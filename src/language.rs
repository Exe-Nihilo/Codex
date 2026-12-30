//! What a plugin can say about a language: its files, its language server, and
//! how its projects are found, built and run. The rest of Grimoire asks here
//! and knows none of these languages by name.

use crate::{
    cargo,
    json::Json,
    plugins::{self, Plugin, fill, list, text},
    project::Task,
    syntax::Lang,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, RwLock},
};

/// Files with one ending.
#[derive(Clone, Debug, PartialEq)]
pub struct Language {
    /// In small letters, without the dot.
    pub ending: String,
    /// Whose colours it has.
    pub like: Lang,
    /// What language servers call it.
    pub id: String,
    /// One or two letters, and their colour in the theme.
    pub icon: Option<(String, usize)>,
    /// Becomes native code, so breakpoints work.
    pub debug: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub run: String,
    pub args: Vec<String>,
    pub options: Json,
    /// The command that installs it.
    pub get: String,
    pub reader: Option<Helper>,
}

/// Built-in code that tells a server about projects no plugin knows yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Helper {
    /// How Unreal compiles each file.
    Unreal,
    /// Which solution is open. Without one, it doesn't start.
    DotNet,
}

/// Something a project can start.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub package: String,
    pub name: String,
    pub example: bool,
}

/// Built-in code for what a plugin's file can't say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reader {
    Cargo,
}

