use jiff::Timestamp;
use crate::log_meta::{Level, LineMeta, LOCAL};
use crate::settings::LogSettings;
use std::sync::Arc;
use strip_ansi_escapes::strip;

pub struct LogEntry {
    pub arrived: Timestamp,
    /// The time written in the line itself, if any
    pub logged: Option<Timestamp>,
    /// Best known time. LogStorage improves on this using nearby lines.
    pub timestamp: Timestamp,
    pub level: Option<Level>,
    pub source: Arc<str>,     // e.g., "stdout", "stderr", "file.log"
    pub content: String,      // The actual log message
    stripped: Option<String>, // content without ANSI codes, if it had any
    pub is_json: bool,        // true if the content is JSON
    pub line_number: usize,   // The line number within this stream
}

impl LogEntry {
    pub fn new(source: impl Into<Arc<str>>, content: impl Into<String>) -> Self {
        // Terminals can't place tabs inside a widget, and stripping would drop them
        let content_str = content.into().replace('\t', "    ");
        
        // Strip ANSI escape codes, keeping a second copy only if there were any
        let stripped = content_str
            .contains('\x1b')
            .then(|| String::from_utf8_lossy(&strip(&content_str)).into_owned());
        
        let meta = LineMeta::parse(stripped.as_deref().unwrap_or(&content_str));
        let arrived = Timestamp::now();

        Self {
            arrived,
            logged: meta.time,
            timestamp: meta.time.unwrap_or(arrived),
            level: meta.level,
            source: source.into(),
            content: content_str,
            stripped,
            is_json: meta.is_json,
            line_number: 0, // Default value, should be set later
        }
    }
    
    /// The metadata shown before the content, according to settings
    pub fn prefix(&self, settings: &LogSettings) -> String {
        let mut prefix = String::new();
        if settings.show_line_numbers {
            prefix.push_str(&format!("[{:>6}] ", self.line_number));
        }
        if settings.show_time {
            prefix.push_str(&format!("[{}] ", LOCAL.to_datetime(self.timestamp).strftime("%Y-%m-%d %H:%M:%S")));
        }
        if settings.show_source_labels {
            prefix.push_str(&format!("[{}] ", self.source.to_uppercase()));
        }
        if settings.show_file_type {
            prefix.push_str(if self.is_json { "\u{e60b} " } else { "  " });
        }
        prefix
    }

    /// Whether this looks like part of the entry before it, such as a stack trace
    pub fn is_continuation(&self) -> bool {
        self.logged.is_none() && self.plain().starts_with(char::is_whitespace)
    }

    /// The content without ANSI codes
    pub fn plain(&self) -> &str {
        self.stripped.as_deref().unwrap_or(&self.content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_detects_json() {
        let entry = LogEntry::new("a.log", "\x1b[31m{\"a\":1}\x1b[0m");
        assert_eq!(entry.plain(), "{\"a\":1}");
        assert!(entry.is_json);
    }

    #[test]
    fn keeps_tabs_as_spaces() {
        assert_eq!(LogEntry::new("a.log", "a\tb").plain(), "a    b");
    }
}
