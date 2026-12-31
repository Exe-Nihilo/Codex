//! Plugins: a folder with a `plugin.json` in `~/.config/codex/plugins`. One
//! can add commands that run a program, programs to run after saving, snippets,
//! and languages with their server and their projects. It holds no code of its
//! own, and does nothing until it is switched on in the settings. A few come
//! with Codex, written the same way. Those are on until switched off.

use crate::{
    app::{App, Msg},
    config,
    doc::Doc,
    json::Json,
    language::{self, Language, Project, Server},
    project::{Task, command},
    templates::{Classes, Template},
    vcs::Source,
    syntax::{Lang, Palette},
};
use std::{
    fs,
    io::{Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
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

/// How a setting is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Switch,
    Text,
    File,
    /// (value, name)
    Choice(Vec<(String, String)>),
}

/// Something that a plugin lets people choose. `{set.key}` in its file stands
/// for the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub key: String,
    pub name: String,
    pub about: String,
    pub ask: Ask,
    /// A switch says "true" or "false".
    pub usual: String,
}

impl Setting {
    fn read(j: &Json) -> Result<Vec<Self>, String> {
        let mut v = vec![];
        for s in j.get("settings").arr() {
            let (key, name) = (text(s, "key"), text(s, "name"));
            if key.is_empty() || name.is_empty() || key.contains(['.', '{', '}', ' ']) {
                return Err("A setting needs a \"name\", and a \"key\" of one word".into());
            }
            let ask = match text(s, "type").as_str() {
                "switch" => Ask::Switch,
                "text" => Ask::Text,
                "file" => Ask::File,
                "choice" => Ask::Choice(s.get("choices").arr().iter().map(|c| c.str().map_or_else(|| (text(c, "value"), text(c, "name")), |c| (c.to_owned(), c.to_owned()))).collect()),
                other => return Err(format!("A setting can't be a \"{other}\", only a switch, text, file or choice")),
            };
            let given = s.get("default");
            let usual = match &ask {
                Ask::Switch => given.bool().unwrap_or(false).to_string(),
                Ask::Choice(all) => {
                    let first = all.first().ok_or_else(|| format!("\"{name}\" has no \"choices\""))?;
                    given.str().unwrap_or(&first.0).to_owned()
                }
                _ => given.str().unwrap_or("").to_owned(),
            };
            v.push(Self { key, name, about: text(s, "about"), ask, usual });
        }
        Ok(v)
    }
}

/// Puts the answers where a plugin's file asks for them. A switch on its own
/// stays a switch in the options of a server. Arguments that end up empty go.
fn answer(j: &mut Json, v: &[(&str, String)], switches: bool) {
    match j {
        Json::Str(s) => match v.iter().find(|a| a.0 == s) {
            Some((_, a)) if switches && (a == "true" || a == "false") => *j = (a == "true").into(),
            _ => *s = fill(s, v),
        },
        Json::Arr(all) => {
            all.retain(|x| !v.iter().any(|a| a.1.is_empty() && x.str() == Some(a.0)));
            all.iter_mut().for_each(|x| answer(x, v, switches));
        }
        Json::Obj(all) => all.iter_mut().filter(|x| x.0 != "settings").for_each(|x| answer(&mut x.1, v, switches || x.0 == "options")),
        _ => {}
    }
}

/// A setting that is asked for but not there.
fn unanswered(j: &Json) -> Option<String> {
    match j {
        Json::Str(s) => s.split_once("{set.").map(|s| s.1.split('}').next().unwrap_or("").to_owned()),
        Json::Arr(all) => all.iter().find_map(unanswered),
        Json::Obj(all) => all.iter().filter(|x| x.0 != "settings").find_map(|x| unanswered(&x.1)),
        _ => None,
    }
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
    pub languages: Vec<Language>,
    /// Whose colours its languages have, unless the settings say another.
    pub palette: Palette,
    /// Builds on languages that other plugins bring.
    pub framework: bool,
    pub settings: Vec<Setting>,
    pub server: Option<Server>,
    pub project: Option<Project>,
    pub source: Option<Source>,
    pub templates: Vec<Template>,
    /// What new files can build on.
    pub classes: Option<Classes>,
    /// Comes with Codex.
    pub built_in: bool,
    /// Why it can't be used.
    pub problem: String,
}

