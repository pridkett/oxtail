use std::io;
use std::sync::mpsc::Sender;
use std::thread;

use crate::line_reader::for_each_line;
use crate::log_entry::LogEntry;
use crate::sources::Message;

/// Reads piped stdin in a separate thread and sends each line as a log entry.
/// The UI reads keyboard events from /dev/tty instead, so the two don't conflict.
pub fn start_reading_stdin(tx: Sender<Message>) {
    thread::spawn(move || {
        let _ = for_each_line(io::stdin().lock(), |line| {
            line.is_empty() || tx.send(Message::Entry(LogEntry::new("stdin", line))).is_ok()
        });
        let _ = tx.send(Message::StdinClosed);
    });
}
