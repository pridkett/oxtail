use std::io::{BufReader, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::line_reader::for_each_line;
use crate::log_entry::LogEntry;
use crate::sources::Message;

/// How long a process gets to shut down cleanly before it's killed
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// A command whose output is being shown. It's stopped when this is dropped.
pub struct Process {
    command: Vec<String>,
    tx: Sender<Message>,
    child: Option<Child>,
}

impl Process {
    pub fn start(command: Vec<String>, tx: Sender<Message>) -> Result<Self> {
        let mut process = Self {
            command,
            tx,
            child: None,
        };
        process.spawn()?;
        Ok(process)
    }

    pub fn command_line(&self) -> String {
        self.command.join(" ")
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
    }

    fn spawn(&mut self) -> Result<()> {
        let mut child = Command::new(&self.command[0])
            .args(&self.command[1..])
            // Left open and unused: some programs exit once their input closes,
            // and sharing the terminal would take key presses from the UI
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Its own group, so that anything it starts can be stopped too
            .process_group(0)
            .spawn()
            .with_context(|| format!("Failed to start {}", self.command[0]))?;

        if let Some(stdout) = child.stdout.take() {
            forward_lines("stdout", stdout, self.tx.clone());
        }
        if let Some(stderr) = child.stderr.take() {
            forward_lines("stderr", stderr, self.tx.clone());
        }
        self.child = Some(child);
        Ok(())
    }

    /// Returns how the process ended, once, after it has
    pub fn check_exit(&mut self) -> Option<String> {
        let status = self.child.as_mut()?.try_wait().ok()??;
        self.child = None;
        Some(describe_exit(status))
    }

    pub fn restart(&mut self) -> Result<()> {
        self.stop();
        self.spawn()
    }

    fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let group = -(child.id() as i32);
        // SAFETY: kill has no memory safety requirements
        let signal_group = |signal| unsafe { libc::kill(group, signal) == 0 };

        signal_group(libc::SIGTERM);
        let started = Instant::now();
        while started.elapsed() < STOP_TIMEOUT {
            let exited = !matches!(child.try_wait(), Ok(None));
            // Signal 0 only checks whether anything in the group is left
            if exited && !signal_group(0) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        signal_group(libc::SIGKILL);
        let _ = child.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
    }
}

fn forward_lines(source: &'static str, output: impl Read + Send + 'static, tx: Sender<Message>) {
    thread::spawn(move || {
        let _ = for_each_line(BufReader::new(output), |line| {
            tx.send(Message::Entry(LogEntry::new(source, line))).is_ok()
        });
    });
}

fn describe_exit(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit code {code}"),
        (_, Some(signal)) => format!("signal {signal}"),
        _ => "unknown status".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};

    fn shell(script: &str) -> (Process, Receiver<Message>) {
        let (tx, rx) = channel();
        let command = ["sh", "-c", script].map(String::from).to_vec();
        (Process::start(command, tx).unwrap(), rx)
    }

    fn next_line(rx: &Receiver<Message>) -> String {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Message::Entry(entry) => entry.plain().to_string(),
            Message::StdinClosed | Message::Request(..) => panic!("unexpected message"),
        }
    }

    fn wait_for_exit(process: &mut Process) -> String {
        for _ in 0..1000 {
            if let Some(exit) = process.check_exit() {
                return exit;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("process did not exit");
    }

    #[test]
    fn reports_exit_once_and_restarts() {
        let (mut process, rx) = shell("echo hi; exit 3");
        assert_eq!(next_line(&rx), "hi");
        assert_eq!(wait_for_exit(&mut process), "exit code 3");
        assert_eq!(process.check_exit(), None);
        assert!(!process.is_running());

        process.restart().unwrap();
        assert!(process.is_running());
        assert_eq!(next_line(&rx), "hi");
    }

    #[test]
    fn dropping_stops_everything_it_started() {
        let (process, rx) = shell("sleep 60 & echo $!; wait");
        let grandchild: i32 = next_line(&rx).parse().unwrap();
        // SAFETY: signal 0 only checks that the process exists
        let is_alive = || unsafe { libc::kill(grandchild, 0) == 0 };
        assert!(is_alive());
        drop(process);
        // Its new parent may take a moment to clean it up
        let gone = (0..500).any(|_| {
            thread::sleep(Duration::from_millis(10));
            !is_alive()
        });
        assert!(gone);
    }

    #[test]
    fn missing_commands_are_reported() {
        let (tx, _rx) = channel();
        assert!(Process::start(vec!["/no/such/command".into()], tx).is_err());
    }
}
