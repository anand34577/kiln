//! A client for language servers, made with clangd in mind.

mod text;

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
};

use serde_json::{json, Value};
use text::Encoding;
use url::Url;

/// A larger message than this is not from a working server.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LspError {
    #[error("the language server has no input or output")]
    NoPipes,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, LspError>;

#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub root: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    Error,
    Warning,
    Hint,
}

/// Lines and columns count characters, from 1.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub severity: Severity,
    pub message: String,
    /// The server's name for this kind of problem.
    pub code: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemKind {
    Function,
    Variable,
    Type,
    Constant,
    Keyword,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    /// With the arguments of a function.
    pub label: String,
    pub insert: String,
    /// The type of a value or what a function returns.
    pub detail: String,
    pub kind: ItemKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// Replace the characters `start..end`, counted from zero.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    Ready,
    Diagnostics(PathBuf, Vec<Diagnostic>),
    Completion(u64, Vec<Item>),
    Hover(u64, Option<String>),
    Definition(u64, Vec<Location>),
    Formatting(u64, PathBuf, Vec<TextEdit>),
    /// A request the server turned down.
    Refused(u64, String),
    Ended,
}

enum Asked {
    Initialize,
    Completion(PathBuf),
    Hover,
    Definition,
    Formatting(PathBuf),
}

struct State {
    input: ChildStdin,
    next: u64,
    asked: HashMap<u64, Asked>,
    /// Messages that wait until the server is ready.
    waiting: Vec<Value>,
    ready: bool,
    encoding: Encoding,
    documents: HashMap<PathBuf, (u64, String)>,
}

/// Dropping it ends the server.
pub struct Client {
    state: Arc<Mutex<State>>,
    child: Child,
}

impl Client {
    /// Start a server. Everything it says is told to `report`, on another
    /// thread.
    pub fn start(launch: &Launch, report: impl Fn(Event) + Send + 'static) -> Result<Self> {
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .current_dir(&launch.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(LspError::NoPipes);
        };
        let state = Arc::new(Mutex::new(State {
            input,
            next: 1,
            asked: HashMap::new(),
            waiting: Vec::new(),
            ready: false,
            encoding: Encoding::default(),
            documents: HashMap::new(),
        }));
        {
            let mut state = lock(&state);
            let id = state.number(Asked::Initialize);
            state.write(&json!({
                "jsonrpc": "2.0", "id": id, "method": "initialize",
                "params": {
                    "processId": std::process::id(),
                    "rootUri": to_uri(&launch.root),
                    "capabilities": {
                        "general": {"positionEncodings": ["utf-32", "utf-8", "utf-16"]},
                        "offsetEncoding": ["utf-32", "utf-8", "utf-16"],
                        "textDocument": {
                            "synchronization": {},
                            "completion": {"completionItem": {"snippetSupport": false}},
                            "hover": {"contentFormat": ["plaintext"]},
                            "definition": {},
                            "formatting": {},
                            "publishDiagnostics": {}
                        }
                    }
                }
            }));
        }
        let reader = state.clone();
        std::thread::Builder::new()
            .name("language-server".into())
            .spawn(move || {
                let mut output = BufReader::new(output);
                while let Some(message) = read_message(&mut output) {
                    let events = lock(&reader).hear(&message);
                    for event in events {
                        report(event);
                    }
                }
                report(Event::Ended);
            })?;
        Ok(Self { state, child })
    }

    /// Tell the server what a file holds now. The first time opens it.
    pub fn update(&self, path: &Path, text: &str) {
        let mut state = lock(&self.state);
        let uri = to_uri(path);
        let message = match state.documents.get_mut(path) {
            Some((_, held)) if held == text => return,
            Some((version, held)) => {
                *version += 1;
                text.clone_into(held);
                json!({
                    "jsonrpc": "2.0", "method": "textDocument/didChange",
                    "params": {
                        "textDocument": {"uri": uri, "version": *version},
                        "contentChanges": [{"text": text}]
                    }
                })
            }
            None => {
                let document = (1, text.to_owned());
                state.documents.insert(path.to_path_buf(), document);
                json!({
                    "jsonrpc": "2.0", "method": "textDocument/didOpen",
                    "params": {"textDocument": {
                        "uri": uri, "languageId": "cpp", "version": 1, "text": text
                    }}
                })
            }
        };
        state.send(message);
    }

