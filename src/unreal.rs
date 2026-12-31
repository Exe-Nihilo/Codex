//! Works out how each Unreal C++ file is compiled, for clangd, and where the
//! engine of a project is.
//!
//! Every Unreal build leaves its compiler settings (`*.rsp`) in Intermediate.
//! Reading those writes nothing to the project. Unreal's own compile database
//! mode is avoided because it overwrites files of the normal editor build.

use crate::{
    json::{Json, obj},
    project::command,
    templates::{Class, Places, Spot},
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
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

/// The end of a bracket that is open at the start of `s`. Texts may hold others.
fn bracket(s: &str) -> Option<usize> {
    let (mut depth, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in s.char_indices() {
        match c {
            _ if std::mem::take(&mut escaped) => {}
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Name and parent of every UCLASS in a header.
fn classes(text: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("UCLASS(") {
        let own_line = rest[..i].rsplit('\n').next().is_some_and(|l| l.trim().is_empty());
        rest = &rest[i + 6..];
        let Some(end) = bracket(rest).filter(|_| own_line) else { continue };
        rest = &rest[end..];
        // All words up to the body, without comments and macros' brackets.
        let (mut head, mut s) = (String::new(), rest);
        while let Some(c) = s.chars().next().filter(|c| !matches!(c, '{' | ';')) {
            let skip = if s.starts_with("//") {
                s.find('\n').unwrap_or(s.len())
            } else if s.starts_with("/*") {
                s.find("*/").map_or(s.len(), |e| e + 2)
            } else if c == '(' {
                bracket(s).unwrap_or(s.len())
            } else {
                head.push(c);
                s = &s[c.len_utf8()..];
                continue;
            };
            head.push(' ');
            s = &s[skip..];
        }
        // Without a body it is only announced.
        if !s.starts_with('{') {
            continue;
        }
        let Some((name, parents)) = head.split_once(':') else { continue };
        let name = name.split_whitespace().filter(|w| *w != "final").next_back().unwrap_or("");
        let parent = parents.split([',', ' ', '\n', '\r', '\t']).find(|w| !w.is_empty() && *w != "public").unwrap_or("");
        if name.starts_with(['A', 'U']) && parent.starts_with(['A', 'U']) && !name.contains("DEPRECATED_") {
            v.push((name.to_owned(), parent.to_owned()));
        }
    }
    v
}

fn classes_in(path: &Path, module: &str, include: &str) -> Vec<Class> {
    let text = fs::read(path).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    classes(&text).into_iter().map(|(name, parent)| Class { name, parent, module: module.into(), include: include.into() }).collect()
}

/// The module a header of the engine is in, and how one includes it.
fn public(path: &Path) -> Option<(String, String)> {
    let parts: Vec<_> = path.iter().map(|p| p.to_string_lossy()).collect();
    let source = parts.iter().position(|p| p == "Source")?;
    let i = source + parts[source..].iter().position(|p| p == "Public" || p == "Classes")?;
    Some((parts[i - 1].to_string(), parts[i + 1..].join("/")))
}

/// Reads all headers that others may include. Takes seconds, on many threads.
fn scan(engine: &Path) -> Vec<Class> {
    let start: Vec<PathBuf> = ["Source/Runtime", "Source/Developer", "Source/Editor", "Plugins"].iter().map(|d| engine.join("Engine").join(d)).collect();
    // Folders that are waiting or being read. At none, all is done.
    let left = AtomicUsize::new(start.len());
    let (todo, found) = (Mutex::new(start), Mutex::new(vec![]));
    let work = || {
        let mut mine = vec![];
        while left.load(Ordering::Acquire) > 0 {
            let Some(dir) = todo.lock().unwrap().pop() else {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            };
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let (path, n) = (e.path(), e.file_name());
                let n = n.to_string_lossy();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    if !["Private", "Internal", "Intermediate", "Binaries", "Content", "Resources", "ThirdParty", "Shaders", "Config"].contains(&&*n) {
                        left.fetch_add(1, Ordering::AcqRel);
                        todo.lock().unwrap().push(path);
                    }
                // Its classes are only copies for Unreal's own tools.
                } else if n.ends_with(".h") && n != "NoExportTypes.h"
                    && let Some((module, include)) = public(&path)
                {
                    mine.extend(classes_in(&path, &module, &include));
                }
            }
            left.fetch_sub(1, Ordering::AcqRel);
        }
        found.lock().unwrap().extend(mine);
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 8);
    std::thread::scope(|s| (0..threads).for_each(|_| drop(s.spawn(work))));
    let mut v = found.into_inner().unwrap();
    v.sort_by(|a, b| (&a.name, &a.include).cmp(&(&b.name, &b.include)));
    v.dedup_by(|a, b| a.name == b.name);
    v
}

/// Hands over the classes of an engine, and whether those are all. They are
/// kept in a file. One that was built from source may have changed, so it is
/// read again.
pub fn engine_classes(engine: &Path, got: &mut dyn FnMut(Vec<Class>, bool)) {
    let build = engine.join("Engine/Build");
    let stamp = format!("1 {} {}", engine.display(), fs::read_to_string(build.join("Build.version")).unwrap_or_default().split_whitespace().collect::<String>());
    let id = engine.to_string_lossy().bytes().fold(7u64, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    let file = crate::config::home().join(".cache/codex").join(format!("unreal-classes-{id:x}.txt"));
    if let Some((first, rest)) = fs::read_to_string(&file).ok().as_deref().and_then(|t| t.split_once('\n'))
        && first == stamp
    {
        let done = build.join("InstalledBuild.txt").exists();
        got(rest.lines().filter_map(line).collect(), done);
        if done {
            return;
        }
    }
    let v = scan(engine);
    let text: String = v.iter().map(|c| format!("{}\t{}\t{}\t{}\n", c.name, c.parent, c.module, c.include)).collect();
    if !v.is_empty() {
        let _ = file.parent().map(fs::create_dir_all);
        let _ = fs::write(file, format!("{stamp}\n{text}"));
    }
    got(v, true);
}

fn line(l: &str) -> Option<Class> {
    let mut p = l.split('\t').map(str::to_owned);
    Some(Class { name: p.next()?, parent: p.next()?, module: p.next()?, include: p.next()? })
}

/// The file that makes this folder a module.
fn rules(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".Build.cs"))
}

/// Classes of the project and its plugins that `module` can include.
pub fn own_classes(index: &[PathBuf], module: &str) -> Vec<Class> {
    let modules: Vec<(&Path, String)> = index.iter().filter(|f| f.to_string_lossy().ends_with(".Build.cs")).filter_map(|f| Some((f.parent()?, name(f).trim_end_matches(".Build.cs").to_owned()))).collect();
    let mut v = vec![];
    for f in index.iter().filter(|f| f.extension().is_some_and(|e| e == "h")) {
        let Some((dir, owner)) = modules.iter().filter(|m| f.starts_with(m.0)).max_by_key(|m| m.0.components().count()) else { continue };
        let Ok(rel) = f.strip_prefix(dir) else { continue };
        let first = rel.iter().next().unwrap_or_default();
        if first == "Private" && owner != module {
            continue;
        }
        let rel = if ["Public", "Private", "Classes"].iter().any(|p| first == *p) { rel.strip_prefix(first).unwrap_or(rel) } else { rel };
        v.extend(classes_in(f, owner, &rel.to_string_lossy().replace('\\', "/")));
    }
    v
}

/// Where new classes go when someone asks for them in this folder. Outside of
/// a module, that is the one below it, or else the game's. Headers and sources
/// can be apart in Public and Private, as plugins for others have to, or together.
pub fn places(dir: &Path, uproject: &Path, index: &[PathBuf]) -> Result<Places, String> {
    let root = uproject.parent().unwrap_or(uproject);
    let around = dir.ancestors().take_while(|a| a.starts_with(root)).find_map(rules);
    let (dir, rules) = match around {
        Some(r) => (dir.to_path_buf(), r),
        None => {
            let below = |d: &Path, called: &str| {
                let all = index.iter().filter(|f| f.starts_with(d) && f.to_string_lossy().ends_with(".Build.cs"));
                all.min_by_key(|f| (name(f) != format!("{called}.Build.cs"), f.components().count())).cloned()
            };
            let game = name(uproject);
            let game = game.trim_end_matches(".uproject");
            let r = if dir == root { None } else { below(dir, &name(dir)) };
            let r = r.or_else(|| below(&root.join("Source"), game)).or_else(|| below(root, game)).ok_or("This project has no C++ yet. Add a first class in the Unreal Editor, which sets it up")?;
            (r.parent().unwrap_or(root).to_path_buf(), r)
        }
    };
    let home = rules.parent().unwrap_or(root);
    let module = name(&rules).trim_end_matches(".Build.cs").to_owned();
    let rel = dir.strip_prefix(home).unwrap_or(Path::new("")).to_path_buf();
    let first = rel.iter().next().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let named = ["Public", "Private", "Classes"].contains(&first.as_str());
    let rest = if named { rel.strip_prefix(&first).unwrap_or(&rel) } else { &rel };
    // Older modules have Classes instead of Public.
    let public = if first == "Classes" || !home.join("Public").is_dir() && home.join("Classes").is_dir() { "Classes" } else { "Public" };
    let apart = Spot {
        name: format!("{public} and Private"),
        headers: home.join(public).join(rest),
        sources: home.join("Private").join(rest),
        from_source: rest.iter().map(|p| format!("{}/", p.to_string_lossy())).collect(),
        api: format!("{}_API ", module.to_uppercase()),
        rules: fs::read_to_string(&rules).unwrap_or_default(),
        copyright: copyright(root),
        module,
    };
    // Others can't use what is private, so it isn't exported.
    let api = if first == "Private" { String::new() } else { apart.api.clone() };
    let together = Spot { name: "Together".into(), headers: dir.clone(), sources: dir.clone(), from_source: String::new(), api, ..apart.clone() };
    let split = [public, "Private"].iter().any(|d| home.join(d).is_dir());
    let plugin = home.ancestors().take_while(|a| a.starts_with(root)).any(|a| crate::project::first(a, &["uplugin"]).is_some());
    let (usual, why) = match (split, plugin) {
        (false, _) => (1, format!("{} has no Public or Private folder", apart.module)),
        (true, true) => (0, format!("{} is part of a plugin with these folders", apart.module)),
        // Someone made a folder beside those two, so that is where it goes.
        (true, false) if !named && !first.is_empty() => (1, "This folder is outside of Public and Private".into()),
        (true, false) => (0, format!("{} has these folders", apart.module)),
    };
    Ok((vec![apart, together], usual, why))
}

/// The line that the project's settings want at the top of each file.
fn copyright(root: &Path) -> String {
    let text = fs::read_to_string(root.join("Config/DefaultGame.ini")).unwrap_or_default();
    let line = text.lines().filter_map(|l| l.trim().strip_prefix("CopyrightNotice=")).next_back().unwrap_or("");
    let line = line.trim().trim_matches('"').trim_start_matches('/').trim();
    if line.is_empty() { String::new() } else { format!("// {line}") }
}

fn association(uproject: &Path) -> Option<String> {
    let text = fs::read_to_string(uproject).ok()?;
    Json::parse(text.trim_start_matches('\u{feff}'))?.get("EngineAssociation").str().map(str::to_owned)
}

/// The version of the engine, unless it was built from source.
pub fn version(uproject: &Path) -> Option<String> {
    association(uproject).filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// The folder that holds `Engine`.
pub fn engine_dir(uproject: &Path) -> Option<PathBuf> {
    let id = association(uproject)?;
    let ask = |key: &str, value: &str| {
        let out = command("reg").args(["query", key, "/v", value]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let dir = PathBuf::from(text.split("REG_SZ").nth(1)?.lines().next()?.trim());
        dir.join("Engine").is_dir().then_some(dir)
    };
    // Launcher engines first, then ones built from source.
    ask(&format!(r"HKLM\SOFTWARE\EpicGames\Unreal Engine\{id}"), "InstalledDirectory").or_else(|| ask(r"HKCU\Software\Epic Games\Unreal Engine\Builds", &id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_are_found_in_headers() {
        let t = "// UCLASS() class UNo : public UObject {}\n#define X UCLASS()\nUCLASS(meta=(ShortTooltip=\"It's :) \\\" (\"), MinimalAPI)\nclass AActor : public UObject\n{\n};\n\tUCLASS() // why: {\r\n\tclass UE_DEPRECATED(5.1, \"Use; {that}\") GAME_API UOne final\r\n\t\t: public UTwo, public IThree\r\n\t{\r\nUCLASS()\nclass UGone;\nUCLASS()\nclass UDEPRECATED_Old : public UObject {};\nUCLASS(";
        let v: Vec<_> = classes(t);
        assert_eq!(v, [("AActor".into(), "UObject".into()), ("UOne".into(), "UTwo".into())]);
        for bad in ["", "UCLASS()", "UCLASS(\"", "UCLASS()\nclass é : {", "UCLASS() /*", "UCLASS() class ("] {
            assert!(classes(bad).is_empty(), "{bad}");
        }
        let p = Path::new("E/Engine/Source/Runtime/UMG/Public/Blueprint/UserWidget.h");
        assert_eq!(public(p), Some(("UMG".into(), "Blueprint/UserWidget.h".into())));
        assert_eq!(public(Path::new("E/Public/Engine/Source/Runtime/UMG/A.h")), None);
    }

    #[test]
    fn new_classes_go_where_unreal_expects_them() {
        let root = std::env::temp_dir().join(format!("codex-spot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (f, t) in [("Source/Hero/Hero.Build.cs", "\"Core\""), ("Source/Hero/Ai/Foe.h", "UCLASS()\nclass AFoe : public AActor\n{"), ("Source/HeroEditor/HeroEditor.Build.cs", ""), ("Plugins/Kit/Kit.uplugin", ""), ("Plugins/Kit/Source/Kit/Kit.Build.cs", ""), ("Plugins/Kit/Source/Kit/Public/Ui/K.h", "UCLASS()\nclass UK : public UObject\n{"), ("Plugins/Kit/Source/Kit/Private/P.h", "UCLASS()\nclass UP : public UObject\n{"), ("Config/DefaultGame.ini", "[X]\nCopyrightNotice=\"// Me\"\n")] {
            fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            fs::write(root.join(f), t).unwrap();
        }
        let (file, index) = (root.join("Hero.uproject"), crate::files::index(&root));
        let all = |d: &str| places(&if d.is_empty() { root.clone() } else { root.join(d) }, &file, &index).unwrap();
        let of = |d: &str| {
            let (mut v, n, _) = all(d);
            v.remove(n)
        };
        let (hero, kit) = (root.join("Source/Hero"), root.join("Plugins/Kit/Source/Kit"));
        for d in ["", "Config", "Source", "Source/Hero"] {
            let s = of(d);
            assert_eq!((&s.headers, &s.sources, s.module.as_str(), s.api.as_str(), s.copyright.as_str()), (&hero, &hero, "Hero", "HERO_API ", "// Me"), "{d}");
        }
        assert_eq!(of("Source/Hero/Ai").sources, hero.join("Ai"));
        // The other way can be chosen all the same.
        let s = &all("Source/Hero/Ai").0[0];
        assert_eq!((&s.headers, &s.sources, s.from_source.as_str()), (&hero.join("Public/Ai"), &hero.join("Private/Ai"), "Ai/"));
        let s = of("Plugins/Kit");
        assert_eq!((s.headers, s.sources, s.from_source.as_str()), (kit.join("Public"), kit.join("Private"), ""));
        // It makes no difference which of the two folders one is in.
        for d in ["Public", "Private"] {
            let s = of(&format!("Plugins/Kit/Source/Kit/{d}/Ui"));
            assert_eq!((s.headers, s.sources, s.from_source.as_str(), s.api.as_str()), (kit.join("Public/Ui"), kit.join("Private/Ui"), "Ui/", "KIT_API "), "{d}");
        }
        let s = &all("Plugins/Kit/Source/Kit/Private").0[1];
        assert_eq!((&s.headers, &s.sources, s.api.as_str()), (&kit.join("Private"), &kit.join("Private"), ""));
        // A game that has the folders uses them, but not from beside them.
        fs::create_dir_all(hero.join("Private")).unwrap();
        assert_eq!((of("Source/Hero").headers, of("Source/Hero/Ai").headers), (hero.join("Public"), hero.join("Ai")));
        let own = |m: &str| own_classes(&index, m).into_iter().map(|c| format!("{} {}", c.name, c.include)).collect::<Vec<_>>();
        assert_eq!(own("Hero"), ["UK Ui/K.h", "AFoe Ai/Foe.h"]);
        assert_eq!(own("Kit"), ["UP P.h", "UK Ui/K.h", "AFoe Ai/Foe.h"]);
        assert!(places(&root, &file, &[]).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    /// Reads an engine that is on this computer: `cargo test engine -- --ignored`
    #[test]
    #[ignore]
    fn an_engine_has_what_the_plugin_lists() {
        let engine = PathBuf::from(std::env::var("UNREAL").expect("the folder that holds Engine"));
        let at = std::time::Instant::now();
        let v = scan(&engine);
        println!("{} classes in {:?}", v.len(), at.elapsed());
        let j = Json::parse(include_str!("../plugins/unreal/plugin.json")).unwrap();
        for b in ["common", "more"].iter().flat_map(|k| j.get("classes").get(k).arr()) {
            let s = |k: &str| b.get(k).str().unwrap_or("").to_owned();
            // These aren't marked like other classes.
            if ["UObject", "UStruct", "UEnum", "UInterface"].contains(&s("name").as_str()) {
                continue;
            }
            let c = v.iter().find(|c| c.name == s("name")).unwrap_or_else(|| panic!("no {}", s("name")));
            assert_eq!((c.include.clone(), c.module.clone()), (s("include"), s("module")), "{}", c.name);
            let mut above = vec![];
            let mut at = c.parent.as_str();
            loop {
                above.push(at.to_owned());
                let Some(p) = v.iter().find(|c| c.name == at) else { break };
                at = &p.parent;
            }
            let listed: Vec<_> = b.get("is").arr().iter().filter_map(|x| x.str()).collect();
            assert_eq!(above, listed, "{}", c.name);
        }
    }

    #[test]
    fn template_drops_inputs_and_outputs() {
        let p = std::env::temp_dir().join(format!("codex-{}.rsp", std::process::id()));
        fs::write(&p, "\"E:/My Game/A.cpp\"\n@\"E:/My Game/M.Shared.rsp\"\n/FI\"E:/D.h\"\n/Yu\"E:/P.h\"\n/Fp\"E:/P.pch\"\n/Fo\"E:/A.obj\"\n/experimental:log \"E:/A.sarif\"\n/sourceDependencies \"E:/A.json\"\n/D X=1").unwrap();
        assert_eq!(template(&p), ["@E:/My Game/M.Shared.rsp", "/FIE:/D.h", "/D", "X=1"]);
        fs::remove_file(p).unwrap();
        assert_eq!(args("/I \"a b\" /DX"), ["/I", "a b", "/DX"]);
    }
}
