use anyhow::Result;
use std::io::BufReader;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use crate::line_reader::for_each_line;
use crate::log_entry::LogEntry;

pub fn start_process(cmd: &str, args: &[&str], tx: Sender<LogEntry>) -> Result<()> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    // Capture stdout in a separate thread
    let tx_stdout = tx.clone();
    thread::spawn(move || {
        let _ = for_each_line(BufReader::new(stdout), |line| {
            tx_stdout.send(LogEntry::new("stdout", line)).is_ok()
        });
    });

    // Capture stderr in a separate thread
    thread::spawn(move || {
        let _ = for_each_line(BufReader::new(stderr), |line| {
            tx.send(LogEntry::new("stderr", line)).is_ok()
        });
    });

    Ok(())
}
