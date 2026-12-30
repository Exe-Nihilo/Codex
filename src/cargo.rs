//! What a Cargo workspace holds: its packages, and the programs in them.

use crate::{files, language::Program, settings::parse_loose};
use std::{
    fs,
    path::{Path, PathBuf},
};


/// The texts in a list of the `[workspace]` section. It may span lines.
fn list(text: &str, key: &str) -> Vec<String> {
    let mut inside = false;
    let mut lines = text.lines().map(str::trim);
    while let Some(l) = lines.next() {
        if l.starts_with('[') {
            inside = l.starts_with("[workspace]");
        } else if let Some((_, v)) = l.split_once('=').filter(|(k, _)| inside && k.trim() == key) {
            let mut out = vec![];
            for part in std::iter::once(v).chain(lines.by_ref()) {
                let part = part.split('#').next().unwrap_or("");
                out.extend(part.split('"').skip(1).step_by(2).map(str::to_owned));
                if part.contains(']') {
                    break;
                }
            }
            return out;
        }
    }
    vec![]
}

/// Folders that a path like `crates/*` stands for.
fn expand(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut at = vec![root.to_path_buf()];
    for part in pattern.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".") {
        at = match part.split_once('*') {
            None => at.into_iter().map(|d| d.join(part)).collect(),
            Some((a, b)) => at
                .iter()
                .flat_map(|d| files::children(d))
                .filter(|(p, dir)| *dir && p.file_name().is_some_and(|n| n.to_string_lossy().strip_prefix(a).is_some_and(|r| r.ends_with(b))))
                .map(|c| c.0)
                .collect(),
        };
    }
    at
}

/// The manifests of the other packages in this workspace.
pub fn members(root: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    let out: Vec<PathBuf> = list(&text, "exclude").iter().flat_map(|p| expand(root, p)).collect();
    let mut v: Vec<PathBuf> = list(&text, "members").iter().flat_map(|p| expand(root, p)).filter(|d| d != root && !out.iter().any(|o| d.starts_with(o))).map(|d| d.join("Cargo.toml")).filter(|f| f.is_file()).collect();
    v.sort();
    v.dedup();
    v
}

/// Programs first, then examples.
pub fn programs(root: &Path) -> Vec<Program> {
    let mut v: Vec<Program> = std::iter::once(root.join("Cargo.toml")).chain(members(root)).flat_map(|m| of(&m)).collect();
    v.sort_by_key(|p| p.example);
    v
}

/// For the arguments of a `cargo run`: those that only build, the program that
/// comes out, and its own arguments.
pub fn built(args: &[String], root: &Path) -> Option<(Vec<String>, PathBuf, Vec<String>)> {
    let own = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let (cargo, rest) = (&args[..own], args.get(own + 1..).unwrap_or_default());
    let after = |key: &str| cargo.iter().position(|a| a == key).and_then(|i| cargo.get(i + 1)).cloned();
    if cargo.first()? != "run" {
        return None;
    }
    let (name, folder) = match (after("--bin"), after("--example")) {
        (_, Some(e)) => (e, "examples"),
        (Some(b), _) => (b, ""),
        _ => (programs(root).into_iter().find(|p| !p.example)?.name, ""),
    };
    let profile = after("--profile").map(|p| if p == "dev" { "debug".into() } else { p }).unwrap_or_else(|| if cargo.iter().any(|a| a == "--release" || a == "-r") { "release".into() } else { "debug".into() });
    let mut build = cargo.to_vec();
    build[0] = "build".into();
    // It may be set in many places, so Cargo has to say.
    let manifest = after("--manifest-path").unwrap_or_else(|| root.join("Cargo.toml").display().to_string());
    let about = crate::project::command("cargo").args(["metadata", "--no-deps", "--format-version", "1", "--manifest-path", &manifest]).output().ok()?;
    let target = crate::json::Json::parse(&String::from_utf8_lossy(&about.stdout)).and_then(|j| j.get("target_directory").str().map(PathBuf::from)).unwrap_or_else(|| root.join("target"));
    Some((build, target.join(profile).join(folder).join(format!("{name}{}", std::env::consts::EXE_SUFFIX)), rest.to_vec()))
}

