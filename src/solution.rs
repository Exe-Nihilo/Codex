//! The solution view: projects and folders the way the solution file, not the
//! disk, arranges them.

use crate::{files, language::Reader, project::Kind};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Group(String, Vec<Item>),
    /// Name and project file. Its folder is where that file is.
    Project(String, PathBuf),
    File(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    pub name: String,
    pub items: Vec<Item>,
    /// Every project, wherever it is in the tree.
    pub projects: Vec<(String, PathBuf)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Solution,
    Group,
    Project,
    Dependencies,
    Package,
    Dir,
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Tells rows apart and remembers which are open.
    pub key: PathBuf,
    pub name: String,
    pub hint: String,
    pub what: What,
    pub depth: usize,
    pub open: Option<bool>,
}

/// Name and attributes of each tag in an XML text. Enough for project files.
pub fn tags(text: &str) -> Vec<(String, HashMap<String, String>)> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |e| &r[e..]);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = rest[..end].trim_end_matches('/');
        let closed = rest[..end].ends_with('/');
        let name = tag.split_whitespace().next().unwrap_or("").to_owned();
        let (mut attrs, mut t) = (HashMap::new(), &tag[name.len().min(tag.len())..]);
        while let Some((k, v)) = t.split_once('=') {
            let v = v.trim_start();
            let Some(q) = v.chars().next().filter(|c| matches!(c, '"' | '\'')) else { break };
            let Some((value, more)) = v[1..].split_once(q) else { break };
            let value = value.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
            attrs.insert(k.trim().to_owned(), value);
            t = more;
        }
        if closed {
            attrs.insert("/".into(), String::new());
        }
        out.push((name, attrs));
        rest = &rest[end + 1..];
    }
    out
}

fn local(root: &Path, p: &str) -> PathBuf {
    root.join(if cfg!(windows) { p.replace('/', "\\") } else { p.replace('\\', "/") })
}

/// Flat entries with the id of what they are in, turned into a tree.
fn tree(all: &[(String, Option<String>, Item)], parent: Option<&str>, depth: usize) -> Vec<Item> {
    let mut v: Vec<Item> = all
        .iter()
        .filter(|(_, p, _)| p.as_deref() == parent && depth < 20)
        .map(|(id, _, item)| match item {
            Item::Group(n, files) => Item::Group(n.clone(), tree(all, Some(id), depth + 1).into_iter().chain(files.iter().cloned()).collect()),
            other => other.clone(),
        })
        .collect();
    v.sort_by_key(|i| match i {
        Item::Group(n, _) => (0, n.to_lowercase()),
        Item::Project(n, _) => (1, n.to_lowercase()),
        Item::File(p) => (2, p.to_string_lossy().to_lowercase()),
    });
    v
}

fn sln(text: &str, root: &Path) -> Vec<Item> {
    let mut all: Vec<(String, Option<String>, Item)> = vec![];
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with("Project(") {
            let q: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
            if let [kind, name, path, id] = q[..] {
                let folder = kind.eq_ignore_ascii_case("{2150E333-8FDC-42A3-9474-1A3956D46DE8}");
                let item = if folder { Item::Group(name.into(), vec![]) } else { Item::Project(name.into(), local(root, path)) };
                all.push((id.to_uppercase(), None, item));
            }
        } else if line.contains("Section(") {
            section = if line.contains("(SolutionItems)") { "files" } else if line.contains("(NestedProjects)") { "nested" } else { "" };
        } else if line.starts_with("End") {
            section = "";
        } else if let Some((a, b)) = line.split_once('=').map(|(a, b)| (a.trim(), b.trim())) {
            match section {
                "files" => {
                    if let Some((_, _, Item::Group(_, f))) = all.last_mut() {
                        f.push(Item::File(local(root, a)));
                    }
                }
                "nested" => {
                    if let Some(e) = all.iter_mut().find(|e| e.0 == a.to_uppercase()) {
                        e.1 = Some(b.to_uppercase());
                    }
                }
                _ => {}
            }
        }
    }
    tree(&all, None, 0)
}

