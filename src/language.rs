//! What a plugin can say about a language: its files, its language server, and
//! how its projects are found, built and run. The rest of Codex asks here
//! and knows none of these languages by name.

use crate::{
    cargo, dotnet,
    json::Json,
    plugins::{self, Plugin, endings, fill, fits, list, text},
    project::{Facts, Task},
    run::Config,
    solution::Solution,
    syntax::Lang,
    unreal,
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
    /// What regions that can be collapsed begin and end with.
    pub regions: Option<crate::fold::Marks>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub run: String,
    pub args: Vec<String>,
    pub options: Json,
    /// The command that installs it.
    pub get: String,
    /// Tells it more about such a project.
    pub reader: Option<Reader>,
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
    DotNet,
    Unreal,
}

impl Reader {
    fn read(j: &Json) -> Result<Option<Self>, String> {
        match text(j, "reader").as_str() {
            "" => Ok(None),
            "cargo" => Ok(Some(Self::Cargo)),
            "dotnet" => Ok(Some(Self::DotNet)),
            "unreal" => Ok(Some(Self::Unreal)),
            other => Err(format!("There is no reader called \"{other}\", only cargo, dotnet and unreal")),
        }
    }
    /// The program whose command lines it can take apart for the debugger.
    pub fn program(self) -> Option<&'static str> {
        (self == Self::Cargo).then_some("cargo")
    }
    /// For the arguments of a run: those that only build, the program that
    /// comes out, and its own arguments.
    pub fn built(self, args: &[String], root: &Path) -> Option<(Vec<String>, PathBuf, Vec<String>)> {
        if self == Self::Cargo { cargo::built(args, root) } else { None }
    }
    /// The project files of the other parts of a project.
    pub fn members(self, root: &Path) -> Vec<PathBuf> {
        if self == Self::Cargo { cargo::members(root) } else { vec![] }
    }
    pub fn programs(self, root: &Path) -> Vec<Program> {
        match self {
            Self::Cargo => cargo::programs(root),
            Self::DotNet => dotnet::programs(root),
            Self::Unreal => vec![],
        }
    }
    /// Ways to run a project that it says itself.
    pub fn launches(self, solution: &Solution) -> Vec<Config> {
        if self == Self::DotNet { dotnet::launches(solution) } else { vec![] }
    }
    /// More of what a task can stand on. Looked up once, when a project opens.
    pub fn facts(self, file: &Path) -> Facts {
        match self {
            Self::Unreal => unreal::engine_dir(file).map(|e| (ENGINE, e.display().to_string())).into_iter().collect(),
            _ => vec![],
        }
    }
    /// Shown behind the kind of a project.
    pub fn version(self, file: &Path) -> Option<String> {
        if self == Self::Unreal { unreal::version(file) } else { None }
    }
}

/// Where Unreal's engine is. Tasks that need it are left out if it isn't found.
pub const ENGINE: &str = "{engine}";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Each {
    Once,
    Program,
    Example,
    /// In the menu of each project of a solution.
    Project,
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    name: String,
    /// The first of these that is there, or else the last.
    run: Vec<String>,
    args: Vec<String>,
    each: Each,
    /// For `Each::Project`: the endings of the projects it is for.
    files: Vec<String>,
    /// A file that has to be in the project.
    needs: String,
    /// The name of the task that has to succeed first.
    before: String,
    /// Goes on when Codex closes.
    keep: bool,
    /// Whether it is among the tasks, and in the run menu.
    menus: (bool, bool),
    target: String,
    way: String,
}

