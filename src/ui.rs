use std::collections::BTreeMap;
use std::io::{self, Write};
use std::iter;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::thread;
use anyhow::Result;
use regex::Regex;
use serde::Serialize;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use unicode_width::UnicodeWidthStr;
use crossbeam_channel::{unbounded, Receiver as CrossbeamReceiver, RecvTimeoutError};
use termion::{
    input::TermRead,
    raw::IntoRawMode,
    event::{Event, Key, MouseEvent, MouseButton},
    cursor,
    screen::{ToAlternateScreen, ToMainScreen},
};
use ratatui::{
    backend::TermionBackend,
    buffer::Buffer,
    layout::{Constraint, Direction, Layout},
    layout::{Rect, Size},
    style::{Color, Style},
    text::Line,
    widgets::{Block, Borders, Clear, Paragraph},
    Frame, Terminal,
};
use crate::docs;
use crate::log_entry::LogEntry;
use crate::log_storage::LogStorage;
use crate::query;
use crate::session::{Reply, Request, Restarted, Status, View};
use crate::sources::{Message, Sources};
use crate::settings::{parse_pattern, LogSettings};
use crate::commands::{self, CommandResult};
use crate::widgets::{Content, CommandPrompt, CommandInputResult, HelpScreen, LogViewer, PromptKind};

// Report clicks and the wheel (1000) using coordinates that work on wide terminals (1006)
const ENABLE_MOUSE: &str = "\x1b[?1000h\x1b[?1006h";
const DISABLE_MOUSE: &str = "\x1b[?1006l\x1b[?1000l";

/// Puts the terminal into full-screen mode and undoes it when dropped
struct TerminalGuard;

impl TerminalGuard {
    fn enter(out: &mut impl Write) -> io::Result<Self> {
        // Leave full-screen mode before a panic message prints, or it would be lost
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            default_hook(info);
        }));

        write!(out, "{}{}{}", ToAlternateScreen, cursor::Hide, ENABLE_MOUSE)?;
        out.flush()?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        // The panic hook has already done this
        if !thread::panicking() {
            restore_terminal();
        }
    }
}

fn restore_terminal() {
    let mut out = io::stdout();
    let _ = write!(out, "{}{}{}", DISABLE_MOUSE, cursor::Show, ToMainScreen);
    let _ = out.flush();
}

// Helper function to spawn an input handling thread
fn spawn_input_handler() -> CrossbeamReceiver<Event> {
    let (tx, rx) = unbounded();
    
    thread::spawn(move || {
        let tty = termion::get_tty().expect("Failed to get TTY");
        let events = tty.events();
        
        for event in events {
            if let Ok(evt) = event {
                if tx.send(evt).is_err() {
                    // Channel closed, receiver dropped, exit thread
                    break;
                }
            }
        }
    });
    
    rx
}

/// Longest time to spend taking in new entries before drawing again
const INGEST_BUDGET: Duration = Duration::from_millis(25);

/// How long to wait for input before checking for new entries
const IDLE_WAIT: Duration = Duration::from_millis(30);

/// Columns to move when scrolling sideways
const SIDEWAYS_STEP: usize = 20;

const UNKNOWN_KEY: &str = "That key does nothing. Press ? for help";

fn to_reply(value: impl Serialize) -> Reply {
    serde_json::to_value(value).map_err(|err| err.to_string())
}

/// Logs, file names and agents can all contain control characters, which could
/// make the terminal do things such as change the clipboard. This is the last
/// step before drawing, so nothing gets around it.
fn remove_control_characters(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        if cell.symbol().contains(char::is_control) {
            let symbol = cell.symbol().replace(char::is_control, "");
            cell.set_symbol(if symbol.is_empty() { " " } else { &symbol });
        }
    }
}

struct App {
    logs: LogStorage,
    viewer: LogViewer,
    prompt: CommandPrompt,
    settings: LogSettings,
    sources: Sources,
    show_sources: bool,
    help: Option<HelpScreen>,
}

impl App {
    fn new(sources: Sources) -> Self {
        Self {
            logs: LogStorage::new(),
            viewer: LogViewer::new(),
            prompt: CommandPrompt::new(),
            settings: LogSettings::default(),
            sources,
            show_sources: false,
            help: None,
        }
    }

