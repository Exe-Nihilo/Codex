//! Plugins: a folder with a `plugin.json` in `~/.config/grimoire/plugins`. One
//! can add commands that run a program, programs to run after saving, snippets
//! and colours for more kinds of files. It holds no code of its own, and does
//! nothing until it is switched on in the settings.

use crate::{
    app::{App, Msg},
    config,
    doc::Doc,
    json::Json,
    project::{Task, command},
    syntax::{self, Lang},
};
use std::{
    fs,
    io::{Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Output {
    /// Replaces what the program was given.
    Replace,
    Insert,
    Tab,
    Message,
    /// The run panel, with links to files.
    Run,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    None,
    /// The selection, or the whole file without one.
    Selection,
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub run: String,
    pub args: Vec<String>,
    pub keys: String,
    /// Endings it is for. None means every file.
    pub files: Vec<String>,
    pub input: Input,
    pub output: Output,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snippet {
    pub key: String,
    pub text: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plugin {
    /// The name of its folder.
    pub id: String,
    pub name: String,
    pub about: String,
    pub commands: Vec<Command>,
    pub on_save: Vec<Command>,
    pub snippets: Vec<Snippet>,
    pub languages: Vec<(String, Lang)>,
    /// Why it can't be used.
    pub problem: String,
}

pub fn dir() -> PathBuf {
    config::dir().join("plugins")
}

fn fits(files: &[String], path: Option<&Path>) -> bool {
    files.is_empty() || path.and_then(|p| p.extension()).is_some_and(|e| files.iter().any(|f| e.eq_ignore_ascii_case(f)))
}

impl Plugin {
    fn read(id: &str, j: &Json) -> Self {
        let text = |j: &Json, k: &str| j.get(k).str().unwrap_or("").trim().to_owned();
        let list = |j: &Json, k: &str| j.get(k).arr().iter().filter_map(|v| v.str()).map(str::to_owned).collect::<Vec<_>>();
        let endings = |j: &Json| list(j, "files").iter().map(|f| f.trim_start_matches(['*', '.']).to_owned()).collect::<Vec<_>>();
        let mut p = Self { id: id.into(), name: text(j, "name"), about: text(j, "about"), ..Self::default() };
        if p.name.is_empty() {
            p.name = id.into();
        }
        let mut problem = String::new();
        let mut read = |c: &Json, save: bool| {
            let command = Command {
                name: text(c, "name"),
                run: text(c, "run"),
                args: list(c, "args"),
                keys: text(c, "keys"),
                files: endings(c),
                input: match text(c, "input").as_str() {
                    "selection" => Input::Selection,
                    "file" => Input::File,
                    _ => Input::None,
                },
                output: match text(c, "output").as_str() {
                    _ if save => Output::None,
                    "replace" => Output::Replace,
                    "insert" => Output::Insert,
                    "tab" => Output::Tab,
                    "message" => Output::Message,
                    "none" => Output::None,
                    _ => Output::Run,
                },
            };
            if command.run.is_empty() || (!save && command.name.is_empty()) {
                problem = "A command needs a \"name\" and a program to \"run\"".into();
            } else if command.output == Output::Replace && command.input == Input::None {
                problem = format!("\"{}\" replaces text, so it needs an \"input\"", command.name);
            }
            command
        };
        p.commands = j.get("commands").arr().iter().map(|c| read(c, false)).collect();
        p.on_save = j.get("on_save").arr().iter().map(|c| read(c, true)).collect();
        p.snippets = j.get("snippets").arr().iter().map(|s| Snippet { key: text(s, "key"), text: s.get("text").str().unwrap_or("").into(), files: endings(s) }).filter(|s| !s.key.is_empty()).collect();
        for l in j.get("languages").arr() {
            match Lang::by_name(&text(l, "like")) {
                Some(lang) => p.languages.extend(endings(l).into_iter().map(|e| (e.to_lowercase(), lang))),
                None => problem = format!("There are no colours called \"{}\"", text(l, "like")),
            }
        }
        p.problem = problem;
        p
    }

    /// What it adds, and which programs it may start.
    pub fn summary(&self) -> String {
        let n = |n: usize, what: &str| (n > 0).then(|| format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
        let saving = n(self.on_save.len(), "step").map(|s| s + " after saving");
        let mut v: Vec<String> = [n(self.commands.len(), "command"), saving, n(self.snippets.len(), "snippet"), n(self.languages.len(), "file type")].into_iter().flatten().collect();
        let mut programs: Vec<&str> = self.commands.iter().chain(&self.on_save).map(|c| c.run.as_str()).collect();
        programs.sort();
        programs.dedup();
        if !programs.is_empty() {
            v.push(format!("runs {}", programs.join(", ")));
        }
        v.join(" · ")
    }
}

/// Every plugin in the folder, also those that are off.
pub fn all() -> Vec<Plugin> {
    let mut v: Vec<Plugin> = fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let text = fs::read_to_string(e.path().join("plugin.json")).ok()?;
            Some(match Json::parse(text.trim_start_matches('\u{feff}')) {
                Some(j) => Plugin::read(&id, &j),
                None => Plugin { name: id.clone(), id, problem: "plugin.json is not valid JSON".into(), ..Plugin::default() },
            })
        })
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

/// Runs a program to its end and returns what it wrote.
fn output(program: &str, args: &[String], dir: &Path, input: &str, limit: Duration) -> Result<String, String> {
    let mut child = command(program).args(args).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("can't run {program}: {e}"))?;
    let (mut to, given) = (child.stdin.take(), input.to_owned());
    // On threads, because a program may write before it has read everything.
    std::thread::spawn(move || to.take().map(|mut t| t.write_all(given.as_bytes())));
    let read = |from: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut f) = from {
                let _ = f.read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).replace("\r\n", "\n")
        })
    };
    let out = read(child.stdout.take().map(|s| Box::new(s) as _));
    let err = read(child.stderr.take().map(|s| Box::new(s) as _));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                crate::runner::stop(child.id());
                return Err(format!("{program} took longer than {} seconds and was stopped", limit.as_secs()));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() { Ok(out) } else { Err(if err.trim().is_empty() { out } else { err }.trim().to_owned()) }
}

