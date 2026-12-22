use crate::settings::{parse_pattern, LogSettings};

pub enum CommandResult {
    Success(()),  // Changed to unit type as we don't use the string value
    Error(String),
    Quit,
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
        
        "clear" => {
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
        
        _ => CommandResult::Error(format!("Unknown command: {}", parts[0]))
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