fn slnx(text: &str, root: &Path) -> Vec<Item> {
    let mut all: Vec<(String, Option<String>, Item)> = vec![];
    let mut inside: Option<String> = None;
    for (name, a) in tags(text) {
        match (name.as_str(), a.get("Name"), a.get("Path")) {
            ("Folder", Some(n), _) => {
                let id = n.trim_matches('/').to_owned();
                // A nested folder may come without the ones around it.
                let parts: Vec<&str> = id.split('/').collect();
                for i in 1..=parts.len() {
                    let whole = parts[..i].join("/");
                    if !all.iter().any(|e| e.0 == whole) {
                        all.push((whole, (i > 1).then(|| parts[..i - 1].join("/")), Item::Group(parts[i - 1].into(), vec![])));
                    }
                }
                inside = (!a.contains_key("/")).then_some(id);
            }
            ("/Folder", ..) => inside = None,
            ("Project", _, Some(p)) => {
                let file = local(root, p);
                let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                all.push((p.clone(), inside.clone(), Item::Project(name, file)));
            }
            ("File", _, Some(p)) => {
                if let Some((_, _, Item::Group(_, f))) = all.iter_mut().find(|e| Some(&e.0) == inside.as_ref()) {
                    f.push(Item::File(local(root, p)));
                }
            }
            _ => {}
        }
    }
    tree(&all, None, 0)
}

fn collect(items: &[Item], out: &mut Vec<(String, PathBuf)>) {
    for i in items {
        match i {
            Item::Group(_, v) => collect(v, out),
            Item::Project(n, p) => out.push((n.clone(), p.clone())),
            Item::File(_) => {}
        }
    }
}

fn with_ext(dir: &Path, ext: &str) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == ext))
}

impl Solution {
    pub fn read(kind: &Kind, root: &Path) -> Self {
        let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let (name, items) = match kind {
            Kind::Plugin { file: solution, .. } if kind.reader() == Some(Reader::DotNet) => {
                let text = fs::read_to_string(solution).unwrap_or_default();
                let items = match solution.extension().and_then(|e| e.to_str()) {
                    Some("sln") => sln(&text, root),
                    Some("slnx") => slnx(&text, root),
                    _ => vec![Item::Project(stem(solution), solution.clone())],
                };
                (stem(solution), items)
            }
            Kind::Plugin { file: uproject, .. } if kind.reader() == Some(Reader::Unreal) => {
                let name = stem(uproject);
                // Plugins may sit in folders of their own.
                let dirs = |d: &Path| files::children(d).into_iter().filter(|c| c.1).map(|c| c.0).collect::<Vec<_>>();
                let mut plugins = vec![];
                for d in dirs(&root.join("Plugins")) {
                    match with_ext(&d, "uplugin") {
                        Some(f) => plugins.push(Item::Project(stem(&f), f)),
                        None => {
                            let v: Vec<_> = dirs(&d).iter().filter_map(|d| with_ext(d, "uplugin")).map(|f| Item::Project(stem(&f), f)).collect();
                            if !v.is_empty() {
                                plugins.push(Item::Group(d.file_name().unwrap_or_default().to_string_lossy().into_owned(), v));
                            }
                        }
                    }
                }
                let mut v = vec![Item::Project(name.clone(), uproject.clone())];
                if !plugins.is_empty() {
                    v.push(Item::Group("Plugins".into(), plugins));
                }
                (name, v)
            }
            Kind::Plugin { plugin, file, .. } => {
                let mut v = vec![Item::Project(stem(root), file.clone())];
                // Parts of the project, and other projects beside it.
                let mut more = vec![];
                if let Some(p) = &plugin.project {
                    more = p.reader.map_or(vec![], |r| r.members(root));
                    more.extend(files::children(root).into_iter().filter(|c| c.1).filter_map(|c| p.find(&c.0)));
                }
                more.sort();
                more.dedup();
                v.extend(more.into_iter().map(|f| Item::Project(stem(f.parent().unwrap_or(&f)), f)));
                (stem(root), v)
            }
            Kind::Folder => (root.file_name().unwrap_or_default().to_string_lossy().into_owned(), vec![]),
        };
        let mut projects = vec![];
        collect(&items, &mut projects);
        Self { name, items, projects }
    }

    /// The rows to show. `list` reads a folder, `open` holds the open rows.
    pub fn rows(&self, root: &Path, open: &HashSet<PathBuf>, list: &mut dyn FnMut(&Path) -> Vec<(PathBuf, bool)>) -> Vec<Row> {
        let n = self.projects.len();
        let mut out = vec![Row { key: root.into(), name: self.name.clone(), hint: format!("{n} project{}", if n == 1 { "" } else { "s" }), what: What::Solution, depth: 0, open: Some(open.contains(root)) }];
        if open.contains(root) {
            self.items(&self.items, root, 1, open, list, &mut out);
        }
        out
    }

