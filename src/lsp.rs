//! Talks to the language servers that plugins name.

use crate::{
    doc::{Diag, Doc, Name},
    json::{Json, obj},
    language, project,
    syntax::Tok,
};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc::{Sender, channel},
    time::Instant,
};

/// The id of the plugin whose server helps with this file.
pub fn helper(doc: &Doc) -> Option<String> {
    doc.path.as_deref().and_then(language::of_file).filter(|l| l.0.server.is_some()).map(|l| l.0.id.clone())
}

/// Why a request was sent, so its answer goes to the right place.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Init,
    Complete { doc: u64, at: usize },
    Hover { doc: u64, at: usize },
    /// Where what was clicked is from.
    Place { doc: u64, at: usize },
    Definition,
    References,
    SwitchHeader,
    Rename,
    /// What can be done at a place, and whether to list it at once.
    Actions { doc: u64, version: i32, show: crate::actions::Show },
    /// The edit of the action that was chosen.
    Resolve { doc: u64, version: i32 },
    /// What the names in a file are, for their colours.
    Names { doc: u64, version: i32 },
    Execute,
    /// What a call takes.
    Hint { doc: u64, at: usize },
    Format { doc: u64, version: i32, guess: Option<String> },
    /// Where a function is used, for a change of what it takes. First with
    /// where it is declared, then without.
    Sites { declared: bool },
    /// Names anywhere in the project, and all that was typed.
    Symbols { query: String },
}

/// Something a server is busy with, such as reading the project.
#[derive(Debug, PartialEq)]
struct Task {
    /// What the server calls it.
    token: Json,
    title: String,
    message: String,
    /// How much is done, from 0 to 1, if it tells.
    part: Option<f32>,
}

/// Keeps the list of tasks up to date. Returns whether one ended.
fn progress(tasks: &mut Vec<Task>, j: &Json) -> bool {
    let (token, v) = (j.get("token"), j.get("value"));
    let kind = v.get("kind").str();
    let at = tasks.iter().position(|t| t.token == *token);
    if kind == Some("end") {
        at.map(|n| tasks.remove(n));
        return true;
    }
    if kind == Some("begin") || at.is_some() {
        let n = at.unwrap_or_else(|| {
            tasks.push(Task { token: token.clone(), title: String::new(), message: String::new(), part: None });
            tasks.len() - 1
        });
        let t = &mut tasks[n];
        // What isn't said again stays as it was.
        if let Some(s) = v.get("title").str() {
            t.title = s.into();
        }
        if let Some(s) = v.get("message").str() {
            t.message = s.into();
        }
        if let Some(n) = v.get("percentage").num() {
            t.part = Some((n as f32 / 100.0).min(1.0));
        }
    }
    false
}

pub struct Server {
    pub ready: bool,
    tasks: Vec<Task>,
    child: Child,
    tx: Sender<String>,
    next: usize,
    pending: HashMap<usize, Want>,
    /// Messages waiting for the server to finish starting.
    queue: Vec<Json>,
    /// Document id -> path and version last sent.
    open: HashMap<u64, (String, i32)>,
    /// What the numbers mean that names come with. Empty: it doesn't tell.
    legend: Vec<Option<Tok>>,
    /// Document id -> the version whose names came last.
    named: HashMap<u64, i32>,
    /// What it said it is able to do.
    caps: Json,
    /// A command that was chosen runs, so edits from the server are welcome.
    acting: bool,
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
        .map(|d| {
            let code = d.get("code").str().or(d.get("code").get("value").str()).unwrap_or("");
            let unused = ["unused-includes", "CS8019", "IDE0005", "unused_imports"].contains(&code);
            Diag {
                start: point(d.get("range").get("start")),
                end: point(d.get("range").get("end")),
                // Nothing is wrong with them, so they are no warnings.
                severity: if unused { 4 } else { d.get("severity").num().unwrap_or(1) as u8 },
                message: d.get("message").str().unwrap_or("").to_owned(),
                faded: unused || d.get("tags").arr().iter().any(|t| t.num() == Some(1)),
                unused,
                raw: d.clone(),
            }
        })
        // Unreal needs these, whatever it looks like from outside.
        .filter(|d| !(d.unused && d.message.contains(".generated.h")))
        .collect()
}