    /// Take in waiting messages. Returns whether there were any.
    fn ingest(&mut self, rx: &Receiver<Message>) -> bool {
        let started = Instant::now();
        let mut received = false;
        while let Ok(message) = rx.try_recv() {
            match message {
                Message::Entry(entry) => self.logs.add_entry(entry),
                Message::StdinClosed => self.sources.stdin_open = Some(false),
                Message::Request(request, reply) => {
                    // Include everything received before the request
                    self.logs.commit();
                    self.viewer.sync(&self.logs);
                    let _ = reply.send(self.answer(request));
                }
            }
            received = true;
            if started.elapsed() > INGEST_BUDGET {
                break;
            }
        }
        if received {
            self.logs.commit();
            self.viewer.sync(&self.logs);
        }
        received
    }

    /// Notice when the process stops. Returns whether it just did.
    fn check_process(&mut self) -> bool {
        let Some(process) = &mut self.sources.process else {
            return false;
        };
        let Some(exit) = process.check_exit() else {
            return false;
        };
        self.add_note(format!("process stopped: {exit}"));
        self.sources.process_exit = Some(exit);
        true
    }

    fn restart_process(&mut self) -> Result<(), String> {
        let Some(process) = &mut self.sources.process else {
            return Err("There's no command to restart".to_string());
        };
        match process.restart() {
            Ok(()) => {
                self.sources.process_exit = None;
                self.add_note("process restarted".to_string());
                Ok(())
            }
            Err(err) => {
                self.sources.process_exit = Some("failed to restart".to_string());
                Err(format!("{err:#}"))
            }
        }
    }

    fn restart_and_report(&mut self) {
        if let Err(err) = self.restart_process() {
            self.prompt.set_status(Some(err));
        }
    }

    /// Tell the user what an agent did, unless they're busy typing
    fn report_agent(&mut self, action: String) {
        if !self.prompt.is_active() {
            self.prompt.set_status(Some(format!("An agent {action}")));
        }
    }

    /// Answer a request from another program
    fn answer(&mut self, request: Request) -> Reply {
        match request {
            Request::Status => to_reply(self.status()),
            Request::Read(query) => query::read(&self.logs, &query).and_then(to_reply),
            Request::Context { id, lines } => query::context(&self.logs, id, lines).and_then(to_reply),
            Request::Run { command } => {
                let command = command.trim().trim_start_matches(':');
                match commands::execute_command(command, &mut self.settings) {
                    CommandResult::Success(()) => {
                        self.apply_settings();
                        self.report_agent(format!("ran :{command}"));
                        to_reply(format!("Done. {} lines are visible.", self.logs.len()))
                    }
                    CommandResult::Error(err) => Err(err),
                    CommandResult::Restart => Err("Use restart_command for that".to_string()),
                    CommandResult::Help(_) => Err("Use get_guide for that".to_string()),
                    CommandResult::Quit => Err("Only the user can quit oxtail".to_string()),
                }
            }
            Request::Show { id } => {
                if self.logs.entry(id).is_none() {
                    return Err(format!("No line has id {id}"));
                }
                if !self.logs.is_visible(id) {
                    return Err("The user's filters hide that line. change_view can clear them.".into());
                }
                let position = self.logs.position_of(id);
                self.viewer.jump_to(position, Content { logs: &self.logs, settings: &self.settings });
                self.report_agent("is pointing out this line".to_string());
                to_reply("The user can see it now")
            }
            Request::Restart => {
                // Taken first, since output can arrive before the agent asks for it
                let cursor = self.logs.total().checked_sub(1);
                self.restart_process()?;
                self.report_agent("restarted the command".to_string());
                to_reply(Restarted { cursor })
            }
        }
    }

    fn status(&self) -> Status {
        let mut levels = BTreeMap::new();
        for level in (0..self.logs.total()).filter_map(|id| self.logs.entry(id)?.level) {
            *levels.entry(level).or_insert(0) += 1;
        }
        let pattern = |regex: &Option<Regex>| regex.as_ref().map(Regex::to_string);
        Status {
            session: std::process::id().to_string(),
            name: self.sources.name.clone(),
            directory: std::env::current_dir().unwrap_or_default().display().to_string(),
            sources: self.sources.details(),
            lines: self.logs.total(),
            levels: levels
                .into_iter()
                .map(|(level, count)| (format!("{level:?}").to_lowercase(), count))
                .collect(),
            view: View {
                visible_lines: self.logs.len(),
                filter: pattern(&self.settings.filter_in),
                filter_out: pattern(&self.settings.filter_out),
                min_level: self.settings.min_level,
                current_line: self.logs.id_at(self.viewer.selected()),
                following: self.viewer.is_following(),
            },
        }
    }