/// Where a program's answer goes.
pub struct Answer {
    pub title: String,
    pub doc: Option<(u64, i32)>,
    pub range: Range<usize>,
    pub output: Output,
    pub result: Result<String, String>,
}

/// Puts a snippet in place of `r`. "$0" is where writing goes on, tabs become
/// the file's own indentation.
fn expand(d: &mut Doc, r: Range<usize>, text: &str) {
    let line = d.line_text(d.line_of(r.start));
    let pad: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let text = text.replace("\r\n", "\n").replace('\t', &d.indent_unit()).replace('\n', &format!("\n{pad}"));
    let at = text.find("$0").map_or(text.chars().count(), |i| text[..i].chars().count());
    let start = r.start;
    d.replace(r, &text.replacen("$0", "", 1));
    d.set_cursor(start + at, false);
}

impl App {
    pub fn load_plugins(&mut self) {
        self.plugins = all();
        self.plugins.retain(|p| p.problem.is_empty() && self.cfg.plugins.contains(&p.id));
        syntax::more(self.plugins.iter().flat_map(|p| p.languages.clone()).collect());
    }

    /// Commands of plugins that fit the open file: (name, keys, plugin, number).
    pub fn plugin_commands(&self) -> Vec<(String, String, String, usize)> {
        let path = self.docs.iter().find(|d| Some(d.id) == self.active).and_then(|d| d.path.as_deref());
        self.plugins.iter().flat_map(|p| p.commands.iter().enumerate().filter(|c| fits(&c.1.files, path)).map(|(n, c)| (format!("{}: {}", p.name, c.name), c.keys.clone(), p.id.clone(), n))).collect()
    }

    fn fill(&mut self, args: &[String]) -> Vec<String> {
        let root = self.root.clone().unwrap_or_else(config::home);
        let (file, line, word, selection) = self.doc().map_or_else(Default::default, |d| (d.path.clone().unwrap_or_default(), d.line_of(d.cursor) + 1, d.rope.slice(d.word_at(d.cursor)).to_string(), d.selected_text()));
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let v = [("{file}", s(&file)), ("{folder}", s(file.parent().unwrap_or(&root))), ("{project}", s(&root)), ("{line}", line.to_string()), ("{word}", word), ("{selection}", selection)];
        args.iter().map(|a| fill(a, &v)).collect()
    }

    pub fn run_plugin(&mut self, id: &str, n: usize) {
        let Some(c) = self.plugins.iter().find(|p| p.id == id).and_then(|p| p.commands.get(n)).cloned() else { return };
        // The program may read the file itself.
        if c.args.iter().any(|a| a.contains("{file}")) && !self.save_all() {
            return;
        }
        let args = self.fill(&c.args);
        let dir = self.root.clone().unwrap_or_else(config::home);
        if c.output == Output::Run {
            return self.start(Task { name: c.name, program: c.run.into(), args, dir: Some(dir), ..Task::default() });
        }
        let (doc, range, input) = self.doc().map_or((None, 0..0, String::new()), |d| {
            let r = if c.input == Input::Selection && !d.selection().is_empty() { d.selection() } else { 0..d.rope.len_chars() };
            match c.input {
                Input::None => (Some((d.id, d.version)), d.selection(), String::new()),
                _ => (Some((d.id, d.version)), r.clone(), d.rope.slice(r).to_string()),
            }
        });
        self.say(format!("{}…", c.name));
        self.background(move || {
            let result = output(&c.run, &args, &dir, &input, Duration::from_secs(30)).map(|o| if c.output == Output::Replace && !input.ends_with('\n') { o.trim_end_matches('\n').to_owned() } else { o });
            Msg::Plugin(Answer { title: c.name, doc, range, output: c.output, result })
        });
    }

