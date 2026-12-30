//! Run configurations: found in the project, or made by the user.

use crate::{
    config,
    json::{Json, obj},
    project::{Kind, Task},
    solution::Solution,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// All text, so that every field can be edited as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub name: String,
    pub program: String,
    pub args: String,
    /// Empty means the project's folder.
    pub dir: String,
    /// One NAME=value per line.
    pub env: String,
    /// A command that has to succeed first.
    pub before: String,
    /// Opened in the browser once the program listens.
    pub url: String,
    /// A program of its own that stays when Grimoire closes.
    pub keep: bool,
    /// Made or changed by the user, so it is saved.
    pub own: bool,
    /// Started under the debugger, this time.
    pub debug: bool,
}

#[derive(Default)]
pub struct Runs {
    pub list: Vec<Config>,
    pub picked: String,
}

/// Splits a command line. Quotes keep spaces together.
pub fn split(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (vec![], String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The other way round.
pub fn join<S: AsRef<str>>(parts: &[S]) -> String {
    parts.iter().map(|p| p.as_ref()).map(|p| if p.is_empty() || p.contains(char::is_whitespace) { format!("\"{p}\"") } else { p.to_owned() }).collect::<Vec<_>>().join(" ")
}

impl Config {
    fn of(name: impl Into<String>, t: &Task) -> Self {
        Self { name: name.into(), program: t.program.display().to_string(), args: join(&t.args), ..Self::default() }
    }

    pub fn task(&self, root: &Path) -> Task {
        Task {
            name: self.name.clone(),
            program: self.program.trim().trim_matches('"').into(),
            args: split(&self.args),
            env: self.env.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).filter(|e| !e.0.is_empty()).collect(),
            dir: Some(if self.dir.trim().is_empty() { root.into() } else { root.join(self.dir.trim()) }),
            keep: self.keep,
        }
    }

    /// What has to run first, if anything.
    pub fn first(&self, root: &Path) -> Option<Task> {
        let mut v = split(&self.before);
        (!v.is_empty()).then(|| Task { name: self.name.clone(), program: v.remove(0).into(), args: v, dir: Some(root.into()), ..Task::default() })
    }

    fn json(&self) -> Json {
        obj([
            ("name", self.name.as_str().into()),
            ("program", self.program.as_str().into()),
            ("args", self.args.as_str().into()),
            ("dir", self.dir.as_str().into()),
            ("env", self.env.as_str().into()),
            ("before", self.before.as_str().into()),
            ("url", self.url.as_str().into()),
            ("keep", self.keep.into()),
        ])
    }

    fn read(j: &Json) -> Option<Self> {
        let s = |k: &str| j.get(k).str().unwrap_or("").to_owned();
        let c = Self { name: s("name"), program: s("program"), args: s("args"), dir: s("dir"), env: s("env"), before: s("before"), url: s("url"), keep: j.get("keep").bool().unwrap_or(false), own: true, debug: false };
        (!c.name.is_empty()).then_some(c)
    }
}

/// What a .NET project offers to run, from its launch settings.
fn dotnet(name: &str, file: &Path) -> Vec<Config> {
    let Ok(text) = fs::read_to_string(file) else { return vec![] };
    if !(text.contains("Sdk.Web\"") || text.contains("Sdk.Worker\"") || text.contains("<OutputType>Exe") || text.contains("<OutputType>WinExe")) {
        return vec![];
    }
    let run = |label: String, profile: Option<&str>, url: String| {
        let mut args = vec!["run".into(), "--project".into(), file.display().to_string()];
        if let Some(p) = profile {
            args.extend(["--launch-profile".into(), p.to_owned()]);
        }
        Config { url, dir: file.parent().map_or(String::new(), |d| d.display().to_string()), ..Config::of(label, &Task { program: "dotnet".into(), args, ..Task::default() }) }
    };
    let settings = file.with_file_name("Properties").join("launchSettings.json");
    let json = fs::read_to_string(settings).ok().and_then(|t| Json::parse(t.trim_start_matches('\u{feff}')));
    let mut v = vec![];
    if let Some(Json::Obj(profiles)) = json.as_ref().map(|j| j.get("profiles")) {
        for (profile, p) in profiles.iter().filter(|(_, p)| p.get("commandName").str() == Some("Project")) {
            let base = p.get("applicationUrl").str().unwrap_or("").split(';').next().unwrap_or("").trim_end_matches('/').to_owned();
            let path = p.get("launchUrl").str().unwrap_or("");
            let url = if p.get("launchBrowser").bool() != Some(true) { String::new() } else if path.contains("://") { path.to_owned() } else if path.is_empty() || base.is_empty() { base } else { format!("{base}/{}", path.trim_start_matches('/')) };
            v.push(run(if profile == name { name.to_owned() } else { format!("{name}: {profile}") }, Some(profile), url));
        }
        // Rider and Visual Studio prefer the encrypted one too.
        v.sort_by_key(|c| !c.name.ends_with(": https"));
    }
    if v.is_empty() {
        v.push(run(name.to_owned(), None, String::new()));
    }
    v
}

pub fn discover(kind: &Kind, root: &Path, solution: &Solution, unreal: &str) -> Vec<Config> {
    let tasks = kind.tasks(root, unreal);
    let find = |s: &str| tasks.iter().find(|t| t.name.starts_with(s));
    let mut v = vec![];
    match kind {
        Kind::Unreal { name, .. } => {
            if let (Some(open), Some(build)) = (find("Open in"), find(&format!("Build {name}Editor "))) {
                let before = join(&[&[build.program.display().to_string()], &build.args[..]].concat());
                let editor = Config { keep: true, ..Config::of(format!("{name} Editor"), open) };
                v.push(Config { before: before.clone(), ..editor.clone() });
                v.push(Config { name: format!("{name} Editor, without building"), ..editor.clone() });
                v.push(Config { name: format!("{name} Game"), args: format!("{} -game -log -windowed -ResX=1280 -ResY=720", editor.args), before, keep: false, ..editor });
            }
        }
        Kind::DotNet { .. } => {
            v.extend(solution.projects.iter().filter(|p| p.1.extension().is_some_and(|e| e == "csproj" || e == "fsproj")).flat_map(|(n, f)| dotnet(n, f)));
            // Web apps first, they are what one usually runs.
            v.sort_by_key(|c| !c.name.contains("Web"));
            if root.join("docker-compose.yml").is_file() {
                v.push(Config { name: "Docker Compose".into(), program: "docker".into(), args: "compose up --build".into(), ..Config::default() });
            }
            v.extend(find("Run tests").map(|t| Config::of("All tests", t)));
        }
        Kind::Plugin { plugin, file } => v.extend(plugin.project.iter().flat_map(|p| p.tasks(root, file)).filter(|t| t.1).map(|(t, _)| Config::of(t.name.clone(), &t))),
        Kind::Folder => {}
    }
    v
}

fn file() -> PathBuf {
    config::dir().join("runs.json")
}

impl Runs {
    pub fn load(found: Vec<Config>, root: &Path) -> Self {
        let j = config::read_json(&file());
        let mine = j.get(&root.to_string_lossy());
        let mut list: Vec<Config> = mine.get("configs").arr().iter().filter_map(Config::read).collect();
        let picked = mine.get("picked").str().unwrap_or("").to_owned();
        // Changed ones take the place of what they were made from.
        let mut all: Vec<Config> = found.into_iter().map(|f| list.iter().position(|c| c.name == f.name).map_or(f, |i| list.remove(i))).collect();
        all.append(&mut list);
        let picked = if all.iter().any(|c| c.name == picked) { picked } else { all.first().map_or(String::new(), |c| c.name.clone()) };
        Self { list: all, picked }
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        // Another window may have saved its project in the meantime.
        let mut j = config::read_json(&file());
        let own = self.list.iter().filter(|c| c.own).map(Config::json).collect();
        j.set(&[&root.to_string_lossy()], obj([("picked", self.picked.as_str().into()), ("configs", Json::Arr(own))]));
        config::write_json(&file(), &j)
    }

    pub fn current(&self) -> Option<&Config> {
        self.list.iter().find(|c| c.name == self.picked)
    }

    /// A name nobody has yet.
    pub fn free_name(&self, want: &str) -> String {
        (1..).map(|n| if n == 1 { want.to_owned() } else { format!("{want} ({n})") }).find(|n| self.list.iter().all(|c| c.name != *n)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_survive_the_round_trip() {
        let v = ["run", "--project", r"C:\My Apps\a.csproj", "", "x=\u{e9}"];
        assert_eq!(split(&join(&v)), v);
        assert_eq!(split("  -Project=\"C:\\a b\\c\"  x "), ["-Project=C:\\a b\\c", "x"]);
        assert!(split("  ").is_empty() && split("\"open").len() == 1);
    }

    #[test]
    fn launch_settings_become_configurations() {
        let dir = std::env::temp_dir().join(format!("grimoire-run-{}", std::process::id()));
        fs::create_dir_all(dir.join("Web/Properties")).unwrap();
        fs::write(dir.join("docker-compose.yml"), "").unwrap();
        fs::write(dir.join("Web/Web.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk.Web\"/>").unwrap();
        fs::write(dir.join("Web/Properties/launchSettings.json"), "\u{feff}{\"profiles\":{\"http\":{\"commandName\":\"Project\",\"applicationUrl\":\"http://localhost:1\"},\"https\":{\"commandName\":\"Project\",\"launchBrowser\":true,\"launchUrl\":\"swagger\",\"applicationUrl\":\"https://localhost:2;http://localhost:1\"},\"IIS\":{\"commandName\":\"IISExpress\"}}}").unwrap();
        fs::write(dir.join("a.slnx"), "<Solution><Project Path=\"Web/Web.csproj\"/></Solution>").unwrap();
        let kind = crate::project::detect(&dir);
        let v = discover(&kind, &dir, &Solution::read(&kind, &dir), "");
        assert_eq!(v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Web: https", "Web: http", "Docker Compose", "All tests"]);
        assert_eq!((v[0].url.as_str(), v[1].url.as_str()), ("https://localhost:2/swagger", ""));
        assert_eq!(v[0].task(&dir).args[3..], ["--launch-profile", "https"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn configurations_round_trip() {
        let c = Config { name: "é \"x\"".into(), program: "a".into(), args: "b \"c d\"".into(), dir: "sub".into(), env: "A=1\nbad\nB = x=y".into(), before: "make all".into(), url: "http://x".into(), keep: true, own: true, debug: false };
        assert_eq!(Config::read(&Json::parse(&c.json().pretty()).unwrap()), Some(c.clone()));
        let t = c.task(Path::new("/r"));
        assert_eq!(t.env, [("A".into(), "1".into()), ("B".into(), "x=y".into())]);
        assert_eq!(c.first(Path::new("/r")).unwrap().args, ["all"]);
    }
}
