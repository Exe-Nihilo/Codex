//! Works out what kind of project a folder holds and how to build it.

use crate::json::Json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Kind {
    Unreal {
        uproject: PathBuf,
        name: String,
        engine: Option<PathBuf>,
    },
    DotNet {
        solution: PathBuf,
    },
    Rust {
        manifest: PathBuf,
    },
    #[default]
    Folder,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Where to run it. The project's folder if not set.
    pub dir: Option<PathBuf>,
    /// Goes on when this window closes, and is asked to close, not stopped.
    pub keep: bool,
}

/// Keeps console windows from flashing up.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c.stdin(std::process::Stdio::null());
    c
}

fn first(root: &Path, exts: &[&str]) -> Option<PathBuf> {
    let files: Vec<_> = fs::read_dir(root).ok()?.flatten().map(|e| e.path()).collect();
    exts.iter().find_map(|x| files.iter().find(|p| p.extension().is_some_and(|e| e == *x)).cloned())
}

fn engine_dir(uproject: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(uproject).ok()?;
    let json = Json::parse(text.trim_start_matches('\u{feff}'))?;
    let id = json.get("EngineAssociation").str()?;
    let ask = |key: &str, value: &str| {
        let out = command("reg").args(["query", key, "/v", value]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let dir = PathBuf::from(text.split("REG_SZ").nth(1)?.lines().next()?.trim());
        dir.join("Engine").is_dir().then_some(dir)
    };
    // Launcher engines first, then ones built from source.
    ask(&format!(r"HKLM\SOFTWARE\EpicGames\Unreal Engine\{id}"), "InstalledDirectory").or_else(|| ask(r"HKCU\Software\Epic Games\Unreal Engine\Builds", id))
}

pub fn detect(root: &Path) -> Kind {
    if let Some(uproject) = first(root, &["uproject"]) {
        let name = uproject.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        return Kind::Unreal { engine: engine_dir(&uproject), uproject, name };
    }
    if let Some(solution) = first(root, &["slnx", "sln", "csproj"]) {
        return Kind::DotNet { solution };
    }
    let manifest = root.join("Cargo.toml");
    if manifest.is_file() { Kind::Rust { manifest } } else { Kind::Folder }
}

/// A few words about a folder, cheap enough to ask for many of them.
pub fn describe(root: &Path) -> String {
    if let Some(p) = first(root, &["uproject"]) {
        let version = fs::read_to_string(p).ok().and_then(|t| Json::parse(t.trim_start_matches('\u{feff}'))).and_then(|j| j.get("EngineAssociation").str().map(str::to_owned));
        return match version {
            Some(v) if v.starts_with(|c: char| c.is_ascii_digit()) => format!("Unreal {v}"),
            _ => "Unreal".into(),
        };
    }
    if first(root, &["slnx", "sln", "csproj"]).is_some() {
        ".NET".into()
    } else if root.join("Cargo.toml").is_file() {
        "Rust".into()
    } else if root.is_dir() {
        "Folder".into()
    } else {
        "missing".into()
    }
}

/// Where the C++ compile database and clangd's index live, outside the project.
pub fn cache(root: &Path) -> PathBuf {
    crate::config::home().join(".cache/grimoire").join(root.file_name().unwrap_or_default())
}

impl Kind {
    pub fn tasks(&self, root: &Path, configuration: &str) -> Vec<Task> {
        let task = |name: String, program: PathBuf, args: Vec<String>| Task { name, program, args, ..Task::default() };
        match self {
            Self::Unreal { uproject, name, engine: Some(engine) } => {
                let bat = engine.join("Engine/Build/BatchFiles/Build.bat");
                let project = format!("-Project={}", uproject.display());
                let editor = |suffix: &str| engine.join(format!("Engine/Binaries/Win64/UnrealEditor{suffix}.exe"));
                let build = |target: String| {
                    let args = vec![target.clone(), "Win64".into(), configuration.into(), project.clone(), "-WaitMutex".into(), "-FromMSBuild".into()];
                    task(format!("Build {target} {configuration}"), bat.clone(), args)
                };
                let special = format!("-Win64-{configuration}");
                let exe = if configuration == "Development" { editor("") } else { editor(&special) };
                vec![
                    build(name.clone()),
                    build(format!("{name}Editor")),
                    Task { keep: true, ..task("Open in Unreal Editor".into(), if exe.exists() { exe } else { editor("") }, vec![uproject.display().to_string()]) },
                ]
            }
            Self::DotNet { solution } => {
                let s = solution.display().to_string();
                let mut v = vec![
                    task("Build solution".into(), "dotnet".into(), vec!["build".into(), s.clone()]),
                    task("Run tests".into(), "dotnet".into(), vec!["test".into(), s]),
                ];
                for p in crate::files::children(root).into_iter().filter(|c| c.1).filter_map(|c| first(&c.0, &["csproj"])) {
                    let web = fs::read_to_string(&p).is_ok_and(|t| t.contains("Sdk.Web\"") || t.contains("<OutputType>Exe"));
                    if web {
                        let name = p.file_stem().unwrap_or_default().to_string_lossy();
                        for (label, verb) in [("Run", "run"), ("Watch", "watch")] {
                            v.push(task(format!("{label} {name}"), "dotnet".into(), vec![verb.into(), "--project".into(), p.display().to_string()]));
                        }
                    }
                }
                v
            }
            Self::Rust { manifest } => {
                let s = manifest.display().to_string();
                let cargo = |name: &str, args: &[&str]| task(name.into(), "cargo".into(), args.iter().map(|a| (*a).to_owned()).chain(["--manifest-path".into(), s.clone()]).collect());
                let mut v = vec![cargo("Build", &["build", "--workspace"])];
                let programs = crate::cargo::programs(root);
                for p in &programs {
                    // Most projects have one program, so its name says nothing new.
                    let name = if programs.iter().filter(|p| p.kind == "--bin").count() == 1 && p.kind == "--bin" { "Run".to_owned() } else { format!("Run {}", p.name) };
                    let args = ["run", "-p", &p.package, p.kind, &p.name];
                    v.push(cargo(&name, &args));
                    if p.kind == "--bin" {
                        v.push(cargo(&format!("{name} optimised"), &[&args[..], &["--release"]].concat()));
                    }
                }
                v.extend([cargo("All tests", &["test", "--workspace"]), cargo("Check", &["check", "--workspace", "--all-targets"]), cargo("Clippy", &["clippy", "--workspace", "--all-targets"])]);
                v
            }
            _ => vec![],
        }
    }
}