    /// Update the view after the settings changed
    fn apply_settings(&mut self) {
        self.logs.update_filter_from_settings(&self.settings);
        self.viewer.sync(&self.logs);
    }

    /// Add a line from oxtail itself to the log
    fn add_note(&mut self, text: String) {
        self.logs.add_entry(LogEntry::new("oxtail", text));
        self.logs.commit();
        self.viewer.sync(&self.logs);
    }

    fn draw(&mut self, f: &mut Frame) {
        self.draw_contents(f);
        remove_control_characters(f.buffer_mut());
    }

    fn draw_contents(&mut self, f: &mut Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(1)])
            .split(f.area());

        let content = Content { logs: &self.logs, settings: &self.settings };
        self.viewer
            .render(chunks[0], f.buffer_mut(), content, &self.sources.summary());
        if self.show_sources {
            self.draw_sources(f, chunks[0]);
        }
        if let Some(help) = &mut self.help {
            help.render(chunks[0], f.buffer_mut());
        }
        f.render_widget(self.prompt.clone(), chunks[1]);
        if let Some(column) = self.prompt.cursor_column() {
            let last_column = chunks[1].right().saturating_sub(1);
            f.set_cursor_position(((chunks[1].x + column).min(last_column), chunks[1].y));
        }
    }

    /// List every source below the summary in the corner
    fn draw_sources(&self, f: &mut Frame, area: Rect) {
        let lines: Vec<Line> = self
            .sources
            .details()
            .into_iter()
            .chain([self.sources.session_note()])
            .map(Line::from)
            .collect();
        let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 2;
        let width = width.min(area.width);
        let popup = Rect {
            x: area.right() - width,
            y: area.y + 1,
            width,
            height: lines.len() as u16 + 2,
        }
        .intersection(area);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Magenta));
        f.render_widget(Clear, popup);
        f.render_widget(Paragraph::new(lines).block(block), popup);
    }

    /// Handle an input event. Breaks when it's time to quit.
    fn handle_event(&mut self, event: Event, size: Size) -> ControlFlow<()> {
        match event {
            Event::Key(key) if self.prompt.is_active() => self.handle_prompt_key(key),
            Event::Key(key) if self.help.is_some() => self.handle_help_key(key),
            Event::Key(key) => self.handle_key(key),
            Event::Mouse(mouse) => {
                self.handle_mouse(mouse, size);
                ControlFlow::Continue(())
            }
            _ => ControlFlow::Continue(()),
        }
    }

    fn handle_prompt_key(&mut self, key: Key) -> ControlFlow<()> {
        let (_, result) = self.prompt.handle_key_event(key);
        match result {
            CommandInputResult::Command(cmd) => {
                match commands::execute_command(&cmd, &mut self.settings) {
                    CommandResult::Success(_) => {
                        self.apply_settings();
                        self.prompt.add_to_history(cmd);
                        self.prompt.deactivate();
                    }
                    CommandResult::Error(err) => {
                        self.prompt.set_status(Some(format!("Error: {}", err)));
                    }
                    CommandResult::Help(name) => match name {
                        Some(name) => match docs::help_on(&name) {
                            Ok(text) => {
                                self.prompt.add_to_history(cmd);
                                self.prompt.deactivate();
                                self.help = Some(HelpScreen::new(text));
                            }
                            Err(err) => self.prompt.set_status(Some(err)),
                        },
                        None => {
                            self.prompt.deactivate();
                            self.show_help();
                        }
                    },
                    CommandResult::Restart => {
                        self.prompt.add_to_history(cmd);
                        self.prompt.deactivate();
                        self.restart_and_report();
                    }
                    CommandResult::Quit => return ControlFlow::Break(()),
                }
            }
            CommandInputResult::Search(pattern) => match parse_pattern(&pattern) {
                Ok(regex) => {
                    if !pattern.is_empty() {
                        self.settings.search = Some(regex);
                        self.prompt.add_to_history(pattern);
                    }
                    self.prompt.deactivate();
                    self.find_nearest();
                }
                Err(err) => self.prompt.set_status(Some(format!("Error: {err}"))),
            },
            CommandInputResult::Cancelled => self.prompt.deactivate(),
            CommandInputResult::Pending => {}
            CommandInputResult::LineJump(line) => {
                self.viewer.jump_to(line.saturating_sub(1), Content { logs: &self.logs, settings: &self.settings });
                self.prompt.deactivate();
            }
        }
        ControlFlow::Continue(())
    }

    fn show_help(&mut self) {
        self.help = Some(HelpScreen::new(docs::guide()));
    }

    fn handle_help_key(&mut self, key: Key) -> ControlFlow<()> {
        let Some(help) = &mut self.help else {
            return ControlFlow::Continue(());
        };
        let page = help.height();
        match key {
            Key::Ctrl('c') => return ControlFlow::Break(()),
            Key::Char('q' | '?') | Key::Esc => self.help = None,
            Key::Char('j') | Key::Down => help.scroll_down(1),
            Key::Char('k') | Key::Up => help.scroll_up(1),
            Key::Char(' ') | Key::PageDown => help.scroll_down(page),
            Key::PageUp => help.scroll_up(page),
            Key::Char('g') | Key::Home => help.scroll_up(usize::MAX),
            Key::Char('G') | Key::End => help.scroll_down(usize::MAX),
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn handle_key(&mut self, key: Key) -> ControlFlow<()> {
        self.prompt.set_status(None);
        let content = Content { logs: &self.logs, settings: &self.settings };
        match key {
            Key::Char('q') | Key::Ctrl('c') => return ControlFlow::Break(()),
            Key::Char(':') => self.prompt.activate(PromptKind::Command),
            Key::Char('/') => self.prompt.activate(PromptKind::Search),
            Key::Char('n') => self.find_next(true),
            Key::Char('N') => self.find_next(false),
            Key::Char('?') => self.show_help(),
            Key::Char('s') => self.show_sources = !self.show_sources,
            // Only once it has stopped, so a stray key press can't interrupt it
            Key::Char('R') if self.sources.process_exit.is_some() => self.restart_and_report(),
            Key::Char('R') => {
                let status = match self.sources.process {
                    Some(_) => "The command is still running. Use :restart to restart it anyway",
                    None => "There's no command to restart",
                };
                self.prompt.set_status(Some(status.to_string()));
            }
            Key::Esc if self.show_sources => self.show_sources = false,
            Key::Esc => self.settings.search = None,
            Key::Char('r') => self.settings.show_raw = !self.settings.show_raw,
            Key::Char('p') => self.viewer.toggle_paused(content),
            // Vim-style navigation
            Key::Char('j') | Key::Down => self.viewer.move_down(content),
            Key::Char('k') | Key::Up => self.viewer.move_up(content),
            Key::Char('g') | Key::Char('<') | Key::Home => self.viewer.jump_to(0, content),
            Key::Char('G') | Key::Char('>') | Key::End => self.viewer.jump_to_end(content),
            Key::Char('w') => self.settings.wrap = !self.settings.wrap,
            Key::Char('h' | 'l') | Key::Left | Key::Right if self.settings.wrap => {
                let hint = "Press w to turn off wrapping and scroll sideways";
                self.prompt.set_status(Some(hint.to_string()));
            }
            Key::Char('h') | Key::Left => self.viewer.scroll_left(SIDEWAYS_STEP),
            Key::Char('l') | Key::Right => self.viewer.scroll_right(SIDEWAYS_STEP),
            Key::PageUp => self.viewer.page_up(content),
            Key::PageDown => self.viewer.page_down(content),
            _ => self.prompt.set_status(Some(UNKNOWN_KEY.to_string())),
        }
        ControlFlow::Continue(())
    }

    /// Go to the next match, or the closest one behind if there's nothing ahead.
    /// While following, that means the most recent match.
    fn find_nearest(&mut self) {
        let Some(regex) = &self.settings.search else {
            return;
        };
        let from = self.viewer.selected();
        let found = self
            .logs
            .find_forward(regex, from)
            .or_else(|| self.logs.find_backward(regex, from));
        self.go_to_match(found, "No matches");
    }

    fn find_next(&mut self, forward: bool) {
        let Some(regex) = &self.settings.search else {
            return;
        };
        let from = self.viewer.selected();
        let found = if forward {
            self.logs.find_forward(regex, from + 1)
        } else {
            self.logs.find_backward(regex, from)
        };
        self.go_to_match(found, "No more matches");
    }

    fn go_to_match(&mut self, found: Option<usize>, otherwise: &str) {
        match found {
            Some(position) => self.viewer.jump_to(position, Content { logs: &self.logs, settings: &self.settings }),
            None => self.prompt.set_status(Some(otherwise.to_string())),
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, size: Size) {
        if let Some(help) = &mut self.help {
            match mouse {
                MouseEvent::Press(MouseButton::WheelUp, _, _) => help.scroll_up(3),
                MouseEvent::Press(MouseButton::WheelDown, _, _) => help.scroll_down(3),
                _ => {}
            }
            return;
        }
        match mouse {
            MouseEvent::Press(MouseButton::WheelUp, _, _) => {
                self.viewer.scroll_up(3, Content { logs: &self.logs, settings: &self.settings });
            }
            MouseEvent::Press(MouseButton::WheelDown, _, _) => {
                self.viewer.scroll_down(3, Content { logs: &self.logs, settings: &self.settings });
            }
            // Clicking the summary in the corner lists the sources
            MouseEvent::Press(MouseButton::Left, x, 1)
                if x as usize + self.sources.summary().width() + 1 >= size.width as usize =>
            {
                self.show_sources = !self.show_sources;
            }
            // Clicking the command prompt activates it
            MouseEvent::Press(MouseButton::Left, _, y)
                if y == size.height && !self.prompt.is_active() =>
            {
                self.prompt.activate(PromptKind::Command);
            }
            _ => {}
        }
    }
}

pub fn run_ui(rx: Receiver<Message>, sources: Sources) -> Result<()> {
    // Set up terminal I/O - direct approach without stacking wrappers
    let mut stdout = io::stdout().into_raw_mode()?;

    // Restores the terminal when this function returns, however that happens
    let _guard = TerminalGuard::enter(&mut stdout)?;

    // Quit normally when asked to stop, so the command and terminal are cleaned up
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [SIGHUP, SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&stop))?;
    }

    let mut terminal = Terminal::new(TermionBackend::new(stdout))?;
    let events = spawn_input_handler();
    let mut app = App::new(sources);
    let mut drawn_size = None;
    let mut changed = true;

    while !stop.load(Ordering::Relaxed) {
        let received = app.ingest(&rx);
        changed |= app.check_process();

        // Only draw when something could look different
        let size = terminal.size()?;
        if changed || received || drawn_size != Some(size) {
            terminal.draw(|f| app.draw(f))?;
            drawn_size = Some(size);
            changed = false;
        }

        // Don't wait if there may be more entries to take in
        let wait = if received { Duration::ZERO } else { IDLE_WAIT };
        match events.recv_timeout(wait) {
            Ok(event) => {
                for event in iter::once(event).chain(events.try_iter()) {
                    if app.handle_event(event, size).is_break() {
                        return Ok(());
                    }
                }
                changed = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            // The terminal is gone
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(lines: &[&str]) -> App {
        let (tx, rx) = std::sync::mpsc::channel();
        for line in lines {
            tx.send(Message::Entry(LogEntry::new("a.log", *line))).unwrap();
        }
        let mut app = App::new(Sources::default());
        app.ingest(&rx);
        app
    }

    fn press(app: &mut App, keys: &str) {
        for key in keys.chars() {
            let _ = app.handle_event(Event::Key(Key::Char(key)), Size::new(80, 24));
        }
    }

    #[test]
    fn searches_from_the_current_line() {
        let mut app = app(&["error 1", "ok", "error 2", "ok", "ok"]);
        press(&mut app, "/error\n");
        assert_eq!(app.viewer.selected(), 2); // Nothing ahead, so the most recent
        press(&mut app, "N");
        assert_eq!(app.viewer.selected(), 0);
        press(&mut app, "nn");
        assert_eq!(app.viewer.selected(), 2);
    }

    #[test]
    fn filtering_keeps_the_current_line() {
        let mut app = app(&["a1", "b1", "a2", "b2", "a3"]);
        press(&mut app, ":3\n:filter a\n");
        assert_eq!(app.logs.len(), 3);
        assert_eq!(app.logs.get(app.viewer.selected()).unwrap().plain(), "a2");
    }

    /// Every key that could be pressed, named the way the docs name it
    fn all_keys() -> Vec<(String, Key)> {
        let mut keys = vec![
            ("Down".to_string(), Key::Down),
            ("Up".to_string(), Key::Up),
            ("Left".to_string(), Key::Left),
            ("Right".to_string(), Key::Right),
            ("PageDown".to_string(), Key::PageDown),
            ("PageUp".to_string(), Key::PageUp),
            ("Home".to_string(), Key::Home),
            ("End".to_string(), Key::End),
            ("Esc".to_string(), Key::Esc),
        ];
        keys.extend(('!'..='~').map(|c| (c.to_string(), Key::Char(c))));
        keys.extend(('a'..='z').map(|c| (format!("Ctrl+{}", c.to_uppercase()), Key::Ctrl(c))));
        keys
    }

    #[test]
    fn documented_keys_match_the_ones_that_work() {
        let documented: Vec<&str> = docs::KEYS
            .iter()
            .flat_map(|(_, keys)| keys.iter().flat_map(|doc| doc.keys))
            .copied()
            .collect();
        for (name, key) in all_keys() {
            let mut app = app(&["one"]);
            let _ = app.handle_key(key);
            let works = app.prompt.status() != Some(UNKNOWN_KEY);
            assert_eq!(works, documented.contains(&name.as_str()), "{name}");
        }
        for name in documented {
            assert!(all_keys().iter().any(|(known, _)| known == name), "{name}");
        }
    }

    #[test]
    fn help_opens_scrolls_and_closes() {
        let mut app = app(&["one"]);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
        let mut screen = |app: &mut App| {
            terminal.draw(|f| app.draw(f)).unwrap();
            let cells = &terminal.backend().buffer().content;
            cells.iter().map(|cell| cell.symbol()).collect::<String>()
        };
        press(&mut app, "?");
        assert!(screen(&mut app).contains("Getting started"));
        press(&mut app, "G");
        assert!(screen(&mut app).contains("This pauses their view."));
        press(&mut app, "q:help filter\n");
        assert!(screen(&mut app).contains(":filter timeout|refused"));
        press(&mut app, "q");
        assert!(!screen(&mut app).contains("Help"));
    }

    #[test]
    fn agents_can_change_the_view_but_not_quit() {
        let mut app = app(&["a1", "b1", "a2"]);
        let run = |app: &mut App, command: &str| {
            app.answer(Request::Run { command: command.to_string() })
        };
        assert!(run(&mut app, ":filter a").is_ok());
        assert_eq!(app.logs.len(), 2);
        assert_eq!(app.prompt.status(), Some("An agent ran :filter a"));
        assert!(app.answer(Request::Show { id: 1 }).is_err());
        assert!(app.answer(Request::Show { id: 0 }).is_ok());
        assert_eq!(app.viewer.selected(), 0);
        for command in ["quit", "restart", "nonsense"] {
            assert!(run(&mut app, command).is_err(), "{command}");
        }
        assert!(app.answer(Request::Restart).is_err());

        let status = app.status();
        assert_eq!((status.lines, status.view.visible_lines), (3, 2));
        assert_eq!(status.view.filter.as_deref(), Some("a"));
        assert!(!status.view.following);
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        let hostile = "x\x1b]52;c;SEFDS0VE\x07y\u{9b}31m\x07\x08\x7f\x1bPq\x1b\\z";
        let mut app = app(&[hostile, "\u{9b}2J\x08"]);
        app.sources.files = vec![hostile.to_string(), "b".to_string()];
        app.show_sources = true;
        app.report_agent(hostile.to_string());
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
        for raw in [false, true] {
            app.settings.show_raw = raw;
            terminal.draw(|f| app.draw(f)).unwrap();
            let cells = &terminal.backend().buffer().content;
            assert!(cells.iter().all(|cell| !cell.symbol().contains(char::is_control)));
        }
    }
}