impl Reader {
    /// The program whose command lines it understands.
    pub fn program(self) -> &'static str {
        match self {
            Self::Cargo => "cargo",
        }
    }
    /// The project files of the other parts of a project.
    pub fn members(self, root: &Path) -> Vec<PathBuf> {
        match self {
            Self::Cargo => cargo::members(root),
        }
    }
    pub fn programs(self, root: &Path) -> Vec<Program> {
        match self {
            Self::Cargo => cargo::programs(root),
        }
    }
    /// For the arguments of a run: those that only build, the program that
    /// comes out, and its own arguments.
    pub fn built(self, args: &[String], root: &Path) -> Option<(Vec<String>, PathBuf, Vec<String>)> {
        match self {
            Self::Cargo => cargo::built(args, root),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    name: String,
    run: String,
    args: Vec<String>,
    /// Once for each program, or for each example (true).
    each: Option<bool>,
    run_menu: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    /// `Cargo.toml` or `*.ending`.
    found_by: Vec<String>,
    pub reader: Option<Reader>,
    /// Folders to show that are left out elsewhere.
    show: Vec<PathBuf>,
    steps: Vec<Step>,
}

impl Language {
    /// The languages of a plugin, or what is wrong with them.
    pub fn read(j: &Json) -> Result<Vec<Self>, String> {
        const COLOURS: [&str; 7] = ["", "red", "green", "yellow", "blue", "magenta", "cyan"];
        let mut v = vec![];
        for l in j.get("languages").arr() {
            let (like, icon, colour) = (text(l, "like"), text(l, "icon"), text(l, "colour"));
            let lang = Lang::by_name(&like).ok_or_else(|| format!("There are no colours called \"{like}\""))?;
            let colour = COLOURS.iter().position(|c| *c == colour).ok_or_else(|| format!("An icon can't be \"{colour}\""))?;
            let id = Some(text(l, "id")).filter(|i| !i.is_empty()).unwrap_or(like);
            v.extend(plugins::endings(l).into_iter().map(|e| Self {
                ending: e.to_lowercase(),
                like: lang,
                id: id.clone(),
                icon: (!icon.is_empty()).then(|| (icon.chars().take(2).collect(), if colour == 0 { 6 } else { colour })),
                debug: l.get("debug").bool().unwrap_or(false),
            }));
        }
        Ok(v)
    }
}

impl Server {
    pub fn read(j: &Json) -> Result<Option<Self>, String> {
        let j = j.get("server");
        if j.is_null() {
            return Ok(None);
        }
        let run = text(j, "run");
        if run.is_empty() {
            return Err("A server needs a program to \"run\"".into());
        }
        let name = Some(text(j, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| run.clone());
        let reader = match text(j, "reader").as_str() {
            "" => None,
            "unreal" => Some(Helper::Unreal),
            "dotnet" => Some(Helper::DotNet),
            other => return Err(format!("A server has no reader called \"{other}\"")),
        };
        Ok(Some(Self { name, run, args: list(j, "args"), options: j.get("options").clone(), get: text(j, "get"), reader }))
    }
}

impl Project {
    pub fn read(j: &Json, plugin: &str) -> Result<Option<Self>, String> {
        let j = j.get("project");
        if j.is_null() {
            return Ok(None);
        }
        let found_by = list(j, "found_by");
        if found_by.is_empty() {
            return Err("A project needs \"found_by\", the file that shows what it is".into());
        }
        let reader = match text(j, "reader").as_str() {
            "" => None,
            "cargo" => Some(Reader::Cargo),
            other => return Err(format!("There is no reader called \"{other}\"")),
        };
        let mut steps = vec![];
        for s in j.get("tasks").arr() {
            let each = match text(s, "each").as_str() {
                "" => None,
                "program" => Some(false),
                "example" => Some(true),
                other => return Err(format!("A task can't be for each \"{other}\"")),
            };
            let s = Step { name: text(s, "name"), run: text(s, "run"), args: list(s, "args"), each, run_menu: s.get("run_menu").bool().unwrap_or(false) };
            if s.name.is_empty() || s.run.is_empty() {
                return Err("A task needs a \"name\" and a program to \"run\"".into());
            }
            steps.push(s);
        }
        let name = Some(text(j, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| plugin.into());
        Ok(Some(Self { name, found_by, reader, show: list(j, "show").into_iter().map(PathBuf::from).collect(), steps }))
    }

    pub fn programs(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().map(|s| s.run.as_str())
    }

    pub fn signs(&self) -> &[String] {
        &self.found_by
    }

    /// The names of its tasks, each once and without placeholders.
    pub fn labels(&self) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for s in &self.steps {
            let name = s.name.split_whitespace().filter(|w| !w.starts_with('{')).collect::<Vec<_>>().join(" ");
            if !v.contains(&name) {
                v.push(name);
            }
        }
        v
    }

    /// The file that makes this folder such a project.
    pub fn find(&self, root: &Path) -> Option<PathBuf> {
        self.found_by.iter().find_map(|f| match f.strip_prefix("*.") {
            Some(e) => crate::project::first(root, &[e]),
            None => Some(root.join(f)).filter(|p| p.is_file()),
        })
    }

    /// Whether a file is the kind that such a project is found by.
    pub fn is_file(&self, file: &Path) -> bool {
        self.found_by.iter().any(|f| match f.strip_prefix("*.") {
            Some(e) => file.extension().is_some_and(|x| x == e),
            None => file.file_name().is_some_and(|n| n == f.as_str()),
        })
    }

    /// What can be done with a project, and whether the run menu offers it.
    pub fn tasks(&self, root: &Path, file: &Path) -> Vec<(Task, bool)> {
        let programs = self.reader.map_or(vec![], |r| r.programs(root));
        // Most projects have one program, so its name says nothing new.
        let alone = programs.iter().filter(|p| !p.example).count() == 1;
        let make = |s: &Step, p: Option<&Program>| {
            let mut v = vec![("{file}", file.display().to_string()), ("{project}", root.display().to_string())];
            v.extend(p.into_iter().flat_map(|p| [("{package}", p.package.clone()), ("{program}", p.name.clone())]));
            let args = s.args.iter().map(|a| fill(a, &v)).collect();
            if p.is_some_and(|p| alone && !p.example) {
                v.retain(|e| e.0 != "{program}");
                v.push(("{program}", String::new()));
            }
            let name = fill(&s.name, &v).split_whitespace().collect::<Vec<_>>().join(" ");
            (Task { name, program: s.run.clone().into(), args, ..Task::default() }, s.run_menu)
        };
        // Those for each program stay together: run and run optimised, then
        // the next program.
        let mut v = vec![];
        for part in self.steps.chunk_by(|a, b| a.each.is_some() && b.each.is_some()) {
            if part[0].each.is_none() {
                v.push(make(&part[0], None));
                continue;
            }
            for p in &programs {
                v.extend(part.iter().filter(|s| s.each == Some(p.example)).map(|s| make(s, Some(p))));
            }
        }
        v
    }

    /// Whether `dir` holds a folder of this name that is worth showing.
    fn shows(&self, dir: &Path, name: &str) -> bool {
        self.show.iter().any(|s| {
            let Some(parent) = s.parent().filter(|_| s.file_name().is_some_and(|n| n == name)) else { return false };
            dir.ends_with(parent) && dir.ancestors().nth(parent.components().count()).is_some_and(|root| self.find(root).is_some())
        })
    }
}

/// Plugins that are on. Those that come with Grimoire are, until the settings
/// say something else.
static ON: LazyLock<RwLock<Arc<Vec<Arc<Plugin>>>>> = LazyLock::new(|| RwLock::new(Arc::new(plugins::built_in(&Default::default()).into_iter().map(Arc::new).collect())));

pub fn set(v: Vec<Arc<Plugin>>) {
    *ON.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(v);
}

pub fn on() -> Arc<Vec<Arc<Plugin>>> {
    ON.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What plugins know about a file with this ending.
pub fn of(ending: &str) -> Option<(Arc<Plugin>, Language)> {
    on().iter().find_map(|p| p.languages.iter().find(|l| l.ending.eq_ignore_ascii_case(ending)).map(|l| (p.clone(), l.clone())))
}

pub fn of_file(path: &Path) -> Option<(Arc<Plugin>, Language)> {
    of(&path.extension()?.to_string_lossy())
}

/// The plugin whose projects have such a file.
pub fn project_file(file: &Path) -> Option<Arc<Plugin>> {
    on().iter().find(|p| p.project.as_ref().is_some_and(|j| j.is_file(file))).cloned()
}

/// The plugin that this folder is a project of, and the file that says so.
pub fn project(root: &Path) -> Option<(Arc<Plugin>, PathBuf)> {
    on().iter().find_map(|p| Some((p.clone(), p.project.as_ref()?.find(root)?)))
}

/// Whether a folder is shown although its name is one of those left out.
pub fn shown(dir: &Path, name: &str) -> bool {
    on().iter().any(|p| p.project.as_ref().is_some_and(|j| j.shows(dir, name)))
}

/// "C++ and Rust": what the debugger understands with these plugins.
pub fn debugged() -> String {
    let on = on();
    let mut v: Vec<&str> = on.iter().filter(|p| p.languages.iter().any(|l| l.debug)).map(|p| p.name.as_str()).collect();
    let last = v.pop().unwrap_or("no language that is switched on");
    if v.is_empty() { last.into() } else { format!("{} and {last}", v.join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Plugin {
        Plugin::read("x", &Json::parse(t).unwrap())
    }

    #[test]
    fn a_language_needs_no_code() {
        let dir = std::env::temp_dir().join(format!("grimoire-language-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = read(r#"{"name": "Go", "languages": [{"files": [".GO"], "like": "cpp", "id": "go", "icon": "Go", "colour": "cyan"}],
            "server": {"run": "gopls"}, "project": {"found_by": ["go.mod", "*.gox"], "tasks": [{"name": "Test  all", "run": "go", "args": ["test", "{project}", "{file}"], "run_menu": true}]}}"#);
        assert_eq!((p.problem.as_str(), p.summary().as_str()), ("", "1 file type · 1 task · runs go, gopls"));
        let l = &p.languages[0];
        assert_eq!((l.ending.as_str(), l.id.as_str(), l.icon.clone(), l.debug), ("go", "go", Some(("Go".into(), 6)), false));
        assert_eq!(p.server.as_ref().unwrap().name, "gopls");
        let j = p.project.as_ref().unwrap();
        assert_eq!((j.name.as_str(), j.find(&dir)), ("Go", None));
        std::fs::write(dir.join("a.gox"), "").unwrap();
        assert_eq!(j.find(&dir), Some(dir.join("a.gox")));
        std::fs::write(dir.join("go.mod"), "").unwrap();
        let file = j.find(&dir).unwrap();
        assert_eq!(file, dir.join("go.mod"));
        let tasks = j.tasks(&dir, &file);
        assert_eq!((tasks.len(), tasks[0].0.name.as_str(), tasks[0].1), (1, "Test all", true));
        assert_eq!(tasks[0].0.args, ["test".to_owned(), dir.display().to_string(), file.display().to_string()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mistakes_are_named() {
        for (t, want) in [
            (r#"{"server": {}}"#, "server"),
            (r#"{"project": {}}"#, "found_by"),
            (r#"{"project": {"found_by": ["a"], "reader": "b"}}"#, "reader"),
            (r#"{"project": {"found_by": ["a"], "tasks": [{"name": "b"}]}}"#, "task"),
            (r#"{"project": {"found_by": ["a"], "tasks": [{"name": "b", "run": "c", "each": "d"}]}}"#, "each"),
            (r#"{"languages": [{"files": ["a"], "like": "cpp", "colour": "beige"}]}"#, "beige"),
        ] {
            assert!(read(t).problem.contains(want), "{t}: {}", read(t).problem);
        }
    }
}
