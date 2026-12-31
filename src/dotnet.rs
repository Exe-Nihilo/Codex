//! What .NET projects offer to run.

use crate::{
    files,
    json::Json,
    language::Program,
    project::{Task, first},
    run::Config,
    solution::Solution,
};
use std::{fs, path::Path};

/// Those in the folders of `root`, by their project files.
pub fn programs(root: &Path) -> Vec<Program> {
    let runs = |p: &Path| fs::read_to_string(p).is_ok_and(|t| t.contains("Sdk.Web\"") || t.contains("<OutputType>Exe"));
    let all = files::children(root).into_iter().filter(|c| c.1).filter_map(|c| first(&c.0, &["csproj"]));
    all.filter(|p| runs(p)).map(|p| Program { package: p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), name: p.display().to_string(), example: false }).collect()
}

/// Every way to start the projects of a solution.
pub fn launches(solution: &Solution) -> Vec<Config> {
    let mut v: Vec<Config> = solution.projects.iter().filter(|p| p.1.extension().is_some_and(|e| e == "csproj" || e == "fsproj")).flat_map(|(n, f)| launch(n, f)).collect();
    // Web apps first, they are what one usually runs.
    v.sort_by_key(|c| !c.name.contains("Web"));
    v
}

/// What a .NET project offers to run, from its launch settings.
fn launch(name: &str, file: &Path) -> Vec<Config> {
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