/// A task of a project, ready to start.
pub struct Offer {
    pub task: Task,
    pub before: Option<Task>,
    /// Whether it is among the tasks, and in the run menu.
    pub tasks: bool,
    pub runs: bool,
    /// How the run menu sorts it, see `run::Config`.
    pub target: String,
    pub way: String,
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
            let regions = match &list(l, "regions")[..] {
                [] if l.get("regions").is_null() => None,
                [a, b] if !a.trim().is_empty() && !b.trim().is_empty() => Some((a.clone(), b.clone())),
                _ => return Err("\"regions\" are two texts: how one begins and how it ends".into()),
            };
            v.extend(plugins::endings(l).into_iter().map(|e| Self {
                ending: e.to_lowercase(),
                like: lang,
                id: id.clone(),
                icon: (!icon.is_empty()).then(|| (icon.chars().take(2).collect(), if colour == 0 { 6 } else { colour })),
                debug: l.get("debug").bool().unwrap_or(false),
                regions: regions.clone(),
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
        Ok(Some(Self { name, run, args: list(j, "args"), options: j.get("options").clone(), get: text(j, "get"), reader: Reader::read(j)? }))
    }
}

impl Step {
    fn asks_for(&self, what: &str) -> bool {
        self.run.iter().chain(&self.args).any(|s| s.contains(what))
    }

    /// The name may leave out what the rest needs.
    fn task(&self, v: &[(&str, String)], named: &[(&str, String)]) -> Task {
        let programs: Vec<PathBuf> = self.run.iter().map(|r| fill(r, v).into()).collect();
        let program = programs.iter().find(|p| programs.len() > 1 && p.is_file()).or(programs.last()).cloned().unwrap_or_default();
        let name = fill(&self.name, named).split_whitespace().collect::<Vec<_>>().join(" ");
        Task { name, program, args: self.args.iter().map(|a| fill(a, v)).collect(), keep: self.keep, ..Task::default() }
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
        let reader = Reader::read(j)?;
        let mut steps: Vec<Step> = vec![];
        for s in j.get("tasks").arr() {
            let each = match text(s, "each").as_str() {
                "" => Each::Once,
                "program" => Each::Program,
                "example" => Each::Example,
                "project" => Each::Project,
                other => return Err(format!("A task can't be for each \"{other}\"")),
            };
            let run = s.get("run").str().map_or_else(|| list(s, "run"), |r| vec![r.trim().to_owned()]);
            let menu = s.get("run_menu");
            let menus = if menu.str() == Some("only") { (false, true) } else { (true, menu.bool().unwrap_or(false)) };
            let s = Step { name: text(s, "name"), run, args: list(s, "args"), each, files: endings(s), needs: text(s, "needs"), before: text(s, "before"), keep: s.get("keep").bool().unwrap_or(false), menus, target: text(s, "target"), way: text(s, "start_as") };
            if s.name.is_empty() || s.run.is_empty() || s.run.iter().any(|r| r.is_empty()) {
                return Err("A task needs a \"name\" and a program to \"run\"".into());
            }
            steps.push(s);
        }
        if let Some(s) = steps.iter().find(|s| !s.before.is_empty() && !steps.iter().any(|b| b.name == s.before && b.each == Each::Once)) {
            return Err(format!("\"{}\" comes after a task called \"{}\", but there is none", s.name, s.before));
        }
        let name = Some(text(j, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| plugin.into());
        Ok(Some(Self { name, found_by, reader, show: list(j, "show").into_iter().map(PathBuf::from).collect(), steps }))
    }

    pub fn programs(&self) -> impl Iterator<Item = &str> {
        // Only the name of one that is looked for somewhere else each time.
        self.steps.iter().filter_map(|s| s.run.last()).map(|r| if r.starts_with('{') { r.rsplit(['/', '\\']).next().unwrap_or(r) } else { r.as_str() })
    }

    pub fn count(&self) -> usize {
        self.steps.len()
    }

    /// Folders to show that are left out elsewhere.
    pub fn show(&self) -> &[PathBuf] {
        &self.show
    }

    /// Whether this file was found by its ending, not by its whole name.
    pub fn by_ending(&self, file: &Path) -> bool {
        !self.found_by.iter().any(|f| file.file_name().is_some_and(|n| n == f.as_str()))
    }

    pub fn signs(&self) -> &[String] {
        &self.found_by
    }

    /// The names of its tasks, each once and without placeholders.
    pub fn labels(&self) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for s in self.steps.iter().filter(|s| s.menus.0) {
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

    /// What can be done with one project of a solution.
    pub fn row_tasks(&self, root: &Path, file: &Path, name: &str) -> Vec<Task> {
        let v = [("{file}", file.display().to_string()), ("{name}", name.to_owned()), ("{project}", root.display().to_string())];
        let fits = self.steps.iter().filter(|s| s.each == Each::Project && fits(&s.files, Some(file)));
        fits.map(|s| s.task(&v, &v)).collect()
    }

    /// What can be done with a project.
    pub fn offers(&self, root: &Path, file: &Path, facts: &Facts) -> Vec<Offer> {
        let programs = self.reader.map_or(vec![], |r| r.programs(root));
        // Most projects have one program, so its name says nothing new.
        let alone = programs.iter().filter(|p| !p.example).count() == 1;
        let make = |s: &Step, p: Option<&Program>| {
            let mut v = vec![("{file}", file.display().to_string()), ("{project}", root.display().to_string())];
            v.extend(facts.iter().cloned());
            v.extend(p.into_iter().flat_map(|p| [("{package}", p.package.clone()), ("{program}", p.name.clone())]));
            let mut named = v.clone();
            if p.is_some_and(|p| alone && !p.example) {
                named.retain(|e| e.0 != "{program}");
                named.push(("{program}", String::new()));
            }
            let before = self.steps.iter().find(|b| !s.before.is_empty() && b.name == s.before).map(|b| b.task(&v, &v));
            Offer { task: s.task(&v, &named), before, tasks: s.menus.0, runs: s.menus.1, target: fill(&s.target, &v), way: s.way.clone() }
        };
        let engine = facts.iter().any(|f| f.0 == ENGINE);
        let steps: Vec<&Step> = self.steps.iter().filter(|s| s.each != Each::Project && (engine || !s.asks_for(ENGINE)) && (s.needs.is_empty() || root.join(&s.needs).is_file())).collect();
        let many = |s: &Step| s.each != Each::Once;
        // Those for each program stay together: run and run optimised, then
        // the next program.
        let mut v = vec![];
        for part in steps.chunk_by(|a, b| many(a) && many(b)) {
            if !many(part[0]) {
                v.push(make(part[0], None));
                continue;
            }
            for p in &programs {
                let each = if p.example { Each::Example } else { Each::Program };
                v.extend(part.iter().filter(|s| s.each == each).map(|s| make(s, Some(p))));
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

/// Plugins that are on. Those that come with Codex are, until the settings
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
        let dir = std::env::temp_dir().join(format!("codex-language-{}", std::process::id()));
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
        let tasks = j.offers(&dir, &file, &vec![]);
        assert_eq!((tasks.len(), tasks[0].task.name.as_str(), tasks[0].tasks, tasks[0].runs), (1, "Test all", true, true));
        assert_eq!(tasks[0].task.args, ["test".to_owned(), dir.display().to_string(), file.display().to_string()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreal_offers_what_it_always_did() {
        let read = |configuration: &str| {
            let answers = [("unreal.configuration".to_owned(), configuration.to_owned())].into();
            plugins::built_in(&answers).into_iter().find(|p| p.id == "unreal").unwrap().project.unwrap()
        };
        let engine = std::env::temp_dir().join(format!("codex-engine-{}", std::process::id()));
        let bin = engine.join("Engine/Binaries/Win64");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("UnrealEditor-Win64-Debug.exe"), "").unwrap();
        let (root, file) = (Path::new("E:/My Game"), Path::new("E:/My Game/Hero.uproject"));
        let facts: Facts = vec![("{name}", "Hero".into()), (ENGINE, engine.display().to_string())];
        let v = read("DebugGame").offers(root, file, &facts);
        let names = |tasks: bool| v.iter().filter(|o| if tasks { o.tasks } else { o.runs }).map(|o| o.task.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names(true), ["Build Hero DebugGame", "Build HeroEditor DebugGame", "Open in Unreal Editor"]);
        assert_eq!(names(false), ["Hero Editor", "Hero Editor, without building", "Hero Game"]);
        assert_eq!(v[1].task.program, engine.join("Engine/Build/BatchFiles/Build.bat"));
        assert_eq!(v[1].task.args, ["HeroEditor", "Win64", "DebugGame", "-Project=E:/My Game/Hero.uproject", "-WaitMutex", "-FromMSBuild"]);
        assert_eq!((v[3].before.as_ref(), v[4].before.is_none(), v[5].before.as_ref()), (Some(&v[1].task), true, Some(&v[1].task)));
        assert_eq!((v[3].task.keep, v[5].task.keep, v[5].task.args.len()), (true, false, 6));
        // The editor of a configuration, if there is one.
        assert_eq!(v[2].task.program, bin.join("UnrealEditor.exe"));
        assert_eq!(read("Debug").offers(root, file, &facts)[2].task.program, bin.join("UnrealEditor-Win64-Debug.exe"));
        // Nothing works without the engine.
        assert!(read("Debug").offers(root, file, &facts[..1].to_vec()).is_empty());
        std::fs::remove_dir_all(engine).unwrap();
    }

    #[test]
    fn mistakes_are_named() {
        for (t, want) in [
            (r#"{"server": {}}"#, "server"),
            (r#"{"project": {}}"#, "found_by"),
            (r#"{"project": {"found_by": ["a"], "reader": "b"}}"#, "reader"),
            (r#"{"project": {"found_by": ["a"], "tasks": [{"name": "b"}]}}"#, "task"),
            (r#"{"project": {"found_by": ["a"], "tasks": [{"name": "b", "run": "c", "each": "d"}]}}"#, "each"),
            (r#"{"project": {"found_by": ["a"], "tasks": [{"name": "b", "run": "c", "before": "d"}]}}"#, "\"d\""),
            (r#"{"server": {"run": "a", "reader": "b"}}"#, "reader"),
            (r#"{"languages": [{"files": ["a"], "like": "cpp", "colour": "beige"}]}"#, "beige"),
            (r#"{"languages": [{"files": ["a"], "like": "cpp", "regions": ["b"]}]}"#, "regions"),
        ] {
            assert!(read(t).problem.contains(want), "{t}: {}", read(t).problem);
        }
    }
}
