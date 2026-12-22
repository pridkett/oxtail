use termion::event::Key;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Widget,
};
use unicode_width::UnicodeWidthStr;

use crate::docs;

/// What the prompt is being used for
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PromptKind {
    Command,
    Search,
}

/// Result returned after command input is complete
#[derive(Debug, Clone)]
pub enum CommandInputResult {
    /// Command was accepted and should be processed
    Command(String),
    /// User cancelled the command input
    Cancelled,
    /// Still in input mode, no command to process yet
    Pending,
    /// Jump to specific line number
    LineJump(usize),
    /// Search for a pattern
    Search(String),
}

/// Manages command history for the command prompt
#[derive(Debug, Clone, Default)]
pub struct CommandHistory {
    commands: Vec<String>,
    position: Option<usize>,
}

impl CommandHistory {
    /// Create a new empty command history
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
            position: None,
        }
    }
    
    /// Add a command to the history
    pub fn add(&mut self, command: String) {
        if !command.trim().is_empty() {
            self.commands.push(command);
        }
        self.position = None;
    }
    
    /// Navigate up in command history
    pub fn up(&mut self) -> Option<String> {
        if self.commands.is_empty() {
            return None;
        }
        
        match self.position {
            None => {
                // First time pressing up, start at the most recent command
                self.position = Some(self.commands.len() - 1);
            }
            Some(pos) if pos > 0 => {
                // Move up in history
                self.position = Some(pos - 1);
            }
            _ => {}
        }
        
        self.position.map(|pos| self.commands[pos].clone())
    }
    
    /// Navigate down in command history
    pub fn down(&mut self) -> Option<String> {
        match self.position {
            Some(pos) if pos < self.commands.len() - 1 => {
                // Move down in history
                self.position = Some(pos + 1);
                Some(self.commands[pos + 1].clone())
            }
            Some(_) => {
                // At the end of history, return to empty
                self.position = None;
                Some(String::new())
            }
            None => None,
        }
    }
    
    /// Search command history for a given query
    pub fn search(&mut self, query: &str) -> Option<String> {
        if query.is_empty() || self.commands.is_empty() {
            return None;
        }
        
        // Search backwards from current position or end
        let start = self.position.unwrap_or(self.commands.len());
        for i in (0..start).rev() {
            if self.commands[i].contains(query) {
                self.position = Some(i);
                return Some(self.commands[i].clone());
            }
        }
        None
    }
}

/// A command prompt widget for ratatui
#[derive(Debug, Clone)]
pub struct CommandPrompt {
    /// The current input buffer
    buffer: String,
    /// Cursor position as a byte offset, always on a character boundary
    cursor_position: usize,
    kind: PromptKind,
    /// Command history
    history: CommandHistory,
    /// Search history
    searches: CommandHistory,
    /// Status message (shown after command execution)
    status: Option<String>,
    /// Whether we're in search mode
    search_mode: bool,
    /// Current search query
    search_query: String,
    /// Whether the prompt is active
    active: bool,
}

impl Default for CommandPrompt {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandPrompt {
    /// Create a new command prompt widget
    pub fn new() -> Self {
        Self {
            buffer: String::new(),
            cursor_position: 0,
            kind: PromptKind::Command,
            history: CommandHistory::new(),
            searches: CommandHistory::new(),
            status: None,
            search_mode: false,
            search_query: String::new(),
            active: false,
        }
    }
    
    /// Activate the command prompt
    pub fn activate(&mut self, kind: PromptKind) {
        self.active = true;
        self.kind = kind;
        self.buffer.clear();
        self.cursor_position = 0;
        self.status = None;
        self.search_mode = false;
        self.search_query.clear();
    }
    
    /// Deactivate the command prompt
    pub fn deactivate(&mut self) {
        self.active = false;
        self.buffer.clear();
        self.cursor_position = 0;
        self.status = None;
        self.search_mode = false;
        self.search_query.clear();
    }
    
