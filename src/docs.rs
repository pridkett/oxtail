//! Everything oxtail says about itself.
//!
//! `--help`, `oxtail guide`, the help screen, the prompt's hints and the
//! README's guide are all generated from here. Tests check that the keys and
//! commands match what the program does, and that the README is up to date.

use crate::mcp;

/// A `:` command
pub struct CommandDoc {
    /// The name, then any aliases
    pub names: &'static [&'static str],
    pub args: &'static str,
    pub summary: &'static str,
    /// Anything that doesn't fit in the summary
    pub detail: &'static str,
    /// Each has to work as written
    pub examples: &'static [&'static str],
}

pub const COMMANDS: &[CommandDoc] = &[
    CommandDoc {
        names: &["filter"],
        args: "[regex]",
        summary: "Only show lines that match",
        detail: "Leave out the regex to clear it.",
        examples: &["filter timeout|refused", "filter"],
    },
    CommandDoc {
        names: &["filter-out"],
        args: "[regex]",
        summary: "Hide lines that match",
        detail: "Leave out the regex to clear it.",
        examples: &["filter-out GET /health"],
    },
    CommandDoc {
        names: &["level"],
        args: "trace|debug|info|warn|error|fatal|all",
        summary: "Only show lines at this level or above",
        detail: "Hides lines without a level, except indented ones such as stack traces, which \
                 count as part of the line before them.",
        examples: &["level warn", "level all"],
    },
    CommandDoc {
        names: &["clear"],
        args: "",
        summary: "Clear the filters, level and search",
        detail: "",
        examples: &["clear"],
    },
    CommandDoc {
        names: &["hide", "hide_source"],
        args: "<source>|all",
        summary: "Hide a source",
        detail: "Sources are `stdout`, `stderr`, `stdin`, `oxtail` for its own notes, and file \
                 names. Case doesn't matter.",
        examples: &["hide stderr", "hide access.log"],
    },
    CommandDoc {
        names: &["show", "show_source"],
        args: "<source>|all",
        summary: "Show a hidden source",
        detail: "To see just one source, hide them all first.",
        examples: &["show stderr", "show all"],
    },
    CommandDoc {
        names: &["sort"],
        args: "time|arrival",
        summary: "Order lines by the time written in them, or by when oxtail read them",
        detail: "",
        examples: &["sort arrival", "sort time"],
    },
    CommandDoc {
        names: &["wrap"],
        args: "on|off",
        summary: "Wrap long lines, or cut them off at the edge",
        detail: "",
        examples: &["wrap off", "wrap on"],
    },
    CommandDoc {
        names: &["show_meta"],
        args: "time|source|lines|filetype|ansi",
        summary: "Show extra details about each line",
        detail: "`lines` is the line number within its source, `filetype` marks JSON, and `ansi` \
                 uses the log's own colors.",
        examples: &["show_meta lines"],
    },
    CommandDoc {
        names: &["hide_meta"],
        args: "time|source|lines|filetype|ansi",
        summary: "Hide those details",
        detail: "",
        examples: &["hide_meta time"],
    },
    CommandDoc {
        names: &["restart"],
        args: "",
        summary: "Restart the command, stopping it first if it's running",
        detail: "",
        examples: &["restart"],
    },
    CommandDoc {
        names: &["help"],
        args: "[command|topic]",
        summary: "Show help",
        detail: "",
        examples: &["help", "help filter", "help times"],
    },
    CommandDoc {
        names: &["quit", "q"],
        args: "",
        summary: "Quit, stopping the command if there is one",
        detail: "",
        examples: &["quit"],
    },
];

pub struct KeyDoc {
    pub keys: &'static [&'static str],
    pub summary: &'static str,
}

const fn key(keys: &'static [&'static str], summary: &'static str) -> KeyDoc {
    KeyDoc { keys, summary }
}

pub const KEYS: &[(&str, &[KeyDoc])] = &[
    (
        "Moving around",
        &[
            key(&["j", "Down"], "Next line"),
            key(&["k", "Up"], "Previous line"),
            key(&["PageDown"], "Next page"),
            key(&["PageUp"], "Previous page"),
            key(&["g", "<", "Home"], "Go to the start"),
            key(&["G", ">", "End"], "Go to the end and follow new lines"),
            key(&["p"], "Pause, or follow new lines again"),
            key(&["h", "Left"], "Scroll left, when wrapping is off"),
            key(&["l", "Right"], "Scroll right, when wrapping is off"),
        ],
    ),
    (
        "Finding things",
        &[
            key(&["/"], "Search"),
            key(&["n"], "Next match"),
            key(&["N"], "Previous match"),
            key(&["Esc"], "Clear the search, or close what's open"),
        ],
    ),
    (
        "Everything else",
        &[
            key(&[":"], "Type a command, or a line number to go to"),
            key(&["?"], "Show help"),
            key(&["s"], "Show the status of each source"),
            key(&["R"], "Restart the command after it stops"),
            key(&["w"], "Turn wrapping on or off"),
            key(&["r"], "Turn the log's own colors on or off"),
            key(&["q", "Ctrl+C"], "Quit, stopping the command if there is one"),
        ],
    ),
];

