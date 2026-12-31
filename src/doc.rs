//! A text document: contents, cursor, undo, and careful loading and saving.

use crate::{
    db::Connection,
    fold::{Fold, Kind, Rows},
    syntax::{Highlighter, Lang, Tok},
};
use ropey::Rope;
use std::{
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
}

struct Group {
    edits: Vec<Edit>,
    before: (usize, usize, u64),
    after: (usize, usize, u64),
    time: Instant,
    typing: bool,
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub start: (usize, usize),
    pub end: (usize, usize),
    /// 1 = error, 2 = warning, 3 = info, 4 = hint
    pub severity: u8,
    pub message: String,
    /// Not needed, so it is shown in gray.
    pub faded: bool,
    /// An include or using that nothing needs.
    pub unused: bool,
    /// As the server said it, to ask what can be done about it.
    pub raw: crate::json::Json,
}

/// A name in the code and what it is, as the language server says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Name {
    pub line: usize,
    /// In UTF-16 units, as servers count.
    pub col: usize,
    pub len: usize,
    pub tok: Tok,
}

pub struct Doc {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub rope: Rope,
    pub cursor: usize,
    pub anchor: usize,
    /// Column kept while moving up and down through shorter lines.
    pub want_col: Option<usize>,
    pub reveal: bool,
    /// The first line that is seen, as of the last picture.
    pub top: usize,
    /// The next picture begins with that line.
    pub to_top: bool,
    pub readonly: Option<String>,
    pub version: i32,
    pub lang: Lang,
    /// Where its queries run. None: the database chosen in the panel.
    pub database: Option<Connection>,
    pub hl: Highlighter,
    pub diags: Vec<Diag>,
    /// The version and file that were last looked through for mistakes.
    pub checked: Option<(i32, PathBuf)>,
    /// In the order of the text.
    pub names: Vec<Name>,
    pub disk_changed: bool,
    /// Breakpoints and where a debugged program stands, for the next picture.
    pub gutter: crate::editor::Gutter,
    /// What stands above lines, and what it was last worked out for.
    pub notes: Vec<crate::blueprints::Note>,
    pub noted: (i32, u32, bool),
    /// Lines that came and went: where, whether from its start, how many went
    /// and how many came. Whoever keeps lines of this file takes them.
    pub shifts: Vec<(usize, bool, usize, usize)>,
    /// What can be collapsed, in the order in which it begins.
    pub folds: Vec<Fold>,
    /// Whether anything of its kind of file can be.
    pub foldable: bool,
    /// The version that was last looked through for it. 0 = none yet.
    pub folds_asked: i32,
    /// First lines of what was collapsed before the file was read again.
    reclose: Vec<String>,
    /// Longest line so far, for horizontal scrolling. 0 = not measured yet.
    pub widest: usize,
    crlf: bool,
    bom: bool,
    stamp: Option<(SystemTime, u64)>,
    undo: Vec<Group>,
    redo: Vec<Group>,
    rev: u64,
    next_rev: u64,
    saved_rev: u64,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

struct Loaded {
    text: String,
    crlf: bool,
    bom: bool,
    readonly: Option<String>,
}

fn decode(bytes: &[u8]) -> Loaded {
    let (bom, body) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (true, rest),
        None => (false, bytes),
    };
    let (text, readonly) = if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        (String::from_utf16_lossy(&units), Some("UTF-16 file, opened read-only".into()))
    } else {
        match std::str::from_utf8(body) {
            Ok(s) => (s.to_owned(), None),
            Err(_) => (String::from_utf8_lossy(body).into_owned(), Some("Not UTF-8, opened read-only".into())),
        }
    };
    // Line endings are only simplified when every line agrees, so saving a
    // file never changes lines that weren't edited.
    let crlf_count = text.matches("\r\n").count();
    let crlf = crlf_count > 0 && crlf_count == text.matches('\n').count() && crlf_count == text.matches('\r').count();
    Loaded { text: if crlf { text.replace("\r\n", "\n") } else { text }, crlf, bom, readonly }
}

impl Doc {
    pub fn scratch(id: u64, title: &str, text: &str, lang: Lang) -> Self {
        Self {
            id,
            path: None,
            title: title.into(),
            rope: Rope::from_str(text),
            cursor: 0,
            anchor: 0,
            want_col: None,
            reveal: false,
            top: 0,
            to_top: false,
            readonly: None,
            version: 1,
            lang,
            database: None,
            hl: Highlighter::default(),
            diags: vec![],
            checked: None,
            names: vec![],
            disk_changed: false,
            gutter: Default::default(),
            shifts: vec![],
            folds: vec![],
            foldable: false,
            notes: vec![],
            noted: (-1, 0, false),
            folds_asked: 0,
            reclose: vec![],
            widest: 0,
            crlf: false,
            bom: false,
            stamp: None,
            undo: vec![],
            redo: vec![],
            rev: 0,
            next_rev: 1,
            saved_rev: 0,
        }
    }

