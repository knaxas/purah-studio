mod commands;

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use serde_json::{Value, json};
use toolchain::{hide_window, kill_tree};

pub use commands::write_compile_commands;

/// Zeile und Spalte ab 0, Spalten in Zeichen
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub range: Range,
    pub is_error: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub detail: String,
    pub insert: String,
    pub sort: String,
}

#[derive(Debug)]
pub enum Event {
    Problems {
        path: PathBuf,
        problems: Vec<Problem>,
    },
    Completions(u64, Vec<Completion>),
    Hover(u64, Option<String>),
    Locations(u64, Vec<Location>),
    /// clangd hat sich beendet
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Completion,
    Hover,
    Definition,
    References,
}

pub struct Client {
    child: Child,
    outbox: Sender<Value>,
    inbox: Receiver<Value>,
    pending: Vec<(u64, Request)>,
    next_id: u64,
    is_ready: bool,
    waiting: Vec<Value>,
    stopped: bool,
}

pub fn to_uri(path: &Path) -> String {
    let mut out = String::from("file:///");
    for byte in path.display().to_string().replace('\\', "/").bytes() {
        if byte.is_ascii_alphanumeric() || b"/:._-~".contains(&byte) {
            out.push(byte as char);
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file:///")?.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).filter(|_| raw[i] == b'%');
        let hex = hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(raw[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let text = String::from_utf8(out).ok()?.replace('/', "\\");
    // clangd macht das laufwerk gern klein, dann wäre dieselbe datei plötzlich ne andere
    let mut chars = text.chars();
    let drive = chars.next()?.to_ascii_uppercase();
    Some(PathBuf::from(format!("{drive}{}", chars.as_str())))
}

fn read_message(input: &mut impl BufRead) -> Option<Value> {
    let mut len = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            len = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; len];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

impl Client {
    pub fn start(
        clangd: &Path,
        root: &Path,
        commands: &Path,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut child = hide_window(&mut Command::new(clangd))
            .arg(format!("--compile-commands-dir={}", commands.display()))
            .args([
                "--query-driver=**/aarch64-none-elf-*",
                "--background-index",
                "--header-insertion=never",
                "--completion-style=detailed",
                "--limit-results=100",
                "--log=error",
                "-j=4",
            ])
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin ist umgeleitet");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout ist umgeleitet"));
        let (outbox, to_send) = channel::<Value>();
        let (received, inbox) = channel();
        thread::spawn(move || {
            while let Ok(message) = to_send.recv() {
                let body = message.to_string();
                let sent = write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len());
                if sent.and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        thread::spawn(move || {
            while let Some(message) = read_message(&mut stdout) {
                if received.send(message).is_err() {
                    break;
                }
                wake();
            }
            drop(received);
            wake();
        });
        let client = Self {
            child,
            outbox,
            inbox,
            pending: Vec::new(),
            next_id: 1,
            is_ready: false,
            waiting: Vec::new(),
            stopped: false,
        };
        let _ = client.outbox.send(json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "rootUri": to_uri(root),
                "capabilities": {
                    "offsetEncoding": ["utf-32"],
                    "general": {"positionEncodings": ["utf-32"]},
                    "textDocument": {
                        "completion": {"completionItem": {"snippetSupport": false}},
                        "hover": {"contentFormat": ["plaintext"]},
                        "publishDiagnostics": {"relatedInformation": true},
                    },
                },
            },
        }));
        Ok(client)
    }

    fn send(&mut self, message: Value) {
        if self.is_ready {
            let _ = self.outbox.send(message);
        } else {
            self.waiting.push(message);
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn open(&mut self, path: &Path, text: &str) {
        let c = path.extension().is_some_and(|e| e == "c");
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": to_uri(path),
                "languageId": if c { "c" } else { "cpp" },
                "version": 0,
                "text": text,
            }}),
        );
    }

    pub fn change(&mut self, path: &Path, version: u64, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": to_uri(path), "version": version},
                "contentChanges": [{"text": text}],
            }),
        );
    }

    pub fn close(&mut self, path: &Path) {
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": to_uri(path)}}),
        );
    }

    pub fn request(&mut self, kind: Request, path: &Path, at: Position) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.push((id, kind));
        let method = match kind {
            Request::Completion => "completion",
            Request::Hover => "hover",
            Request::Definition => "definition",
            Request::References => "references",
        };
        self.send(json!({
            "jsonrpc": "2.0", "id": id, "method": format!("textDocument/{method}"),
            "params": {
                "textDocument": {"uri": to_uri(path)},
                "position": {"line": at.line, "character": at.column},
                "context": {"includeDeclaration": true, "triggerKind": 1},
            },
        }));
        id
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            match self.inbox.try_recv() {
                Ok(message) => events.extend(self.handle(message)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if !std::mem::replace(&mut self.stopped, true) {
                        events.push(Event::Stopped);
                    }
                    break;
                }
            }
        }
        events
    }

    fn handle(&mut self, message: Value) -> Option<Event> {
        if let Some(method) = message["method"].as_str() {
            if method == "textDocument/publishDiagnostics" {
                let params = &message["params"];
                return Some(Event::Problems {
                    path: from_uri(params["uri"].as_str()?)?,
                    problems: list(&params["diagnostics"]).filter_map(problem).collect(),
                });
            }
            // rückfragen wie „progress anlegen“ einfach abnicken
            if !message["id"].is_null() {
                let id = &message["id"];
                let _ = self
                    .outbox
                    .send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
            return None;
        }
        let id = message["id"].as_u64()?;
        if id == 0 {
            self.is_ready = true;
            let hello = json!({"jsonrpc": "2.0", "method": "initialized", "params": {}});
            let _ = self.outbox.send(hello);
            for message in std::mem::take(&mut self.waiting) {
                let _ = self.outbox.send(message);
            }
            return None;
        }
        let at = self.pending.iter().position(|(i, _)| *i == id)?;
        let (_, kind) = self.pending.remove(at);
        let result = &message["result"];
        Some(match kind {
            Request::Hover => {
                let text = result["contents"]["value"].as_str().map(str::to_owned);
                Event::Hover(id, text.filter(|t| !t.is_empty()))
            }
            Request::Completion => {
                let items = if result.is_array() {
                    result
                } else {
                    &result["items"]
                };
                let mut items: Vec<_> = list(items).filter_map(completion).collect();
                items.sort_by(|a, b| a.sort.cmp(&b.sort));
                Event::Completions(id, items)
            }
            Request::Definition | Request::References => {
                Event::Locations(id, list(result).filter_map(location).collect())
            }
        })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        kill_tree(&mut self.child);
    }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn position(v: &Value) -> Option<Position> {
    Some(Position {
        line: v["line"].as_u64()? as usize,
        column: v["character"].as_u64()? as usize,
    })
}

fn range(v: &Value) -> Option<Range> {
    Some(Range {
        start: position(&v["start"])?,
        end: position(&v["end"])?,
    })
}

fn location(v: &Value) -> Option<Location> {
    Some(Location {
        path: from_uri(v["uri"].as_str()?)?,
        range: range(&v["range"])?,
    })
}

/// Fehler in lib/ und devkitPro sind immer nur clang, das mit gcc-eigenheiten nicht klarkommt.
/// Ob die wirklich bauen, sagt eh der compiler.
fn is_foreign(v: &Value) -> bool {
    let message = v["message"].as_str().unwrap_or_default();
    let place = v["relatedInformation"][0]["location"]["uri"].as_str();
    message.starts_with("In included file")
        && place.is_some_and(|uri| !uri.contains("/source/program/"))
}

fn problem(v: &Value) -> Option<Problem> {
    if is_foreign(v) {
        return None;
    }
    let severity = v["severity"].as_u64().unwrap_or(1);
    (severity <= 2).then_some(Problem {
        range: range(&v["range"])?,
        is_error: severity == 1,
        message: v["message"].as_str()?.to_owned(),
    })
}

fn completion(v: &Value) -> Option<Completion> {
    let label = v["label"].as_str()?.trim_start_matches(['•', ' ']);
    let insert = v["textEdit"]["newText"].as_str();
    Some(Completion {
        label: label.to_owned(),
        detail: v["detail"].as_str().unwrap_or_default().to_owned(),
        insert: insert
            .or(v["insertText"].as_str())
            .unwrap_or(label)
            .to_owned(),
        sort: v["sortText"].as_str().unwrap_or(label).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_survive_spaces_and_umlauts() {
        let path = Path::new(r"C:\Mein Ordner\Möd (1)\main.cpp");
        let uri = to_uri(path);
        assert_eq!(uri, "file:///C:/Mein%20Ordner/M%C3%B6d%20%281%29/main.cpp");
        assert_eq!(from_uri(&uri).unwrap(), path);
        assert_eq!(from_uri("file:///c%3A/x").unwrap(), Path::new(r"C:\x"));
    }
}
