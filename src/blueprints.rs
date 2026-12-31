//! Which Blueprints and other assets mention something from C++. Assets are
//! binary, but each has a list of all the names in it near its start, as plain
//! text. Only that is read, and nothing is ever written to them.

use crate::{
    app::{App, Bottom, Msg, same},
    doc::Doc,
    files::{self, Hit},
    language::Reader,
    look,
    project,
    theme::Theme,
};
use eframe::egui::{RichText, ScrollArea, Ui};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicUsize, Ordering}},
    time::UNIX_EPOCH,
};

// ---- reading assets ----

/// The end of the entry at `i` of a list of names, and its text if that is
/// plain: a length, the text with a zero at its end, and two short hashes.
fn entry(b: &[u8], i: usize) -> Option<(usize, &[u8])> {
    let n = i32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?);
    let from = i + 4;
    if (2..=1025).contains(&n) {
        let text = b.get(from..from + n as usize)?;
        let (zero, text) = text.split_last()?;
        let plain = *zero == 0 && text.iter().all(|c| *c >= 32);
        plain.then_some((from + n as usize + 4, text))
    } else if (-1025..=-2).contains(&n) {
        // Two bytes for each letter: never something from C++.
        let end = from + n.unsigned_abs() as usize * 2;
        (b.get(end - 2..end)? == [0, 0]).then_some((end + 4, &[]))
    } else {
        None
    }
}

/// Whether a name can be something from C++.
fn useful(n: &[u8]) -> bool {
    let code = |n: &[u8]| n.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_');
    n.len() > 1 && n.len() < 128 && match n.strip_prefix(b"/Script/") {
        Some(module) => code(module),
        None => code(n) && !n[0].is_ascii_digit(),
    }
}

/// All names in an asset that can come from C++, in small letters because Unreal
/// doesn't tell them apart, and whether it is a Blueprint.
fn names(f: &mut (impl Read + Seek)) -> std::io::Result<(Vec<String>, bool)> {
    const PART: usize = 64 * 1024;
    let mut b = vec![];
    let more = |f: &mut dyn Read, b: &mut Vec<u8>| f.take(PART.max(b.len()) as u64).read_to_end(b);
    more(f, &mut b)?;
    // Four in a row can't be there by accident.
    let row = |i: usize| (0..4).try_fold(i, |i, _| entry(&b, i).map(|e| e.0)).is_some();
    let Some(mut i) = (0..b.len()).find(|i| row(*i)) else { return Ok((vec![], false)) };
    let mut out = HashSet::new();
    loop {
        // The next may go on in the part that isn't read yet.
        if b.len() < i + 2100 && more(f, &mut b)? > 0 {
            continue;
        }
        let Some((end, name)) = entry(&b, i) else { break };
        if useful(name) {
            out.insert(String::from_utf8_lossy(name).to_ascii_lowercase());
        }
        i = end;
    }
    // Blueprints also say which C++ class they come from in the end, but as a
    // text elsewhere. Those made from other Blueprints don't have it as a name.
    let mut blueprint = false;
    if out.iter().any(|n| n.ends_with("blueprintgeneratedclass")) {
        f.seek(SeekFrom::Start(0))?;
        b.clear();
        f.read_to_end(&mut b)?;
        const TAG: &[u8] = b"NativeParentClass\0";
        // The name of the tag may be a name as well.
        let mut at = 0;
        while let Some(i) = b[at..].windows(TAG.len()).position(|w| w == TAG).map(|i| at + i + TAG.len()) {
            at = i;
            // /Script/CoreUObject.Class'/Script/Game.Hero'
            let Some(n) = b.get(i..i + 4).map(|n| i32::from_le_bytes(n.try_into().unwrap())).filter(|n| (8..1025).contains(n)) else { continue };
            let Some(text) = b.get(i + 4..i + 3 + n as usize).map(String::from_utf8_lossy) else { continue };
            let class = text.trim_end_matches('\'').rsplit('\'').next().unwrap_or("").to_ascii_lowercase();
            if let Some((module, class)) = class.split_once('.').filter(|c| c.0.starts_with("/script/")) {
                blueprint = true;
                out.extend([module.to_owned(), class.to_owned()]);
                break;
            }
        }
    }
    Ok((out.into_iter().collect(), blueprint))
}

#[derive(Clone, Debug)]
struct Asset {
    path: PathBuf,
    /// When it was written and how long it is.
    stamp: (u64, u64),
    blueprint: bool,
    names: Vec<u32>,
}

#[derive(Default)]
struct Store {
    assets: Vec<Asset>,
    names: Vec<String>,
    ids: HashMap<String, u32>,
    /// The assets that have each name, in order.
    having: Vec<Vec<u32>>,
}