    fn items(&self, items: &[Item], at: &Path, depth: usize, open: &HashSet<PathBuf>, list: &mut dyn FnMut(&Path) -> Vec<(PathBuf, bool)>, out: &mut Vec<Row>) {
        for i in items {
            match i {
                Item::Group(name, kids) => {
                    let key = group_key(at, name);
                    let on = open.contains(&key);
                    out.push(Row { key: key.clone(), name: name.clone(), hint: String::new(), what: What::Group, depth, open: Some(on) });
                    if on {
                        self.items(kids, &key, depth + 1, open, list, out);
                    }
                }
                Item::File(p) => out.push(file_row(p, depth, None)),
                Item::Project(name, file) => {
                    let on = open.contains(file);
                    let gone = !file.is_file();
                    out.push(Row { key: file.clone(), name: name.clone(), hint: if gone { "missing".into() } else { String::new() }, what: What::Project, depth, open: Some(on) });
                    if on {
                        self.project(file, depth + 1, open, list, out);
                    }
                }
            }
        }
    }

    fn project(&self, file: &Path, depth: usize, open: &HashSet<PathBuf>, list: &mut dyn FnMut(&Path) -> Vec<(PathBuf, bool)>, out: &mut Vec<Row>) {
        let Some(dir) = file.parent() else { return };
        let ext = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let reader = crate::language::project_file(file).and_then(|p| Some(p.project.as_ref()?.reader));
        if matches!(ext.as_str(), "csproj" | "fsproj") || reader == Some(Some(Reader::Cargo)) {
            let key = file.join(":dependencies");
            let on = open.contains(&key);
            out.push(Row { key: key.clone(), name: "Dependencies".into(), hint: String::new(), what: What::Dependencies, depth, open: Some(on) });
            if on {
                for (name, version) in dependencies(file) {
                    out.push(Row { key: key.join(&name), name, hint: version, what: What::Package, depth: depth + 1, open: None });
                }
            }
        }
        let others: HashSet<&Path> = self.projects.iter().filter(|p| p.1 != file).filter_map(|p| p.1.parent()).filter(|p| *p != dir).collect();
        // Packages of a workspace have rows of their own, and folders that hold
        // nothing else need none. A solution says itself what to show.
        let tidy = reader.is_some_and(|r| !matches!(r, Some(Reader::DotNet | Reader::Unreal)));
        let list: &mut dyn FnMut(&Path) -> Vec<(PathBuf, bool)> = &mut |d: &Path| {
            let mut v = list(d);
            if tidy {
                v.retain(|(p, dir)| !dir || !others.contains(p.as_path()) && !(others.iter().any(|o| o.starts_with(p)) && list(p).iter().all(|c| others.contains(c.0.as_path()))));
            }
            v
        };
        let kids: Vec<_> = list(dir)
            .into_iter()
            .filter(|(p, is_dir)| {
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                match ext.as_str() {
                    // This one shares its folder with the whole solution.
                    "dcproj" => !is_dir && (name.starts_with("docker-compose") || name == ".dockerignore") && p != file,
                    "uproject" => !(*is_dir && matches!(name.as_str(), "content" | "plugins")),
                    "uplugin" => !(*is_dir && name == "content"),
                    _ => p != file && !others.contains(p.as_path()),
                }
            })
            .collect();
        nested(kids, depth, open, list, out);
    }

    /// Opens everything around a file, so that its row exists.
    pub fn reveal(&self, root: &Path, file: &Path, open: &mut HashSet<PathBuf>) {
        fn walk(items: &[Item], at: &Path, project: &Path, open: &mut HashSet<PathBuf>) -> bool {
            items.iter().any(|i| match i {
                Item::Group(n, kids) => {
                    let key = group_key(at, n);
                    let found = walk(kids, &key, project, open);
                    if found {
                        open.insert(key);
                    }
                    found
                }
                Item::Project(_, p) => p == project,
                Item::File(_) => false,
            })
        }
        open.insert(root.into());
        // The project deepest in the tree is the one it belongs to.
        if let Some((_, p)) = self.projects.iter().filter(|p| p.1.parent().is_some_and(|d| file.starts_with(d))).max_by_key(|p| p.1.components().count()) {
            walk(&self.items, root, p, open);
            open.insert(p.clone());
        }
        open.extend(file.ancestors().skip(1).take_while(|a| a.starts_with(root)).map(Path::to_path_buf));
        // It may be tucked under another file.
        if let Some(over) = file.parent().and_then(|d| under(file, files::children(d).iter().filter(|c| !c.1).map(|c| c.0.as_path()))) {
            open.insert(over);
        }
    }
}

