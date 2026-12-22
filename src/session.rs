//! Lets other programs reach a running oxtail through a Unix socket.
//!
//! Each connection carries one JSON request and one JSON reply, a line each.
//! The socket's folder can only be opened by the user who runs oxtail.

use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use rmcp::schemars::{self, JsonSchema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::log_meta::Level;
use crate::sources::Message;

const MAX_REQUEST_BYTES: u64 = 64 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Request {
    Status,
    Read(Query),
    Context { id: usize, lines: usize },
    /// Run a `:` command that changes the view
    Run { command: String },
    /// Select an entry on the user's screen
    Show { id: usize },
    Restart,
}

/// Which entries to read. Independent of what's on the user's screen.
#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Query {
    /// Only this source: stdout, stderr, stdin, oxtail, or a file's name
    pub source: Option<String>,
    /// Only lines matching this regex. Ignores case unless it has a capital letter.
    pub pattern: Option<String>,
    /// Skip lines matching this regex
    pub exclude: Option<String>,
    /// Only this level or above: trace, debug, info, warn, error or fatal
    pub min_level: Option<String>,
    /// Only lines from this time on. Either a time such as 2025-03-24T15:16:16Z, or how long ago, such as 30s, 10m, 2h or 1d
    pub since: Option<String>,
    /// Only lines up to this time, in the same formats as since
    pub until: Option<String>,
    /// Only lines that arrived after the one with this id, oldest first. Pass the cursor from an earlier result to get what's new.
    pub after: Option<usize>,
    /// Only lines before the one with this id in the timeline, for paging back
    pub before: Option<usize>,
    /// Most lines to return. Defaults to 100, at most 1000.
    pub limit: Option<usize>,
}

/// One line of a log
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    pub id: usize,
    pub time: String,
    pub source: String,
    /// Line number within its source
    pub line_number: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<Level>,
    pub text: String,
    /// Whether the text was too long to return in full
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shortened: bool,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Lines {
    /// In timeline order
    pub lines: Vec<Line>,
    /// How many lines matched, including any that weren't returned
    pub matched: usize,
    /// Pass this as after to get lines that arrive later
    pub cursor: Option<usize>,
}

/// A running oxtail
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// Identifies the session in other calls
    pub session: String,
    /// Given with --name
    pub name: Option<String>,
    /// Where it was started
    pub directory: String,
    /// What it's reading, and whether that's still running
    pub sources: Vec<String>,
    /// Lines in total, and by level where one was found
    pub lines: usize,
    pub levels: std::collections::BTreeMap<String, usize>,
    pub view: View,
}

/// What the user has on screen
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct View {
    pub visible_lines: usize,
    pub filter: Option<String>,
    pub filter_out: Option<String>,
    pub min_level: Option<Level>,
    /// Id of the current line
    pub current_line: Option<usize>,
    /// Whether it's following new lines rather than paused
    pub following: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Restarted {
    /// The last line from before the restart. Pass this to wait_for_logs or read_logs as after to see everything since.
    pub cursor: Option<usize>,
}

pub type Reply = Result<Value, String>;

/// Listens for requests until dropped
pub struct SessionServer {
    socket: PathBuf,
}

impl SessionServer {
    pub fn start(folder: &Path, tx: Sender<Message>) -> Result<Self> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .and_then(|()| fs::set_permissions(folder, Permissions::from_mode(0o700)))
            .with_context(|| format!("Can't use {}", folder.display()))?;

        let socket = folder.join(format!("{}.sock", std::process::id()));
        // Left by an earlier process that had the same id
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket)
            .with_context(|| format!("Can't listen on {}", socket.display()))?;

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let tx = tx.clone();
                thread::spawn(move || {
                    let _ = answer(stream, tx);
                });
            }
        });
        Ok(Self { socket })
    }
}

impl Drop for SessionServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

fn answer(mut stream: UnixStream, tx: Sender<Message>) -> io::Result<()> {
    stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
    stream.set_write_timeout(Some(REPLY_TIMEOUT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST_BYTES)).read_line(&mut line)?;

    let reply = match serde_json::from_str(&line) {
        Ok(request) => ask_ui(request, &tx),
        Err(err) => Err(format!("Invalid request: {err}")),
    };
    let mut reply = serde_json::to_vec(&reply)?;
    reply.push(b'\n');
    stream.write_all(&reply)
}

fn ask_ui(request: Request, tx: &Sender<Message>) -> Reply {
    let (reply_tx, reply_rx): (SyncSender<Reply>, _) = mpsc::sync_channel(1);
    tx.send(Message::Request(request, reply_tx))
        .map_err(|_| "oxtail is closing".to_string())?;
    reply_rx
        .recv_timeout(REPLY_TIMEOUT)
        .map_err(|_| "oxtail didn't answer in time".to_string())?
}

