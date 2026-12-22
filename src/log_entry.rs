use chrono::{DateTime, Local};
use crate::settings::LogSettings;
use serde::de::IgnoredAny;
use std::sync::Arc;
use strip_ansi_escapes::strip;

pub struct LogEntry {
    pub timestamp: DateTime<Local>,
    pub source: Arc<str>,    // e.g., "stdout", "stderr", "file.log"
    pub content: String,     // The actual log message
    stripped: Option<String>, // content without ANSI codes, if it had any
    pub is_json: bool,       // true if the content is JSON
    pub line_number: usize,  // The line number within this stream
}

impl LogEntry {
    pub fn new(source: impl Into<Arc<str>>, content: impl Into<String>) -> Self {
        // Terminals can't place tabs inside a widget, and stripping would drop them
        let content_str = content.into().replace('\t', "    ");
        
        // Strip ANSI escape codes, keeping a second copy only if there were any
        let stripped = content_str
            .contains('\x1b')
            .then(|| String::from_utf8_lossy(&strip(&content_str)).into_owned());
        
        // Check if content is a JSON object or array
        let plain = stripped.as_deref().unwrap_or(&content_str);
        let is_json = plain.trim_start().starts_with(['{', '['])
            && serde_json::from_str::<IgnoredAny>(plain).is_ok();
            
        Self {
            timestamp: Local::now(),
            source: source.into(),
            content: content_str,
            stripped,
            is_json,
            line_number: 0, // Default value, should be set later
        }
    }
    
    // Format the entry according to settings
    pub fn format(&self, settings: &LogSettings) -> String {
        let mut parts = Vec::new();

        // Add line number if enabled
        if settings.show_line_numbers {
            parts.push(format!("[{:>6}]", self.line_number));
        }
        
        // Add timestamp if enabled
        if settings.show_time {
            parts.push(format!("[{}]", self.timestamp.format("%Y-%m-%d %H:%M:%S")));
        }
        
        // Add source label if enabled
        if settings.show_source_labels {
            parts.push(format!("[{}]", self.source.to_uppercase()));
        }
        
        // Choose between raw content (with ANSI codes) or plain content
        let display_content = if settings.show_raw {
            self.content.as_str()
        } else {
            self.plain()
        };
        
        // Add the content with file type indicator if enabled
        let content_with_type = if settings.show_file_type {
            if self.is_json {
                format!("\u{e60b} {}", display_content)
            } else {
                format!("  {}", display_content)
            }
        } else {
            display_content.to_string()
        };
        
        parts.push(content_with_type);
        
        parts.join(" ")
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