/// Each name is five numbers: how many lines after the one before, the column,
/// counted from the one before in the same line, the length, the kind and more.
fn names(j: &Json, legend: &[Option<Tok>]) -> Vec<Name> {
    let (mut line, mut col, mut out) = (0, 0, vec![]);
    for n in j.get("data").arr().chunks_exact(5) {
        let n = |i: usize| n[i].num().unwrap_or(0);
        if n(0) > 0 {
            (line, col) = (line + n(0), 0);
        }
        col += n(1);
        if let Some(Some(tok)) = legend.get(n(3)) {
            out.push(Name { line, col, len: n(2), tok: *tok });
        }
    }
    out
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

#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub filter: String,
    pub sort: String,
    pub insert: String,
    pub extra: Vec<((usize, usize), (usize, usize), String)>,
    /// `insert` is a snippet of a plugin.
    pub snippet: bool,
}

impl Item {
    pub fn word(w: String) -> Self {
        Self { detail: String::new(), filter: w.clone(), sort: w.clone(), insert: w.clone(), extra: vec![], label: w, snippet: false }
    }
    pub fn snippet(key: &str, text: &str) -> Self {
        let detail = text.split_whitespace().collect::<Vec<_>>().join(" ").replace("$0", "…");
        Self { detail, sort: format!("!{key}"), insert: text.into(), snippet: true, ..Self::word(key.into()) }
    }
}

