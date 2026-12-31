//! Changes what a C++ function takes, everywhere it is declared and called. The
//! language server says where that is; what stands there is read here.

use crate::{
    app::{App, same},
    doc::Doc,
    look::{self, Icon},
    lsp::{self, FileEdit, Want},
    syntax::Lang,
    theme::Theme,
};
use eframe::egui::{self, Key, Modifiers, RichText, ScrollArea, TextEdit, vec2};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};

/// A place in a file, as servers count.
type At = (usize, usize);

#[derive(Clone, Debug, Default, PartialEq)]
struct Param {
    /// Which one it was. None: it is new.
    was: Option<usize>,
    kind: String,
    name: String,
    default: String,
    /// What calls pass for a new one.
    value: String,
}

/// Something that names the function.
#[derive(Clone, Debug)]
struct Site {
    path: PathBuf,
    at: At,
    declared: bool,
}

pub struct Signature {
    name: String,
    /// Those that go along: what Unreal calls for some functions.
    others: Vec<String>,
    /// What of Unreal mentions it.
    assets: Option<crate::blueprints::Mentions>,
    /// What is still asked for: where a function is named, and how.
    asking: Option<(PathBuf, At, String)>,
    /// Where the one that is asked about is declared, in between two answers.
    declared: Vec<(PathBuf, At)>,
    sites: Vec<(Site, String)>,
    /// None: it isn't known yet.
    params: Option<Vec<Param>>,
    before: Vec<Param>,
    note: String,
}

// ---- reading code ----

/// The place after what starts at `i`: a text, a comment or one character.
fn skip(c: &[char], i: usize) -> usize {
    match c[i] {
        // Not the one in 1'000.
        '\'' if i > 0 && c[i - 1].is_ascii_alphanumeric() => i + 1,
        q @ ('"' | '\'') => {
            let mut n = i + 1;
            while n < c.len() && c[n] != q && c[n] != '\n' {
                n += 1 + (c[n] == '\\') as usize;
            }
            (n + 1).min(c.len())
        }
        '/' if c.get(i + 1) == Some(&'/') => i + c[i..].iter().take_while(|c| **c != '\n').count(),
        '/' if c.get(i + 1) == Some(&'*') => (i + 2..c.len()).find(|n| c[*n] == '/' && c[n - 1] == '*' && *n > i + 2).map_or(c.len(), |n| n + 1),
        _ => i + 1,
    }
}

/// The end of the `<…>` that starts at `i`, if it can be one of types and is no
/// comparison.
fn angles(c: &[char], i: usize) -> Option<usize> {
    let mut depth = 0;
    for (n, x) in c.iter().enumerate().skip(i) {
        match x {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(n + 1);
                }
            }
            x if x.is_alphanumeric() || x.is_whitespace() || "_:,*&()[]".contains(*x) => {}
            _ => return None,
        }
    }
    None
}

/// What stands between the brackets after a name that ends at `i`, and its
/// parts, split at the commas.
fn list(c: &[char], mut i: usize) -> Option<(Range<usize>, Vec<Range<usize>>)> {
    let blank = |i: usize| i + c[i.min(c.len())..].iter().take_while(|c| c.is_whitespace()).count();
    i = blank(i);
    if c.get(i) == Some(&'<') {
        i = blank(angles(c, i)?);
    }
    if c.get(i) != Some(&'(') {
        return None;
    }
    let start = i + 1;
    let (mut depth, mut from, mut parts) = (0, start, vec![]);
    i = start;
    while i < c.len() {
        match c[i] {
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                if !parts.is_empty() || c[from..i].iter().any(|c| !c.is_whitespace()) {
                    parts.push(from..i);
                }
                return Some((start..i, parts));
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(from..i);
                from = i + 1;
            }
            '<' if i > 0 && (c[i - 1].is_alphanumeric() || c[i - 1] == '_') => {
                if let Some(end) = angles(c, i) {
                    i = end;
                    continue;
                }
            }
            _ => {}
        }
        i = skip(c, i);
    }
    None
}