fn group_key(at: &Path, name: &str) -> PathBuf {
    at.join(format!(":{name}"))
}

fn file_row(p: &Path, depth: usize, open: Option<bool>) -> Row {
    Row { key: p.into(), name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), hint: String::new(), what: What::File, depth, open }
}

/// The file this one belongs to: `A.razor` for `A.razor.css`,
/// `appsettings.json` for `appsettings.Development.json`.
fn under<'a>(file: &Path, others: impl Iterator<Item = &'a Path>) -> Option<PathBuf> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let f = name(file);
    others
        .filter(|o| *o != file)
        .filter(|o| {
            let o = name(o);
            let whole = f.strip_prefix(&o).is_some_and(|r| r.starts_with('.'));
            whole || o.rsplit_once('.').is_some_and(|(stem, ext)| matches!(ext, "json" | "yml" | "yaml" | "config") && f.strip_prefix(stem).is_some_and(|r| r.starts_with('.') && r.ends_with(&format!(".{ext}")) && r.matches('.').count() == 2))
        })
        .max_by_key(|o| name(o).len())
        .map(Path::to_path_buf)
}

/// The rows of a folder, with companion files under the ones they belong to.
fn nested(kids: Vec<(PathBuf, bool)>, depth: usize, open: &HashSet<PathBuf>, list: &mut dyn FnMut(&Path) -> Vec<(PathBuf, bool)>, out: &mut Vec<Row>) {
    let plain: Vec<PathBuf> = kids.iter().filter(|c| !c.1).map(|c| c.0.clone()).collect();
    let over: Vec<Option<PathBuf>> = kids.iter().map(|(p, dir)| if *dir { None } else { under(p, plain.iter().map(PathBuf::as_path)) }).collect();
    for (n, (p, is_dir)) in kids.iter().enumerate() {
        if *is_dir {
            let on = open.contains(p);
            out.push(Row { what: What::Dir, open: Some(on), ..file_row(p, depth, None) });
            if on && depth < 40 {
                let v = list(p);
                nested(v, depth + 1, open, list, out);
            }
        } else if over[n].is_none() {
            // Everything below it, one level is enough.
            let mine: Vec<&PathBuf> = kids.iter().zip(&over).filter(|(k, _)| !k.1).filter(|(k, _)| top(&k.0, &kids, &over) == *p && k.0 != *p).map(|(k, _)| &k.0).collect();
            let on = open.contains(p);
            out.push(file_row(p, depth, (!mine.is_empty()).then_some(on)));
            if on {
                out.extend(mine.into_iter().map(|m| file_row(m, depth + 1, None)));
            }
        }
    }
}

fn top(p: &Path, kids: &[(PathBuf, bool)], over: &[Option<PathBuf>]) -> PathBuf {
    let mut at = p.to_path_buf();
    for _ in 0..8 {
        match kids.iter().position(|k| k.0 == at).and_then(|i| over[i].clone()) {
            Some(o) => at = o,
            None => break,
        }
    }
    at
}

/// The plain folder view, as it is on disk.
pub fn folder_rows(dir: &Path, depth: usize, open: &HashSet<PathBuf>, list: &mut dyn FnMut(&Path) -> Vec<(PathBuf, bool)>, out: &mut Vec<Row>) {
    for (p, is_dir) in list(dir) {
        let on = is_dir && open.contains(&p);
        out.push(Row { what: if is_dir { What::Dir } else { What::File }, ..file_row(&p, depth, is_dir.then_some(on)) });
        if on && depth < 40 {
            folder_rows(&p, depth + 1, open, list, out);
        }
    }
}

