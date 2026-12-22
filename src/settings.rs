use std::collections::HashMap;

use regex::{Regex, RegexBuilder};

use crate::log_meta::Level;

/// Which sources are shown. Names ignore case.
#[derive(Clone)]
pub struct SourceVisibility {
    /// Applies to every source that hasn't been set by name
    default: bool,
    by_name: HashMap<String, bool>,
}

impl SourceVisibility {
    pub fn is_visible(&self, name: &str) -> bool {
        self.by_name
            .get(&name.to_lowercase())
            .copied()
            .unwrap_or(self.default)
    }

    pub fn set(&mut self, name: &str, visible: bool) {
        self.by_name.insert(name.to_lowercase(), visible);
    }

    /// Set every source, including ones that haven't appeared yet
    pub fn set_all(&mut self, visible: bool) {
        self.by_name.clear();
        self.default = visible;
    }
}

impl Default for SourceVisibility {
    fn default() -> Self {
        Self {
            default: true,
            by_name: HashMap::new(),
        }
    }
}

/// Compile a user's pattern. Case only matters if it contains a capital.
pub fn parse_pattern(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .case_insensitive(!pattern.chars().any(char::is_uppercase))
        .build()
        .map_err(|err| match err {
            regex::Error::Syntax(_) => "Invalid regex".to_string(),
            err => err.to_string(),
        })
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum SortBy {
    /// The time in each line, where there is one
    #[default]
    Time,
    /// When oxtail read each line
    Arrival,
}

// Global settings
pub struct LogSettings {
    pub sources: SourceVisibility,
    /// Only show entries that match this
    pub filter_in: Option<Regex>,
    /// Hide entries that match this
    pub filter_out: Option<Regex>,
    /// Only show entries at this level or above
    pub min_level: Option<Level>,
    pub sort_by: SortBy,
    /// Current search, highlighted wherever it matches
    pub search: Option<Regex>,

    // Global metadata settings
    pub show_time: bool,
    pub show_source_labels: bool,
    pub show_line_numbers: bool,
    pub show_file_type: bool,
    /// Break long lines into several rows instead of cutting them off
    pub wrap: bool,
    pub show_raw: bool, // When true, shows content with ANSI codes, otherwise shows plain content
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            sources: SourceVisibility::default(),
            filter_in: None,
            filter_out: None,
            min_level: None,
            sort_by: SortBy::default(),
            search: None,
            show_time: true,
            show_source_labels: true,
            show_line_numbers: false,
            show_file_type: false,
            wrap: true,
            show_raw: false, // Default to plain text (no ANSI codes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_use_smart_case() {
        assert!(parse_pattern("error").unwrap().is_match("ERROR"));
        assert!(!parse_pattern("Error").unwrap().is_match("ERROR"));
        assert_eq!(parse_pattern("(").unwrap_err(), "Invalid regex");
    }

    #[test]
    fn source_names_ignore_case() {
        let mut sources = SourceVisibility::default();
        sources.set("App.log", false);
        assert!(!sources.is_visible("App.log"));
        assert!(!sources.is_visible("APP.LOG"));
        assert!(sources.is_visible("other.log"));
    }

    #[test]
    fn hide_all_covers_sources_not_seen_yet() {
        let mut sources = SourceVisibility::default();
        sources.set_all(false);
        sources.set("a.log", true);
        assert!(sources.is_visible("a.log"));
        assert!(!sources.is_visible("stdin"));
    }
}
