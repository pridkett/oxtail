use std::collections::HashMap;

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

// Global settings
pub struct LogSettings {
    pub sources: SourceVisibility,

    // Global metadata settings
    pub show_time: bool,
    pub show_source_labels: bool,
    pub show_line_numbers: bool,
    pub show_file_type: bool,
    pub show_raw: bool, // When true, shows content with ANSI codes, otherwise shows plain content
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            sources: SourceVisibility::default(),
            show_time: true,
            show_source_labels: true,
            show_line_numbers: false,
            show_file_type: false,
            show_raw: false, // Default to plain text (no ANSI codes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