/// Packages and projects a project file asks for, with versions.
pub fn dependencies(file: &Path) -> Vec<(String, String)> {
    let text = fs::read_to_string(file).unwrap_or_default();
    let mut v: Vec<(String, String)> = if file.extension().is_some_and(|e| e == "toml") {
        crate::settings::parse_loose(&text).into_iter().filter(|(s, ..)| s.ends_with("dependencies")).map(|(_, k, v)| (k, if v.starts_with('{') { String::new() } else { v })).collect()
    } else {
        tags(&text)
            .into_iter()
            .filter_map(|(n, a)| match n.as_str() {
                "PackageReference" => Some((a.get("Include")?.clone(), a.get("Version").cloned().unwrap_or_default())),
                "ProjectReference" => Some((a.get("Include")?.replace('\\', "/").rsplit('/').next()?.rsplit_once('.')?.0.to_owned(), "project".into())),
                _ => None,
            })
            .collect()
    };
    v.sort_by_key(|(n, v)| (v != "project", n.to_lowercase()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLN: &str = r#"
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Web", "Web\Web.csproj", "{A}"
EndProject
Project("{2150E333-8FDC-42A3-9474-1A3956D46DE8}") = "Items", "Items", "{B}"
	ProjectSection(SolutionItems) = preProject
		.env = .env
	EndProjectSection
EndProject
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Lib", "libs\Lib\Lib.csproj", "{C}"
EndProject
Global
	GlobalSection(NestedProjects) = preSolution
		{C} = {B}
	EndGlobalSection
EndGlobal"#;

    #[test]
    fn both_solution_formats_mean_the_same() {
        let root = Path::new("/r");
        let want = vec![Item::Group("Items".into(), vec![Item::Project("Lib".into(), local(root, "libs/Lib/Lib.csproj")), Item::File(root.join(".env"))]), Item::Project("Web".into(), local(root, "Web/Web.csproj"))];
        assert_eq!(sln(SLN, root), want);
        let x = r#"<Solution><!-- <Project Path="no.csproj"/> --><Folder Name="/Items/"><File Path=".env" /><Project Path="libs/Lib/Lib.csproj" /></Folder><Project Path="Web/Web.csproj"><Platform /></Project></Solution>"#;
        assert_eq!(slnx(x, root), want);
        for bad in ["", "<", "<a b", "<a b=>", "<a b='", "Project(\"", "\u{feff}<é a='é'/>"] {
            sln(bad, root);
            slnx(bad, root);
        }
    }

    #[test]
    fn companions_go_under_their_file() {
        let v: Vec<PathBuf> = ["Nav.razor", "Nav.razor.css", "Nav.razor.cs", "appsettings.json", "appsettings.Development.json", "Navigation.cs", "a.cs", "a.b.cs"].iter().map(PathBuf::from).collect();
        let of = |n: &str| under(Path::new(n), v.iter().map(PathBuf::as_path)).map(|p| p.display().to_string());
        assert_eq!(of("Nav.razor.css").as_deref(), Some("Nav.razor"));
        assert_eq!(of("appsettings.Development.json").as_deref(), Some("appsettings.json"));
        assert!(["Nav.razor", "Navigation.cs", "a.b.cs", "appsettings.json"].iter().all(|n| of(n).is_none()));
        let (mut out, mut open) = (vec![], HashSet::new());
        let kids: Vec<_> = v.iter().map(|p| (p.clone(), false)).collect();
        nested(kids.clone(), 0, &open, &mut |_| vec![], &mut out);
        assert_eq!(out.len(), 5);
        open.insert("Nav.razor".into());
        out.clear();
        nested(kids, 0, &open, &mut |_| vec![], &mut out);
        assert_eq!((out.len(), out[1].depth, out[0].open), (7, 1, Some(true)));
    }

    #[test]
    fn a_file_can_be_revealed() {
        let dir = std::env::temp_dir().join(format!("codex-sln-{}", std::process::id()));
        for d in ["Web/Pages", "libs/Lib"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        for (f, t) in [("All.sln", SLN), ("Web/Web.csproj", "<Project><ItemGroup><PackageReference Include=\"Z\" Version=\"1\"/><ProjectReference Include=\"..\\libs\\Lib\\Lib.csproj\"/></ItemGroup></Project>"), ("Web/Pages/A.razor", ""), ("Web/Pages/A.razor.css", ""), ("libs/Lib/Lib.csproj", ""), ("libs/Lib/L.cs", "")] {
            fs::write(dir.join(f), t).unwrap();
        }
        let s = Solution::read(&crate::project::detect(&dir), &dir);
        assert_eq!((s.name.as_str(), s.projects.len()), ("All", 2));
        for f in ["Web/Pages/A.razor.css", "libs/Lib/L.cs"] {
            let (f, mut open) = (local(&dir, f), HashSet::new());
            s.reveal(&dir, &f, &mut open);
            assert!(s.rows(&dir, &open, &mut files::children).iter().any(|r| r.key == f), "{}", f.display());
        }
        assert_eq!(dependencies(&dir.join("Web/Web.csproj")), [("Lib".into(), "project".into()), ("Z".into(), "1".into())]);
        fs::remove_dir_all(dir).unwrap();
    }
}