/// Reads `const FVector& Start = FVector(0)`.
fn param(text: &str, n: usize) -> Param {
    let c: Vec<char> = text.chars().collect();
    let (mut i, mut depth, mut eq) = (0, 0, None);
    while i < c.len() {
        match c[i] {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                eq = Some(i);
                break;
            }
            _ => {}
        }
        i = skip(&c, i);
    }
    let part = |r: Range<usize>| c[r].iter().collect::<String>().trim().to_owned();
    let (left, default) = (part(0..eq.unwrap_or(c.len())), eq.map_or(String::new(), |e| part(e + 1..c.len())));
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let kind = left.trim_end_matches(word).trim_end();
    let name = left[left.trim_end_matches(word).len()..].trim();
    // Without a name, the last word is part of the type.
    let types = ["int", "char", "bool", "float", "double", "long", "short", "unsigned", "signed", "const", "auto", "void"];
    let alone = kind.is_empty() || kind.ends_with("::") || types.contains(&name) || ["const", "struct", "class", "enum", "typename"].contains(&kind);
    let (kind, name) = if alone || name.is_empty() { (left.clone(), String::new()) } else { (kind.to_owned(), name.to_owned()) };
    Param { was: Some(n), kind, name, default, value: String::new() }
}

// ---- writing it again ----

/// What goes between the brackets of a declaration. `defaults`: values that
/// calls may leave out stand here.
fn declare(old: &[String], before: &[Param], now: &[Param], defaults: bool) -> Vec<String> {
    let new = |p: &Param| {
        let end = if defaults && !p.default.is_empty() { format!(" = {}", p.default) } else { String::new() };
        let gap = if p.name.is_empty() { "" } else { " " };
        format!("{}{gap}{}{end}", p.kind, p.name)
    };
    now.iter()
        .map(|p| match p.was {
            Some(n) => {
                let was = &before[n];
                let here = param(&old[n], n);
                if was.kind == p.kind && was.default == p.default {
                    old[n].trim().to_owned()
                } else {
                    // It may have another name here.
                    new(&Param { kind: if was.kind == p.kind { here.kind } else { p.kind.clone() }, name: here.name, ..p.clone() })
                }
            }
            None => new(p),
        })
        .collect()
}

/// What a call passes now, or why that isn't known.
fn call(old: &[String], before: &[Param], now: &[Param]) -> Result<Vec<String>, String> {
    if old.len() > before.len() {
        return Err("passes more than the function takes".into());
    }
    let given: Vec<Option<String>> = (now.iter())
        .map(|p| match p.was {
            Some(n) => old.get(n).map(|t| t.trim().to_owned()),
            None => Some(p.value.trim().to_owned()).filter(|v| !v.is_empty()),
        })
        .collect();
    let last = given.iter().rposition(Option::is_some).map_or(0, |n| n + 1);
    // One without a value that nobody can leave out has to be there as well.
    let last = now.iter().rposition(|p| p.default.is_empty()).map_or(0, |n| n + 1).max(last);
    given.into_iter().zip(now).take(last).map(|(g, p)| g.or_else(|| {
        let was = p.was.map(|n| before[n].default.clone()).filter(|d| !d.is_empty());
        was.or(Some(p.default.clone())).filter(|d| !d.is_empty())
    }).ok_or_else(|| format!("has no value for {}", if p.name.is_empty() { &p.kind } else { &p.name }))).collect()
}

/// Puts the parts together, in lines of their own if they were.
fn join(c: &[char], parts: &[Range<usize>], now: &[String]) -> String {
    let lead = |r: &Range<usize>| c[r.clone()].iter().take_while(|c| c.is_whitespace()).collect::<String>();
    let gap = parts.get(1).map(lead).filter(|g| g.contains('\n')).unwrap_or_else(|| " ".into());
    let (first, end) = match parts {
        [] => (String::new(), String::new()),
        [a, ..] => {
            let z = &c[parts[parts.len() - 1].clone()];
            let tail = z.iter().rev().take_while(|c| c.is_whitespace()).count();
            (lead(a), if tail == z.len() { String::new() } else { z[z.len() - tail..].iter().collect() })
        }
    };
    if now.is_empty() { String::new() } else { format!("{first}{}{end}", now.join(&format!(",{gap}"))) }
}