    /// Check if the prompt is currently active
    pub fn is_active(&self) -> bool {
        self.active
    }
    
    /// Set a status message
    pub fn set_status(&mut self, status: Option<String>) {
        self.status = status;
    }
    
    #[cfg(test)]
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }
    
    /// Add a command to history
    pub fn add_to_history(&mut self, command: String) {
        self.history().add(command);
    }
    
    /// History for whatever the prompt is being used for
    fn history(&mut self) -> &mut CommandHistory {
        match self.kind {
            PromptKind::Command => &mut self.history,
            PromptKind::Search => &mut self.searches,
        }
    }

    fn search_history(&mut self) -> Option<String> {
        let query = self.search_query.clone();
        self.history().search(&query)
    }

    /// Finish typing a command's name, as far as it's clear which one is meant
    fn complete(&mut self) {
        if self.kind != PromptKind::Command || self.buffer.contains(' ') {
            return;
        }
        let commands = docs::commands_starting_with(&self.buffer);
        let Some(first) = commands.first() else {
            return;
        };
        let first = first.names[0];
        let shared = (self.buffer.len()..=first.len())
            .rev()
            .find(|&end| commands.iter().all(|doc| doc.names[0].starts_with(&first[..end])))
            .unwrap_or(self.buffer.len());
        self.buffer = first[..shared].to_string();
        if commands.len() == 1 && !commands[0].args.is_empty() {
            self.buffer.push(' ');
        }
        self.cursor_position = self.buffer.len();
    }

    /// What could be typed next
    fn hint(&self) -> String {
        if self.kind == PromptKind::Search {
            return if self.buffer.is_empty() { "regex" } else { "" }.to_string();
        }
        let name = self.buffer.split(' ').next().unwrap_or_default();
        if let Some(doc) = docs::find_command(name) {
            return format!("{} - {}", doc.usage(), doc.summary);
        }
        if self.buffer.contains(' ') {
            return String::new();
        }
        let names: Vec<_> = docs::commands_starting_with(name)
            .iter()
            .map(|doc| doc.names[0])
            .collect();
        names.join("  ")
    }