/// Where sessions put their sockets
pub fn sessions_folder() -> Result<PathBuf> {
    if let Some(folder) = std::env::var_os("OXTAIL_SESSIONS_DIR") {
        return Ok(folder.into());
    }
    // Not the temporary folder, since programs that start MCP servers often change it
    let home = std::env::var_os("HOME").context("HOME isn't set")?;
    Ok(Path::new(&home).join(".local/state/oxtail/sessions"))
}

/// Send a request to the session with a socket
fn call_socket<T: DeserializeOwned>(socket: &Path, request: &Request) -> Result<T, String> {
    let send = || -> io::Result<String> {
        let mut stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
        stream.set_write_timeout(Some(REPLY_TIMEOUT))?;
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        stream.write_all(&line)?;
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply)?;
        Ok(reply)
    };
    let reply = send().map_err(|err| format!("Can't reach oxtail: {err}"))?;
    let reply: Reply = serde_json::from_str(&reply).map_err(|err| format!("Invalid reply: {err}"))?;
    serde_json::from_value(reply?).map_err(|err| format!("Unexpected reply: {err}"))
}

/// Every session that can be reached, with its socket
pub fn find_sessions(folder: &Path) -> Vec<(PathBuf, Status)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut sessions = Vec::new();
    for socket in entries.flatten().map(|entry| entry.path()) {
        if socket.extension().is_none_or(|extension| extension != "sock") {
            continue;
        }
        match UnixStream::connect(&socket) {
            Ok(_) => {}
            Err(err) => {
                // Nothing is listening, so its oxtail was killed
                if err.kind() == io::ErrorKind::ConnectionRefused {
                    let _ = fs::remove_file(&socket);
                }
                continue;
            }
        }
        if let Ok(status) = call_socket::<Status>(&socket, &Request::Status) {
            sessions.push((socket, status));
        }
    }
    sessions.sort_by(|a, b| a.1.session.cmp(&b.1.session));
    sessions
}

/// Send a request to a session by id or name. That can be left out if there's only one.
pub fn call<T: DeserializeOwned>(
    folder: &Path,
    session: Option<&str>,
    request: &Request,
) -> Result<T, String> {
    let sessions = find_sessions(folder);
    let describe = |(_, status): &(PathBuf, Status)| {
        let name = status.name.as_deref().unwrap_or("unnamed");
        format!("{} ({name}, in {})", status.session, status.directory)
    };
    let all = sessions.iter().map(describe).collect::<Vec<_>>().join("; ");
    if sessions.is_empty() {
        return Err("No oxtail is running. Ask the user to start one.".to_string());
    }
    let mut matching = sessions.iter().filter(|(_, status)| match session {
        Some(wanted) => status.session == wanted || status.name.as_deref() == Some(wanted),
        None => true,
    });
    match (matching.next(), matching.next()) {
        (Some((socket, _)), None) => call_socket(socket, request),
        (None, _) => Err(format!("No such session. Running: {all}")),
        _ => Err(format!("Say which session. Running: {all}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_requests_and_cleans_up() {
        let folder = std::env::temp_dir().join(format!("oxt-{}", std::process::id()));
        let (tx, rx) = mpsc::channel();
        let server = SessionServer::start(&folder, tx).unwrap();
        let mode = fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);

        thread::spawn(move || {
            for message in rx {
                if let Message::Request(request, reply) = message {
                    let answer = match request {
                        Request::Show { id } => Ok(serde_json::json!(id)),
                        _ => Err("no".to_string()),
                    };
                    let _ = reply.send(answer);
                }
            }
        });
        let socket = server.socket.clone();
        assert_eq!(call_socket::<usize>(&socket, &Request::Show { id: 7 }), Ok(7));
        assert_eq!(call_socket::<usize>(&socket, &Request::Restart), Err("no".to_string()));

        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.write_all(b"nonsense\n").unwrap();
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply).unwrap();
        assert!(reply.contains("Invalid request"));

        drop(server);
        assert!(!socket.exists());

        // A socket nobody listens on is cleaned up
        drop(UnixListener::bind(folder.join("1.sock")).unwrap());
        // A process that another test is just starting can hold it open for a moment
        let removed = (0..100).any(|_| {
            thread::sleep(Duration::from_millis(10));
            assert!(find_sessions(&folder).is_empty());
            !folder.join("1.sock").exists()
        });
        assert!(removed);
        fs::remove_dir(&folder).unwrap();
    }
}