/// The changes to one file, and what has to be done by hand: the line and why.
fn change(d: &Doc, sites: &[(At, bool, &str)], before: &[Param], now: &[Param]) -> (Vec<(At, At, String)>, Vec<(usize, String)>) {
    let old: Vec<char> = d.rope.chars().collect();
    let mut text = old.clone();
    let mut order: Vec<_> = sites.iter().map(|(at, declared, name)| (d.from_lsp(*at), at.0, *declared, *name)).collect();
    // From the end, so that calls within calls are done before those around them.
    order.sort_by_key(|s| std::cmp::Reverse(s.0));
    order.dedup_by_key(|s| s.0);
    let (mut edits, mut left): (Vec<(Range<usize>, String)>, Vec<_>) = (vec![], vec![]);
    for (at, line, declared, name) in order {
        let end = at + name.chars().count();
        if text.get(at..end).is_none_or(|t| !t.iter().copied().eq(name.chars())) {
            left.push((line, "doesn't name it directly".to_owned()));
            continue;
        }
        let (Some((whole, parts)), Some((was, _))) = (list(&text, end), list(&old, end)) else {
            left.push((line, "uses it without calling it, such as for a delegate".into()));
            continue;
        };
        let mut olds: Vec<String> = parts.iter().map(|r| text[r.clone()].iter().collect()).collect();
        if declared && olds.len() == 1 && olds[0].trim() == "void" {
            olds.clear();
        }
        let new = if declared {
            if olds.len() != before.len() {
                left.push((line, "takes something else".into()));
                continue;
            }
            // Values to leave out stand where the function is only declared, or
            // where they stood before.
            let after: String = text[whole.end + 1..].iter().take_while(|c| !matches!(c, ';' | '{')).collect();
            let only = text.get(whole.end + 1 + after.chars().count()) == Some(&';') && !after.contains(':');
            let had = olds.iter().enumerate().any(|(n, t)| !param(t, n).default.is_empty());
            declare(&olds, before, now, only || had || sites.iter().filter(|s| s.1).count() == 1)
        } else {
            match call(&olds, before, now) {
                Ok(v) => v,
                Err(why) => {
                    left.push((line, why));
                    continue;
                }
            }
        };
        let new = join(&text, &parts, &new);
        text.splice(whole, new.chars());
        // Those inside of it are part of its new text.
        edits.retain(|e| !was.contains(&e.0.start) && e.0 != was);
        if old[was.clone()].iter().copied().ne(new.chars()) {
            edits.push((was, new));
        }
    }
    left.sort();
    (edits.into_iter().map(|(r, t)| (d.to_lsp(r.start), d.to_lsp(r.end), t)).collect(), left)
}

/// Where a name stands as a word of its own.
fn words(d: &Doc, name: &str) -> Vec<Range<usize>> {
    let word = |i: Option<usize>| i.and_then(|i| d.rope.get_char(i)).is_some_and(|c| c.is_alphanumeric() || c == '_');
    d.find_all(name).into_iter().filter(|r| !word(r.start.checked_sub(1)) && !word(Some(r.end)) && d.rope.slice(r.clone()) == name).collect()
}

pub fn find_word(d: &Doc, name: &str) -> Option<usize> {
    words(d, name).first().map(|r| r.start)
}

/// What servers call something they made, until it gets a name.
pub fn placeholder(text: &str) -> Option<&'static str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let words: Vec<&str> = text.split(|c| !word(c)).collect();
    ["placeholder", "extracted", "var_name", "fun_name", "NewMethod"].into_iter().find(|n| words.contains(n))
}

