//! Finding files in a project, and by parts of their names.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

/// Generated or tool-owned folders that are never worth showing.
const NOISE: &[&str] = &[".git", ".diversion", ".vs", ".idea", "Binaries", "Intermediate", "DerivedDataCache", "Saved", "obj", "bin", "node_modules", "target", ".cache", "__ExternalActors__", "__ExternalObjects__"];
const BINARY: &[&str] = &["uasset", "umap", "png", "jpg", "jpeg", "webp", "gif", "ico", "bmp", "tga", "psd", "fbx", "wav", "mp3", "ogg", "mp4", "ttf", "otf", "woff", "woff2", "exe", "dll", "lib", "pdb", "obj", "zip", "7z", "pak", "bin", "so", "a", "pdf", "blend", "db", "bak"];

pub fn is_noise(name: &str) -> bool {
    NOISE.iter().any(|n| n.eq_ignore_ascii_case(name))
}
pub fn is_binary(path: &Path) -> bool {
    path.extension().is_some_and(|e| BINARY.iter().any(|b| e.eq_ignore_ascii_case(b)))
}

/// Folders first, then files, both by name. Follows Windows junctions.
pub fn children(dir: &Path) -> Vec<(PathBuf, bool)> {
    // In a Rust package, `src/bin` holds programs and not what a build left.
    let show = |name: &str| crate::language::shown(dir, name);
    let mut v: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            !is_noise(&name) || show(&name)
        })
        .map(|e| {
            let p = e.path();
            let d = e.file_type().map_or(false, |t| if t.is_symlink() { p.is_dir() } else { t.is_dir() });
            (p, d)
        })
        .collect();
    v.sort_by_cached_key(|(p, d)| (!d, p.file_name().unwrap_or_default().to_string_lossy().to_lowercase()));
    v
}

pub fn index(root: &Path) -> Vec<PathBuf> {
    let (mut out, mut todo, mut seen) = (vec![], vec![root.to_path_buf()], HashSet::new());
    while let Some(dir) = todo.pop() {
        // Junctions can point back up the tree.
        if !seen.insert(fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        for (p, is_dir) in children(&dir) {
            if is_dir {
                todo.push(p);
            } else if !is_binary(&p) {
                out.push(p);
            }
        }
        if out.len() > 200_000 {
            break;
        }
    }
    out.sort();
    out
}

/// A place in a file, and its line.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// Letters must appear in order. Matches at word starts and in a row score higher.
pub fn fuzzy(query: &str, text: &str) -> Option<i32> {
    let t: Vec<char> = text.chars().collect();
    let (mut at, mut score, mut last) = (0, 0, usize::MAX);
    for q in query.chars().filter(|c| !c.is_whitespace()) {
        let i = (at..t.len()).find(|&i| t[i].eq_ignore_ascii_case(&q))?;
        let start = i == 0 || !t[i - 1].is_alphanumeric() || (t[i].is_uppercase() && t[i - 1].is_lowercase());
        score += if last != usize::MAX && i == last + 1 { 8 } else { 0 } + if start { 6 } else { 0 } - (i - at).min(10) as i32;
        last = i;
        at = i + 1;
    }
    Some(score - t.len() as i32 / 8)
}

/// File name matches beat matches spread over the folder path.
pub fn fuzzy_path(query: &str, rel: &str) -> Option<i32> {
    let name = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    let exact = name.rsplit_once('.').map_or(name, |n| n.0).eq_ignore_ascii_case(query.trim());
    fuzzy(query, name).map(|s| s + 40 + if exact { 100 } else { 0 }).or_else(|| fuzzy(query, rel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_prefers_file_names() {
        assert!(fuzzy("abc", "acb").is_none());
        let a = fuzzy_path("nav", "Web/UI/NavBar.razor").unwrap();
        assert!(a > fuzzy_path("nav", "native/assets/view.cs").unwrap());
        assert!(fuzzy_path("Doc", "src/doc.rs").unwrap() > fuzzy_path("Doc", "src/docker.rs").unwrap());
    }
}