    /// Close files that are no longer open in the editor.
    pub fn keep_only(&self, open: &HashSet<PathBuf>) {
        let mut state = lock(&self.state);
        let closed: Vec<PathBuf> = state
            .documents
            .keys()
            .filter(|path| !open.contains(*path))
            .cloned()
            .collect();
        for path in closed {
            state.documents.remove(&path);
            let uri = to_uri(&path);
            state.send(json!({
                "jsonrpc": "2.0", "method": "textDocument/didClose",
                "params": {"textDocument": {"uri": uri}}
            }));
        }
    }

    /// Ask what fits at a place. Lines and columns count from 1.
    pub fn complete(&self, path: &Path, line: usize, column: usize) -> u64 {
        let asked = Asked::Completion(path.to_path_buf());
        lock(&self.state).ask_at(asked, "textDocument/completion", path, line, column)
    }

    pub fn hover(&self, path: &Path, line: usize, column: usize) -> u64 {
        lock(&self.state).ask_at(Asked::Hover, "textDocument/hover", path, line, column)
    }

    pub fn definition(&self, path: &Path, line: usize, column: usize) -> u64 {
        let method = "textDocument/definition";
        lock(&self.state).ask_at(Asked::Definition, method, path, line, column)
    }

    pub fn format(&self, path: &Path, tab: usize) -> u64 {
        let mut state = lock(&self.state);
        let id = state.number(Asked::Formatting(path.to_path_buf()));
        state.send(json!({
            "jsonrpc": "2.0", "id": id, "method": "textDocument/formatting",
            "params": {
                "textDocument": {"uri": to_uri(path)},
                "options": {"tabSize": tab, "insertSpaces": true}
            }
        }));
        id
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl State {
    fn number(&mut self, asked: Asked) -> u64 {
        let id = self.next;
        self.next += 1;
        self.asked.insert(id, asked);
        id
    }

    fn send(&mut self, message: Value) {
        if self.ready {
            self.write(&message);
        } else {
            self.waiting.push(message);
        }
    }

    fn write(&mut self, message: &Value) {
        let body = message.to_string();
        // A closed pipe means the server is gone, which its reader reports.
        let _ = write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len());
        let _ = self.input.flush();
    }

    fn ask_at(
        &mut self,
        asked: Asked,
        method: &str,
        path: &Path,
        line: usize,
        column: usize,
    ) -> u64 {
        let id = self.number(asked);
        let (line, column) = (line.saturating_sub(1), column.saturating_sub(1));
        let column = self.documents.get(path).map_or(column, |(_, text)| {
            self.encoding.to_server(text, line, column)
        });
        self.send(json!({
            "jsonrpc": "2.0", "id": id, "method": method,
            "params": {
                "textDocument": {"uri": to_uri(path)},
                "position": {"line": line, "character": column}
            }
        }));
        id
    }

    fn hear(&mut self, message: &Value) -> Vec<Event> {
        let id = message.get("id");
        match (message["method"].as_str(), id) {
            (Some("textDocument/publishDiagnostics"), _) => {
                self.diagnostics(&message["params"]).into_iter().collect()
            }
            // The server asks something. Kiln offers none of it, and says so.
            (Some(_), Some(id)) => {
                self.write(&json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": {"code": -32601, "message": "not supported"}
                }));
                Vec::new()
            }
            (Some(_), None) => Vec::new(),
            (None, _) => {
                let id = id.and_then(Value::as_u64);
                let Some((id, asked)) = id.and_then(|id| Some((id, self.asked.remove(&id)?)))
                else {
                    return Vec::new();
                };
                if let Some(error) = message["error"]["message"].as_str() {
                    return vec![Event::Refused(id, error.to_owned())];
                }
                vec![self.answer(id, asked, &message["result"])]
            }
        }
    }

    fn answer(&mut self, id: u64, asked: Asked, result: &Value) -> Event {
        match asked {
            Asked::Initialize => {
                let agreed = [
                    &result["capabilities"]["positionEncoding"],
                    &result["offsetEncoding"],
                ];
                self.encoding = agreed
                    .into_iter()
                    .find_map(|name| Encoding::named(name.as_str()?))
                    .unwrap_or_default();
                self.ready = true;
                self.write(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
                for message in std::mem::take(&mut self.waiting) {
                    self.write(&message);
                }
                Event::Ready
            }
            Asked::Completion(_path) => {
                let items = result["items"].as_array().or_else(|| result.as_array());
                Event::Completion(id, items.into_iter().flatten().filter_map(item).collect())
            }
            Asked::Hover => {
                let text = hover_text(&result["contents"]);
                Event::Hover(id, (!text.is_empty()).then_some(text))
            }
            Asked::Definition => {
                let places = match result {
                    Value::Array(places) => places.iter().collect(),
                    Value::Object(_) => vec![result],
                    _ => Vec::new(),
                };
                let found = places.into_iter().filter_map(|place| self.location(place));
                Event::Definition(id, found.collect())
            }
            Asked::Formatting(path) => {
                let edits = result.as_array().into_iter().flatten();
                let edits = edits.filter_map(|edit| self.edit(&path, edit)).collect();
                Event::Formatting(id, path, edits)
            }
        }
    }

    /// A position in a document, as a line and a character column from zero.
    fn position(&self, path: &Path, position: &Value) -> Option<(usize, usize)> {
        let line = position["line"].as_u64()? as usize;
        let column = position["character"].as_u64()? as usize;
        let column = match self.documents.get(path) {
            Some((_, text)) => self.encoding.to_characters(text, line, column),
            None => column,
        };
        Some((line, column))
    }

    fn location(&self, place: &Value) -> Option<Location> {
        // Either a Location or a LocationLink.
        let uri = place["uri"].as_str().or(place["targetUri"].as_str())?;
        let path = from_uri(uri)?;
        let range = if place["range"].is_object() {
            &place["range"]
        } else {
            &place["targetSelectionRange"]
        };
        let (line, column) = self.position(&path, &range["start"])?;
        Some(Location {
            path,
            line: line + 1,
            column: column + 1,
        })
    }

    fn edit(&self, path: &Path, edit: &Value) -> Option<TextEdit> {
        let (_, text) = self.documents.get(path)?;
        let (line, column) = self.position(path, &edit["range"]["start"])?;
        let start = text::offset(text, line, column);
        let (line, column) = self.position(path, &edit["range"]["end"])?;
        Some(TextEdit {
            start,
            end: text::offset(text, line, column).max(start),
            text: edit["newText"].as_str()?.to_owned(),
        })
    }

    fn diagnostics(&self, params: &Value) -> Option<Event> {
        let path = from_uri(params["uri"].as_str()?)?;
        let found = params["diagnostics"].as_array()?;
        // Word about an earlier text would mark the wrong lines.
        if let (Some(version), Some((held, _))) =
            (params["version"].as_u64(), self.documents.get(&path))
        {
            if version != *held {
                return None;
            }
        }
        let found = found
            .iter()
            .filter_map(|diagnostic| {
                let (line, column) = self.position(&path, &diagnostic["range"]["start"])?;
                let code = &diagnostic["code"];
                Some(Diagnostic {
                    line: line + 1,
                    column: column + 1,
                    severity: match diagnostic["severity"].as_u64() {
                        Some(1) | None => Severity::Error,
                        Some(2) => Severity::Warning,
                        _ => Severity::Hint,
                    },
                    message: diagnostic["message"].as_str()?.trim().to_owned(),
                    code: code
                        .as_str()
                        .map_or_else(|| code.to_string(), str::to_owned),
                })
            })
            .collect();
        Some(Event::Diagnostics(path, found))
    }
}

