use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::line_reader::decode_line;
use crate::log_entry::LogEntry;
use crate::sources::Message;

const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// How many quiet polls to wait before showing a line that has no newline yet.
const PARTIAL_LINE_POLLS: u32 = 5;

/// Follows one file, coping with appends, truncation and rotation.
struct FileTail {
    path: PathBuf,
    source: String,
    reader: BufReader<File>,
    inode: u64,
    position: u64,
    partial: Vec<u8>,
    quiet_polls: u32,
}

impl FileTail {
    fn open(path: &Path, source: String) -> io::Result<Self> {
        let file = File::open(path)?;
        let inode = file.metadata()?.ino();
        Ok(Self {
            path: path.to_path_buf(),
            source,
            reader: BufReader::new(file),
            inode,
            position: 0,
            partial: Vec::new(),
            quiet_polls: 0,
        })
    }

    /// Read whatever is new. `emit` returns false once nobody is listening.
    fn poll(&mut self, emit: &mut impl FnMut(&str, String) -> bool) -> io::Result<bool> {
        if self.reader.get_ref().metadata()?.len() < self.position {
            // Truncated in place: start over
            self.reader.seek(SeekFrom::Start(0))?;
            self.position = 0;
            self.partial.clear();
        }
        if !self.read_available(emit)? {
            return Ok(false);
        }

        // The path now points at a different file, so the old one was rotated.
        // While the path is missing, keep the old handle and try again later.
        if let Ok(metadata) = fs::metadata(&self.path) {
            if metadata.ino() != self.inode {
                if let Ok(next) = Self::open(&self.path, self.source.clone()) {
                    if !self.flush_partial(emit) {
                        return Ok(false);
                    }
                    *self = next;
                    return self.read_available(emit);
                }
            }
        }
        Ok(true)
    }

    fn read_available(
        &mut self,
        emit: &mut impl FnMut(&str, String) -> bool,
    ) -> io::Result<bool> {
        let mut read_any = false;
        loop {
            let count = self.reader.read_until(b'\n', &mut self.partial)?;
            if count == 0 {
                break;
            }
            read_any = true;
            self.position += count as u64;
            if self.partial.ends_with(b"\n") && !self.flush_partial(emit) {
                return Ok(false);
            }
        }

        // Give a half-written line time to finish before showing it as is
        self.quiet_polls = if read_any { 0 } else { self.quiet_polls + 1 };
        if self.quiet_polls >= PARTIAL_LINE_POLLS {
            return Ok(self.flush_partial(emit));
        }
        Ok(true)
    }

    fn flush_partial(&mut self, emit: &mut impl FnMut(&str, String) -> bool) -> bool {
        if self.partial.is_empty() {
            return true;
        }
        let line = decode_line(&self.partial);
        self.partial.clear();
        emit(&self.source, line)
    }
}

/// Name each file by its base name, or by its full path if that's ambiguous.
pub fn source_names(files: &[PathBuf]) -> Vec<String> {
    let base = |path: &PathBuf| {
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    };
    let mut counts: HashMap<String, usize> = HashMap::new();
    for file in files {
        *counts.entry(base(file)).or_default() += 1;
    }
    files
        .iter()
        .map(|file| match base(file) {
            name if counts[&name] == 1 => name,
            _ => file.display().to_string(),
        })
        .collect()
}

pub fn start_watching(files: Vec<PathBuf>, tx: Sender<Message>) -> Result<()> {
    // Open everything up front so a bad path is reported before the UI starts
    let mut tails = Vec::new();
    for (path, source) in files.iter().zip(source_names(&files)) {
        let tail = FileTail::open(path, source)
            .with_context(|| format!("Failed to open {}", path.display()))?;
        tails.push(tail);
    }

    thread::spawn(move || {
        let mut emit = |source: &str, line: String| {
            tx.send(Message::Entry(LogEntry::new(source, line))).is_ok()
        };
        loop {
            for tail in &mut tails {
                // Read errors may be temporary, so just try again next time
                if let Ok(false) = tail.poll(&mut emit) {
                    return;
                }
            }
            thread::sleep(POLL_INTERVAL);
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("oxtail-{}-{id}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn append(path: &Path, text: &str) {
        let mut file = File::options().append(true).create(true).open(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn poll(tail: &mut FileTail) -> Vec<String> {
        let mut lines = Vec::new();
        tail.poll(&mut |_, line| {
            lines.push(line);
            true
        })
        .unwrap();
        lines
    }

    #[test]
    fn follows_appends_without_repeating() {
        let dir = TempDir::new();
        let path = dir.0.join("a.log");
        append(&path, "one\ntwo\n");
        let mut tail = FileTail::open(&path, "a.log".into()).unwrap();
        assert_eq!(poll(&mut tail), ["one", "two"]);
        assert!(poll(&mut tail).is_empty());
        append(&path, "three\n");
        assert_eq!(poll(&mut tail), ["three"]);
    }

    #[test]
    fn keeps_blank_lines_so_numbers_match_the_file() {
        let dir = TempDir::new();
        let path = dir.0.join("a.log");
        append(&path, "one\n\nthree\n");
        let mut tail = FileTail::open(&path, "a.log".into()).unwrap();
        assert_eq!(poll(&mut tail), ["one", "", "three"]);
        for _ in 0..=PARTIAL_LINE_POLLS {
            assert!(poll(&mut tail).is_empty());
        }
    }

    #[test]
    fn joins_lines_written_in_pieces() {
        let dir = TempDir::new();
        let path = dir.0.join("a.log");
        append(&path, "hel");
        let mut tail = FileTail::open(&path, "a.log".into()).unwrap();
        assert!(poll(&mut tail).is_empty());
        append(&path, "lo\n");
        assert_eq!(poll(&mut tail), ["hello"]);
    }

    #[test]
    fn eventually_shows_a_last_line_without_newline() {
        let dir = TempDir::new();
        let path = dir.0.join("a.log");
        append(&path, "end");
        let mut tail = FileTail::open(&path, "a.log".into()).unwrap();
        let lines: Vec<_> = (0..=PARTIAL_LINE_POLLS).flat_map(|_| poll(&mut tail)).collect();
        assert_eq!(lines, ["end"]);
    }

    #[test]
    fn restarts_after_truncation() {
        let dir = TempDir::new();
        let path = dir.0.join("a.log");
        append(&path, "a long first line\n");
        let mut tail = FileTail::open(&path, "a.log".into()).unwrap();
        poll(&mut tail);
        fs::write(&path, "new\n").unwrap();
        assert_eq!(poll(&mut tail), ["new"]);
    }

    #[test]
    fn follows_rotation() {
        let dir = TempDir::new();
        let path = dir.0.join("a.log");
        append(&path, "old\n");
        let mut tail = FileTail::open(&path, "a.log".into()).unwrap();
        poll(&mut tail);
        append(&path, "last words\n");
        fs::rename(&path, dir.0.join("a.log.1")).unwrap();
        append(&path, "fresh\n");
        assert_eq!(poll(&mut tail), ["last words", "fresh"]);
    }

    #[test]
    fn same_named_files_get_distinct_sources() {
        let files = ["a/x.log", "b/x.log", "y.log"].map(PathBuf::from);
        assert_eq!(source_names(&files), ["a/x.log", "b/x.log", "y.log"]);
    }
}
