//! Talks to language servers (clangd for C++, csharp-ls for C#,
//! rust-analyzer for Rust).

use crate::{
    doc::{Diag, Doc},
    json::{Json, obj},
    project,
    syntax::Lang,
};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc::{Sender, channel},
    time::Instant,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Cpp,
    CSharp,
    Rust,
}

impl Kind {
    pub fn of(lang: Lang) -> Option<Self> {
        match lang {
            Lang::Cpp => Some(Self::Cpp),
            Lang::CSharp => Some(Self::CSharp),
            Lang::Rust => Some(Self::Rust),
            // csharp-ls misreads .razor files as plain C# and reports false errors.
            _ => None,
        }
    }
}

/// Why a request was sent, so its answer goes to the right place.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Init,
    Complete { doc: u64, at: usize },
    Hover { doc: u64, at: usize },
    Definition,
    References,
    SwitchHeader,
    Rename,
}

pub struct Server {
    pub status: String,
    pub ready: bool,
    child: Child,
    tx: Sender<String>,
    next: usize,
    pending: HashMap<usize, Want>,
    /// Messages waiting for the server to finish starting.
    queue: Vec<Json>,
    /// Document id -> path and version last sent.
    open: HashMap<u64, (String, i32)>,
}

pub fn to_uri(p: &Path) -> String {
    let mut out = String::from("file://");
    let s = p.to_string_lossy().replace('\\', "/");
    if !s.starts_with('/') {
        out.push('/');
    }
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

pub fn from_uri(u: &str) -> Option<PathBuf> {
    let b = u.strip_prefix("file://")?.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let s = String::from_utf8(out).ok()?;
    let drive = s.as_bytes().get(2) == Some(&b':');
    Some(if drive { PathBuf::from(s[1..].replace('/', "\\")) } else { s.into() })
}

fn read_message(r: &mut impl BufRead) -> Option<Json> {
    loop {
        let mut len = 0;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                len = v.trim().parse().ok()?;
            }
        }
        let mut body = vec![0; len];
        r.read_exact(&mut body).ok()?;
        if let Some(j) = Json::parse(&String::from_utf8_lossy(&body)) {
            return Some(j);
        }
    }
}

pub fn position((line, col): (usize, usize)) -> Json {
    obj([("line", line.into()), ("character", col.into())])
}
pub fn point(j: &Json) -> (usize, usize) {
    (j.get("line").num().unwrap_or(0), j.get("character").num().unwrap_or(0))
}

pub fn diags(j: &Json) -> Vec<Diag> {
    j.get("diagnostics")
        .arr()
        .iter()
        .map(|d| Diag {
            start: point(d.get("range").get("start")),
            end: point(d.get("range").get("end")),
            severity: d.get("severity").num().unwrap_or(1) as u8,
            message: d.get("message").str().unwrap_or("").to_owned(),
        })
        .collect()
}

/// (file, position) pairs from any of the reply shapes the protocol allows.
pub fn locations(j: &Json) -> Vec<(PathBuf, (usize, usize))> {
    let one = std::slice::from_ref(j);
    let list = if let Json::Arr(v) = j { v } else { one };
    list.iter()
        .filter_map(|l| {
            let uri = l.get("uri").str().or(l.get("targetUri").str())?;
            let range = if l.get("range").is_null() { l.get("targetSelectionRange") } else { l.get("range") };
            Some((from_uri(uri)?, point(range.get("start"))))
        })
        .collect()
}

pub struct FileEdit {
    pub path: PathBuf,
    pub edits: Vec<((usize, usize), (usize, usize), String)>,
}

pub fn text_edits(j: &Json) -> Vec<((usize, usize), (usize, usize), String)> {
    j.arr().iter().map(|e| (point(e.get("range").get("start")), point(e.get("range").get("end")), e.get("newText").str().unwrap_or("").to_owned())).collect()
}

pub fn workspace_edit(j: &Json) -> Vec<FileEdit> {
    let mut out = vec![];
    if let Json::Obj(v) = j.get("changes") {
        out.extend(v.iter().filter_map(|(u, e)| Some(FileEdit { path: from_uri(u)?, edits: text_edits(e) })));
    }
    out.extend(j.get("documentChanges").arr().iter().filter_map(|d| Some(FileEdit { path: from_uri(d.get("textDocument").get("uri").str()?)?, edits: text_edits(d.get("edits")) })));
    out
}

/// Plain text from a hover reply, without markdown code fences.
pub fn hover_text(j: &Json) -> String {
    let c = j.get("contents");
    let one = |c: &Json| c.str().or(c.get("value").str()).unwrap_or("").to_owned();
    let text = if let Json::Arr(v) = c { v.iter().map(one).collect::<Vec<_>>().join("\n") } else { one(c) };
    let lines: Vec<_> = text.lines().filter(|l| !l.trim_start().starts_with("```") && l.trim() != "---").collect();
    lines.join("\n").replace("\\_", "_").replace("\\<", "<").replace("\\*", "*").trim().to_owned()
}