fn of(manifest: &Path) -> Vec<Program> {
    let all = parse_loose(&fs::read_to_string(manifest).unwrap_or_default());
    // A comment may follow the closing quote.
    let get = |section: &str, key: &str| all.iter().filter(|(s, k, _)| s == section && k == key).map(|e| e.2.split('"').next().unwrap_or("").replace('\\', "/")).collect::<Vec<_>>();
    let Some(package) = get("package", "name").pop() else { return vec![] };
    let dir = manifest.parent().unwrap_or(manifest);
    // `name.rs`, or a folder `name` with a `main.rs`.
    let within = |d: PathBuf| {
        let one = |(p, is_dir): (PathBuf, bool)| if is_dir { p.join("main.rs").is_file().then(|| p.file_name().map(|n| n.to_string_lossy().into_owned())).flatten() } else { p.extension().is_some_and(|e| e == "rs").then(|| p.file_stem().map(|n| n.to_string_lossy().into_owned())).flatten() };
        files::children(&d).into_iter().filter_map(one).collect::<Vec<_>>()
    };
    let (mut bins, paths) = (get("bin", "name"), get("bin", "path"));
    if dir.join("src/main.rs").is_file() && !paths.iter().any(|p| p.trim_start_matches("./") == "src/main.rs") {
        bins.insert(0, package.clone());
    }
    let known = |n: &String| paths.iter().any(|p| p.ends_with(&format!("src/bin/{n}.rs")) || p.ends_with(&format!("src/bin/{n}/main.rs")));
    bins.extend(within(dir.join("src/bin")).into_iter().filter(|n| !known(n)));
    let mut examples = get("example", "name");
    examples.extend(within(dir.join("examples")));
    let mut out: Vec<Program> = vec![];
    for (name, example) in bins.into_iter().map(|n| (n, false)).chain(examples.into_iter().map(|n| (n, true))) {
        let p = Program { package: package.clone(), name, example };
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{project, run, solution::Solution};
    use std::collections::HashSet;

    #[test]
    fn workspaces_are_understood() {
        let dir = std::env::temp_dir().join(format!("grimoire-cargo-{}", std::process::id()));
        for (f, t) in [
            ("Cargo.toml", "[workspace]\ndefault-members = [\"no\"]\nmembers = [\n  \"crates/*\", # all\n  \"tool\",\n]\nexclude = [\"crates/old\"]\n"),
            ("crates/app/Cargo.toml", "[package]\nname = \"my-app\" # x\n\n[dependencies]\nserde = \"1\"\n"),
            ("crates/app/src/main.rs", ""),
            ("crates/app/src/bin/extra.rs", ""),
            ("crates/app/src/bin/big/main.rs", ""),
            ("crates/app/examples/demo.rs", ""),
            ("crates/old/Cargo.toml", "[package]\nname = \"old\"\n"),
            ("crates/old/src/main.rs", ""),
            ("tool/Cargo.toml", "[package]\nname = \"tool\"\n[[bin]]\nname = \"renamed\"\npath = \"src/main.rs\"\n"),
            ("tool/src/main.rs", ""),
        ] {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, t).unwrap();
        }
        let v: Vec<String> = programs(&dir).iter().map(|p| format!("{} {} {}", p.package, if p.example { "--example" } else { "--bin" }, p.name)).collect();
        assert_eq!(v, ["my-app --bin my-app", "my-app --bin big", "my-app --bin extra", "tool --bin renamed", "my-app --example demo"]);

        let kind = project::detect(&dir);
        let s = Solution::read(&kind, &dir);
        assert_eq!(s.projects.iter().skip(1).map(|p| p.0.as_str()).collect::<Vec<_>>(), ["app", "tool"]);
        let runs = run::discover(&kind, &dir, &s, "");
        assert_eq!(runs.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Run my-app", "Run my-app optimised", "Run big", "Run big optimised", "Run extra", "Run extra optimised", "Run renamed", "Run renamed optimised", "Run demo", "All tests"]);

        // The plugin's tasks say what they always said.
        let file = dir.join("Cargo.toml").display().to_string();
        let tasks: Vec<String> = kind.tasks(&dir, "").iter().map(|t| format!("{} = {} {}", t.name, t.program.display(), t.args.join(" ").replace(&file, "F"))).collect();
        assert_eq!(tasks[..3], ["Build = cargo build --workspace --manifest-path F", "Run my-app = cargo run -p my-app --bin my-app --manifest-path F", "Run my-app optimised = cargo run -p my-app --bin my-app --release --manifest-path F"]);
        assert_eq!(tasks[9..], ["Run demo = cargo run -p my-app --example demo --manifest-path F", "All tests = cargo test --workspace --manifest-path F", "Check = cargo check --workspace --all-targets --manifest-path F", "Clippy = cargo clippy --workspace --all-targets --manifest-path F"]);

        // `src/bin` can be seen, and each package is shown once.
        let (extra, mut open) = (dir.join("crates").join("app").join("src").join("bin").join("extra.rs"), HashSet::new());
        s.reveal(&dir, &extra, &mut open);
        open.insert(dir.join("Cargo.toml"));
        let rows = s.rows(&dir, &open, &mut files::children);
        assert_eq!(rows.iter().filter(|r| r.key == extra).count(), 1);
        assert!(files::index(&dir).contains(&extra));

        // One program needs no name.
        let one = dir.join("tool");
        let kind = project::detect(&one);
        assert_eq!(run::discover(&kind, &one, &Solution::read(&kind, &one), "").iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Run", "Run optimised", "All tests"]);
        fs::remove_dir_all(dir).unwrap();
    }
}