    /// Start of the character before the cursor
    fn previous_boundary(&self) -> usize {
        self.buffer[..self.cursor_position]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    /// Text shown before the buffer
    fn prefix(&self) -> String {
        if self.search_mode {
            format!("(reverse-i-search)`{}': ", self.search_query)
        } else {
            match self.kind {
                PromptKind::Command => ":".to_string(),
                PromptKind::Search => "/".to_string(),
            }
        }
    }

    /// Screen column of the cursor, or None when the prompt isn't active
    pub fn cursor_column(&self) -> Option<u16> {
        let before_cursor = &self.buffer[..self.cursor_position];
        self.active
            .then(|| (self.prefix().width() + before_cursor.width()) as u16)
    }

    /// Handle keyboard input, returning whether the input was consumed
    /// and any completed command
    pub fn handle_key_event(&mut self, key: Key) -> (bool, CommandInputResult) {
        if !self.active {
            return (false, CommandInputResult::Pending);
        }
        
        // Handle search mode separately
        if self.search_mode {
            match key {
                Key::Esc => {
                    // Exit search mode but stay in command mode
                    self.search_mode = false;
                    self.search_query.clear();
                    return (true, CommandInputResult::Pending);
                },
                Key::Char('\n') => {
                    // Accept the search result and exit search mode
                    self.search_mode = false;
                    self.search_query.clear();
                    self.cursor_position = self.buffer.len();
                    return (true, CommandInputResult::Pending);
                },
                Key::Char(c) => {
                    // Add character to search query and search
                    self.search_query.push(c);
                    if let Some(result) = self.search_history() {
                        self.buffer = result;
                        self.cursor_position = self.buffer.len();
                    }
                    return (true, CommandInputResult::Pending);
                },
                Key::Backspace => {
                    // Remove character from search query and search again
                    if !self.search_query.is_empty() {
                        self.search_query.pop();
                        if let Some(result) = self.search_history() {
                            self.buffer = result;
                            self.cursor_position = self.buffer.len();
                        }
                    }
                    return (true, CommandInputResult::Pending);
                },
                _ => return (true, CommandInputResult::Pending),
            }
        } else {
            // Regular command mode
            match key {
                Key::Esc => {
                    return (true, CommandInputResult::Cancelled);
                },
                Key::Char('\n') => {
                    if self.kind == PromptKind::Search {
                        return (true, CommandInputResult::Search(self.buffer.clone()));
                    }
                    // Check if the buffer contains only numbers
                    if let Ok(line_number) = self.buffer.parse::<usize>() {
                        return (true, CommandInputResult::LineJump(line_number));
                    } else {
                        // Return the command for execution
                        let cmd = self.buffer.clone();
                        return (true, CommandInputResult::Command(cmd));
                    }
                },
                Key::Char('\t') => self.complete(),
                Key::Ctrl('a') => {
                    // Ctrl+A: Move to beginning of line
                    self.cursor_position = 0;
                },
                Key::Ctrl('e') => {
                    // Ctrl+E: Move to end of line
                    self.cursor_position = self.buffer.len();
                },
                Key::Ctrl('k') => {
                    // Ctrl+K: Kill to end of line
                    if self.cursor_position < self.buffer.len() {
                        self.buffer.truncate(self.cursor_position);
                    }
                },
                Key::Ctrl('u') => {
                    // Ctrl+U: Kill to beginning of line
                    if self.cursor_position > 0 {
                        self.buffer = self.buffer[self.cursor_position..].to_string();
                        self.cursor_position = 0;
                    }
                },
                Key::Ctrl('w') => {
                    // Ctrl+W: Delete word backward
                    let before = self.buffer[..self.cursor_position].trim_end();
                    let new_pos = before
                        .char_indices()
                        .rev()
                        .find(|(_, c)| c.is_whitespace())
                        .map_or(0, |(i, c)| i + c.len_utf8());
                    self.buffer.replace_range(new_pos..self.cursor_position, "");
                    self.cursor_position = new_pos;
                },
                Key::Ctrl('r') => {
                    // Ctrl+R: Reverse search
                    self.search_mode = true;
                    self.search_query.clear();
                },
                Key::Char(c) => {
                    self.status = None; // Clear status when editing
                    
                    // Insert character at cursor position
                    self.buffer.insert(self.cursor_position, c);
                    self.cursor_position += c.len_utf8();
                },
                Key::Backspace => {
                    self.status = None; // Clear status when editing
                    
                    // Handle backspace at cursor position
                    if self.cursor_position > 0 {
                        self.cursor_position = self.previous_boundary();
                        self.buffer.remove(self.cursor_position);
                    }
                },
                Key::Delete => {
                    self.status = None;
                    // Delete character under cursor
                    if self.cursor_position < self.buffer.len() {
                        self.buffer.remove(self.cursor_position);
                    }
                },
                Key::Left => {
                    // Move cursor left
                    self.cursor_position = self.previous_boundary();
                },
                Key::Right => {
                    // Move cursor right
                    if let Some(c) = self.buffer[self.cursor_position..].chars().next() {
                        self.cursor_position += c.len_utf8();
                    }
                },
                Key::Home => {
                    // Move to beginning of line
                    self.cursor_position = 0;
                },
                Key::End => {
                    // Move to end of line
                    self.cursor_position = self.buffer.len();
                },
                Key::Up => {
                    // Navigate command history backward
                    if let Some(cmd) = self.history().up() {
                        self.buffer = cmd;
                        self.cursor_position = self.buffer.len();
                    }
                },
                Key::Down => {
                    // Navigate command history forward
                    if let Some(cmd) = self.history().down() {
                        self.buffer = cmd;
                        self.cursor_position = self.buffer.len();
                    } else {
                        self.buffer = String::new();
                        self.cursor_position = 0;
                    }
                },
                _ => {},
            }
            return (true, CommandInputResult::Pending);
        }
    }
}

impl Widget for CommandPrompt {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if !self.active {
            // In normal mode, show a message about the last action or some help
            let normal_text = self
                .status
                .as_deref()
                .unwrap_or("Press ? for help, : for commands, / to search");
            let span = Span::styled(normal_text, Style::default().fg(Color::Gray));
            buf.set_span(area.x, area.y, &span, area.width);
            return;
        }
        