impl App {
    /// Names what was just extracted. Servers read headers from the disk, so they
    /// don't know all of it before it is saved. False: it was something else.
    pub fn name_made(&mut self, name: &str) -> bool {
        let Some((old, files)) = self.intel.made.take() else { return false };
        let here = self.doc().map(|d| d.rope.slice(d.word_at(d.cursor)).to_string());
        if here.as_deref() != Some(&old) {
            return false;
        }
        if name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            self.say(format!("{name} can't be a name"));
            return true;
        }
        let edits: Vec<FileEdit> = files.into_iter().filter_map(|path| {
            let edits = self.text_of(&path, |d| words(d, &old).into_iter().map(|r| (d.to_lsp(r.start), d.to_lsp(r.end), name.to_owned())).collect())?;
            Some(FileEdit { path, edits })
        }).collect();
        let (_, failed) = self.edit_files(&edits);
        self.last_edit = Instant::now();
        if failed > 0 {
            self.error(format!("{failed} files could not be opened, so {old} is still in them"));
        } else if edits.len() > 1 {
            self.say(format!("Made {name} in {} files. Review, then Save all.", edits.len()));
        }
        true
    }

    /// Begins with the function whose name is under the cursor, or whose call or
    /// declaration is around it.
    pub fn change_signature(&mut self) {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let (Some(path), Lang::Cpp) = (d.path.clone(), d.lang) else { return self.say("Changing what a function takes works in C++ so far") };
        if !lsp::helper(d).and_then(|k| self.intel.servers.get(&k)).is_some_and(|s| s.ready) {
            return self.say("This needs the language server, which isn't running (yet)");
        }
        let c: Vec<char> = d.rope.chars().collect();
        let mut r = d.word_at(d.cursor);
        if list(&c, r.end).is_none() {
            let (mut i, mut depth) = (d.cursor, 0);
            r = 0..0;
            while i > 0 && d.cursor - i < 4000 {
                i -= 1;
                match c[i] {
                    ')' => depth += 1,
                    '(' if depth == 0 => {
                        r = d.word_at(i);
                        break;
                    }
                    '(' => depth -= 1,
                    ';' | '{' | '}' => break,
                    _ => {}
                }
            }
        }
        let name = d.rope.slice(r.clone()).to_string();
        if name.is_empty() || ["if", "for", "while", "switch", "return", "sizeof"].contains(&name.as_str()) {
            return self.say("Put the cursor on the name of a function");
        }
        let at = d.to_lsp(r.start);
        self.signature = Some(Signature { name: name.clone(), others: vec![], assets: None, asking: Some((path, at, name)), declared: vec![], sites: vec![], params: None, before: vec![], note: String::new() });
        self.ask_sites(true);
    }

    fn ask_sites(&mut self, declared: bool) {
        let Some((path, at, _)) = self.signature.as_ref().and_then(|s| s.asking.clone()) else { return };
        // The server has to know the file, so it is opened if it isn't.
        let back = self.active;
        if self.open(&path).is_some() {
            let at = self.doc().map_or(0, |d| d.from_lsp(at));
            self.ask(Want::Sites { declared }, at, "");
        }
        self.active = back;
    }

    /// The text of a file as it is in the window, or on the disk.
    pub fn text_of<T>(&self, path: &Path, f: impl FnOnce(&Doc) -> T) -> Option<T> {
        match self.docs.iter().find(|d| d.path.as_deref().is_some_and(|p| same(p, path))) {
            Some(d) => Some(f(d)),
            None => Doc::open(0, path).ok().map(|d| f(&d)),
        }
    }

    /// First with where it is declared, then without. The difference tells
    /// which is which.
    pub fn got_sites(&mut self, declared: bool, r: &crate::json::Json) {
        let found = lsp::locations(r);
        let Some(s) = &mut self.signature else { return };
        if declared {
            s.declared = found;
            return self.ask_sites(false);
        }
        let Some((_, _, name)) = s.asking.take() else { return };
        // What Unreal writes itself, it will write again.
        let own = |p: &Path| !p.to_string_lossy().ends_with(".generated.h") && !p.to_string_lossy().ends_with(".gen.cpp");
        for (path, at) in std::mem::take(&mut s.declared).into_iter().filter(|l| own(&l.0)) {
            let declared = !found.contains(&(path.clone(), at));
            s.sites.push((Site { path, at, declared }, name.clone()));
        }
        let Some(first) = s.sites.iter().find(|s| s.0.declared).map(|s| s.0.clone()) else {
            self.signature = None;
            return self.say(format!("Found no declaration of {name}. While clangd still reads the project, it may not know it yet"));
        };
        if s.params.is_none() {
            let before = self.text_of(&first.path, |d| {
                let c: Vec<char> = d.rope.chars().collect();
                let (_, parts) = list(&c, d.from_lsp(first.at) + name.chars().count())?;
                let v: Vec<Param> = parts.into_iter().enumerate().map(|(n, r)| param(&c[r].iter().collect::<String>(), n)).collect();
                Some(if v.len() == 1 && v[0].kind == "void" { vec![] } else { v })
            });
            let Some(Some(before)) = before else {
                self.signature = None;
                return self.say(format!("Can't read what {name} takes"));
            };
            // Unreal calls these for events and calls over the network. They take
            // the same, but nothing in the code says that they belong together.
            let files: Vec<PathBuf> = self.signature.iter().flat_map(|s| &s.sites).filter(|s| s.0.declared).map(|s| s.0.path.clone()).collect();
            let more = [format!("{name}_Implementation"), format!("{name}_Validate")].into_iter().filter(|n| files.iter().any(|f| self.text_of(f, |d| find_word(d, n)).flatten().is_some())).collect();
            let s = self.signature.as_mut().unwrap();
            (s.params, s.before, s.others) = (Some(before.clone()), before, more);
        }
        let headers = self.signature.iter().flat_map(|s| &s.sites).filter(|s| s.0.declared).map(|s| s.0.path.clone()).collect();
        let found = self.assets_for(&name, &headers, &[]).filter(|m| !m.list.is_empty());
        if let Some(s) = self.signature.as_mut().filter(|_| found.is_some()) {
            s.assets = found;
        }
        self.next_sites();
    }

    /// Goes on with the next of the functions that go along.
    fn next_sites(&mut self) {
        let Some(s) = &self.signature else { return };
        let Some(n) = s.others.iter().find(|n| !s.sites.iter().any(|s| s.1 == **n)).cloned() else { return };
        let files: Vec<PathBuf> = s.sites.iter().filter(|s| s.0.declared).map(|s| s.0.path.clone()).collect();
        let at = files.into_iter().find_map(|f| self.text_of(&f, |d| find_word(d, &n).map(|i| d.to_lsp(i))).flatten().map(|at| (f, at)));
        let Some(s) = &mut self.signature else { return };
        match at {
            Some((f, at)) => {
                s.asking = Some((f, at, n));
                self.ask_sites(true);
            }
            None => s.others.retain(|o| *o != n),
        }
    }

    /// The server couldn't say.
    pub fn no_sites(&mut self, why: &str) {
        self.signature = None;
        self.error(format!("Can't change it: {why}"));
    }

    /// All changes, and what is left to do by hand.
    fn signature_edits(&self, s: &Signature) -> (Vec<FileEdit>, Vec<(PathBuf, usize, String)>) {
        let (mut edits, mut left) = (vec![], vec![]);
        let Some(now) = &s.params else { return (edits, left) };
        let mut files: HashMap<PathBuf, Vec<(At, bool, &str)>> = HashMap::new();
        for (site, name) in &s.sites {
            files.entry(site.path.clone()).or_default().push((site.at, site.declared, name));
        }
        for (path, sites) in files {
            match self.text_of(&path, |d| change(d, &sites, &s.before, now)) {
                Some((e, l)) => {
                    left.extend(l.into_iter().map(|(line, why)| (path.clone(), line, why)));
                    if !e.is_empty() {
                        edits.push(FileEdit { path, edits: e });
                    }
                }
                None => left.push((path, 0, "can't be read".into())),
            }
        }
        edits.sort_by(|a, b| a.path.cmp(&b.path));
        left.sort();
        (edits, left)
    }

    pub fn signature_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut s) = self.signature.take() else { return };
        let (enter, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
        let busy = self.intel_busy().into_iter().any(|b| b.0.starts_with("C++"));
        let (mut go, mut close, mut show) = (enter, esc, None);
        let r = egui::Modal::new(egui::Id::unique("signature")).frame(t.little_frame(14)).show(ctx, |ui| {
            ui.set_width(860.0_f32.min(ctx.content_rect().width() - 40.0));
            let others: String = s.others.iter().map(|o| format!(", {o}")).collect();
            ui.label(RichText::new(format!("Change what {}{others} takes", s.name)).color(t.accent));
            let Some(params) = &mut s.params else {
                ui.label(RichText::new("Looking for all its uses…").color(t.muted()));
                return;
            };
            ui.add_space(6.0);
            let w = (ui.available_width() - 100.0 - 4.0 * 8.0) / 10.0;
            let widths = [w * 3.6, w * 2.2, w * 2.1, w * 2.1];
            ui.horizontal(|ui| {
                for (text, w) in ["Type", "Name", "Default", "Calls pass"].into_iter().zip(widths) {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), egui::Sense::hover());
                    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, text, egui::TextStyle::Body.resolve(ui.style()), t.muted());
                }
            });
            let (mut up, mut down, mut gone) = (None, None, None);
            let n = params.len();
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (i, p) in params.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let new = p.was.is_none();
                        let field = |ui: &mut egui::Ui, text: &mut String, hint: &str, w: f32, on: bool| {
                            ui.add_enabled_ui(on, |ui| ui.add_sized(vec2(w, 24.0), TextEdit::singleline(text).font(egui::TextStyle::Monospace).hint_text(hint)));
                        };
                        field(ui, &mut p.kind, "const FVector&", widths[0], true);
                        // Its uses in the function would stay: that is what Rename is for.
                        field(ui, &mut p.name, "Name", widths[1], new);
                        field(ui, &mut p.default, "", widths[2], true);
                        field(ui, &mut p.value, if new { "a value" } else { "" }, widths[3], new);
                        let button = |ui: &mut egui::Ui, icon: Icon, tip: &str, on: bool| ui.add_enabled_ui(on, |ui| look::icon_button(ui, t, icon, tip, false, None)).inner.clicked();
                        if button(ui, look::UP, "Earlier", i > 0) {
                            up = Some(i);
                        }
                        if button(ui, look::DOWN, "Later", i + 1 < n) {
                            down = Some(i);
                        }
                        if button(ui, look::REMOVE, "Remove", true) {
                            gone = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = up {
                params.swap(i, i - 1);
            } else if let Some(i) = down {
                params.swap(i, i + 1);
            } else if let Some(i) = gone {
                params.remove(i);
            }
            if ui.button("Add a parameter").clicked() {
                params.push(Param::default());
            }
            ui.add_space(8.0);
            let (edits, left) = self.signature_edits(&s);
            let places: usize = edits.iter().map(|e| e.edits.len()).sum();
            let params = s.params.as_deref().unwrap_or_default();
            let line: Vec<String> = params.iter().map(|p| format!("{} {}{}", p.kind, p.name, if p.default.is_empty() { String::new() } else { format!(" = {}", p.default) })).collect();
            ui.label(RichText::new(format!("{}({})", s.name, line.join(", "))).monospace());
            let named = params.iter().all(|p| !p.kind.trim().is_empty());
            // C++ wants all that can be left out at the end.
            let ordered = params.iter().skip_while(|p| p.default.is_empty()).all(|p| !p.default.is_empty());
            let ready = s.asking.is_none() && named && ordered && places > 0;
            let text = match () {
                _ if s.asking.is_some() => "Looking for all its uses…".into(),
                _ if !named => "Each parameter needs a type".into(),
                _ if !ordered => "Parameters that can be left out have to come last".into(),
                _ if places == 0 => "Nothing changes yet".into(),
                _ => format!("Changes {places} places in {} files. They stay unsaved, so you can look at them and undo it.", edits.len()),
            };
            ui.label(RichText::new(text).color(t.muted()));
            if let Some(m) = &s.assets {
                self.assets_warning(ui, t, m, "Those that call it or override it need a look in Unreal afterwards: their nodes keep the old parameters until they are refreshed.");
            }
            if busy {
                ui.label(RichText::new("clangd still reads the project, so it may not know all uses yet.").color(t.yellow()));
            }
            if !left.is_empty() {
                ui.label(RichText::new(match left.len() {
                    1 => "One place needs your own hands:".to_owned(),
                    n => format!("{n} places need your own hands:"),
                }).color(t.yellow()));
                ScrollArea::vertical().id_salt("left").max_height(130.0).show(ui, |ui| {
                    for (p, line, why) in &left {
                        if look::line(ui, t, None, &format!("{}:{}  {why}", self.rel(p), line + 1), "", false).clicked() {
                            show = Some((p.clone(), *line));
                        }
                    }
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                go |= ui.add_enabled(ready, egui::Button::new("Change it")).clicked();
                close |= ui.button("Cancel").clicked();
            });
            go &= ready;
            if go {
                s.note = if left.is_empty() { String::new() } else { format!(" Left to do by hand: {}.", left.len()) };
                let (count, failed) = self.edit_files(&edits);
                self.last_edit = Instant::now();
                match failed {
                    0 => self.say(format!("Changed {count} places in {} files.{} Review, then Save all.", edits.len(), s.note)),
                    _ => self.error(format!("{failed} files could not be opened, so the change is incomplete. Undo it or fix those by hand.")),
                }
            }
        });
        if let Some((p, line)) = show {
            self.goto(&p, line, 0);
        } else if go && s.params.is_some() || close || r.backdrop_response.clicked() {
            self.focus_editor = true;
        } else {
            self.signature = Some(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(v: &[&str]) -> Vec<Param> {
        v.iter().enumerate().map(|(n, t)| param(t, n)).collect()
    }

    /// Changes each place where `F` stands. Those in lines with `decl` declare it.
    fn run(text: &str, now: impl Fn(&[Param]) -> Vec<Param>) -> (String, Vec<(usize, String)>) {
        let mut d = Doc::scratch(1, "t", text, Lang::Cpp);
        let c: Vec<char> = text.chars().collect();
        let sites: Vec<_> = d.find_all("F").into_iter().map(|r| (d.to_lsp(r.start), d.line_text(d.line_of(r.start)).contains("decl"), "F")).collect();
        let first = sites.iter().find(|s| s.1).unwrap();
        let before: Vec<Param> = list(&c, d.from_lsp(first.0) + 1).unwrap().1.into_iter().enumerate().map(|(n, r)| param(&c[r].iter().collect::<String>(), n)).collect();
        let (edits, left) = change(&d, &sites, &before, &now(&before));
        d.replace_many(edits.into_iter().map(|(a, b, t)| (d.from_lsp(a)..d.from_lsp(b), t)).collect());
        (d.rope.to_string(), left)
    }

    #[test]
    fn parameters_are_read() {
        let p = |t: &str| {
            let p = param(t, 0);
            (p.kind, p.name, p.default)
        };
        let is = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(p(" const FVector& Start = FVector(0, 1) "), is("const FVector&", "Start", "FVector(0, 1)"));
        assert_eq!(p("TMap<int, FName> Map"), is("TMap<int, FName>", "Map", ""));
        assert_eq!([p("int"), p("unsigned int"), p("const FName"), p("AActor*")].map(|p| p.1), [""; 4]);
        assert_eq!(p("UPARAM(ref) TArray<int>& A"), is("UPARAM(ref) TArray<int>&", "A", ""));
        assert_eq!(p("std::string"), is("std::string", "", ""));
        assert_eq!(p("char c = '='"), is("char", "c", "'='"));
    }

    #[test]
    fn calls_and_declarations_are_split_at_the_right_commas() {
        let parts = |t: &str| {
            let c: Vec<char> = t.chars().collect();
            list(&c, 1).map(|l| l.1.into_iter().map(|r| c[r].iter().collect::<String>().trim().to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(parts("F(a, G(b, c), {1, 2}, \"x, )\", ',')").unwrap(), ["a", "G(b, c)", "{1, 2}", "\"x, )\"", "','"]);
        assert_eq!(parts("F(TMap<A, B>(), a < b, c > d)").unwrap(), ["TMap<A, B>()", "a < b", "c > d"]);
        assert_eq!(parts("F<int, X>(a /* b, ) */, [&](int q) { return q, 1; })").unwrap(), ["a /* b, ) */", "[&](int q) { return q, 1; }"]);
        assert_eq!((parts("F ( )").unwrap().len(), parts("F, 1)"), parts("F(1")), (0, None, None));
    }

    #[test]
    fn a_function_changes_with_all_that_call_it() {
        let text = "void F(int A, const V& B, float C = 1.f); // decl\nvoid X::F(int A, const V& Other, float C) // decl\n{\n\tF(1, b);\n\tF(F(1, b, 2), F(3, c), 4);\n\tBind(&X::F);\n}\n";
        // B first, a new one in the middle, A gone.
        let (now, left) = run(text, |p| vec![p[1].clone(), Param { kind: "bool".into(), name: "New".into(), value: "true".into(), ..Default::default() }, p[2].clone()]);
        assert_eq!(now, "void F(const V& B, bool New, float C = 1.f); // decl\nvoid X::F(const V& Other, bool New, float C) // decl\n{\n\tF(b, true);\n\tF(F(c, true), true, 4);\n\tBind(&X::F);\n}\n");
        assert_eq!(left.iter().map(|l| l.0).collect::<Vec<_>>(), [5]);
        // The same as before changes nothing.
        assert_eq!(run(text, |p| p.to_vec()).0, text);
    }

    #[test]
    fn what_was_left_out_is_written_if_it_has_to_be() {
        let text = "void F(int A = 1, int B = 2); // decl\nF();\nF(7);\n";
        let (now, _) = run(text, |p| vec![p[1].clone(), p[0].clone()]);
        assert_eq!(now, "void F(int B = 2, int A = 1); // decl\nF();\nF(2, 7);\n");
        // A new one with a value of its own can be left out as well.
        let new = |value: &str| Param { kind: "int".into(), name: "C".into(), default: "3".into(), value: value.into(), ..Default::default() };
        assert_eq!(run(text, |p| vec![p[0].clone(), p[1].clone(), new("")]).0, "void F(int A = 1, int B = 2, int C = 3); // decl\nF();\nF(7);\n");
        assert_eq!(run(text, |p| vec![p[0].clone(), p[1].clone(), new("9")]).0, "void F(int A = 1, int B = 2, int C = 3); // decl\nF(1, 2, 9);\nF(7, 2, 9);\n");
        // No value at all: that is for a person.
        let (now, left) = run("void F(); // decl\nF();\n", |_| vec![Param { default: String::new(), ..new("") }]);
        assert_eq!((now.as_str(), left.len()), ("void F(int C); // decl\nF();\n", 1));
    }

    #[test]
    fn types_change_where_it_is_declared_and_lines_stay() {
        let text = "void F( // decl\n\tint A,\n\tint B\n);\n";
        let (now, _) = run(text, |p| vec![Param { kind: "long".into(), ..p[1].clone() }, p[0].clone()]);
        assert!(now.contains("long B") && now.contains("\n\tint A") && now.ends_with("\n);\n"), "{now}");
        assert_eq!(read(&["int A"])[0].name, "A");
    }

    #[test]
    fn what_servers_made_is_found_to_get_a_name() {
        assert_eq!(placeholder("auto placeholder = a * b;\n"), Some("placeholder"));
        assert_eq!(placeholder("int extracted(int &c) {"), Some("extracted"));
        assert_eq!(placeholder("not_extracted placeholders"), None);
    }
}