/// The tag of a plugin that brings one.
pub const LANGUAGE: &str = "Language";
pub const FRAMEWORK: &str = "Framework";
pub const SOURCE: &str = "Source control";

/// One that comes with Codex: its id, its file and its picture.
type BuiltIn = (&'static str, &'static str, &'static [u8]);

macro_rules! built_in {
    ($($id:literal),*) => { [$(($id, include_str!(concat!("../plugins/", $id, "/plugin.json")), include_bytes!(concat!("../plugins/", $id, "/logo.png")))),*] };
}

/// Those that come with Codex: (id, file).
/// A folder may fit more than one. Unreal makes solutions too, so it goes first.
/// So does Diversion, since an old .git is often left behind.
pub const BUILT_IN: [BuiltIn; 7] = built_in!["unreal", "dotnet", "diversion", "git", "cpp", "csharp", "rust"];

pub fn built_in(answers: &Answers) -> Vec<Plugin> {
    BUILT_IN.iter().map(|(id, text, _)| Plugin { built_in: true, ..Plugin::parse(id, text, answers) }).collect()
}

/// What people chose, as "plugin.key".
pub type Answers = std::collections::BTreeMap<String, String>;

pub fn dir() -> PathBuf {
    config::dir().join("plugins")
}

pub fn text(j: &Json, k: &str) -> String {
    j.get(k).str().unwrap_or("").trim().to_owned()
}
pub fn list(j: &Json, k: &str) -> Vec<String> {
    j.get(k).arr().iter().filter_map(|v| v.str()).map(str::to_owned).collect()
}
/// The endings something is for, without `*.`.
pub fn endings(j: &Json) -> Vec<String> {
    list(j, "files").iter().map(|f| f.trim_start_matches(['*', '.']).to_owned()).collect()
}

pub fn fits(files: &[String], path: Option<&Path>) -> bool {
    files.is_empty() || path.and_then(|p| p.extension()).is_some_and(|e| files.iter().any(|f| e.eq_ignore_ascii_case(f)))
}

impl Plugin {
    fn parse(id: &str, text: &str, answers: &Answers) -> Self {
        match Json::parse(text.trim_start_matches('\u{feff}')) {
            Some(mut j) => {
                let settings = Setting::read(&j);
                let keys: Vec<_> = settings.iter().flatten().map(|s| (format!("{{set.{}}}", s.key), answers.get(&format!("{id}.{}", s.key)).filter(|a| s.ask != Ask::File || !a.trim().is_empty()).unwrap_or(&s.usual).clone())).collect();
                answer(&mut j, &keys.iter().map(|k| (k.0.as_str(), k.1.clone())).collect::<Vec<_>>(), false);
                let mut p = Self::read(id, &j);
                match settings {
                    Ok(s) => p.settings = s,
                    Err(e) => p.problem = e,
                }
                p
            }
            None => Self { id: id.into(), name: id.into(), problem: "plugin.json is not valid JSON".into(), ..Self::default() },
        }
    }

    pub fn read(id: &str, j: &Json) -> Self {
        let mut p = Self { id: id.into(), name: text(j, "name"), about: text(j, "about"), framework: text(j, "kind") == "framework", ..Self::default() };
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
        let more = (|| -> Result<(), String> {
            if let Some(s) = unanswered(j) {
                return Err(format!("It asks for a setting called \"{s}\", but has none"));
            }
            p.languages = Language::read(j)?;
            let colours = text(j, "code_colours");
            if !colours.is_empty() {
                p.palette = Palette::by_name(&colours).ok_or_else(|| format!("There are no code colours called \"{colours}\""))?;
            }
            p.server = Server::read(j)?;
            p.project = Project::read(j, &p.name)?;
            p.source = Source::read(j)?;
            p.templates = Template::read(j)?;
            p.classes = Classes::read(j)?;
            Ok(())
        })();
        if let Err(e) = more {
            problem = e;
        }
        p.problem = problem;
        p
    }

    /// What it adds, and which programs it may start.
    pub fn summary(&self) -> String {
        let n = |n: usize, what: &str| (n > 0).then(|| format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
        let saving = n(self.on_save.len(), "step").map(|s| s + " after saving");
        let mut v: Vec<String> = [n(self.commands.len(), "command"), saving, n(self.snippets.len(), "snippet"), n(self.templates.len(), "template"), n(self.languages.len(), "file type"), n(self.project.as_ref().map_or(0, |p| p.count()), "task")].into_iter().flatten().collect();
        let programs = self.programs();
        if !programs.is_empty() {
            v.push(format!("runs {}", programs.join(", ")));
        }
        v.join(" · ")
    }

    /// Every program it may start.
    pub fn programs(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.commands.iter().chain(&self.on_save).map(|c| c.run.as_str()).chain(self.server.iter().map(|s| s.run.as_str())).chain(self.source.iter().map(|s| s.run.as_str())).chain(self.project.iter().flat_map(|p| p.programs())).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Brings a whole language, not just colours for some files.
    pub fn is_language(&self) -> bool {
        !self.framework && !self.languages.is_empty() && (self.server.is_some() || self.project.is_some())
    }

    /// All that a search looks through, in small letters.
    pub fn words(&self) -> String {
        let endings: Vec<_> = self.languages.iter().map(|l| format!(".{}", l.ending)).collect();
        format!("{} {} {} {} {}", self.name, self.about, self.brings().join(" "), self.summary(), endings.join(" ")).to_lowercase()
    }

    /// A copy of what Codex once offered to add, and now does by itself.
    fn outdated(&self, own: &[Plugin]) -> bool {
        ["snippets", "git-extras"].contains(&self.id.as_str())
            && self.problem.is_empty()
            && self.on_save.is_empty()
            && self.languages.is_empty()
            && self.server.is_none()
            && self.project.is_none()
            && self.snippets.iter().all(|s| own.iter().flat_map(|p| &p.snippets).any(|o| (&o.key, &o.text) == (&s.key, &s.text)))
            && self.commands.iter().all(|c| own.iter().flat_map(|p| &p.commands).any(|o| (&o.name, &o.args) == (&c.name, &c.args)))
    }

    /// Whether its snippets belong in this file. Those of Unreal don't in
    /// other C++.
    pub fn snippets_for<'a>(&'a self, path: Option<&'a Path>, project: &crate::project::Kind) -> impl Iterator<Item = &'a Snippet> + use<'a> {
        let here = !self.framework || matches!(project, crate::project::Kind::Plugin { plugin, .. } if plugin.id == self.id);
        self.snippets.iter().filter(move |s| here && fits(&s.files, path))
    }

    /// Its picture, as a PNG file.
    pub fn logo(&self) -> Option<Vec<u8>> {
        if self.built_in {
            return BUILT_IN.iter().find(|b| b.0 == self.id).map(|b| b.2.to_vec());
        }
        let file = dir().join(&self.id).join("logo.png");
        // Anything larger isn't meant for a small square.
        fs::metadata(&file).ok().filter(|m| m.len() < 1 << 20).and_then(|_| fs::read(file).ok())
    }

    /// What it is, in a word or two each. A language says it all.
    pub fn brings(&self) -> Vec<&'static str> {
        if self.is_language() {
            return vec![LANGUAGE];
        }
        if self.framework {
            return vec![FRAMEWORK];
        }
        if self.source.is_some() {
            return vec![SOURCE];
        }
        let all = [
            (self.server.is_some(), "Code help"),
            (self.project.is_some(), "Build and run"),
            (!self.commands.is_empty(), "Commands"),
            (!self.on_save.is_empty(), "After saving"),
            (!self.snippets.is_empty(), "Snippets"),
            (!self.templates.is_empty(), "Templates"),
            (!self.languages.is_empty(), "Colours"),
        ];
        all.into_iter().filter(|a| a.0).map(|a| a.1).collect()
    }
}

/// Every plugin, also those that are off. Those of Codex come first.
pub fn all(answers: &Answers) -> Vec<Plugin> {
    let mut v: Vec<Plugin> = fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let text = fs::read_to_string(e.path().join("plugin.json")).ok()?;
            let mut p = Plugin::parse(&id, &text, answers);
            // Otherwise it would be on without anyone having said so.
            if taken(&id) {
                p.problem = format!("Codex has a plugin called {id}. Give this folder another name");
            }
            Some(p)
        })
        .collect();
    let own = built_in(answers);
    v.retain(|p| !p.outdated(&own));
    v.sort_by_key(|p| p.name.to_lowercase());
    v.splice(0..0, own);
    v
}