#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub filter: String,
    pub sort: String,
    pub insert: String,
    pub extra: Vec<((usize, usize), (usize, usize), String)>,
}

pub fn items(j: &Json) -> Vec<Item> {
    let list = if let Json::Arr(v) = j { v } else { j.get("items").arr() };
    list.iter()
        .map(|i| {
            let label = i.get("label").str().unwrap_or("").trim().to_owned();
            let s = |k: &str| i.get(k).str().map(str::to_owned);
            Item {
                detail: s("detail").unwrap_or_default(),
                filter: s("filterText").unwrap_or_else(|| label.clone()),
                sort: s("sortText").unwrap_or_else(|| label.clone()),
                insert: i.get("textEdit").get("newText").str().map(str::to_owned).or(s("insertText")).unwrap_or_else(|| label.clone()),
                extra: text_edits(i.get("additionalTextEdits")),
                label,
            }
        })
        .collect()
}

impl Server {
    /// `deliver` gets each message, then `None` when the server stops.
    pub fn start(exe: &str, args: &[String], root: &Path, options: Json, deliver: impl Fn(Option<Json>) + Send + 'static) -> std::io::Result<Self> {
        let mut child = project::command(exe).args(args).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let (tx, rx) = channel::<String>();
        std::thread::spawn(move || {
            for body in rx {
                if write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Some(m) = read_message(&mut r) {
                deliver(Some(m));
            }
            deliver(None);
        });
        let mut s = Self { status: "starting".into(), ready: false, child, tx, next: 1, pending: HashMap::new(), queue: vec![], open: HashMap::new() };
        let caps = obj([
            (
                "textDocument",
                obj([
                    ("synchronization", obj([])),
                    ("completion", obj([("completionItem", obj([("snippetSupport", false.into())]))])),
                    ("hover", obj([("contentFormat", Json::Arr(vec!["plaintext".into(), "markdown".into()]))])),
                    ("definition", obj([])),
                    ("references", obj([])),
                    ("rename", obj([])),
                    ("publishDiagnostics", obj([])),
                ]),
            ),
            ("workspace", obj([("configuration", true.into()), ("workspaceFolders", true.into())])),
            ("window", obj([("workDoneProgress", true.into())])),
        ]);
        let uri = to_uri(root);
        let folder = obj([("uri", uri.as_str().into()), ("name", "project".into())]);
        let params = obj([("processId", (std::process::id() as usize).into()), ("rootUri", uri.into()), ("workspaceFolders", Json::Arr(vec![folder])), ("capabilities", caps), ("initializationOptions", options)]);
        let id = s.next;
        s.next += 1;
        s.pending.insert(id, Want::Init);
        s.write(&obj([("jsonrpc", "2.0".into()), ("id", id.into()), ("method", "initialize".into()), ("params", params)]));
        Ok(s)
    }

    fn write(&self, j: &Json) {
        let _ = self.tx.send(j.write());
    }
    fn send(&mut self, j: Json) {
        if self.ready { self.write(&j) } else { self.queue.push(j) }
    }
    pub fn notify(&mut self, method: &str, params: Json) {
        self.send(obj([("jsonrpc", "2.0".into()), ("method", method.into()), ("params", params)]));
    }
    fn request(&mut self, method: &str, params: Json, want: Want) {
        // Only the newest request of each kind matters.
        let same = std::mem::discriminant(&want);
        self.pending.retain(|_, w| std::mem::discriminant(w) != same);
        let id = self.next;
        self.next += 1;
        self.pending.insert(id, want);
        self.send(obj([("jsonrpc", "2.0".into()), ("id", id.into()), ("method", method.into()), ("params", params)]));
    }

    /// Tells the server about new or edited text, if anything changed.
    pub fn sync(&mut self, doc: &Doc) {
        let Some(path) = &doc.path else { return };
        let uri = to_uri(path);
        let text = || Json::from(doc.rope.to_string());
        match self.open.insert(doc.id, (uri.clone(), doc.version)) {
            None => {
                let d = obj([("uri", uri.into()), ("languageId", doc.lang.lsp_id().into()), ("version", (doc.version as usize).into()), ("text", text())]);
                self.notify("textDocument/didOpen", obj([("textDocument", d)]));
            }
            Some((_, v)) if v != doc.version => {
                let d = obj([("uri", uri.into()), ("version", (doc.version as usize).into())]);
                self.notify("textDocument/didChange", obj([("textDocument", d), ("contentChanges", Json::Arr(vec![obj([("text", text())])]))]));
            }
            _ => {}
        }
    }
    pub fn saved(&mut self, doc: &Doc) {
        self.sync(doc);
        if let Some(p) = &doc.path {
            self.notify("textDocument/didSave", obj([("textDocument", obj([("uri", to_uri(p).into())]))]));
        }
    }
    pub fn closed(&mut self, id: u64) {
        if let Some((uri, _)) = self.open.remove(&id) {
            self.notify("textDocument/didClose", obj([("textDocument", obj([("uri", uri.into())]))]));
        }
    }

    /// Asks about a position in a document.
    pub fn ask(&mut self, doc: &Doc, at: usize, want: Want, new_name: &str) {
        let Some(path) = &doc.path else { return };
        self.sync(doc);
        let id = obj([("uri", to_uri(path).into())]);
        if want == Want::SwitchHeader {
            return self.request("textDocument/switchSourceHeader", id, want);
        }
        let mut p = vec![("textDocument".to_owned(), id), ("position".to_owned(), position(doc.to_lsp(at)))];
        let method = match &want {
            Want::Complete { .. } => "textDocument/completion",
            Want::Hover { .. } => "textDocument/hover",
            Want::Definition => "textDocument/definition",
            Want::References => {
                p.push(("context".into(), obj([("includeDeclaration", true.into())])));
                "textDocument/references"
            }
            _ => {
                p.push(("newName".into(), new_name.into()));
                "textDocument/rename"
            }
        };
        self.request(method, Json::Obj(p), want);
    }

    /// Handles protocol chores. Returns answers to our requests as `Ok`, and
    /// other notifications as `Err(method, params)` for the app.
    pub fn receive(&mut self, j: Json) -> Option<Result<(Want, Json), (String, Json)>> {
        let method = j.get("method").str().map(str::to_owned);
        let id = j.get("id");
        match method {
            None => {
                let want = self.pending.remove(&id.num()?)?;
                if want == Want::Init {
                    self.ready = true;
                    self.status = "ready".into();
                    self.write(&obj([("jsonrpc", "2.0".into()), ("method", "initialized".into()), ("params", obj([]))]));
                    for m in std::mem::take(&mut self.queue) {
                        self.write(&m);
                    }
                    return None;
                }
                Some(Ok((want, if j.get("error").is_null() { j.get("result").clone() } else { j.get("error").clone() })))
            }
            Some(m) if !id.is_null() => {
                let result = match m.as_str() {
                    "workspace/configuration" => Json::Arr(vec![Json::Null; j.get("params").get("items").arr().len()]),
                    // Edits only ever come from an explicit rename.
                    "workspace/applyEdit" => obj([("applied", false.into())]),
                    _ => Json::Null,
                };
                self.write(&obj([("jsonrpc", "2.0".into()), ("id", id.clone()), ("result", result)]));
                None
            }
            Some(m) if m == "$/progress" => {
                let v = j.get("params").get("value");
                let text = |k: &str| v.get(k).str().unwrap_or("").to_owned();
                self.status = match v.get("kind").str() {
                    Some("end") => "ready".into(),
                    _ => [text("title"), text("message")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
                };
                None
            }
            Some(m) => Some(Err((m, j.get("params").clone()))),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // rustup's rust-analyzer is a small program that starts the real one.
        crate::runner::stop(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Completion popup state.
pub struct Popup {
    pub doc: u64,
    /// Start of the word being completed.
    pub start: usize,
    pub items: Vec<Item>,
    pub selected: usize,
    pub born: Instant,
}

impl Popup {
    pub fn matches(&self, doc: &Doc) -> Vec<usize> {
        if doc.id != self.doc || doc.cursor < self.start {
            return vec![];
        }
        let typed = doc.rope.slice(self.start..doc.cursor).to_string();
        if !typed.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return vec![];
        }
        let mut v: Vec<_> = self.items.iter().enumerate().filter_map(|(i, it)| Some((crate::files::fuzzy(&typed, &it.filter)?, i))).collect();
        v.sort_by(|a, b| {
            let score = if typed.is_empty() { std::cmp::Ordering::Equal } else { b.0.cmp(&a.0) };
            score.then_with(|| self.items[a.1].sort.cmp(&self.items[b.1].sort))
        });
        v.truncate(100);
        v.into_iter().map(|x| x.1).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_round_trip() {
        let p = PathBuf::from(r"E:\My Games\C#\é+x.cs");
        assert_eq!(to_uri(&p), "file:///E:/My%20Games/C%23/%C3%A9%2Bx.cs");
        assert_eq!(from_uri(&to_uri(&p)).unwrap(), p);
        assert_eq!(from_uri("file:///e%3A/a.cs").unwrap(), PathBuf::from(r"e:\a.cs"));
        assert_eq!(from_uri("csharp:/metadata/x"), None);
    }

    #[test]
    fn reads_framed_messages() {
        let mut data = std::io::Cursor::new(b"Content-Type: x\r\nContent-Length: 8\r\n\r\n{\"a\":1}\ncontent-length: 2\r\n\r\n[]".to_vec());
        assert_eq!(read_message(&mut data).unwrap().get("a").num(), Some(1));
        assert_eq!(read_message(&mut data), Some(Json::Arr(vec![])));
        assert_eq!(read_message(&mut data), None);
    }
}