fn item(value: &Value) -> Option<Item> {
    // clangd marks items from elsewhere with a bullet in front.
    let label = value["label"].as_str()?.trim_start_matches(['•', ' ']);
    let insert = value["textEdit"]["newText"]
        .as_str()
        .or(value["insertText"].as_str())
        .unwrap_or(label);
    Some(Item {
        label: label.to_owned(),
        insert: insert.to_owned(),
        detail: value["detail"].as_str().unwrap_or_default().to_owned(),
        kind: match value["kind"].as_u64() {
            Some(2..=4) => ItemKind::Function,
            Some(5 | 6 | 10) => ItemKind::Variable,
            Some(7 | 8 | 13 | 22 | 25) => ItemKind::Type,
            Some(12 | 20 | 21) => ItemKind::Constant,
            Some(14) => ItemKind::Keyword,
            _ => ItemKind::Other,
        },
    })
}

fn hover_text(contents: &Value) -> String {
    match contents {
        Value::String(text) => text.trim().to_owned(),
        Value::Object(fields) => fields
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned(),
        Value::Array(parts) => {
            let parts: Vec<String> = parts.iter().map(hover_text).collect();
            parts.join("\n\n")
        }
        _ => String::new(),
    }
}

fn read_message(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.by_ref().take(8_192).read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let length = length.filter(|length| *length <= MAX_MESSAGE)?;
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    match serde_json::from_slice(&body) {
        Ok(message) => Some(message),
        Err(error) => {
            tracing::warn!(%error, "a message from the language server makes no sense");
            Some(Value::Null)
        }
    }
}