pub fn taken(id: &str) -> bool {
    BUILT_IN.iter().any(|b| b.0.eq_ignore_ascii_case(id))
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
pub fn expand(d: &mut Doc, r: Range<usize>, text: &str) {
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
        let mut new = all(&self.cfg.plugin_settings);
        new.retain(|p| p.problem.is_empty() && self.cfg.plugin_on(&p.id, p.built_in));
        if new.iter().eq(self.plugins.iter().map(|p| &**p)) {
            return;
        }
        // Another build configuration is no reason to read all code again.
        let known = |v: &mut dyn Iterator<Item = &Plugin>| v.map(|p| (p.id.clone(), p.server.clone(), p.languages.clone(), p.project.as_ref().map(|j| (j.reader, j.signs().to_vec(), j.show().to_vec())))).collect::<Vec<_>>();
        let changed = known(&mut new.iter()) != known(&mut self.plugins.iter().map(|p| &**p));
        self.plugins = new.into_iter().map(Arc::new).collect();
        language::set(self.plugins.clone());
        // What is open may be something else now.
        for d in &mut self.docs {
            d.look_again();
        }
        if let Some(root) = self.root.clone() {
            self.project = crate::project::detect(&root);
            self.solution = crate::solution::Solution::read(&self.project, &root);
            self.find_runs();
            self.find_source();
            if changed {
                self.listing.clear();
                self.reindex();
                self.restart_intel();
            }
        }
    }

    /// Commands of plugins that fit the open file: (name, keys, plugin, number).
    pub fn plugin_commands(&self) -> Vec<(String, String, String, usize)> {
        let path = self.docs.iter().find(|d| Some(d.id) == self.active).and_then(|d| d.path.as_deref());
        // Those for Git make no sense while Diversion is used.
        let fit = self.plugins.iter().filter(|p| p.source.as_ref().is_none_or(|s| Some(s.kind) == self.changes.vcs));
        fit.flat_map(|p| p.commands.iter().enumerate().filter(|c| fits(&c.1.files, path)).map(|(n, c)| (format!("{}: {}", p.name, c.name), c.keys.clone(), p.id.clone(), n))).collect()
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
        let project = std::mem::take(&mut self.project);
        let done = self.doc().is_some_and(|d| {
            let r = d.word_at(d.cursor).start..d.cursor;
            if r.is_empty() || !d.selection().is_empty() || d.readonly.is_some() {
                return false;
            }
            let word = d.rope.slice(r.clone()).to_string();
            let path = d.path.clone();
            let found = plugins.iter().flat_map(|p| p.snippets_for(path.as_deref(), &project)).find(|s| s.key == word);
            found.map(|s| expand(d, r, &s.text)).is_some()
        });
        self.plugins = plugins;
        self.project = project;
        if done {
            self.last_edit = Instant::now();
            self.intel.popup = None;
        }
        done
    }
}

