use std::sync::mpsc::SyncSender;

use crate::log_entry::LogEntry;
use crate::process_handler::Process;
use crate::session::{Reply, Request, SessionServer};

/// Sent to the UI by the threads that read each source
pub enum Message {
    Entry(LogEntry),
    StdinClosed,
    /// From another program, with where to send the reply
    Request(Request, SyncSender<Reply>),
}

/// Everything oxtail is reading from
#[derive(Default)]
pub struct Sources {
    pub files: Vec<String>,
    /// Whether piped input is still open, if there is any
    pub stdin_open: Option<bool>,
    pub process: Option<Process>,
    /// How the process ended, if it has
    pub process_exit: Option<String>,
    /// Given with --name
    pub name: Option<String>,
    /// Lets agents reach this session, unless that's turned off
    pub session: Option<SessionServer>,
}

fn state(running: bool) -> &'static str {
    if running {
        "running"
    } else {
        "stopped"
    }
}

impl Sources {
    fn process_running(&self) -> Option<bool> {
        self.process.as_ref().map(Process::is_running)
    }

    /// Short description for the corner of the screen
    pub fn summary(&self) -> String {
        let streams = [("stdin", self.stdin_open), ("process", self.process_running())];
        let streams: Vec<_> = streams
            .into_iter()
            .filter_map(|(name, running)| Some((name, running?)))
            .collect();

        match (streams.as_slice(), self.files.as_slice()) {
            ([], []) => String::new(),
            ([], [file]) => file.clone(),
            ([(name, running)], []) => format!("{name} ({})", state(*running)),
            (streams, files) => {
                let running = streams.iter().filter(|(_, running)| *running).count();
                let file_label = if files.len() == 1 { "file" } else { "files" };
                let counts: Vec<String> = [
                    (running, "running"),
                    (streams.len() - running, "stopped"),
                    (files.len(), file_label),
                ]
                .iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, label)| format!("{count} {label}"))
                .collect();
                let total = streams.len() + files.len();
                format!("{total} sources ({})", counts.join(", "))
            }
        }
    }

    /// One line about each source
    pub fn details(&self) -> Vec<String> {
        let mut details = Vec::new();
        if let Some(process) = &self.process {
            let exit = match &self.process_exit {
                Some(exit) => format!(", {exit}, press R to restart"),
                None => String::new(),
            };
            let state = state(process.is_running());
            details.push(format!("process ({state}{exit}): {}", process.command_line()));
        }
        if let Some(open) = self.stdin_open {
            details.push(format!("stdin ({})", state(open)));
        }
        details.extend(self.files.iter().map(|file| format!("file: {file}")));
        details
    }

    /// Whether and how agents can reach this session
    pub fn session_note(&self) -> String {
        match (&self.session, &self.name) {
            (None, _) => "agents: no access".to_string(),
            (Some(_), Some(name)) => format!("agents: can use session {name}"),
            (Some(_), None) => format!("agents: can use session {}", std::process::id()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_sources() {
        let mut sources = Sources {
            files: vec!["a.log".into()],
            ..Default::default()
        };
        assert_eq!(sources.summary(), "a.log");
        sources.stdin_open = Some(true);
        assert_eq!(sources.summary(), "2 sources (1 running, 1 file)");
        sources.files.push("b.log".into());
        sources.stdin_open = Some(false);
        assert_eq!(sources.summary(), "3 sources (1 stopped, 2 files)");
        sources.files.clear();
        assert_eq!(sources.summary(), "stdin (stopped)");
    }
}