/// Words of a text to choose from, without the one that is being written.
pub fn words(text: &str, at: usize) -> Vec<Item> {
    let (mut seen, mut start, mut word) = (std::collections::BTreeSet::new(), 0, String::new());
    for (i, c) in text.chars().chain([' ']).enumerate() {
        if c.is_alphanumeric() || c == '_' {
            if word.is_empty() {
                start = i;
            }
            word.push(c);
        } else if !word.is_empty() {
            let w = std::mem::take(&mut word);
            if start != at && w.chars().count() > 2 && !w.starts_with(|c: char| c.is_ascii_digit()) {
                seen.insert(w);
            }
        }
    }
    seen.into_iter().map(Item::word).collect()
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
                snippet: false,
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
        let mut s = Self { ready: false, tasks: vec![], child, tx, next: 1, pending: HashMap::new(), queue: vec![], open: HashMap::new(), legend: vec![], named: HashMap::new(), caps: Json::Null, acting: false };
        let names = ["namespace", "type", "class", "enum", "interface", "struct", "typeParameter", "parameter", "variable", "property", "enumMember", "event", "function", "method", "macro", "keyword", "modifier", "comment", "string", "number", "regexp", "operator", "decorator"].map(Json::from).to_vec();
        let kinds = ["quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"].map(Json::from).to_vec();
        let caps = obj([
            (
                "textDocument",
                obj([
                    ("synchronization", obj([])),
                    ("completion", obj([("completionItem", obj([("snippetSupport", false.into())]))])),
                    ("hover", obj([("contentFormat", Json::Arr(vec!["markdown".into(), "plaintext".into()]))])),
                    ("signatureHelp", obj([("signatureInformation", obj([("documentationFormat", Json::Arr(vec!["plaintext".into()])), ("parameterInformation", obj([("labelOffsetSupport", true.into())])), ("activeParameterSupport", true.into())]))])),
                    ("formatting", obj([])),
                    ("rangeFormatting", obj([])),
                    ("definition", obj([])),
                    ("references", obj([])),
                    ("rename", obj([])),
                    (
                        "semanticTokens",
                        obj([
                            ("requests", obj([("full", true.into())])),
                            ("tokenTypes", Json::Arr(names)),
                            ("tokenModifiers", Json::Arr(vec![])),
                            ("formats", Json::Arr(vec!["relative".into()])),
                        ]),
                    ),
                    ("publishDiagnostics", obj([("tagSupport", obj([("valueSet", Json::Arr(vec![1.into(), 2.into()]))])), ("versionSupport", true.into())])),
                    (
                        "codeAction",
                        obj([
                            ("codeActionLiteralSupport", obj([("codeActionKind", obj([("valueSet", Json::Arr(kinds))]))])),
                            ("dataSupport", true.into()),
                            ("disabledSupport", true.into()),
                            ("resolveSupport", obj([("properties", Json::Arr(vec!["edit".into()]))])),
                        ]),
                    ),
                ]),
            ),
            ("workspace", obj([("configuration", true.into()), ("applyEdit", true.into()), ("workspaceEdit", obj([("documentChanges", true.into())])), ("workspaceFolders", true.into()), ("symbol", obj([]))])),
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

    /// What it is busy with, and how much of that is done.
    pub fn busy(&self) -> Vec<(String, Option<f32>)> {
        if !self.ready {
            return vec![("starting".into(), None)];
        }
        self.tasks.iter().map(|t| (format!("{} {}", t.title, t.message).trim().to_owned(), t.part)).collect()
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
                let id = language::of_file(path).map_or_else(|| doc.lang.lsp_id().to_owned(), |l| l.1.id);
                let d = obj([("uri", uri.into()), ("languageId", id.into()), ("version", (doc.version as usize).into()), ("text", text())]);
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
        self.named.remove(&id);
        if let Some((uri, _)) = self.open.remove(&id) {
            self.notify("textDocument/didClose", obj([("textDocument", obj([("uri", uri.into())]))]));
        }
    }

    /// Asks what the names in a document are, unless that is known.
    pub fn ask_names(&mut self, doc: &Doc) {
        let (Some(path), want) = (&doc.path, Want::Names { doc: doc.id, version: doc.version }) else { return };
        if self.legend.is_empty() || self.named.get(&doc.id) == Some(&doc.version) || self.pending.values().any(|w| *w == want) {
            return;
        }
        self.sync(doc);
        self.request("textDocument/semanticTokens/full", obj([("textDocument", obj([("uri", to_uri(path).into())]))]), want);
    }
    /// The names of a document may be others now.
    pub fn forget_names(&mut self, doc: u64) {
        self.named.remove(&doc);
    }
    pub fn names(&self, j: &Json) -> Vec<Name> {
        names(j, &self.legend)
    }

    /// The version of a document that the server knows.
    pub fn sent(&self, id: u64) -> Option<i32> {
        self.open.get(&id).map(|o| o.1)
    }

    pub fn actions(&mut self, doc: &Doc, r: std::ops::Range<usize>, diags: Vec<Json>, want: Want) {
        let Some(path) = &doc.path else { return };
        self.sync(doc);
        let range = obj([("start", position(doc.to_lsp(r.start))), ("end", position(doc.to_lsp(r.end)))]);
        let p = obj([("textDocument", obj([("uri", to_uri(path).into())])), ("range", range), ("context", obj([("diagnostics", Json::Arr(diags))]))]);
        self.request("textDocument/codeAction", p, want);
    }
    /// Whether it does something, such as `documentFormattingProvider`.
    pub fn can(&self, what: &str) -> bool {
        let c = self.caps.get(what);
        !c.is_null() && c.bool() != Some(false)
    }

    /// Asks how a document should be laid out. `instead`: under another name,
    /// which the server knows only for as long as that takes.
    pub fn format(&mut self, doc: &Doc, instead: Option<&Path>, range: Option<std::ops::Range<usize>>, unit: &str, want: Want) {
        let Some(path) = instead.or(doc.path.as_deref()) else { return };
        let uri = to_uri(path);
        let id = || obj([("uri", uri.as_str().into())]);
        if instead.is_some() {
            let d = obj([("uri", uri.as_str().into()), ("languageId", doc.lang.lsp_id().into()), ("version", 1.into()), ("text", doc.rope.to_string().into())]);
            self.notify("textDocument/didOpen", obj([("textDocument", d)]));
        } else {
            self.sync(doc);
        }
        let options = obj([("tabSize", (if unit == "\t" { 4 } else { unit.len() }).into()), ("insertSpaces", (unit != "\t").into())]);
        let mut p = vec![("textDocument".to_owned(), id()), ("options".to_owned(), options)];
        let method = if let Some(r) = range {
            p.push(("range".into(), obj([("start", position(doc.to_lsp(r.start))), ("end", position(doc.to_lsp(r.end)))])));
            "textDocument/rangeFormatting"
        } else {
            "textDocument/formatting"
        };
        self.request(method, Json::Obj(p), want);
        if instead.is_some() {
            self.notify("textDocument/didClose", obj([("textDocument", id())]));
        }
    }

    pub fn resolve(&mut self, action: Json, want: Want) {
        self.request("codeAction/resolve", action, want);
    }
    pub fn execute(&mut self, command: &str, arguments: Json) {
        self.acting = true;
        self.request("workspace/executeCommand", obj([("command", command.into()), ("arguments", if arguments.is_null() { Json::Arr(vec![]) } else { arguments })]), Want::Execute);
    }

    pub fn find_symbols(&mut self, name: &str, query: &str) {
        // One that still starts would answer long after.
        if self.ready && !name.is_empty() {
            self.request("workspace/symbol", obj([("query", name.into())]), Want::Symbols { query: query.into() });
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
            Want::Definition | Want::Place { .. } => "textDocument/definition",
            Want::Hint { .. } => "textDocument/signatureHelp",
            Want::References | Want::Sites { .. } => {
                p.push(("context".into(), obj([("includeDeclaration", (want != Want::Sites { declared: false }).into())])));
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
                if let Want::Names { doc, version } = want {
                    self.named.insert(doc, version);
                }
                if want == Want::Init {
                    self.caps = j.get("result").get("capabilities").clone();
                    let provider = self.caps.get("semanticTokensProvider");
                    if !provider.get("full").is_null() && provider.get("full").bool() != Some(false) {
                        self.legend = provider.get("legend").get("tokenTypes").arr().iter().map(|t| Tok::named(t.str().unwrap_or(""))).collect();
                    }
                    self.ready = true;
                    self.write(&obj([("jsonrpc", "2.0".into()), ("method", "initialized".into()), ("params", obj([]))]));
                    for m in std::mem::take(&mut self.queue) {
                        self.write(&m);
                    }
                    return None;
                }
                if want == Want::Execute {
                    self.acting = false;
                }
                Some(Ok((want, if j.get("error").is_null() { j.get("result").clone() } else { j.get("error").clone() })))
            }
            Some(m) if !id.is_null() => {
                let edit = m == "workspace/applyEdit" && self.acting;
                let result = match m.as_str() {
                    "workspace/configuration" => Json::Arr(vec![Json::Null; j.get("params").get("items").arr().len()]),
                    // Edits only ever come from what someone chose.
                    "workspace/applyEdit" => obj([("applied", edit.into())]),
                    _ => Json::Null,
                };
                self.write(&obj([("jsonrpc", "2.0".into()), ("id", id.clone()), ("result", result)]));
                edit.then(|| Err((m, j.get("params").clone())))
            }
            Some(m) if m == "$/progress" => {
                if progress(&mut self.tasks, j.get("params")) {
                    // It knows more now than when it was asked.
                    self.named.clear();
                }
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
    /// Only words of the file. Enter stays a new line then.
    pub words: bool,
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
        let mut v: Vec<_> = self.items.iter().enumerate().filter(|x| !self.words || x.1.insert != typed).filter_map(|(i, it)| Some((crate::files::fuzzy(&typed, &it.filter)?, i))).collect();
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
    fn a_file_offers_its_own_words() {
        let labels = |t: &str, at| words(t, at).into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(labels("total = 12 + tot; no été_1 9lives total", 13), ["total", "été_1"]);
        assert_eq!(labels("", 0), [""; 0]);
    }

    #[test]
    fn tasks_go_on_until_each_has_ended() {
        let mut v = vec![];
        let mut tell = |s: &str| {
            let ended = progress(&mut v, &Json::parse(s).unwrap());
            (ended, v.iter().map(|t| (t.title.clone(), t.message.clone(), t.part)).collect::<Vec<_>>())
        };
        let task = |title: &str, message: &str, part| (title.to_owned(), message.to_owned(), part);
        tell(r#"{"token":"a","value":{"kind":"begin","title":"Indexing","percentage":0}}"#);
        tell(r#"{"token":7,"value":{"kind":"begin","title":"Checking"}}"#);
        let (_, now) = tell(r#"{"token":"a","value":{"kind":"report","message":"1/2","percentage":50}}"#);
        assert_eq!(now, [task("Indexing", "1/2", Some(0.5)), task("Checking", "", None)]);
        assert_eq!(tell(r#"{"token":7,"value":{"kind":"end"}}"#), (true, vec![task("Indexing", "1/2", Some(0.5))]));
        // Late news of one that ended doesn't bring it back.
        assert_eq!(tell(r#"{"token":7,"value":{"kind":"report","message":"x"}}"#).1.len(), 1);
        assert_eq!(tell(r#"{"token":"a","value":{"kind":"end"}}"#), (true, vec![]));
    }

    #[test]
    fn names_are_counted_from_the_one_before() {
        let legend = [Some(Tok::Type), None, Some(Tok::Field)];
        let j = Json::parse(r#"{"data":[2,4,3,0,0, 0,5,2,1,0, 0,3,6,2,1, 1,1,1,9,0, 0,2,1,0,0]}"#).unwrap();
        let name = |line, col, len, tok| Name { line, col, len, tok };
        assert_eq!(names(&j, &legend), [name(2, 4, 3, Tok::Type), name(2, 12, 6, Tok::Field), name(3, 3, 1, Tok::Type)]);
        assert!(names(&Json::Null, &legend).is_empty());
    }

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