/// Every asset below a folder.
fn list(dir: &Path, out: &mut Vec<(PathBuf, (u64, u64))>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, Ok(kind)) = (e.path(), e.file_type()) else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            if !files::is_noise(&name) || name.starts_with("__External") {
                list(&p, out);
            }
        } else if (name.ends_with(".uasset") || name.ends_with(".umap")) && let Ok(m) = e.metadata() {
            let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis() as u64);
            out.push((p, (time, m.len())));
        }
    }
}

impl Store {
    fn new(all: Vec<(PathBuf, (u64, u64), bool, Vec<String>)>) -> Self {
        let mut s = Self::default();
        for (n, (path, stamp, blueprint, names)) in all.into_iter().enumerate() {
            let ids = names.into_iter().map(|name| {
                let next = s.names.len() as u32;
                let id = *s.ids.entry(name).or_insert_with_key(|name| {
                    s.names.push(name.clone());
                    s.having.push(vec![]);
                    next
                });
                s.having[id as usize].push(n as u32);
                id
            });
            let names = ids.collect();
            s.assets.push(Asset { path, stamp, blueprint, names });
        }
        s
    }

    fn having(&self, name: &str) -> &[u32] {
        self.ids.get(name).map_or(&[], |i| &self.having[*i as usize])
    }

    /// Looks at what is new or changed since. None: nothing is.
    fn refresh(&self, root: &Path) -> Option<Self> {
        let mut found = vec![];
        for d in ["Content", "Plugins"] {
            list(&root.join(d), &mut found);
        }
        found.sort();
        let known: HashMap<&Path, &Asset> = self.assets.iter().map(|a| (a.path.as_path(), a)).collect();
        let old = |f: &(PathBuf, (u64, u64))| known.get(f.0.as_path()).filter(|a| a.stamp == f.1);
        let new: Vec<_> = found.iter().filter(|f| old(f).is_none()).collect();
        if new.is_empty() && found.len() == self.assets.len() {
            return None;
        }
        // Reading waits for the disk more than it works, but leaves room for others.
        let (next, threads) = (AtomicUsize::new(0), std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8)));
        let mut read: HashMap<usize, (Vec<String>, bool)> = std::thread::scope(|s| {
            let work = || {
                let mut v = vec![];
                while let Some((n, f)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|n| Some((n, new.get(n)?))) {
                    // One that Unreal writes right now is looked at the next time.
                    if let Ok(r) = File::open(&f.0).and_then(|mut f| names(&mut f)) {
                        v.push((n, r));
                    }
                }
                v
            };
            let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
            all.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
        });
        let places: HashMap<PathBuf, usize> = new.iter().enumerate().map(|(n, f)| (f.0.clone(), n)).collect();
        let all = found.iter().map(|f| match old(f) {
            Some(a) => (f.0.clone(), f.1, a.blueprint, a.names.iter().map(|n| self.names[*n as usize].clone()).collect()),
            None => match places.get(&f.0).and_then(|n| read.remove(n)) {
                Some((names, blueprint)) => (f.0.clone(), f.1, blueprint, names),
                None => (f.0.clone(), (0, 0), false, vec![]),
            },
        });
        Some(Self::new(all.collect()))
    }

    /// Lines of text: all names, an empty line, and each asset with the numbers
    /// of its names.
    fn save(&self, file: &Path, root: &Path) -> std::io::Result<()> {
        let mut t = format!("{HEAD}\n{}\n\n", self.names.join("\n"));
        for a in &self.assets {
            let Some(path) = a.path.strip_prefix(root).ok().and_then(Path::to_str) else { continue };
            t += &format!("{path}\t{}\t{}\t{}\t", a.stamp.0, a.stamp.1, a.blueprint as u8);
            for n in &a.names {
                t += &format!("{n:x} ");
            }
            t.push('\n');
        }
        fs::create_dir_all(file.parent().unwrap_or(root))?;
        // Another window may read it now.
        let new = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&new, t)?;
        fs::rename(new, file)
    }

    fn load(file: &Path, root: &Path) -> Option<Self> {
        let t = fs::read_to_string(file).ok()?;
        let (names, assets) = t.strip_prefix(HEAD)?.strip_prefix('\n')?.split_once("\n\n")?;
        let names: Vec<&str> = names.lines().collect();
        let asset = |l: &str| {
            let mut p = l.split('\t');
            let (path, time, len, blueprint) = (root.join(p.next()?), p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()? == "1");
            let v = p.next()?.split_whitespace().map(|n| Some(names.get(usize::from_str_radix(n, 16).ok()?)?.to_string())).collect::<Option<_>>()?;
            Some((path, (time, len), blueprint, v))
        };
        Some(Self::new(assets.lines().map(asset).collect::<Option<_>>()?))
    }
}

/// To be changed whenever other names are kept.
const HEAD: &str = "Names in assets 1";

// ---- reading headers ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Type,
    Function,
    Property,
}

/// Something in C++ that Unreal knows.
#[derive(Clone, Debug, PartialEq)]
pub struct Decl {
    kind: Kind,
    pub name: String,
    /// The one it is in.
    class: Option<String>,
    /// Where it begins with its macro, and the line and byte of its name.
    line: usize,
    at: (usize, usize),
}