fn to_uri(path: &Path) -> String {
    Url::from_file_path(path).map_or_else(|()| path.display().to_string(), Into::into)
}

/// A file's path. Drive letters come back in either case.
fn from_uri(uri: &str) -> Option<PathBuf> {
    let path = Url::parse(uri).ok()?.to_file_path().ok()?;
    let text = path.to_str()?;
    if cfg!(windows) && text.as_bytes().get(1) == Some(&b':') {
        return Some(PathBuf::from(format!(
            "{}{}",
            text[..1].to_ascii_uppercase(),
            &text[1..]
        )));
    }
    Some(path)
}

/// Apply edits that do not overlap.
pub fn apply(text: &str, edits: &[TextEdit]) -> String {
    let mut edits: Vec<&TextEdit> = edits.iter().collect();
    edits.sort_by_key(|edit| (edit.start, edit.end));
    let characters: Vec<char> = text.chars().collect();
    let mut result = String::with_capacity(text.len());
    let mut at = 0;
    for edit in edits {
        if edit.start < at || edit.end > characters.len() {
            continue;
        }
        result.extend(&characters[at..edit.start]);
        result.push_str(&edit.text);
        at = edit.end;
    }
    result.extend(&characters[at..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_read_one_by_one() {
        let mut input: &[u8] = b"Content-Length: 8\r\nX-Other: 1\r\n\r\n{\"id\":1}Content-Length: 2\r\n\r\n{}Content-Length: 99\r\n\r\n{";
        assert_eq!(read_message(&mut input), Some(json!({"id": 1})));
        assert_eq!(read_message(&mut input), Some(json!({})));
        assert_eq!(read_message(&mut input), None);
        let mut absurd: &[u8] = b"Content-Length: 99999999999\r\n\r\n";
        assert_eq!(read_message(&mut absurd), None);
    }

    #[test]
    fn completion_items_lose_their_decoration() {
        let found = item(&json!({
            "label": "•digitalWrite(uint8_t pin, uint8_t val)", "kind": 3,
            "detail": "void", "insertText": "digitalWrite"
        }))
        .unwrap();
        assert_eq!(found.label, "digitalWrite(uint8_t pin, uint8_t val)");
        assert_eq!(
            (found.insert.as_str(), found.kind),
            ("digitalWrite", ItemKind::Function)
        );
    }

    #[test]
    fn edits_are_applied_in_order() {
        let edit = |start, end, text: &str| TextEdit {
            start,
            end,
            text: text.into(),
        };
        let edits = [edit(6, 7, ""), edit(0, 3, "long"), edit(99, 100, "x")];
        assert_eq!(apply("int é  = 1", &edits), "long é = 1");
    }

    #[test]
    fn paths_survive_as_uris() {
        let path = std::env::temp_dir().join("a b").join("ü#.ino");
        assert_eq!(from_uri(&to_uri(&path)).unwrap(), path);
    }
}
