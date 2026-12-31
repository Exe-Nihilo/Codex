//! Run configurations: found in the project, or made by the user.

use crate::{
    config,
    json::{Json, obj},
    project::{Kind, Task},
    solution::Solution,
};
use std::path::{Path, PathBuf};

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
    /// A program of its own that stays when Codex closes.
    pub keep: bool,
    /// Made or changed by the user, so it is saved.
    pub own: bool,
    /// Started under the debugger, this time.
    pub debug: bool,
    /// What it starts and as what, such as "Editor". Not saved: it comes from
    /// the project. See `parts`.
    pub target: String,
    pub way: String,
}

#[derive(Default)]
pub struct Runs {
    pub list: Vec<Config>,
    pub picked: String,
    /// Whether the start button starts it under the debugger.
    pub debug: bool,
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
    pub fn of(name: impl Into<String>, t: &Task) -> Self {
        Self { name: name.into(), program: t.program.display().to_string(), args: join(&t.args), keep: t.keep, ..Self::default() }
    }

    /// The target and the way it starts. Without them the name says it, as in
    /// "Shop: https".
    pub fn parts(&self) -> (&str, &str) {
        if !self.target.is_empty() { (&self.target, &self.way) } else { self.name.split_once(": ").unwrap_or((&self.name, "")) }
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
        let c = Self { name: s("name"), program: s("program"), args: s("args"), dir: s("dir"), env: s("env"), before: s("before"), url: s("url"), keep: j.get("keep").bool().unwrap_or(false), own: true, ..Self::default() };
        (!c.name.is_empty()).then_some(c)
    }
}

/// What a project offers to run.
pub fn discover(kind: &Kind, root: &Path, solution: &Solution) -> Vec<Config> {
    let mut v = kind.reader().map_or(vec![], |r| r.launches(solution));
    for o in kind.offers(root).into_iter().filter(|o| o.runs) {
        let before = o.before.map_or(String::new(), |b| join(&[&[b.program.display().to_string()], &b.args[..]].concat()));
        v.push(Config { before, target: o.target, way: o.way, ..Config::of(o.task.name.clone(), &o.task) });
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
        let mut all: Vec<Config> = found.into_iter().map(|f| list.iter().position(|c| c.name == f.name).map_or(f.clone(), |i| Config { target: f.target, way: f.way, ..list.remove(i) })).collect();
        all.append(&mut list);
        let picked = if all.iter().any(|c| c.name == picked) { picked } else { all.first().map_or(String::new(), |c| c.name.clone()) };
        Self { list: all, picked, debug: mine.get("debug").bool().unwrap_or(false) }
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        // Another window may have saved its project in the meantime.
        let mut j = config::read_json(&file());
        let own = self.list.iter().filter(|c| c.own).map(Config::json).collect();
        j.set(&[&root.to_string_lossy()], obj([("picked", self.picked.as_str().into()), ("debug", self.debug.into()), ("configs", Json::Arr(own))]));
        config::write_json(&file(), &j)
    }

    pub fn current(&self) -> Option<&Config> {
        self.list.iter().find(|c| c.name == self.picked)
    }

    /// The targets, each once and in order.
    pub fn targets(&self) -> Vec<&str> {
        let mut v: Vec<&str> = vec![];
        for (t, _) in self.list.iter().map(Config::parts) {
            if !v.contains(&t) {
                v.push(t);
            }
        }
        v
    }

    /// The configuration to choose for another target: one that starts the same
    /// way as now, or else its first.
    pub fn of_target(&self, target: &str) -> Option<&Config> {
        let way = self.current().map_or("", |c| c.parts().1);
        let all = || self.list.iter().filter(|c| c.parts().0 == target);
        all().find(|c| c.parts().1 == way).or(all().next())
    }

    /// A name nobody has yet.
    pub fn free_name(&self, want: &str) -> String {
        (1..).map(|n| if n == 1 { want.to_owned() } else { format!("{want} ({n})") }).find(|n| self.list.iter().all(|c| c.name != *n)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn command_lines_survive_the_round_trip() {
        let v = ["run", "--project", r"C:\My Apps\a.csproj", "", "x=\u{e9}"];
        assert_eq!(split(&join(&v)), v);
        assert_eq!(split("  -Project=\"C:\\a b\\c\"  x "), ["-Project=C:\\a b\\c", "x"]);
        assert!(split("  ").is_empty() && split("\"open").len() == 1);
    }

    #[test]
    fn launch_settings_become_configurations() {
        let dir = std::env::temp_dir().join(format!("codex-run-{}", std::process::id()));
        fs::create_dir_all(dir.join("Web/Properties")).unwrap();
        fs::write(dir.join("docker-compose.yml"), "").unwrap();
        fs::write(dir.join("Web/Web.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk.Web\"/>").unwrap();
        fs::write(dir.join("Web/Properties/launchSettings.json"), "\u{feff}{\"profiles\":{\"http\":{\"commandName\":\"Project\",\"applicationUrl\":\"http://localhost:1\"},\"https\":{\"commandName\":\"Project\",\"launchBrowser\":true,\"launchUrl\":\"swagger\",\"applicationUrl\":\"https://localhost:2;http://localhost:1\"},\"IIS\":{\"commandName\":\"IISExpress\"}}}").unwrap();
        fs::write(dir.join("a.slnx"), "<Solution><Project Path=\"Web/Web.csproj\"/></Solution>").unwrap();
        let kind = crate::project::detect(&dir);
        let v = discover(&kind, &dir, &Solution::read(&kind, &dir));
        assert_eq!(v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Web: https", "Web: http", "Docker Compose", "All tests"]);
        assert_eq!((v[0].url.as_str(), v[1].url.as_str()), ("https://localhost:2/swagger", ""));
        assert_eq!(v[0].task(&dir).args[3..], ["--launch-profile", "https"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn configurations_have_a_target_and_a_way() {
        let of = |name: &str, target: &str, way: &str| Config { name: name.into(), target: target.into(), way: way.into(), ..Config::default() };
        let mut r = Runs { list: vec![of("Shop: https", "", ""), of("Shop: http", "", ""), of("Game x", "Game", "http"), of("Tests", "", "")], picked: "Shop: http".into(), debug: false };
        assert_eq!(r.targets(), ["Shop", "Game", "Tests"]);
        assert_eq!((r.list[1].parts(), r.list[2].parts(), r.list[3].parts()), (("Shop", "http"), ("Game", "http"), ("Tests", "")));
        // The way stays if the other target has it.
        assert_eq!(r.of_target("Game").unwrap().name, "Game x");
        assert_eq!(r.of_target("Tests").unwrap().name, "Tests");
        r.picked = "Tests".into();
        assert_eq!(r.of_target("Shop").unwrap().name, "Shop: https");
        assert!(r.of_target("?").is_none());
    }

    #[test]
    fn configurations_round_trip() {
        let c = Config { name: "é \"x\"".into(), program: "a".into(), args: "b \"c d\"".into(), dir: "sub".into(), env: "A=1\nbad\nB = x=y".into(), before: "make all".into(), url: "http://x".into(), keep: true, own: true, ..Config::default() };
        assert_eq!(Config::read(&Json::parse(&c.json().pretty()).unwrap()), Some(c.clone()));
        let t = c.task(Path::new("/r"));
        assert_eq!(t.env, [("A".into(), "1".into()), ("B".into(), "x=y".into())]);
        assert_eq!(c.first(Path::new("/r")).unwrap().args, ["all"]);
    }
}