const PROMPT_KEYS: &[KeyDoc] = &[
    key(&["Tab"], "Complete the command's name"),
    key(&["Up", "Down"], "Go through earlier commands or searches"),
    key(&["Ctrl+R"], "Search through them"),
    key(&["Ctrl+A", "Ctrl+E"], "Go to the start or end"),
    key(&["Ctrl+W"], "Delete the word before the cursor"),
    key(&["Ctrl+U", "Ctrl+K"], "Delete everything before or after the cursor"),
    key(&["Esc"], "Cancel"),
];

pub struct Topic {
    pub name: &'static str,
    pub title: &'static str,
    pub body: fn() -> String,
}

pub const TOPICS: &[Topic] = &[
    Topic {
        name: "start",
        title: "Getting started",
        body: || START.to_string(),
    },
    Topic {
        name: "keys",
        title: "Keys",
        body: keys_markdown,
    },
    Topic {
        name: "commands",
        title: "Commands",
        body: commands_markdown,
    },
    Topic {
        name: "sources",
        title: "Sources",
        body: || SOURCES.to_string(),
    },
    Topic {
        name: "times",
        title: "Times and levels",
        body: || TIMES.to_string(),
    },
    Topic {
        name: "patterns",
        title: "Filters and searches",
        body: || PATTERNS.to_string(),
    },
    Topic {
        name: "mcp",
        title: "Access for agents",
        body: || format!("{MCP}\n{}", mcp::tools_markdown()),
    },
];

const START: &str = "\
Give oxtail files to follow, a command to run after `--`, piped input, or any mix of them:

```
oxtail app.log error.log
oxtail -- docker logs -f ollama
oxtail app.log -- npm start
journalctl -f | oxtail
```

Everything is merged into one timeline that follows new lines as they arrive. Moving up pauses it \
and highlights the current line, and reaching the end starts following again.

Press `?` for help, `:` to type a command, `/` to search and `q` to quit.
";

const SOURCES: &str = "\
Every line comes from a source: `stdin`, the command's `stdout` and `stderr`, or a file, which goes \
by its name. The top right corner sums them up. Press `s` or click it for details.

- **Files** are followed like `tail -F` does, so they can be truncated, rotated or replaced.
- **Commands** run until you quit. oxtail then stops the command and anything it started, killing \
whatever is left after two seconds. A command that stops by itself can be restarted with `R`. \
Commands can't read the keyboard.
- **`oxtail`** is the source of its own notes, such as when a command stopped.

oxtail captures the mouse for scrolling and clicking. To select text, hold Shift while dragging \
(Option in iTerm2, Fn in Terminal.app).
";

const TIMES: &str = "\
oxtail reads the time in each line to put all sources in order. It understands ISO 8601 and similar \
formats, syslog, web server access logs, and the `timestamp`, `@timestamp`, `time` and `ts` fields \
in JSON.

- Times without a zone are taken to be local. Pass `--utc` if they're UTC, as in many containers.
- Lines without a time stay with the line before them, so stack traces aren't split up.
- In a source with no times at all, lines get the time they were read.
- `:sort arrival` ignores the times in lines.

Levels come from words like `ERROR`, `[error]` and `level=error`, and from the `level`, `severity` \
and `lvl` fields in JSON. They set the color of each line.
";

const PATTERNS: &str = "\
`:filter`, `:filter-out` and `/` take a regex in [Rust's syntax](https://docs.rs/regex/#syntax). \
Case only matters if the pattern contains a capital letter.

A search goes to the first match from the current line on. If there isn't one, it goes to the closest \
match before it, so while following new lines you get the most recent match.

Active filters are shown in the title. `:clear` removes them all.
";

const MCP: &str = "\
AI agents can reach running oxtail sessions through [MCP](https://modelcontextprotocol.io). `oxtail \
mcp` is the server. For Claude Code, add it with:

```
claude mcp add --scope user oxtail -- oxtail mcp
```

Other clients need a stdio server with the command `oxtail` and the argument `mcp`. Then start oxtail \
as usual and ask your agent about the logs. If you run several, `--name api` gives one a name to use.

Reading logs doesn't change your screen. When an agent changes the view or restarts the command, \
oxtail tells you.

Agents see everything in the logs, including any secrets, so start oxtail with `--no-mcp` to keep \
them out. Sessions listen on a Unix socket in `~/.local/state/oxtail/sessions`, which only your user \
can open. Set `OXTAIL_SESSIONS_DIR` to move it.

The tools are:
";

fn key_list(keys: &[KeyDoc]) -> String {
    let item = |doc: &KeyDoc| {
        let keys: Vec<_> = doc.keys.iter().map(|key| format!("`{key}`")).collect();
        format!("- {} - {}\n", keys.join(" or "), doc.summary)
    };
    keys.iter().map(item).collect()
}