    pub fn open(id: u64, path: &Path) -> io::Result<Self> {
        let stamp = stamp(path);
        if stamp.is_some_and(|s| s.1 > 64 << 20) {
            return Err(io::Error::other("file is larger than 64 MB"));
        }
        let bytes = fs::read(path)?;
        if bytes[..bytes.len().min(8000)].contains(&0) && !bytes.starts_with(b"\xFF\xFE") {
            return Err(io::Error::other("binary file"));
        }
        let l = decode(&bytes);
        let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut d = Self::scratch(id, &title, &l.text, Lang::of(path));
        (d.path, d.crlf, d.bom, d.readonly, d.stamp) = (Some(path.into()), l.crlf, l.bom, l.readonly, stamp);
        Ok(d)
    }

    /// Line ending and encoding, for people.
    pub fn format(&self) -> (&'static str, &'static str) {
        (if self.crlf { "CRLF" } else { "LF" }, if self.bom { "UTF-8 BOM" } else { "UTF-8" })
    }
    /// Its file has another name or place now.
    pub fn moved(&mut self, to: PathBuf) {
        self.title = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.lang = Lang::of(&to);
        self.path = Some(to);
        self.folds_asked = 0;
    }
    /// What its ending means may have changed.
    pub fn look_again(&mut self) {
        if let Some(p) = &self.path {
            self.lang = Lang::of(p);
            self.hl = Default::default();
            self.folds_asked = 0;
        }
    }
    pub fn dirty(&self) -> bool {
        self.rev != self.saved_rev
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut text = self.rope.to_string();
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        let mut out = if self.bom { b"\xEF\xBB\xBF".to_vec() } else { vec![] };
        out.extend_from_slice(text.as_bytes());
        out
    }

    /// Refuses to replace a file that changed on disk unless `force` is set.
    pub fn save(&mut self, force: bool) -> io::Result<()> {
        if let Some(why) = &self.readonly {
            return Err(io::Error::other(why.clone()));
        }
        let path = self.path.clone().ok_or_else(|| io::Error::other("this tab has no file"))?;
        if !force && self.stamp.is_some() && stamp(&path) != self.stamp {
            self.disk_changed = true;
            return Err(io::Error::other("the file changed on disk"));
        }
        fs::write(&path, self.bytes())?;
        self.stamp = stamp(&path);
        self.saved_rev = self.rev;
        self.disk_changed = false;
        self.break_undo();
        Ok(())
    }

    /// What the settings want done before saving. Undo takes it back.
    pub fn tidy(&mut self, trim: bool, newline: bool) {
        let (line, col) = (self.line_of(self.cursor), self.cursor - self.rope.line_to_char(self.line_of(self.cursor)));
        let mut edits = vec![];
        let last = self.rope.len_lines() - 1;
        if trim && self.path.as_ref().is_none_or(|p| p.extension().is_none_or(|e| !e.eq_ignore_ascii_case("md"))) {
            for l in 0..=last {
                let text = self.line_text(l);
                let keep = text.trim_end_matches([' ', '\t']).chars().count();
                let start = self.rope.line_to_char(l);
                if keep < text.chars().count() {
                    edits.push((start + keep..start + text.chars().count(), String::new()));
                }
            }
        }
        let n = self.rope.len_chars();
        if newline && n > 0 && self.rope.char(n - 1) != '\n' {
            match edits.last_mut() {
                // The two would touch each other.
                Some(e) if e.0.end == n => e.1 = "\n".into(),
                _ => edits.push((n..n, "\n".into())),
            }
        }
        if edits.is_empty() || self.readonly.is_some() {
            return;
        }
        self.replace_many(edits);
        let at = self.at(line, col);
        self.set_cursor(at, false);
        self.reveal = false;
    }

    /// Follows changes made by other programs. Unsaved work is never replaced;
    /// it's flagged instead. Returns true if the text was reloaded.
    pub fn check_disk(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        let now = stamp(path);
        if now.is_none() || now == self.stamp {
            return false;
        }
        if self.dirty() {
            self.disk_changed = true;
            return false;
        }
        self.reload()
    }

    pub fn reload(&mut self) -> bool {
        let Some(path) = self.path.clone() else { return false };
        let now = stamp(&path);
        let Ok(bytes) = fs::read(&path) else { return false };
        let l = decode(&bytes);
        (self.crlf, self.bom, self.readonly, self.stamp) = (l.crlf, l.bom, l.readonly, now);
        let old = self.rope.to_string();
        if old != l.text {
            let cursor = self.cursor;
            self.reclose = self.folds.iter().filter(|f| f.closed).map(|f| self.line_text(f.from)).collect();
            self.break_undo();
            self.raw_replace(0..self.rope.len_chars(), &l.text);
            self.break_undo();
            self.cursor = cursor.min(self.rope.len_chars());
            self.anchor = self.cursor;
        }
        self.saved_rev = self.rev;
        self.disk_changed = false;
        old != l.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }
    pub fn selected_text(&self) -> String {
        self.rope.slice(self.selection()).to_string()
    }
    pub fn set_cursor(&mut self, at: usize, extend: bool) {
        self.cursor = at.min(self.rope.len_chars());
        if !extend {
            self.anchor = self.cursor;
        }
        self.want_col = None;
        self.reveal = true;
        self.break_undo();
    }
    /// The line and column of the cursor, and the first line that is seen.
    pub fn place(&self) -> [usize; 3] {
        let line = self.line_of(self.cursor);
        [line, self.cursor - self.rope.line_to_char(line), self.top]
    }
    /// Goes back to such a place, as far as the text still has it.
    pub fn put(&mut self, [line, col, top]: [usize; 3]) {
        self.set_cursor(self.at(line, col), false);
        (self.reveal, self.top, self.to_top) = (false, top.min(self.rope.len_lines() - 1), true);
    }
    pub fn select(&mut self, r: Range<usize>) {
        self.set_cursor(r.start, false);
        self.set_cursor(r.end, true);
    }