        let mut display_text = self.prefix() + &self.buffer;
        if let (false, Some(msg)) = (self.search_mode, &self.status) {
            display_text.push_str(&format!(" | {msg}"));
        }
        
        let style = if self.search_mode {
            Style::default().fg(Color::Blue)
        } else if self.status.is_some() {
            Style::default().fg(Color::Green)
        } else {
            Style::default().fg(Color::White)
        };
        
        let mut spans = vec![Span::styled(display_text, style)];
        if !self.search_mode && self.status.is_none() {
            let hint = format!("    {}", self.hint());
            spans.push(Span::styled(hint, Style::default().fg(Color::DarkGray)));
        }
        buf.set_line(area.x, area.y, &Line::from(spans), area.width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> CommandPrompt {
        let mut prompt = CommandPrompt::new();
        prompt.activate(PromptKind::Command);
        for c in text.chars() {
            prompt.handle_key_event(Key::Char(c));
        }
        prompt
    }

    #[test]
    fn edits_multibyte_text() {
        let mut prompt = typed("é日x");
        prompt.handle_key_event(Key::Left);
        prompt.handle_key_event(Key::Backspace);
        assert_eq!(prompt.buffer, "éx");
        prompt.handle_key_event(Key::Left);
        prompt.handle_key_event(Key::Right);
        prompt.handle_key_event(Key::Char('ü'));
        assert_eq!(prompt.buffer, "éüx");
        prompt.handle_key_event(Key::Home);
        prompt.handle_key_event(Key::Delete);
        assert_eq!(prompt.buffer, "üx");
    }

    #[test]
    fn deletes_words_backward() {
        let mut prompt = typed("hide café crème  ");
        prompt.handle_key_event(Key::Ctrl('w'));
        assert_eq!(prompt.buffer, "hide café ");
        prompt.handle_key_event(Key::Ctrl('w'));
        prompt.handle_key_event(Key::Ctrl('w'));
        prompt.handle_key_event(Key::Ctrl('w'));
        assert_eq!(prompt.buffer, "");
    }

    #[test]
    fn tab_completes_commands() {
        let complete = |text: &str| {
            let mut prompt = typed(text);
            prompt.handle_key_event(Key::Char('\t'));
            prompt.buffer
        };
        assert_eq!(complete("lev"), "level ");
        assert_eq!(complete("f"), "filter");
        assert_eq!(complete("cl"), "clear");
        assert_eq!(complete("zzz"), "zzz");
        assert_eq!(complete("filter a"), "filter a");
    }

    #[test]
    fn hints_describe_the_command() {
        assert_eq!(typed("filt").hint(), "filter  filter-out");
        assert!(typed("level warn").hint().starts_with("level trace|debug"));
    }

    #[test]
    fn cursor_column_counts_wide_characters() {
        assert_eq!(typed("é日").cursor_column(), Some(4));
        assert_eq!(CommandPrompt::new().cursor_column(), None);
    }

    #[test]
    fn numbers_jump_to_a_line() {
        let (_, result) = typed("42").handle_key_event(Key::Char('\n'));
        assert!(matches!(result, CommandInputResult::LineJump(42)));
    }
}