fn keys_markdown() -> String {
    let mut text = String::new();
    for (group, keys) in KEYS {
        text.push_str(&format!("**{group}**\n\n{}\n", key_list(keys)));
    }
    text.push_str(&format!("**While typing**\n\n{}", key_list(PROMPT_KEYS)));
    text
}

fn commands_markdown() -> String {
    let mut text = "Press `:` to type one of these.\n\n".to_string();
    for command in COMMANDS {
        text.push_str(&format!("- `:{}` - {}.", command.usage(), command.summary));
        if !command.detail.is_empty() {
            text.push_str(&format!(" {}", command.detail));
        }
        if command.names.len() > 1 {
            text.push_str(&format!(" Also `:{}`.", command.names[1..].join("`, `:")));
        }
        text.push('\n');
    }
    text
}

impl CommandDoc {
    pub fn usage(&self) -> String {
        format!("{} {}", self.names[0], self.args).trim_end().to_string()
    }

    fn markdown(&self) -> String {
        let mut text = format!("## :{}\n\n{}.", self.usage(), self.summary);
        if !self.detail.is_empty() {
            text.push_str(&format!(" {}", self.detail));
        }
        text.push_str("\n\nFor example:\n\n```\n");
        for example in self.examples {
            text.push_str(&format!(":{example}\n"));
        }
        text.push_str("```\n");
        text
    }
}

pub fn find_command(name: &str) -> Option<&'static CommandDoc> {
    COMMANDS.iter().find(|doc| doc.names.contains(&name))
}

/// Main names of the commands that start with something
pub fn commands_starting_with(start: &str) -> Vec<&'static CommandDoc> {
    COMMANDS
        .iter()
        .filter(|doc| doc.names[0].starts_with(start))
        .collect()
}

/// The whole guide as Markdown
pub fn guide() -> String {
    let section = |topic: &Topic| format!("## {}\n\n{}", topic.title, (topic.body)());
    TOPICS.iter().map(section).collect::<Vec<_>>().join("\n")
}

/// Help on a command or topic as Markdown
pub fn help_on(name: &str) -> Result<String, String> {
    if let Some(command) = find_command(name.trim_start_matches(':')) {
        return Ok(command.markdown());
    }
    if let Some(topic) = TOPICS.iter().find(|topic| topic.name == name) {
        return Ok(format!("## {}\n\n{}", topic.title, (topic.body)()));
    }
    let topics: Vec<_> = TOPICS.iter().map(|topic| topic.name).collect();
    Err(format!("No help on {name}. Topics: {}", topics.join(", ")))
}

/// Markdown made easier to read in a terminal
pub fn plain(markdown: &str) -> String {
    markdown
        .lines()
        .filter(|line| !line.starts_with("```"))
        .map(|line| line.replace(['`'], "").replace("**", ""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Shown after the options in `--help`
pub fn long_help() -> String {
    let sections = ["start", "keys", "commands"].map(|name| help_on(name).unwrap_or_default());
    let text = plain(&sections.join("\n")).replace("## ", "");
    format!("{text}\n\nRun `oxtail guide` for the full guide.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{execute_command, CommandResult};
    use crate::settings::LogSettings;

    #[test]
    fn every_documented_command_works() {
        for doc in COMMANDS {
            for example in doc.examples {
                let result = execute_command(example, &mut LogSettings::default());
                assert!(!matches!(result, CommandResult::Error(_)), "{example}");
            }
            for name in doc.names {
                let result = execute_command(name, &mut LogSettings::default());
                let unknown = matches!(result, CommandResult::Error(err) if err.contains("Unknown"));
                assert!(!unknown, "{name}");
            }
        }
    }

    #[test]
    fn every_documented_choice_works() {
        for doc in COMMANDS {
            for choice in doc.args.split('|').filter(|arg| arg.starts_with(char::is_alphabetic)) {
                let command = format!("{} {choice}", doc.names[0]);
                let result = execute_command(&command, &mut LogSettings::default());
                assert!(!matches!(result, CommandResult::Error(_)), "{command}");
            }
        }
    }

    /// To update the README, run this with UPDATE_README=1
    #[test]
    fn readme_contains_the_guide() {
        const START: &str = "<!-- guide:start, generated from src/docs.rs -->\n";
        const END: &str = "<!-- guide:end -->";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/README.md");
        let readme = std::fs::read_to_string(path).unwrap();
        let (before, rest) = readme.split_once(START).unwrap();
        let (_, after) = rest.split_once(END).unwrap();
        let expected = format!("{before}{START}\n{}\n{END}{after}", guide());
        if std::env::var_os("UPDATE_README").is_some() {
            std::fs::write(path, expected).unwrap();
        } else {
            let message = "README.md is out of date. Run: UPDATE_README=1 cargo test readme";
            assert!(readme == expected, "{message}");
        }
    }
}