    pub fn line_of(&self, at: usize) -> usize {
        self.rope.char_to_line(at.min(self.rope.len_chars()))
    }
    /// End of the line's text, before its line break.
    pub fn line_end(&self, line: usize) -> usize {
        let s = self.rope.line_to_char(line);
        let l = self.rope.line(line);
        let n = l.len_chars();
        s + if n > 0 && l.char(n - 1) == '\n' { n - 1 } else { n }
    }
    pub fn line_text(&self, line: usize) -> String {
        let mut s = self.rope.line(line).to_string();
        if s.ends_with('\n') {
            s.pop();
        }
        s
    }
    pub fn at(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.rope.len_lines() - 1);
        (self.rope.line_to_char(line) + col).min(self.line_end(line))
    }

    /// Language servers count columns in UTF-16 units.
    pub fn to_lsp(&self, at: usize) -> (usize, usize) {
        let line = self.line_of(at);
        let units = |c| self.rope.char_to_utf16_cu(c);
        (line, units(at) - units(self.rope.line_to_char(line)))
    }
    pub fn from_lsp(&self, (line, col): (usize, usize)) -> usize {
        if line >= self.rope.len_lines() {
            return self.rope.len_chars();
        }
        let start = self.rope.char_to_utf16_cu(self.rope.line_to_char(line));
        self.rope.utf16_cu_to_char((start + col).min(self.rope.len_utf16_cu())).min(self.line_end(line))
    }

    fn raw_replace(&mut self, r: Range<usize>, text: &str) -> usize {
        let edit = Edit { at: r.start, removed: self.rope.slice(r.clone()).to_string(), inserted: text.into() };
        let before = (self.cursor, self.anchor, self.rev);
        self.apply(&edit);
        self.rev = self.next_rev;
        self.next_rev += 1;
        self.cursor = r.start + text.chars().count();
        self.anchor = self.cursor;
        let after = (self.cursor, self.anchor, self.rev);
        self.redo.clear();
        let typing = edit.removed.is_empty() && text.chars().count() == 1 && text != "\n";
        match self.undo.last_mut() {
            Some(g)
                if typing
                    && g.typing
                    && g.after.0 == edit.at
                    && g.after.2 != self.saved_rev
                    && g.time.elapsed() < Duration::from_secs(1) =>
            {
                g.edits.push(edit);
                g.after = after;
                g.time = Instant::now();
            }
            _ => self.undo.push(Group { edits: vec![edit], before, after, time: Instant::now(), typing }),
        }
        self.cursor
    }

    fn apply(&mut self, e: &Edit) {
        let at = self.rope.char_to_line(e.at);
        self.hl.invalidate(at);
        self.move_names(e);
        let ends = |s: &str| s.matches('\n').count();
        let (gone, new) = (ends(&e.removed), ends(&e.inserted));
        if gone + new > 0 {
            let whole = self.rope.line_to_char(at) == e.at && (gone == 0 || e.removed.ends_with('\n'));
            self.move_folds(at, whole, gone, new);
        }
        if gone + new > 0 && !self.diags.is_empty() {
            // Problems stay with their lines until the server has looked again.
            // Those of lines that went, or were cut in two, are gone.
            let whole = self.rope.line_to_char(at) == e.at && (gone == 0 || e.removed.ends_with('\n'));
            let from = if whole { at + gone } else { at + gone + 1 };
            self.diags.retain(|d| d.start.0 >= from || (d.end.0 < at) || (!whole && d.end.0 == at));
            for d in self.diags.iter_mut().filter(|d| d.start.0 >= from) {
                (d.start.0, d.end.0) = (d.start.0 + new - gone, d.end.0 + new - gone);
            }
        }
        // Everything at once is a file read again: nobody knows what moved.
        if gone + new > 0 && e.removed.len() < self.rope.len_bytes() {
            self.shifts.push((at, self.rope.line_to_char(at) == e.at, gone, new));
        }
        self.rope.remove(e.at..e.at + e.removed.chars().count());
        self.rope.insert(e.at, &e.inserted);
        // Only the edited lines can have become the longest.
        for l in self.rope.char_to_line(e.at)..=self.rope.char_to_line(e.at + e.inserted.chars().count()) {
            self.widest = self.widest.max(self.width(l));
        }
        self.version += 1;
        self.want_col = None;
        self.reveal = true;
    }

    /// Known names go along with the text until the server has looked again, so
    /// that colours don't flicker while typing.
    fn move_names(&mut self, e: &Edit) {
        if self.names.is_empty() {
            return;
        }
        let units = |s: &str| s.encode_utf16().count();
        let from = self.to_lsp(e.at);
        let after = |s: &str| match s.rsplit_once('\n') {
            Some((all, last)) => (from.0 + all.matches('\n').count() + 1, units(last)),
            None => (from.0, from.1 + units(s)),
        };
        let (end, to) = (after(&e.removed), after(&e.inserted));
        let word = |s: &str| s.chars().all(|c| c.is_alphanumeric() || c == '_');
        self.names.retain_mut(|n| {
            let last = (n.line, n.col + n.len);
            if (n.line, n.col) <= from && end <= last && word(&e.inserted) {
                // Written into or at the end of the name itself.
                n.len = n.len + to.1 - end.1;
            } else if (n.line, n.col) >= end {
                if n.line == end.0 {
                    n.col = n.col - end.1 + to.1;
                }
                n.line = n.line - end.0 + to.0;
            } else if last > from {
                return false;
            }
            n.len > 0
        });
    }

    /// The names in a line, as ranges of its characters. One that isn't exactly
    /// a word any more is left out.
    pub fn names_in(&self, line: usize, text: &str) -> Vec<(Range<usize>, Tok)> {
        let from = self.names.partition_point(|n| n.line < line);
        let here = self.names[from..].iter().take_while(|n| n.line == line);
        let start = self.rope.line_to_char(line);
        let chars: Vec<char> = if from < self.names.len() && self.names[from].line == line { text.chars().collect() } else { return vec![] };
        let word = |i: usize| chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
        here.map(|n| (self.from_lsp((line, n.col)) - start..self.from_lsp((line, n.col + n.len)) - start, n.tok))
            .filter(|(r, _)| r.clone().all(word) && !word(r.end) && (r.start == 0 || !word(r.start - 1)))
            .collect()
    }

    /// Folds stay with their lines until the text is looked through again.
    /// `whole`: only complete lines came or went.
    fn move_folds(&mut self, at: usize, whole: bool, gone: usize, new: usize) {
        let end = at + gone;
        self.folds.retain_mut(|f| {
            if f.from > end || (whole && f.from == end) {
                (f.from, f.to) = (f.from - gone + new, f.to - gone + new);
                return true;
            }
            // Its first or last line went.
            if f.from > at || (whole && f.from == at) || (f.to >= at && f.to < end) {
                return false;
            }
            if f.to >= end {
                f.to = f.to - gone + new;
            }
            f.to > f.from
        });
    }

    /// Takes what was found in this text. What is collapsed stays so.
    pub fn set_folds(&mut self, mut found: Vec<Fold>) {
        let again = std::mem::take(&mut self.reclose);
        for f in &mut found {
            f.closed = self.folds.iter().any(|o| o.closed && (o.from, o.kind) == (f.from, f.kind)) || (!again.is_empty() && again.contains(&self.line_text(f.from)));
        }
        self.folds = found;
        // Nothing closes over the cursor by itself.
        self.open_at(self.line_of(self.cursor));
    }

    pub fn rows(&self) -> Rows {
        Rows::new(&self.folds)
    }

    /// Opens everything that hides a line.
    pub fn open_at(&mut self, line: usize) {
        for f in self.folds.iter_mut().filter(|f| f.from < line && line <= f.to) {
            f.closed = false;
        }
    }

    /// Collapses or expands these. A cursor in what is hidden goes in front of it.
    pub fn fold(&mut self, closed: bool, which: impl Fn(&Fold) -> bool) {
        for f in self.folds.iter_mut().filter(|f| which(f)) {
            f.closed = closed;
        }
        if let Some((line, _)) = self.rows().beside(self.line_of(self.cursor)) {
            self.set_cursor(self.line_end(line), false);
        }
    }

    /// Collapses the innermost part around the cursor that isn't yet.
    pub fn collapse(&mut self) {
        let line = self.line_of(self.cursor);
        if let Some(from) = self.folds.iter().rev().find(|f| !f.closed && (f.from..=f.to).contains(&line)).map(|f| f.from) {
            self.fold(true, |f| f.from == from);
        }
    }

    pub fn expand(&mut self) {
        let line = self.line_of(self.cursor);
        self.fold(false, |f| f.from == line);
    }

    /// Collapses all of a kind.
    pub fn collapse_all(&mut self, kind: Kind) {
        self.fold(true, |f| f.kind == kind);
    }

    /// A place that can be seen: past what is hidden, or in front of it.
    pub fn seen(&self, at: usize, forward: bool) -> usize {
        match self.rows().beside(self.line_of(at)) {
            Some((_, after)) if forward && after < self.rope.len_lines() => self.rope.line_to_char(after),
            Some((before, _)) => self.line_end(before),
            None => at,
        }
    }

    fn width(&self, line: usize) -> usize {
        let l = self.rope.line(line);
        l.len_chars() + 3 * l.chars().take_while(|c| *c == '\t').count()
    }
    pub fn measure(&mut self) {
        self.widest = (0..self.rope.len_lines()).map(|l| self.width(l)).max().unwrap_or(0).max(1);
    }

    fn break_undo(&mut self) {
        if let Some(g) = self.undo.last_mut() {
            g.typing = false;
        }
    }

    pub fn replace(&mut self, r: Range<usize>, text: &str) {
        if self.readonly.is_none() && !(r.is_empty() && text.is_empty()) {
            self.raw_replace(r, text);
        }
    }
    pub fn insert(&mut self, text: &str) {
        self.replace(self.selection(), text);
    }

    /// Several replacements as one undo step. Ranges must not overlap.
    pub fn replace_many(&mut self, mut edits: Vec<(Range<usize>, String)>) {
        if self.readonly.is_some() || edits.is_empty() {
            return;
        }
        edits.sort_by_key(|(r, _)| std::cmp::Reverse((r.start, r.end)));
        let first = self.undo.len();
        for (r, t) in edits {
            self.break_undo();
            self.raw_replace(r, &t);
        }
        let mut groups = self.undo.split_off(first).into_iter();
        if let Some(mut g) = groups.next() {
            for next in groups {
                g.edits.extend(next.edits);
                g.after = next.after;
            }
            g.typing = false;
            self.undo.push(g);
        }
    }

    pub fn undo(&mut self) {
        if let Some(g) = self.undo.pop() {
            for e in g.edits.iter().rev() {
                self.apply(&Edit { at: e.at, removed: e.inserted.clone(), inserted: e.removed.clone() });
            }
            (self.cursor, self.anchor, self.rev) = g.before;
            self.redo.push(g);
        }
    }
    pub fn redo(&mut self) {
        if let Some(mut g) = self.redo.pop() {
            for e in &g.edits {
                self.apply(e);
            }
            (self.cursor, self.anchor, self.rev) = g.after;
            g.typing = false;
            self.undo.push(g);
        }
    }

    pub fn word_at(&self, at: usize) -> Range<usize> {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let (mut s, mut e) = (at, at);
        while s > 0 && word(self.rope.char(s - 1)) {
            s -= 1;
        }
        while e < self.rope.len_chars() && word(self.rope.char(e)) {
            e += 1;
        }
        s..e
    }

    pub fn word_step(&self, at: usize, forward: bool) -> usize {
        let class = |c: char| if c.is_alphanumeric() || c == '_' { 2 } else if c.is_whitespace() { 0 } else { 1 };
        let n = self.rope.len_chars();
        let mut i = at;
        if forward {
            if i < n {
                let k = class(self.rope.char(i));
                while i < n && class(self.rope.char(i)) == k && self.rope.char(i) != '\n' {
                    i += 1;
                }
                while i < n && class(self.rope.char(i)) == 0 && self.rope.char(i) != '\n' {
                    i += 1;
                }
                if i == at {
                    i += 1;
                }
            }
        } else {
            while i > 0 && class(self.rope.char(i - 1)) == 0 && (self.rope.char(i - 1) != '\n' || i == at) {
                i -= 1;
            }
            if i > 0 && self.rope.char(i - 1) != '\n' {
                let k = class(self.rope.char(i - 1));
                while i > 0 && class(self.rope.char(i - 1)) == k {
                    i -= 1;
                }
            }
        }
        i
    }

    fn selected_lines(&self) -> Range<usize> {
        let s = self.selection();
        let (a, mut b) = (self.line_of(s.start), self.line_of(s.end));
        if b > a && self.rope.line_to_char(b) == s.end {
            b -= 1;
        }
        a..b + 1
    }

    /// Rewrites each selected line and keeps those lines selected.
    fn edit_lines(&mut self, f: impl Fn(&str) -> String) {
        let lines = self.selected_lines();
        let had_selection = !self.selection().is_empty();
        let (line, end_gap) = (self.line_of(self.cursor), self.line_end(self.line_of(self.cursor)) - self.cursor);
        let edits: Vec<_> = lines
            .clone()
            .filter_map(|l| {
                let (old, r) = (self.line_text(l), self.rope.line_to_char(l)..self.line_end(l));
                let new = f(&old);
                (new != old).then_some((r, new))
            })
            .collect();
        self.replace_many(edits);
        if had_selection {
            self.anchor = self.rope.line_to_char(lines.start);
            self.cursor = self.line_end(lines.end - 1);
        } else {
            self.cursor = self.line_end(line).saturating_sub(end_gap).max(self.rope.line_to_char(line));
            self.anchor = self.cursor;
        }
    }

    /// Follows the file's own style: tabs unless its lines start with spaces.
    pub fn indent_unit(&self) -> String {
        for l in self.rope.lines().take(400) {
            if l.chars().next() == Some('\t') {
                return "\t".into();
            }
            let n = l.chars().take_while(|c| *c == ' ').count();
            if n >= 2 && l.len_chars() > n + 1 {
                return " ".repeat(if n % 4 == 0 { 4 } else { 2 });
            }
        }
        if self.lang == Lang::Cpp { "\t".into() } else { "    ".into() }
    }

    pub fn indent(&mut self, out: bool) {
        let unit = self.indent_unit();
        if out {
            self.edit_lines(|l| {
                let n = if l.starts_with('\t') { 1 } else { l.chars().take(unit.len().max(4)).take_while(|c| *c == ' ').count() };
                l[n..].to_owned()
            });
        } else if self.selected_lines().len() > 1 {
            self.edit_lines(|l| if l.is_empty() { String::new() } else { format!("{unit}{l}") });
        } else {
            self.insert(&unit);
        }
    }

    pub fn toggle_comment(&mut self) {
        let Some(mark) = self.lang.line_comment() else { return };
        let all = self.selected_lines().all(|l| {
            let t = self.line_text(l);
            t.trim().is_empty() || t.trim_start().starts_with(mark)
        });
        self.edit_lines(|l| {
            let pad = l.len() - l.trim_start().len();
            if l.trim().is_empty() {
                l.to_owned()
            } else if all {
                let rest = &l[pad + mark.len()..];
                format!("{}{}", &l[..pad], rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                format!("{}{mark} {}", &l[..pad], &l[pad..])
            }
        });
    }

    pub fn newline(&mut self) {
        let s = self.selection();
        let line = self.line_text(self.line_of(s.start));
        let col = s.start - self.rope.line_to_char(self.line_of(s.start));
        let mut pad: String = line.chars().take(col).take_while(|c| *c == ' ' || *c == '\t').collect();
        let prev = (s.start > 0).then(|| self.rope.char(s.start - 1));
        let next = (s.end < self.rope.len_chars()).then(|| self.rope.char(s.end));
        if prev == Some('{') {
            let base = pad.clone();
            pad += &self.indent_unit();
            if next == Some('}') {
                self.insert(&format!("\n{pad}\n{base}"));
                self.cursor -= base.chars().count() + 1;
                self.anchor = self.cursor;
                return;
            }
        }
        self.insert(&format!("\n{pad}"));
    }

    /// Typing with bracket pairing.
    pub fn type_text(&mut self, text: &str) {
        let mut it = text.chars();
        let (Some(c), None) = (it.next(), it.next()) else { return self.insert(text) };
        let next = (self.cursor < self.rope.len_chars()).then(|| self.rope.char(self.cursor));
        let empty = self.selection().is_empty();
        if empty && next == Some(c) && matches!(c, ')' | ']' | '}' | '"') {
            return self.set_cursor(self.cursor + 1, false);
        }
        let prev_word = self.cursor > 0 && self.rope.char(self.cursor - 1).is_alphanumeric();
        let close = match c {
            '(' => ")",
            '[' => "]",
            '{' => "}",
            '"' if !prev_word => "\"",
            _ => "",
        };
        let roomy = next.is_none_or(|n| n.is_whitespace() || ")]};,".contains(n));
        if !close.is_empty() && !empty {
            let inner = self.selected_text();
            let start = self.selection().start;
            self.insert(&format!("{c}{inner}{close}"));
            self.select(start + 1..start + 1 + inner.chars().count());
        } else if !close.is_empty() && roomy && self.lang != Lang::Plain {
            self.insert(&format!("{c}{close}"));
            self.cursor -= 1;
            self.anchor = self.cursor;
        } else {
            self.insert(text);
        }
    }

    pub fn backspace(&mut self, word: bool) {
        let s = self.selection();
        if !s.is_empty() {
            return self.replace(s, "");
        }
        if s.start == 0 {
            return;
        }
        let from = if word { self.word_step(s.start, false) } else { s.start - 1 };
        let pair = !word && s.end < self.rope.len_chars() && {
            let (a, b) = (self.rope.char(from), self.rope.char(s.end));
            matches!((a, b), ('(', ')') | ('[', ']') | ('{', '}') | ('"', '"'))
        };
        self.replace(from..s.end + pair as usize, "");
    }

    pub fn delete(&mut self, word: bool) {
        let s = self.selection();
        if !s.is_empty() {
            self.replace(s, "");
        } else if s.end < self.rope.len_chars() {
            let to = if word { self.word_step(s.end, true) } else { s.end + 1 };
            self.replace(s.end..to, "");
        }
    }

    /// The current line including its line break, for cut and copy without a selection.
    pub fn whole_line(&self) -> Range<usize> {
        let l = self.line_of(self.cursor);
        let end = self.line_end(l);
        self.rope.line_to_char(l)..(end + 1).min(self.rope.len_chars())
    }

    pub fn duplicate(&mut self) {
        let s = self.selection();
        if s.is_empty() {
            let l = self.line_of(self.cursor);
            let (text, end, cursor) = (self.line_text(l), self.line_end(l), self.cursor);
            self.replace(end..end, &format!("\n{text}"));
            self.set_cursor(cursor + text.chars().count() + 1, false);
        } else {
            let text = self.selected_text();
            self.replace(s.end..s.end, &text);
        }
    }

    pub fn find(&self, needle: &str, from: usize, forward: bool) -> Option<Range<usize>> {
        if needle.is_empty() {
            return None;
        }
        let hits = self.find_all(needle);
        let hit = if forward {
            hits.iter().find(|r| r.start >= from).or(hits.first())
        } else {
            hits.iter().rev().find(|r| r.end <= from).or(hits.last())
        };
        hit.cloned()
    }

    /// Ignores case unless the search text contains a capital letter.
    pub fn find_all(&self, needle: &str) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return vec![];
        }
        let exact = needle.chars().any(char::is_uppercase);
        // One char in, one char out, so positions still match the document.
        let fold = |c: char| if exact { c } else { c.to_lowercase().next().unwrap_or(c) };
        let want: Vec<char> = needle.chars().map(fold).collect();
        let text: Vec<char> = self.rope.chars().map(fold).collect();
        let (mut hits, mut i) = (vec![], 0);
        while !want.is_empty() && i + want.len() <= text.len() {
            if text[i..].starts_with(&want) {
                hits.push(i..i + want.len());
                i += want.len();
            } else {
                i += 1;
            }
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(t: &str) -> Doc {
        Doc::scratch(0, "t", t, Lang::Cpp)
    }

    #[test]
    fn folds_stay_with_their_lines() {
        let mut seed = 11u64;
        let mut r = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..3000 {
            let mut d = doc("a\nvoid f() {\n\tb();\n\tc();\n}\nd\nvoid g() {\n\te();\n}\nh\n");
            d.set_folds(crate::fold::find(&d.rope, Lang::Cpp, None));
            d.fold(true, |_| true);
            assert_eq!(d.folds.len(), 2);
            for _ in 0..3 {
                let a = r(d.rope.len_chars() + 1);
                let b = (a + r(12)).min(d.rope.len_chars());
                d.replace(a..b, ["", "x", "\n", "x\ny", "x\n", "\n\n"][r(6)]);
                assert!(d.folds.iter().all(|f| f.from < f.to && f.to < d.rope.len_lines()));
                // One whose first line is whole is where it is found again.
                for name in ["void f() {", "void g() {"] {
                    let at = (0..d.rope.len_lines()).find(|l| d.line_text(*l) == name);
                    if let (Some(at), true) = (at, d.folds.len() == 2) {
                        assert!(d.folds.iter().any(|f| f.from == at), "{name} {:?} {:?}", d.folds, d.rope.to_string());
                    }
                }
            }
            for _ in 0..3 {
                d.undo();
                assert!(d.folds.iter().all(|f| f.from < f.to && f.to < d.rope.len_lines()));
            }
        }
    }

    #[test]
    fn what_is_collapsed_stays_so_when_the_file_changes() {
        let p = std::env::temp_dir().join(format!("codex-{}-folds.cpp", std::process::id()));
        fs::write(&p, "void f() {\n}\nvoid g() {\n}\n").unwrap();
        let mut d = Doc::open(0, &p).unwrap();
        let look = |d: &mut Doc| d.set_folds(crate::fold::find(&d.rope, Lang::Cpp, None));
        look(&mut d);
        d.fold(true, |f| f.from == 2);
        fs::write(&p, "int a;\nvoid f() {\n}\n\nvoid g() {\n}\n").unwrap();
        assert!(d.reload());
        look(&mut d);
        assert_eq!(d.folds.iter().map(|f| (f.from, f.closed)).collect::<Vec<_>>(), [(1, false), (4, true)]);
        fs::remove_file(p).unwrap();
    }

    fn round_trip(name: &str, bytes: &[u8]) {
        let p = std::env::temp_dir().join(format!("codex-{}-{name}.txt", std::process::id()));
        fs::write(&p, bytes).unwrap();
        let mut d = Doc::open(0, &p).unwrap();
        d.save(false).unwrap();
        assert_eq!(fs::read(&p).unwrap(), bytes, "{name}");
        fs::remove_file(p).unwrap();
    }

    #[test]
    fn saving_unedited_files_is_byte_exact() {
        round_trip("crlf", b"a\r\nb\r\n");
        round_trip("lf", b"a\nb");
        round_trip("mixed", b"a\r\nb\nc\rd\r\n");
        round_trip("bom", b"\xEF\xBB\xBFa\r\n");
        round_trip("unicode", "é\u{2028}x\u{85}y\n".as_bytes());
        round_trip("empty", b"");
    }

    #[test]
    fn unknown_encodings_cannot_be_saved() {
        let p = std::env::temp_dir().join(format!("codex-{}-ansi.txt", std::process::id()));
        fs::write(&p, b"caf\xE9").unwrap();
        let mut d = Doc::open(0, &p).unwrap();
        d.insert("x");
        assert!(!d.dirty() && d.save(true).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"caf\xE9");
        fs::remove_file(p).unwrap();
    }

    #[test]
    fn external_changes_never_clobber_unsaved_work() {
        let p = std::env::temp_dir().join(format!("codex-{}-ext.txt", std::process::id()));
        fs::write(&p, "one").unwrap();
        let mut d = Doc::open(0, &p).unwrap();
        fs::write(&p, "changed").unwrap();
        assert!(d.check_disk());
        assert_eq!(d.rope.to_string(), "changed");
        d.insert("mine ");
        fs::write(&p, "theirs again").unwrap();
        assert!(!d.check_disk() && d.disk_changed);
        assert!(d.save(false).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "theirs again");
        d.save(true).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "mine changed");
        fs::remove_file(p).unwrap();
    }

    #[test]
    fn names_go_along_with_the_text() {
        let mut d = doc("a Foo bar;\n🙂 Baz();\n");
        let name = |line, col, len, tok| Name { line, col, len, tok };
        d.names = vec![name(0, 2, 3, Tok::Type), name(0, 6, 3, Tok::Text), name(1, 3, 3, Tok::Func)];
        let seen = |d: &Doc| -> Vec<(String, Tok)> {
            (0..d.rope.len_lines()).flat_map(|l| {
                let t = d.line_text(l);
                d.names_in(l, &t).into_iter().map(|(r, k)| (t.chars().skip(r.start).take(r.len()).collect(), k)).collect::<Vec<_>>()
            }).collect()
        };
        let want = |v: &[(&str, Tok)]| v.iter().map(|(s, t)| (s.to_string(), *t)).collect::<Vec<_>>();
        assert_eq!(seen(&d), want(&[("Foo", Tok::Type), ("bar", Tok::Text), ("Baz", Tok::Func)]));
        // Longer, moved to the right, and onto another line.
        d.replace(5..5, "x");
        d.replace(0..0, "bb ");
        d.replace(9..10, "\n\n é ");
        assert_eq!(seen(&d), want(&[("Foox", Tok::Type), ("bar", Tok::Text), ("Baz", Tok::Func)]), "{}", d.rope);
        d.undo();
        d.undo();
        d.undo();
        assert_eq!(seen(&d).last(), want(&[("Baz", Tok::Func)]).last());
        // Two lines become one, and a name that goes is gone.
        let mut d = doc("Foo\nBar Baz");
        d.names = vec![name(0, 0, 3, Tok::Type), name(1, 0, 3, Tok::Type), name(1, 4, 3, Tok::Func)];
        d.replace(3..8, " ");
        assert_eq!(seen(&d), want(&[("Foo", Tok::Type), ("Baz", Tok::Func)]));
        d.replace(3..4, "");
        assert_eq!(d.rope.to_string(), "FooBaz");
        assert!(seen(&d).is_empty());
    }

    #[test]
    fn undo_groups_typing_and_tracks_saved_state() {
        let mut d = doc("");
        for c in ["a", "b", "c"] {
            d.type_text(c);
        }
        assert!(d.dirty());
        d.undo();
        assert_eq!(d.rope.to_string(), "");
        assert!(!d.dirty());
        d.redo();
        assert_eq!(d.rope.to_string(), "abc");
    }

    #[test]
    fn random_edits_undo_back_to_the_start() {
        let start = "void F()\n{\n\tint a = 1; // é🙂\n}\n";
        let mut d = doc(start);
        let mut seed = 12345u64;
        let mut r = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n.max(1)
        };
        for _ in 0..3000 {
            let n = d.rope.len_chars() + 1;
            let (a, b) = (r(n), r(n));
            if r(3) == 0 { d.select(a.min(b)..a.max(b).min(a.min(b) + 6)) } else { d.set_cursor(a, false) }
            match r(12) {
                0 => d.newline(),
                1 => d.backspace(r(2) == 0),
                2 => d.delete(r(2) == 0),
                3 => d.indent(r(2) == 0),
                4 => d.toggle_comment(),
                5 if d.rope.len_chars() < 4000 => d.duplicate(),
                6 => d.type_text("("),
                7 => d.type_text("{"),
                8 => d.undo(),
                9 => d.redo(),
                _ => d.type_text(["x", "é", "🙂", "\"", ")"][r(5)]),
            }
            assert!(d.cursor <= d.rope.len_chars() && d.anchor <= d.rope.len_chars());
            assert_eq!(d.from_lsp(d.to_lsp(d.cursor)), d.cursor);
        }
        while !d.undo.is_empty() {
            d.undo();
        }
        assert_eq!(d.rope.to_string(), start);
        assert!(!d.dirty());
    }

    #[test]
    fn editing_helpers() {
        let mut d = doc("\tif (x) {}");
        d.set_cursor(9, false);
        d.newline();
        assert_eq!(d.rope.to_string(), "\tif (x) {\n\t\t\n\t}");
        let mut d = doc("a\n\tb\n");
        d.select(0..4);
        d.toggle_comment();
        assert_eq!(d.rope.to_string(), "// a\n\t// b\n");
        d.toggle_comment();
        assert_eq!(d.rope.to_string(), "a\n\tb\n");
        let mut d = doc("foo bar foo");
        d.replace_many(vec![(0..3, "x".into()), (8..11, "yy".into())]);
        assert_eq!(d.rope.to_string(), "x bar yy");
        d.undo();
        assert_eq!(d.rope.to_string(), "foo bar foo");
        assert_eq!(d.find_all("FOO").len(), 0);
        assert_eq!(d.find_all("foo").len(), 2);
    }
}