/// In one pass, so a file's own text is never taken for a placeholder.
pub fn fill(arg: &str, v: &[(&str, String)]) -> String {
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
    if d.exists() || taken(id) {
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_are_read_and_checked() {
        let usual = Answers::new();
        let rust = built_in(&usual).pop().unwrap();
        assert_eq!(built_in(&usual).iter().map(|p| p.brings()[0]).collect::<Vec<_>>(), [FRAMEWORK, FRAMEWORK, SOURCE, SOURCE, LANGUAGE, LANGUAGE, LANGUAGE]);
        for p in built_in(&usual) {
            let logo = eframe::icon_data::from_png_bytes(&p.logo().unwrap()).unwrap();
            assert_eq!((logo.width, logo.height, p.about.is_empty()), (128, 128, false), "{}", p.id);
        }
        // What was once added with a click is built in, unless it was changed.
        let own = built_in(&usual);
        let old = |t: &str| Plugin::read("snippets", &Json::parse(t).unwrap()).outdated(&own);
        assert!(old(r#"{"snippets": [{"key": "cw", "text": "Console.WriteLine($0);"}]}"#));
        assert!(!old(r#"{"snippets": [{"key": "cw", "text": "mine"}]}"#) && !old(r#"{"commands": [{"name": "a", "run": "b"}]}"#));
        assert!([".rs", "cargo", "language"].iter().all(|w| rust.words().contains(w)));
        let tags = |t: &str| Plugin::read("x", &Json::parse(t).unwrap()).brings();
        assert_eq!(tags(r#"{"languages": [{"files": ["x"], "like": "json"}], "snippets": [{"key": "a", "text": "b"}]}"#), ["Snippets", "Colours"]);
        assert_eq!(rust.project.as_ref().unwrap().labels(), ["Build", "Run", "Run optimised", "All tests", "Check", "Clippy"]);
        let p = Plugin::read("x", &Json::parse(NEW).unwrap());
        assert_eq!(p.summary(), "1 command · 1 snippet · runs git");
        for p in built_in(&usual) {
            assert!(p.problem.is_empty() && p.built_in && taken(&p.id), "{}: {}", p.id, p.problem);
        }
        assert_eq!(rust.summary(), "1 file type · 7 tasks · runs cargo, rust-analyzer");
        assert!(taken("RUST") && make("Rust", NEW).is_err());
        let bad = |t: &str| !Plugin::read("x", &Json::parse(t).unwrap()).problem.is_empty();
        assert!(bad(r#"{"commands": [{"name": "a"}]}"#) && bad(r#"{"commands": [{"name": "a", "run": "b", "output": "replace"}]}"#) && bad(r#"{"languages": [{"files": ["x"], "like": "klingon"}]}"#));
        let p = Plugin::read("x", &Json::parse(r#"{"on_save": [{"run": "a", "files": ["*.cs"]}, {"run": "b"}]}"#).unwrap());
        assert_eq!(p.summary(), "2 steps after saving · runs a, b");
        assert!(fits(&p.on_save[0].files, Some(Path::new("a/B.CS"))) && !fits(&p.on_save[0].files, None));
    }

    #[test]
    fn settings_reach_what_asks_for_them() {
        let made = |t: &str, v: &[(&str, &str)]| Plugin::parse("p", t, &v.iter().map(|(k, v)| (format!("p.{k}"), v.to_string())).collect());
        let t = r#"{"settings": [
            {"key": "fast", "type": "switch", "name": "Fast", "default": true},
            {"key": "more", "type": "text", "name": "More"},
            {"key": "how", "type": "choice", "name": "How", "choices": ["a", {"value": "b", "name": "Bee"}]}],
            "server": {"run": "s", "args": ["--fast={set.fast}", "{set.more}", "-x"], "options": {"on": "{set.fast}", "how": "{set.how}"}},
            "commands": [{"name": "c", "run": "r", "args": ["{set.how}", "{file}"]}]}"#;
        let p = made(t, &[]);
        assert_eq!((p.problem.as_str(), p.settings.len()), ("", 3));
        let s = p.server.unwrap();
        assert_eq!((s.args, s.options.get("on").bool(), s.options.get("how").str()), (vec!["--fast=true".into(), "-x".into()], Some(true), Some("a")));
        assert_eq!(p.commands[0].args, ["a", "{file}"]);
        let s = made(t, &[("fast", "false"), ("more", "-v"), ("how", "b"), ("gone", "x")]).server.unwrap();
        assert_eq!((s.args, s.options.get("on").bool(), s.options.get("how").str()), (vec!["--fast=false".into(), "-v".into(), "-x".into()], Some(false), Some("b")));
        for bad in [r#"{"settings": [{"key": "a", "name": "A", "type": "dial"}]}"#, r#"{"settings": [{"key": "a b", "name": "A", "type": "text"}]}"#, r#"{"settings": [{"key": "a", "name": "A", "type": "choice"}]}"#, r#"{"server": {"run": "{set.x}"}}"#] {
            assert!(!made(bad, &[]).problem.is_empty(), "{bad}");
        }
        // Those of the languages keep saying what they always said.
        let all = built_in(&Answers::new());
        assert_eq!(all[4].server.as_ref().unwrap().args, ["--background-index=true", "--header-insertion=never", "--fallback-style=Microsoft", "-j=4", "--limit-results=100"]);
        assert_eq!(all[6].server.as_ref().unwrap().options.get("check").get("command").str(), Some("check"));
        let clippy = built_in(&[("rust.check".to_owned(), "clippy".to_owned())].into());
        let git = |v: &str| built_in(&[("git.program".to_owned(), v.to_owned())].into()).remove(3).source.unwrap().run;
        assert_eq!((git("C:/g/git.exe").as_str(), git(" ").as_str()), ("C:/g/git.exe", "git"));
        assert_eq!(clippy[6].server.as_ref().unwrap().options.get("check").get("command").str(), Some("clippy"));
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
