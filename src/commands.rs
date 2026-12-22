use crate::log_meta::Level;
use crate::settings::{parse_pattern, LogSettings, SortBy};

pub enum CommandResult {
    Success(()),  // Changed to unit type as we don't use the string value
    Error(String),
    Quit,
    Restart,
    /// Show help, on a command or topic if one was named
    Help(Option<String>),
}

pub fn execute_command(cmd: &str, settings: &mut LogSettings) -> CommandResult {
    let parts: Vec<&str> = cmd.trim().split_whitespace().collect();
    
    if parts.is_empty() {
        return CommandResult::Success({});
    }
    
    match parts[0] {
        // Quit command
        "q" | "quit" => {
            CommandResult::Quit
        },
        
        "help" => CommandResult::Help(parts.get(1).map(|name| name.to_string())),
        
        "restart" => CommandResult::Restart,
        
        // With no pattern, these clear the filter
        "filter" | "filter-out" => {
            // Take the pattern as typed, since spaces matter in a regex
            let pattern = cmd.trim_start()[parts[0].len()..].trim_start();
            let regex = match pattern {
                "" => None,
                _ => match parse_pattern(pattern) {
                    Ok(regex) => Some(regex),
                    Err(err) => return CommandResult::Error(err),
                },
            };
            if parts[0] == "filter" {
                settings.filter_in = regex;
            } else {
                settings.filter_out = regex;
            }
            CommandResult::Success(())
        },
        
        "level" => {
            settings.min_level = match parts.get(1) {
                None | Some(&"all") => None,
                Some(name) => match Level::parse(name) {
                    Some(level) => Some(level),
                    None => return CommandResult::Error(format!("Unknown level: {}", name)),
                },
            };
            CommandResult::Success(())
        },
        
        "wrap" => {
            settings.wrap = match parts.get(1) {
                Some(&"on") => true,
                Some(&"off") => false,
                _ => return CommandResult::Error("Turn wrapping on or off".to_string()),
            };
            CommandResult::Success(())
        },
        
        "sort" => {
            settings.sort_by = match parts.get(1) {
                Some(&"time") => SortBy::Time,
                Some(&"arrival") => SortBy::Arrival,
                _ => return CommandResult::Error("Sort by time or arrival".to_string()),
            };
            CommandResult::Success(())
        },
        
        "clear" => {
            settings.min_level = None;
            settings.filter_in = None;
            settings.filter_out = None;
            settings.search = None;
            CommandResult::Success(())
        },
        
        // Source visibility commands - accept both full and shortened forms
        "show_source" | "show" => {
            if parts.len() < 2 {
                return CommandResult::Error("Source name required".to_string());
            }
            
            let source_name = &parts[1..].join(" ");
            if source_name == "all" {
                settings.sources.set_all(true);
                CommandResult::Success(())
            } else {
                settings.sources.set(source_name, true);
                CommandResult::Success(())
            }
        },
        
        "hide_source" | "hide" => {
            if parts.len() < 2 {
                return CommandResult::Error("Source name required".to_string());
            }
            
            let source_name = &parts[1..].join(" ");
            if source_name == "all" {
                settings.sources.set_all(false);
                CommandResult::Success(())
            } else {
                settings.sources.set(source_name, false);
                CommandResult::Success(())
            }
        },
        
        "show_meta" | "hide_meta" => {
            if parts.len() < 2 {
                return CommandResult::Error("Metadata type required".to_string());
            }
            
            let show = parts[0].starts_with("show");
            
            match parts[1] {
                "time" => {
                    settings.show_time = show;
                    CommandResult::Success(())
                },
                "source" => {
                    settings.show_source_labels = show;
                    CommandResult::Success(())
                },
                "lines" => {
                    settings.show_line_numbers = show;
                    CommandResult::Success(())
                },
                "filetype" => {
                    settings.show_file_type = show;
                    CommandResult::Success(())
                },
                "ansi" => {
                    settings.show_raw = show;
                    CommandResult::Success(())
                },
                _ => CommandResult::Error(format!("Unknown metadata type: {}", parts[1]))
            }
        },
        
        _ => CommandResult::Error(format!("Unknown command: {}. Try :help", parts[0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(settings: &mut LogSettings, cmd: &str) -> bool {
        matches!(execute_command(cmd, settings), CommandResult::Success(()))
    }

    #[test]
    fn sets_and_clears_filters() {
        let mut settings = LogSettings::default();
        assert!(run(&mut settings, "filter took  \\d+ ms"));
        assert!(settings.filter_in.as_ref().unwrap().is_match("took  12 ms"));
        assert!(!run(&mut settings, "filter ("));
        assert!(settings.filter_in.is_some());
        assert!(run(&mut settings, "filter"));
        assert!(settings.filter_in.is_none());

        assert!(run(&mut settings, "level warn"));
        assert_eq!(settings.min_level, Some(Level::Warn));
        assert!(!run(&mut settings, "level loud"));
        assert!(run(&mut settings, "filter-out debug"));
        assert!(run(&mut settings, "clear"));
        assert!(settings.filter_out.is_none());
    }

    #[test]
    fn hides_files_with_spaces_in_their_name() {
        let mut settings = LogSettings::default();
        assert!(run(&mut settings, "hide My App.log"));
        assert!(!settings.sources.is_visible("My App.log"));
    }
}