/// Text without comments and what is in quotes, all else in its place.
fn bare(text: &str) -> Vec<u8> {
    let mut b = text.as_bytes().to_vec();
    let mut i = 0;
    while i < b.len() {
        let end = match (b[i], b.get(i + 1)) {
            (b'/', Some(b'/')) => i + b[i..].iter().take_while(|c| **c != b'\n').count(),
            (b'/', Some(b'*')) => (i + 3..b.len()).find(|n| b[*n] == b'/' && b[n - 1] == b'*').map_or(b.len(), |n| n + 1),
            (q @ (b'"' | b'\''), _) if q == b'"' || i == 0 || !b[i - 1].is_ascii_alphanumeric() => {
                let mut n = i + 1;
                while n < b.len() && b[n] != q && b[n] != b'\n' {
                    n += 1 + (b[n] == b'\\') as usize;
                }
                (n + 1).min(b.len())
            }
            _ => {
                i += 1;
                continue;
            }
        };
        b[i..end].iter_mut().filter(|c| **c != b'\n').for_each(|c| *c = b' ');
        i = end;
    }
    b
}

fn letter(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The end of what is in brackets from `i`.
fn past(b: &[u8], i: usize, [open, close]: [u8; 2]) -> usize {
    let mut depth = 0;
    for (n, c) in b.iter().enumerate().skip(i) {
        if *c == open {
            depth += 1;
        } else if *c == close {
            depth -= 1;
            if depth == 0 {
                return n + 1;
            }
        }
    }
    b.len()
}

/// All that a header declares for Unreal, and the parents of its classes.
fn declared(text: &str) -> (Vec<Decl>, Vec<(String, Vec<String>)>) {
    let b = bare(text);
    let starts: Vec<usize> = std::iter::once(0).chain(b.iter().enumerate().filter(|c| *c.1 == b'\n').map(|c| c.0 + 1)).collect();
    let line = |i: usize| starts.partition_point(|s| *s <= i) - 1;
    let place = |i: usize| (line(i), i - starts[line(i)]);
    let text = |r: std::ops::Range<usize>| String::from_utf8_lossy(&b[r]).into_owned();
    let (mut out, mut parents) = (vec![], vec![]);
    // The classes around it, and how deep in brackets each is.
    let (mut within, mut depth): (Vec<(String, usize)>, usize) = (vec![], 0);
    let (mut next, mut mark, mut before) = (None, None, String::new());
    let mut i = 0;
    // The last word that ends before a sign that ends a declaration.
    let find = |mut i: usize, function: bool| {
        let mut last: Option<std::ops::Range<usize>> = None;
        while i < b.len() {
            match b[i] {
                b'(' if function && last.is_some() => return last,
                b'(' => i = past(&b, i, *b"()"),
                b'<' => i = past(&b, i, *b"<>"),
                b':' if b.get(i + 1) == Some(&b':') => i += 2,
                b';' | b'=' | b'{' | b'}' | b'[' | b':' => return last.filter(|_| !function),
                c if letter(c) => {
                    let end = i + b[i..].iter().take_while(|c| letter(**c)).count();
                    if text(i..end) != "UE_DEPRECATED" {
                        last = Some(i..end);
                    } else {
                        i = past(&b, end, *b"()");
                        continue;
                    }
                    i = end;
                }
                _ => i += 1,
            }
        }
        None
    };
    while i < b.len() {
        match b[i] {
            b'{' => {
                if let Some(name) = next.take() {
                    within.push((name, depth));
                }
                depth += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                if within.last().is_some_and(|w| w.1 == depth) {
                    within.pop();
                }
            }
            c if letter(c) => {
                let end = i + b[i..].iter().take_while(|c| letter(**c)).count();
                let word = text(i..end);
                let open = end + b[end..].iter().take_while(|c| c.is_ascii_whitespace()).count();
                let called = b.get(open) == Some(&b'(');
                let own_line = b[starts[line(i)]..i].iter().all(u8::is_ascii_whitespace);
                match word.as_str() {
                    "UCLASS" | "USTRUCT" | "UENUM" | "UINTERFACE" if called && own_line => {
                        mark = Some(line(i));
                        i = past(&b, open, *b"()");
                        continue;
                    }
                    "UFUNCTION" | "UPROPERTY" if called && own_line => {
                        let from = past(&b, open, *b"()");
                        let function = word == "UFUNCTION";
                        if let Some(r) = find(from, function) {
                            let kind = if function { Kind::Function } else { Kind::Property };
                            out.push(Decl { kind, name: text(r.clone()), class: within.last().map(|w| w.0.clone()), line: line(i), at: place(r.start) });
                        }
                        i = from;
                        continue;
                    }
                    "class" | "struct" | "enum" if !(word != "enum" && before == "enum") => {
                        // Up to its body. Anything else is no definition.
                        let stop = end + b[end..].iter().take_while(|c| !b"{;()>=".contains(c)).count();
                        // One like alignas(16) may be in between.
                        let stop = if b.get(stop) == Some(&b'(') && mark.is_some() { stop + b[stop..].iter().take_while(|c| !b"{;".contains(c)).count() } else { stop };
                        if b.get(stop) == Some(&b'{') || b.get(stop) == Some(&b'>') && b[stop..].iter().find(|c| b"{;(".contains(c)) == Some(&b'{') && b[end..stop].contains(&b':') {
                            let stop = stop + b[stop..].iter().take_while(|c| **c != b'{').count();
                            let head = end + b[end..stop].iter().position(|c| *c == b':').unwrap_or(stop - end);
                            let mut names = vec![];
                            let mut n = end;
                            while n < head {
                                let e = n + b[n..head].iter().take_while(|c| letter(**c)).count();
                                if e == n {
                                    n = if b[n] == b'(' { past(&b, n, *b"()") } else { n + 1 };
                                } else {
                                    names.push(n..e);
                                    n = e;
                                }
                            }
                            if let Some(r) = names.into_iter().rfind(|r| !["final", "class", "struct"].contains(&text(r.clone()).as_str())) {
                                let name = text(r.clone());
                                if word != "enum" {
                                    let of = text(head..stop);
                                    let of = of.trim_start_matches(':').split(',').filter_map(|p| p.split('<').next()?.split(|c: char| !c.is_alphanumeric() && c != '_').rfind(|w| !w.is_empty()).map(str::to_owned));
                                    parents.push((name.clone(), of.collect()));
                                    next = Some(name.clone());
                                }
                                if let Some(line) = mark.take() {
                                    out.push(Decl { kind: Kind::Type, name, class: None, line, at: place(r.start) });
                                }
                            }
                            before.clear();
                            i = stop;
                            continue;
                        }
                    }
                    _ => {}
                }
                before = word;
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    (out, parents)
}

/// What Unreal calls a class or struct: without its first letter.
fn short(name: &str) -> String {
    let mut c = name.chars();
    let prefix = matches!(c.next(), Some('A' | 'U' | 'F' | 'I')) && c.next().is_some_and(char::is_uppercase);
    name[prefix as usize..].to_ascii_lowercase()
}

/// `_Implementation` and such belong to the function without it.
pub fn plain(name: &str) -> &str {
    ["_Implementation", "_Validate"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name)
}

// ---- both together ----

#[derive(Default)]
pub struct Assets {
    store: Arc<Store>,
    decls: Vec<(PathBuf, Decl)>,
    /// The assets that have to do with each class or one made from it.
    classes: HashMap<String, Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mention {
    pub path: PathBuf,
    pub blueprint: bool,
}

/// What the assets that mention a name are called, and how many.
pub struct Mentions {
    pub name: String,
    pub list: Vec<Mention>,
}

/// "3 Blueprints and 1 other asset".
pub fn count(v: &[Mention]) -> String {
    let blue = v.iter().filter(|m| m.blueprint).count();
    let some = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    match (blue, v.len() - blue) {
        (b, 0) => some(b, "Blueprint"),
        (0, o) => some(o, "asset"),
        (b, o) => format!("{} and {}", some(b, "Blueprint"), some(o, "other asset")),
    }
}

/// The level that something placed in it is saved for, in a file of its own.
fn level(path: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = path.components().collect();
    let i = parts.iter().position(|p| p.as_os_str().to_string_lossy().starts_with("__External"))?;
    // What follows is …/Maps/Arena/5/AB/NAME.uasset.
    let to = parts.len().checked_sub(3).filter(|n| *n > i + 1)?;
    Some(parts[..i].iter().chain(&parts[i + 1..to]).collect::<PathBuf>().with_extension("umap"))
}

impl Assets {
    fn new(store: Arc<Store>, headers: &[PathBuf], modules: &[(PathBuf, String)]) -> Self {
        let (mut decls, mut own, mut below) = (vec![], HashMap::<String, String>::new(), HashMap::<String, Vec<String>>::new());
        for h in headers {
            let Ok(text) = fs::read(h) else { continue };
            let (d, parents) = declared(&String::from_utf8_lossy(&text));
            let module = modules.iter().filter(|m| h.starts_with(&m.0)).max_by_key(|m| m.0.components().count()).map_or(String::new(), |m| format!("/script/{}", m.1.to_ascii_lowercase()));
            for (name, of) in parents {
                for p in of {
                    below.entry(p).or_default().push(name.clone());
                }
                own.insert(name, module.clone());
            }
            for e in d.iter().filter(|d| d.kind == Kind::Type) {
                own.insert(e.name.clone(), module.clone());
            }
            decls.extend(d.into_iter().map(|d| (h.clone(), d)));
        }
        // Another module may have something with the same name.
        let direct: HashMap<&String, Vec<u32>> = own.iter().map(|(name, module)| {
            let with: HashSet<_> = store.having(module).iter().collect();
            (name, store.having(&short(name)).iter().filter(|a| with.contains(a)).copied().collect())
        }).collect();
        let mut classes = HashMap::new();
        for name in own.keys() {
            let (mut all, mut todo, mut seen) = (vec![], vec![name], HashSet::new());
            while let Some(c) = todo.pop() {
                if seen.insert(c) {
                    all.extend(direct.get(c).into_iter().flatten().copied());
                    todo.extend(below.get(c).into_iter().flatten());
                }
            }
            all.sort_unstable();
            all.dedup();
            classes.insert(name.clone(), all);
        }
        let types = direct.into_iter().map(|(n, v)| (format!("={n}"), v)).collect::<Vec<_>>();
        classes.extend(types);
        Self { store, decls, classes }
    }

    pub fn mentions(&self, d: &Decl) -> Vec<Mention> {
        let found: Vec<u32> = if d.kind == Kind::Type {
            self.classes.get(&format!("={}", d.name)).cloned().unwrap_or_default()
        } else {
            let name = d.name.to_ascii_lowercase();
            // Unreal keeps the number of Name_2 elsewhere.
            let base = name.rsplit_once('_').filter(|(_, n)| *n == "0" || !n.starts_with('0') && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).map(|n| n.0);
            let of = d.class.as_ref().and_then(|c| self.classes.get(c)).map_or(&[][..], |v| v);
            let mut v: Vec<u32> = [Some(name.as_str()), base].into_iter().flatten().flat_map(|n| self.store.having(n)).filter(|a| of.binary_search(a).is_ok()).copied().collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        let mut v: Vec<Mention> = found.into_iter().map(|n| &self.store.assets[n as usize]).map(|a| Mention { path: level(&a.path).unwrap_or(a.path.clone()), blueprint: a.blueprint }).collect();
        v.sort_by(|a, b| (!a.blueprint, a.path.file_name(), &a.path).cmp(&(!b.blueprint, b.path.file_name(), &b.path)));
        v.dedup();
        v
    }

    /// What has this name, in this file if one is given.
    fn named<'a>(&'a self, name: &str, file: Option<&'a Path>) -> impl Iterator<Item = &'a Decl> {
        let name = plain(name).to_owned();
        // Of an interface, Unreal knows the class with the other letter.
        let other = name.strip_prefix('I').map(|n| format!("U{n}"));
        self.decls.iter().filter(move |(p, d)| (d.name == name || other.as_ref() == Some(&d.name)) && file.is_none_or(|f| same(p, f))).map(|d| &d.1)
    }

    /// All that mention one of these.
    fn all<'a>(&self, name: &str, decls: impl Iterator<Item = &'a Decl>) -> Mentions {
        let mut list: Vec<Mention> = vec![];
        for m in decls.flat_map(|d| self.mentions(d)) {
            if !list.contains(&m) {
                list.push(m);
            }
        }
        Mentions { name: plain(name).into(), list }
    }
}

/// A line above a line of code.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub line: usize,
    pub text: String,
    /// Where the name that it is about begins, in characters.
    pub at: usize,
}

fn notes(a: &Assets, d: &Doc) -> Vec<Note> {
    let (found, _) = declared(&d.rope.to_string());
    let mut v: Vec<Note> = found.into_iter().filter(|d| d.kind != Kind::Property).filter_map(|e| {
        let m = a.mentions(&e);
        let line = d.rope.line_to_byte(e.at.0) + e.at.1;
        (!m.is_empty()).then(|| Note { line: e.line, text: count(&m), at: d.rope.byte_to_char(line) })
    }).collect();
    v.sort_by_key(|n| n.line);
    v.dedup_by_key(|n| n.line);
    v
}

/// What of the project has to do with assets, and what is known about it.
#[derive(Default)]
pub struct Blueprints {
    pub known: Option<Arc<Assets>>,
    busy: bool,
    /// Something may have changed while it was read.
    again: bool,
    /// How often something new was found.
    turn: u32,
    /// Below the usages.
    pub shown: Option<Mentions>,
}

impl App {
    /// Looks through the assets again, in the background. Only what changed since
    /// is read.
    pub fn read_assets(&mut self) {
        let Some(root) = self.root.clone().filter(|_| self.project.reader() == Some(Reader::Unreal)) else { return };
        // Without the list of files it isn't known where the headers are. This
        // is called again when that is there.
        if self.index.is_empty() {
            return;
        }
        if self.blueprints.busy {
            self.blueprints.again = true;
            return;
        }
        self.blueprints.busy = true;
        let (index, known, session) = (self.index.clone(), self.blueprints.known.clone(), self.session);
        self.background(move || {
            let file = project::cache(&root).join("assets.txt");
            let old = known.map(|k| k.store.clone()).or_else(|| Store::load(&file, &root).map(Arc::new)).unwrap_or_default();
            let store = match old.refresh(&root) {
                Some(new) => {
                    // Without it the next start only takes longer.
                    let _ = new.save(&file, &root);
                    Arc::new(new)
                }
                None => old,
            };
            let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let modules: Vec<_> = index.iter().filter_map(|f| Some((f.parent()?.to_owned(), name(f).strip_suffix(".Build.cs")?.to_owned()))).collect();
            let headers: Vec<_> = index.iter().filter(|f| f.extension().is_some_and(|e| e == "h")).cloned().collect();
            Msg::Assets(session, Arc::new(Assets::new(store, &headers, &modules)))
        });
    }

    pub fn got_assets(&mut self, a: Arc<Assets>) {
        self.blueprints.busy = false;
        self.blueprints.known = Some(a);
        self.blueprints.turn += 1;
        if std::mem::take(&mut self.blueprints.again) {
            self.read_assets();
        }
    }

    /// Brings the lines above classes and functions of the open header up to date.
    pub fn follow_assets(&mut self) {
        let (turn, on) = (self.blueprints.turn, self.cfg.blueprint_notes);
        let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == self.active) else { return };
        let now = (d.version, turn, on);
        if d.noted == now {
            return;
        }
        d.noted = now;
        let header = on && d.path.as_ref().is_some_and(|p| p.extension().is_some_and(|e| e == "h"));
        let new = self.blueprints.known.as_ref().filter(|_| header).map_or(vec![], |a| notes(a, d));
        // What is seen stays where it is, unless its beginning is seen.
        if new.iter().map(|n| n.line).ne(d.notes.iter().map(|n| n.line)) && d.top > 0 {
            d.to_top = true;
        }
        d.notes = new;
    }

    /// For what the server found: which assets mention it as well. `word` is the
    /// name that stands there, and `lines` the code around it.
    pub fn assets_for(&self, word: &str, files: &HashSet<PathBuf>, lines: &[Hit]) -> Option<Mentions> {
        let a = self.blueprints.known.as_ref()?;
        let mut found: Vec<&Decl> = files.iter().filter(|f| f.extension().is_some_and(|e| e == "h")).flat_map(|f| a.named(word, Some(f))).collect();
        // Servers may leave out the header. Then a body tells which class it is of.
        if found.is_empty() {
            found.extend(a.named(word, None).filter(|d| d.class.as_ref().is_some_and(|c| lines.iter().any(|h| h.text.contains(&format!("{c}::{word}("))))));
        }
        (!found.is_empty()).then(|| a.all(word, found.into_iter()))
    }

    /// Before something gets another name: what may mention it.
    pub fn assets_of(&self, word: &str) -> Option<Mentions> {
        let a = self.blueprints.known.as_ref()?;
        let d = self.docs.iter().find(|d| Some(d.id) == self.active)?;
        // If the cursor is where it is declared, it is no other of that name.
        let here = d.path.as_deref().and_then(|p| a.named(word, Some(p)).find(|e| e.at.0.abs_diff(d.line_of(d.cursor)) < 3));
        let m = match here {
            Some(e) => a.all(word, std::iter::once(e)),
            None => a.all(word, a.named(word, None)),
        };
        (!m.list.is_empty()).then_some(m)
    }

    /// A click on the line above something.
    pub fn show_note(&mut self, at: usize) {
        let Some(d) = self.doc() else { return };
        let r = d.word_at(at);
        let (word, path) = (d.rope.slice(r.clone()).to_string(), d.path.clone());
        self.blueprints.shown = path.and_then(|p| self.assets_for(&word, &HashSet::from([p]), &[]));
        self.usages.clear();
        self.bottom = Some(Bottom::Usages);
        // The usages in C++ come along when the server knows them.
        self.ask(crate::lsp::Want::References, r.start, "");
    }

    /// The warning before a change to something that assets mention.
    pub fn assets_warning(&self, ui: &mut Ui, t: &Theme, m: &Mentions, what: &str) {
        let all: Vec<String> = m.list.iter().take(3).map(|m| title(&m.path)).collect();
        let more = if m.list.len() > 3 { ", …" } else { "" };
        let verb = if m.list.len() == 1 { "mentions" } else { "mention" };
        ui.label(RichText::new(format!("{} {verb} {}: {}{more}", count(&m.list), m.name, all.join(", "))).color(t.yellow()));
        ui.label(RichText::new(what).color(t.muted()));
    }

    pub fn mention_list(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(m) = self.blueprints.shown.take() else { return };
        ui.label(RichText::new(if m.list.is_empty() { format!("No Blueprint mentions {}", m.name) } else { format!("{} with {}, as last saved in Unreal", count(&m.list), m.name) }).color(t.accent3));
        let mut show = None;
        ScrollArea::vertical().id_salt("mentions").auto_shrink(false).show(ui, |ui| for a in &m.list {
            let hint = a.path.parent().map_or(String::new(), |p| self.rel(p));
            let icon = if a.blueprint { t.accent } else { t.muted() };
            let r = look::line(ui, t, Some((look::BLUEPRINT, icon)), &title(&a.path), &hint, false);
            r.context_menu(|ui| {
                if ui.button("Show in the file manager").clicked() {
                    show = Some(a.path.clone());
                    ui.close();
                }
                if let Some(p) = game_path(&a.path).filter(|_| ui.button("Copy its path in Unreal").clicked()) {
                    ui.ctx().copy_text(p);
                    ui.close();
                }
            });
            if r.on_hover_text("Click to show it in the file manager").clicked() {
                show = Some(a.path.clone());
            }
        });
        self.blueprints.shown = Some(m);
        if let Some(p) = show {
            self.show_in_folder(&p);
        }
    }
}

fn title(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// /Game/Characters/BP_Hero, which the content browser of Unreal finds.
fn game_path(p: &Path) -> Option<String> {
    let parts: Vec<String> = p.with_extension("").components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let i = parts.iter().rposition(|c| c == "Content")?;
    let plugin = parts[..i].iter().any(|c| c == "Plugins");
    Some(format!("/{}/{}", if plugin { parts.get(i.checked_sub(1)?)? } else { "Game" }, parts[i + 1..].join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// An asset as Unreal writes it, as far as it matters here.
    fn asset(names: &[&str], parent: Option<&str>) -> Vec<u8> {
        let text = |t: &str| [&(t.len() as i32 + 1).to_le_bytes()[..], t.as_bytes(), &[0]].concat();
        let mut b = [&[0xc1, 0x83, 0x2a, 0x9e, 9, 0, 0, 0, 0, 0][..], &text("None"), &[7; 40]].concat();
        for n in names {
            b.extend(text(n));
            b.extend([1, 2, 3, 4]);
        }
        b.extend([0xff; 30]);
        if let Some(p) = parent {
            b.extend([text("NativeParentClass"), text(&format!("/Script/CoreUObject.Class'{p}'"))].concat());
        }
        b
    }

    fn read(b: &[u8]) -> (Vec<String>, bool) {
        let (mut v, blue) = names(&mut Cursor::new(b)).unwrap();
        v.sort();
        (v, blue)
    }

    #[test]
    fn names_of_an_asset_are_read() {
        let some = ["Health", "/Script/Game", "/Game/BP_X", "BP Node", "Die"];
        assert_eq!(read(&asset(&some, None)), (vec!["/script/game".into(), "die".into(), "health".into()], false));
        // A Blueprint made from another one still belongs to the class in C++.
        let (v, blue) = read(&asset(&["BlueprintGeneratedClass", "NativeParentClass", "A1", "B1"], Some("/Script/Game.Hero")));
        assert!(blue && v.contains(&"hero".to_owned()) && v.contains(&"/script/game".to_owned()));
        // More than is read at once.
        let many: Vec<String> = (0..20000).map(|n| format!("Name_x{n}")).collect();
        assert_eq!(read(&asset(&many.iter().map(String::as_str).collect::<Vec<_>>(), None)).0.len(), 20000);
        for broken in [&b""[..], b"abc", &[255; 5000], &asset(&some, None)[..90]] {
            read(broken);
        }
    }

    const HERO: &str = r#"// class UCLASS() Nothing {
UCLASS(Blueprintable, meta = (DisplayName = "A ) { hero"))
class GAME_API AHero : public ACharacter, public IHurt
{
    GENERATED_BODY()
public:
    class UOther* Other;
    UFUNCTION(BlueprintCallable, Category = "X")
    virtual TMap<int32, FName> Find(const FName& Name = TEXT("("), int32 N = 1) const;
    UPROPERTY(EditAnywhere, meta = (ClampMin = "0"))
    TObjectPtr<class UThing> Thing = nullptr;
    UPROPERTY() uint8 bOn : 1;
    struct FInner { int32 A; };
    /** Dies */
    UFUNCTION(BlueprintNativeEvent) void Die();
};
template <class T> struct TNot { };
UENUM(BlueprintType)
enum class EMood : uint8 { Calm };
USTRUCT() struct FStats { GENERATED_BODY() UPROPERTY()
    float Speed{1}; };
"#;

    #[test]
    fn headers_say_what_unreal_knows() {
        let (d, parents) = declared(HERO);
        let v: Vec<_> = d.iter().map(|d| (d.name.as_str(), d.class.as_deref().unwrap_or(""), d.line, d.at.0)).collect();
        assert_eq!(v, [("AHero", "", 1, 2), ("Find", "AHero", 7, 8), ("Thing", "AHero", 9, 10), ("bOn", "AHero", 11, 11), ("Die", "AHero", 14, 14), ("EMood", "", 17, 18), ("FStats", "", 19, 19)]);
        assert_eq!(parents[0], ("AHero".into(), vec!["ACharacter".into(), "IHurt".into()]));
    }

    #[test]
    fn a_name_counts_only_with_its_class() {
        let dir = std::env::temp_dir().join(format!("codex-{}-assets", std::process::id()));
        let put = |p: &str, b: &[u8]| {
            let p = dir.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b).unwrap();
        };
        put("Source/Game/Hero.h", HERO.as_bytes());
        put("Source/Game/Boss.h", b"UCLASS()\nclass ABoss : public AHero {\n};\n");
        let blue = "BlueprintGeneratedClass";
        put("Content/BP_Hero.uasset", &asset(&[blue, "die", "None", "X1"], Some("/Script/Game.Hero")));
        put("Content/BP_Boss.uasset", &asset(&[blue, "Die", "Find", "X1"], Some("/Script/Game.Boss")));
        put("Content/BP_Rock.uasset", &asset(&[blue, "Die", "Hero", "X1"], Some("/Script/Engine.Actor")));
        put("Content/__ExternalActors__/Maps/Arena/0/AB/N1.uasset", &asset(&["/Script/Game", "Hero", "None", "X1"], None));
        put("Content/__ExternalActors__/Maps/Arena/1/AB/N2.uasset", &asset(&["/Script/Game", "Hero", "None", "X1"], None));
        let headers = ["Hero.h", "Boss.h"].map(|h| dir.join("Source/Game").join(h));
        let store = Store::default().refresh(&dir).unwrap();
        assert!(store.refresh(&dir).is_none());
        // Also as it was saved.
        let file = dir.join("cache/assets.txt");
        store.save(&file, &dir).unwrap();
        let again = Store::load(&file, &dir).unwrap();
        assert!(again.refresh(&dir).is_none());
        let a = Assets::new(Arc::new(again), &headers, &[(dir.join("Source/Game"), "Game".into())]);
        let who = |n: &str| a.all(n, a.named(n, None)).list.iter().map(|m| title(&m.path)).collect::<Vec<_>>();
        assert_eq!(who("Die"), ["BP_Boss", "BP_Hero"]);
        assert_eq!(who("Die_Implementation"), who("Die"));
        assert_eq!(who("Find"), ["BP_Boss"]);
        assert_eq!(who("AHero"), ["BP_Hero", "Arena"]);
        assert_eq!(count(&a.all("AHero", a.named("AHero", None)).list), "1 Blueprint and 1 other asset");
        let d = Doc::scratch(1, "t", HERO, crate::syntax::Lang::Cpp);
        let n = notes(&a, &d);
        assert_eq!(n.iter().map(|n| (n.line, n.text.as_str())).collect::<Vec<_>>(), [(1, "1 Blueprint and 1 other asset"), (7, "1 Blueprint"), (14, "2 Blueprints")]);
        assert_eq!(d.rope.slice(d.word_at(n[2].at)).to_string(), "Die");
        // One that is gone is forgotten.
        fs::remove_file(dir.join("Content/BP_Boss.uasset")).unwrap();
        assert_eq!(store.refresh(&dir).unwrap().having("die").len(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn assets_have_a_path_in_unreal() {
        assert_eq!(game_path(Path::new("E:/G/Content/A/BP_X.uasset")).as_deref(), Some("/Game/A/BP_X"));
        assert_eq!(game_path(Path::new("E:/G/Plugins/Fun/Content/BP_X.uasset")).as_deref(), Some("/Fun/BP_X"));
    }

    /// With a real project: `UNREAL_PROJECT=<folder> cargo test real_assets -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_assets_are_read() {
        let root = PathBuf::from(std::env::var("UNREAL_PROJECT").expect("the folder of a project"));
        let at = std::time::Instant::now();
        let s = Store::default().refresh(&root).unwrap();
        println!("{} assets, {} names in {:?}; {} Blueprints; {} without names", s.assets.len(), s.names.len(), at.elapsed(), s.assets.iter().filter(|a| a.blueprint).count(), s.assets.iter().filter(|a| a.names.is_empty()).count());
        let at = std::time::Instant::now();
        assert!(s.refresh(&root).is_none());
        println!("again in {:?}", at.elapsed());
        let index = files::index(&root);
        let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
        let modules: Vec<_> = index.iter().filter_map(|f| Some((f.parent()?.to_owned(), name(f).strip_suffix(".Build.cs")?.to_owned()))).collect();
        let headers: Vec<_> = index.iter().filter(|f| f.extension().is_some_and(|e| e == "h")).cloned().collect();
        let at = std::time::Instant::now();
        let a = Assets::new(Arc::new(s), &headers, &modules);
        println!("{} headers, {} declarations in {:?}", headers.len(), a.decls.len(), at.elapsed());
        for (p, d) in &a.decls {
            let raw = a.store.having(&if d.kind == Kind::Type { short(&d.name) } else { d.name.to_ascii_lowercase() }).len();
            let m = a.mentions(d);
            println!("{:?}\t{}\t{}\t{raw}\t{}\t{}", d.kind, d.class.as_deref().unwrap_or(""), d.name, m.len(), m.iter().take(4).map(|m| title(&m.path)).collect::<Vec<_>>().join(" "));
            let _ = p;
        }
    }
}
