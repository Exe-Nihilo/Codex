//! Works out how each Unreal C++ file is compiled, for clangd.
//!
//! Every Unreal build leaves its compiler settings (`*.rsp`) in Intermediate.
//! Reading those writes nothing to the project. Unreal's own compile database
//! mode is avoided because it overwrites files of the normal editor build.

use crate::json::{Json, obj};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

fn dirs(p: &Path) -> Vec<PathBuf> {
    fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}
fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Splits a response file line. `/FI"a b"` is one argument, `/I "a b"` is two.
fn args(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (vec![], String::new(), false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The settings from one compiled file, without its inputs and outputs.
fn template(rsp: &Path) -> Vec<String> {
    let text = fs::read_to_string(rsp).unwrap_or_default();
    let (mut out, mut skip, mut pair) = (vec![], false, false);
    for a in text.lines().flat_map(args) {
        if std::mem::take(&mut skip) {
            continue;
        }
        if a == "/experimental:log" || a == "/sourceDependencies" {
            skip = true;
        } else if ["/I", "/D", "/external:I"].contains(&a.as_str()) {
            out.push(a);
            pair = true;
        } else if std::mem::take(&mut pair) {
            out.push(a);
        } else if !["/Fo", "/Yu", "/Yc", "/Fp", "/Fd"].iter().any(|x| a.starts_with(x)) && (a.starts_with('/') || a.starts_with('@')) {
            out.push(a);
        }
    }
    out
}

/// Module name -> its folder of build settings, from the most recent build.
fn modules(roots: &[PathBuf]) -> HashMap<String, PathBuf> {
    let mut builds: HashMap<(String, String), (SystemTime, Vec<PathBuf>)> = HashMap::new();
    for root in roots {
        for target in dirs(&root.join("Intermediate/Build/Win64/x64")) {
            for configuration in dirs(&target) {
                for module in dirs(&configuration) {
                    let newest = fs::read_dir(&module)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|e| e.path().extension().is_some_and(|x| x == "obj"))
                        .filter_map(|e| e.metadata().ok()?.modified().ok())
                        .max();
                    if let (Some(t), true) = (newest, module.join(format!("{}.Shared.rsp", name(&module))).exists()) {
                        let b = builds.entry((name(&target), name(&configuration))).or_insert((t, vec![]));
                        b.0 = b.0.max(t);
                        b.1.push(module);
                    }
                }
            }
        }
    }
    let mut builds: Vec<_> = builds.into_values().collect();
    // Later entries win, so older builds only fill in missing modules.
    builds.sort_by_key(|b| b.0);
    builds.into_iter().flat_map(|b| b.1).map(|m| (name(&m), m)).collect()
}

/// Writes `compile_commands.json` to `out`. Returns how many files it covers.
pub fn compile_database(root: &Path, engine: &Path, files: &[PathBuf], out: &Path) -> std::io::Result<usize> {
    let mut roots = vec![root.to_path_buf()];
    roots.extend(files.iter().filter(|f| f.extension().is_some_and(|e| e == "uplugin")).filter_map(|f| f.parent()).map(Path::to_path_buf));
    let built = modules(&roots);
    let slashes = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let mut list = vec![];
    for rules in files.iter().filter(|f| f.to_string_lossy().ends_with(".Build.cs")) {
        let module = name(rules).trim_end_matches(".Build.cs").to_owned();
        let (Some(dir), Some(source)) = (built.get(&module), rules.parent()) else { continue };
        let mut rsps: Vec<_> = fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| name(p).ends_with(".cpp.obj.rsp")).collect();
        rsps.sort_by_key(|p| (name(p).contains(".gen."), name(p)));
        let Some(settings) = rsps.first().map(|p| template(p)) else { continue };
        for f in files.iter().filter(|f| f.starts_with(source) && f.extension().is_some_and(|e| e == "cpp")) {
            let mut a: Vec<Json> = vec!["cl.exe".into()];
            a.extend(settings.iter().map(|s| s.as_str().into()));
            a.extend(["/c".into(), slashes(f).into()]);
            list.push(obj([("directory", slashes(&engine.join("Engine/Source")).into()), ("file", slashes(f).into()), ("arguments", Json::Arr(a))]));
        }
    }
    let n = list.len();
    let text = Json::Arr(list).write();
    let path = out.join("compile_commands.json");
    // Left alone when nothing changed, so clangd keeps its work.
    if n > 0 && fs::read_to_string(&path).ok().as_ref() != Some(&text) {
        fs::create_dir_all(out)?;
        fs::write(path, text)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_drops_inputs_and_outputs() {
        let p = std::env::temp_dir().join(format!("grimoire-{}.rsp", std::process::id()));
        fs::write(&p, "\"E:/My Game/A.cpp\"\n@\"E:/My Game/M.Shared.rsp\"\n/FI\"E:/D.h\"\n/Yu\"E:/P.h\"\n/Fp\"E:/P.pch\"\n/Fo\"E:/A.obj\"\n/experimental:log \"E:/A.sarif\"\n/sourceDependencies \"E:/A.json\"\n/D X=1").unwrap();
        assert_eq!(template(&p), ["@E:/My Game/M.Shared.rsp", "/FIE:/D.h", "/D", "X=1"]);
        fs::remove_file(p).unwrap();
        assert_eq!(args("/I \"a b\" /DX"), ["/I", "a b", "/DX"]);
    }
}
