use std::io::{self, Write};
use std::iter;
use std::ops::ControlFlow;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use std::thread;
use anyhow::Result;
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
    layout::{Constraint, Direction, Layout},
    Frame, Terminal,
};
use crate::log_entry::LogEntry;
use crate::log_storage::LogStorage;
use crate::settings::LogSettings;
use crate::commands::{self, CommandResult};
use crate::widgets::{CommandPrompt, CommandInputResult, LogViewer, LogViewerExt};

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

struct App {
    logs: LogStorage,
    viewer: LogViewer,
    prompt: CommandPrompt,
    settings: LogSettings,
}

impl App {
    fn new() -> Self {
        Self {
            logs: LogStorage::new(),
            viewer: LogViewer::new(),
            prompt: CommandPrompt::new(),
            settings: LogSettings::default(),
        }
    }

    /// Take in waiting entries. Returns whether there were any.
    fn ingest(&mut self, rx: &Receiver<LogEntry>) -> bool {
        let started = Instant::now();
        let previous_count = self.logs.len();
        let mut received = false;
        while let Ok(entry) = rx.try_recv() {
            self.logs.add_entry(entry);
            received = true;
            if started.elapsed() > INGEST_BUDGET {
                break;
            }
        }
        if received {
            self.logs.commit();
            self.viewer.adjust_for_new_entries(self.logs.len() - previous_count);
        }
        received
    }

    fn draw(&self, f: &mut Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(1)])
            .split(f.size());

        f.render_log_viewer(self.viewer.clone(), chunks[0], &self.logs, &self.settings);
        f.render_widget(self.prompt.clone(), chunks[1]);
        if let Some(column) = self.prompt.cursor_column() {
            let last_column = chunks[1].right().saturating_sub(1);
            f.set_cursor((chunks[1].x + column).min(last_column), chunks[1].y);
        }
    }

    /// Handle an input event. Breaks when it's time to quit.
    fn handle_event(&mut self, event: Event, terminal_height: u16) -> ControlFlow<()> {
        match event {
            Event::Key(key) if self.prompt.is_active() => self.handle_prompt_key(key),
            Event::Key(key) => self.handle_key(key, terminal_height),
            Event::Mouse(mouse) => {
                self.handle_mouse(mouse, terminal_height);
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
                        self.logs.update_filter_from_settings(&self.settings);
                        self.prompt.add_to_history(cmd);
                        self.prompt.deactivate();
                    }
                    CommandResult::Error(err) => {
                        self.prompt.set_status(Some(format!("Error: {}", err)));
                    }
                    CommandResult::Quit => return ControlFlow::Break(()),
                }
            }
            CommandInputResult::Cancelled => self.prompt.deactivate(),
            CommandInputResult::Pending => {}
            CommandInputResult::LineJump(line) => {
                self.viewer.jump_to_line(line, self.logs.len());
                self.prompt.deactivate();
            }
        }
        ControlFlow::Continue(())
    }

    fn handle_key(&mut self, key: Key, terminal_height: u16) -> ControlFlow<()> {
        let page = (terminal_height as usize).saturating_sub(3);
        let total_lines = self.logs.len();
        match key {
            Key::Char('q') => return ControlFlow::Break(()),
            Key::Char(':') => self.prompt.activate(),
            Key::Char('r') => self.settings.show_raw = !self.settings.show_raw,
            Key::Char('p') => {
                self.viewer.set_paused(!self.viewer.is_paused());
            }
            // Vim-style navigation
            Key::Char('j') | Key::Down => {
                self.viewer.scroll_down(1);
            }
            Key::Char('k') | Key::Up => {
                self.viewer.scroll_up(1, total_lines);
            }
            // Beginning/end navigation
            Key::Char('g') | Key::Char('<') => {
                self.viewer.jump_to_start(total_lines);
            }
            Key::Char('G') | Key::Char('>') => {
                self.viewer.jump_to_end();
            }
            Key::PageUp => {
                self.viewer.page_up(page, total_lines);
            }
            Key::PageDown => {
                self.viewer.page_down(page);
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, terminal_height: u16) {
        match mouse {
            MouseEvent::Press(MouseButton::WheelUp, _, _) => {
                self.viewer.scroll_up(3, self.logs.len());
            }
            MouseEvent::Press(MouseButton::WheelDown, _, _) => {
                self.viewer.scroll_down(3);
            }
            // Clicking the command prompt activates it
            MouseEvent::Press(MouseButton::Left, _, y)
                if y == terminal_height && !self.prompt.is_active() =>
            {
                self.prompt.activate();
            }
            _ => {}
        }
    }
}

pub fn run_ui(rx: Receiver<LogEntry>) -> Result<()> {
    // Set up terminal I/O - direct approach without stacking wrappers
    let mut stdout = io::stdout().into_raw_mode()?;

    // Restores the terminal when this function returns, however that happens
    let _guard = TerminalGuard::enter(&mut stdout)?;

    let mut terminal = Terminal::new(TermionBackend::new(stdout))?;
    let events = spawn_input_handler();
    let mut app = App::new();
    let mut drawn_size = None;
    let mut changed = true;

    loop {
        let received = app.ingest(&rx);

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
                    if app.handle_event(event, size.height).is_break() {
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
}