    pub fn plugin_done(&mut self, a: Answer) {
        let text = match a.result {
            Ok(t) => t,
            Err(e) => return self.error(format!("{}: {}", a.title, e.lines().next().unwrap_or("it failed"))),
        };
        match a.output {
            Output::Tab => self.show_text(&a.title, &text, Lang::Plain),
            Output::Message => self.say(format!("{}: {}", a.title, text.lines().next().unwrap_or("done"))),
            Output::Replace | Output::Insert => {
                let range = if a.output == Output::Insert { a.range.end..a.range.end } else { a.range };
                match self.docs.iter_mut().find(|d| a.doc == Some((d.id, d.version))) {
                    Some(d) => {
                        d.replace(range, &text);
                        self.last_edit = Instant::now();
                        self.say(format!("{}: done", a.title));
                    }
                    None => self.error(format!("{}: the text changed meanwhile, so nothing was replaced", a.title)),
                }
            }
            Output::Run | Output::None => {}
        }
    }

    /// Formatters and the like. The editor notices the changed file by itself.
    pub fn after_saving(&mut self, path: &Path) {
        let steps: Vec<Command> = self.plugins.iter().flat_map(|p| &p.on_save).filter(|c| fits(&c.files, Some(path))).cloned().collect();
        if steps.is_empty() {
            return;
        }
        let root = self.root.clone().unwrap_or_else(config::home);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let v = [("{file}", s(path)), ("{folder}", s(path.parent().unwrap_or(&root))), ("{project}", s(&root))];
        self.background(move || {
            let mut last = Ok(String::new());
            let mut title = String::new();
            for c in steps {
                let args: Vec<String> = c.args.iter().map(|a| fill(a, &v)).collect();
                title = format!("After saving, {}", c.run);
                last = output(&c.run, &args, &root, "", Duration::from_secs(60));
                if last.is_err() {
                    break;
                }
            }
            Msg::Plugin(Answer { title, doc: None, range: 0..0, output: Output::None, result: last })
        });
    }

    /// Tab after a snippet's name. False if there is none.
    pub fn snippet(&mut self) -> bool {
        let plugins = std::mem::take(&mut self.plugins);
        let done = self.doc().is_some_and(|d| {
            let r = d.word_at(d.cursor).start..d.cursor;
            if r.is_empty() || !d.selection().is_empty() || d.readonly.is_some() {
                return false;
            }
            let word = d.rope.slice(r.clone()).to_string();
            let found = plugins.iter().flat_map(|p| &p.snippets).find(|s| s.key == word && fits(&s.files, d.path.as_deref()));
            found.map(|s| expand(d, r, &s.text)).is_some()
        });
        self.plugins = plugins;
        if done {
            self.last_edit = Instant::now();
            self.intel.popup = None;
        }
        done
    }
}

/// In one pass, so a file's own text is never taken for a placeholder.
fn fill(arg: &str, v: &[(&str, String)]) -> String {
    let (mut out, mut rest) = (String::new(), arg);
    while let Some((i, k, to)) = v.iter().filter_map(|(k, to)| rest.find(k).map(|i| (i, *k, to))).min_by_key(|m| m.0) {
        out += &rest[..i];
        out += to;
        rest = &rest[i + k.len()..];
    }
    out + rest
}

/// Makes a plugin's folder. Never touches one that exists.
pub fn make(id: &str, text: &str) -> Result<PathBuf, String> {
    let d = dir().join(id);
    if d.exists() {
        return Err(format!("There is a plugin called {id} already"));
    }
    fs::create_dir_all(&d).and_then(|_| fs::write(d.join("plugin.json"), text)).map_err(|e| e.to_string())?;
    Ok(d.join("plugin.json"))
}

/// What a new plugin starts with.
pub const NEW: &str = r#"{
  "name": "My plugin",
  "about": "What it does",
  "commands": [
    { "name": "Version of git", "run": "git", "args": ["--version"], "output": "message" }
  ],
  "on_save": [],
  "snippets": [
    { "key": "todo", "text": "TODO: $0" }
  ],
  "languages": []
}
"#;

/// Ready-made ones to add with a click: (folder, name, what it does, file).
pub const EXAMPLES: [(&str, &str, &str, &str); 2] = [
    (
        "snippets",
        "Snippets for C#, Razor and Unreal",
        "Type a short name such as prop, cw, upro or ufun and press Tab",
        r#"{
  "name": "Snippets for C#, Razor and Unreal",
  "about": "Type a short name and press Tab",
  "snippets": [
    { "files": ["cs", "razor"], "key": "prop", "text": "public $0 { get; set; }" },
    { "files": ["cs", "razor"], "key": "cw", "text": "Console.WriteLine($0);" },
    { "files": ["cs", "razor"], "key": "foreach", "text": "foreach (var item in $0)\n{\n}" },
    { "files": ["cs", "razor"], "key": "tryc", "text": "try\n{\n\t$0\n}\ncatch (Exception e)\n{\n}" },
    { "files": ["cs", "razor"], "key": "task", "text": "public async Task $0()\n{\n}" },
    { "files": ["razor"], "key": "param", "text": "[Parameter] public $0 { get; set; }" },
    { "files": ["razor"], "key": "inj", "text": "@inject $0" },
    { "files": ["h"], "key": "upro", "text": "UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = \"$0\")\n" },
    { "files": ["h"], "key": "ufun", "text": "UFUNCTION(BlueprintCallable, Category = \"$0\")\n" },
    { "files": ["cpp", "h"], "key": "ulog", "text": "UE_LOG(LogTemp, Log, TEXT(\"$0\"));" },
    { "files": ["cpp", "h"], "key": "fori", "text": "for (int32 i = 0; i < $0; ++i)\n{\n}" }
  ]
}
"#,
    ),
    (
        "git-extras",
        "Git extras",
        "Who wrote each line, and the history of the open file",
        r#"{
  "name": "Git extras",
  "about": "Who wrote each line, and the history of the open file",
  "commands": [
    { "name": "Who wrote this file", "run": "git", "args": ["blame", "--date=short", "--", "{file}"], "output": "tab" },
    { "name": "History of this file", "run": "git", "args": ["log", "--follow", "--date=short", "--pretty=%h  %ad  %an  %s", "--", "{file}"], "output": "tab" }
  ]
}
"#,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_are_read_and_checked() {
        for (id, name, _, text) in EXAMPLES {
            let p = Plugin::read(id, &Json::parse(text).expect(id));
            assert!(p.problem.is_empty() && p.name == name, "{}", p.problem);
        }
        let p = Plugin::read("x", &Json::parse(NEW).unwrap());
        assert_eq!(p.summary(), "1 command · 1 snippet · runs git");
        let bad = |t: &str| !Plugin::read("x", &Json::parse(t).unwrap()).problem.is_empty();
        assert!(bad(r#"{"commands": [{"name": "a"}]}"#) && bad(r#"{"commands": [{"name": "a", "run": "b", "output": "replace"}]}"#) && bad(r#"{"languages": [{"files": ["x"], "like": "klingon"}]}"#));
        let p = Plugin::read("x", &Json::parse(r#"{"on_save": [{"run": "a", "files": ["*.cs"]}, {"run": "b"}]}"#).unwrap());
        assert_eq!(p.summary(), "2 steps after saving · runs a, b");
        assert!(fits(&p.on_save[0].files, Some(Path::new("a/B.CS"))) && !fits(&p.on_save[0].files, None));
    }

    #[test]
    fn placeholders_are_filled_once() {
        let v = [("{file}", "a {line}".to_owned()), ("{line}", "7".to_owned())];
        assert_eq!(fill("{file}:{line} {other}", &v), "a {line}:7 {other}");
    }

    #[test]
    fn snippets_follow_the_file() {
        let mut d = Doc::scratch(1, "t", "a {\n    b;\n    tryc\n}\n", Lang::CSharp);
        let r = d.find("tryc", 0, true).unwrap();
        expand(&mut d, r, "try\n{\n\t$0\n}");
        assert_eq!(d.rope.to_string(), "a {\n    b;\n    try\n    {\n        \n    }\n}\n");
        d.insert("x");
        assert_eq!(d.line_text(4), "        x");
    }

    #[test]
    fn programs_answer_fail_and_end() {
        let here = std::env::temp_dir();
        let run = |a: &[&str], input: &str, s: u64| output(a[0], &a[1..].iter().map(|s| s.to_string()).collect::<Vec<_>>(), &here, input, Duration::from_secs(s));
        if cfg!(windows) {
            assert_eq!(run(&["sort.exe"], "second line\nfirst line\n", 20).unwrap(), "first line\nsecond line\n");
            assert!(run(&["cmd.exe", "/c", "echo no>&2 & exit 1"], "", 20).unwrap_err().starts_with("no"));
            assert!(run(&["ping.exe", "-n", "20", "127.0.0.1"], "", 1).unwrap_err().contains("stopped"));
        }
        assert!(run(&["there-is-no-such-program"], "", 5).is_err());
    }
}
