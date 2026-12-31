//! The two windows that search: "Find in project" looks inside of files, and
//! "Search everywhere" for files, symbols and commands by their names.

use crate::{
    app::{App, Cmd, MENUS, Msg},
    doc::Doc,
    editor, files,
    intel::key,
    json::Json,
    lsp, look,
    pattern::Pattern,
    theme::Theme,
};
use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Key, Layout, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use ropey::Rope;
use std::{
    collections::HashMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

/// The most lines that are listed.
const MOST: usize = 1000;
/// Longer files are data.
const LARGEST: u64 = 4 << 20;
const ROW: f32 = 24.0;

/// A line that has what was searched for.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    /// The part of the line that is shown, and where it matches.
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

impl Found {
    fn new(path: &Path, line: usize, text: &str, at: Vec<Range<usize>>) -> Self {
        let col = at.first().map_or(0, |r| r.start);
        let lead = text.chars().take_while(|c| c.is_whitespace()).count().min(col);
        // Far to the right, the line begins a little before the match.
        let from = if col - lead > 100 { col - 40 } else { lead };
        let cut = if from > lead { "…" } else { "" };
        let shown: String = cut.chars().chain(text.trim_end().chars().skip(from).take(300).map(|c| if c.is_control() { ' ' } else { c })).collect();
        let (long, more) = (shown.chars().count(), cut.chars().count());
        let marks = at.into_iter().map(|r| (r.start - from + more).min(long)..(r.end - from + more).min(long)).filter(|r| !r.is_empty()).collect();
        Self { path: path.into(), line, col, text: shown, marks }
    }
}

/// Which files count: `*.cs, !*.g.cs`, `cs` or `src/*.rs`.
#[derive(Default)]
struct Mask {
    only: Vec<String>,
    not: Vec<String>,
}

impl Mask {
    fn new(text: &str) -> Self {
        let mut m = Self::default();
        for p in text.split([',', ';', ' ']).map(|p| p.trim().replace('\\', "/").to_lowercase()).filter(|p| !p.is_empty()) {
            match p.strip_prefix('!') {
                Some("") => {}
                Some(p) => m.not.push(p.into()),
                None => m.only.push(p),
            }
        }
        m
    }

    fn takes(&self, rel: &str) -> bool {
        if self.only.is_empty() && self.not.is_empty() {
            return true;
        }
        let rel = rel.replace('\\', "/").to_lowercase();
        let name = rel.rsplit('/').next().unwrap_or("");
        let fits = |p: &String| {
            if p.contains('/') {
                like(p, &rel) || like(&format!("*/{p}"), &rel)
            } else if p.contains(['*', '?']) {
                like(p, name)
            } else {
                // A name, or an ending with or without its dot.
                name == p || name.strip_suffix(p.as_str()).is_some_and(|n| p.starts_with('.') || n.ends_with('.'))
            }
        };
        (self.only.is_empty() || self.only.iter().any(fits)) && !self.not.iter().any(fits)
    }
}

/// Whether `text` is like `mask`, where * is anything and ? one letter.
fn like(mask: &str, text: &str) -> bool {
    let (m, t): (Vec<char>, Vec<char>) = (mask.chars().collect(), text.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < t.len() {
        if i < m.len() && m[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < m.len() && (m[i] == '?' || m[i] == t[j]) {
            (i, j) = (i + 1, j + 1);
        } else if let Some((s, at)) = star {
            // The last * takes one more.
            star = Some((s, at + 1));
            (i, j) = (s + 1, at + 1);
        } else {
            return false;
        }
    }
    m[i..].iter().all(|c| *c == '*')
}

/// The text of a file, unless it is too long or isn't text.
fn read(path: &Path) -> Option<String> {
    if fs::metadata(path).ok()?.len() > LARGEST {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return None;
    }
    let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Some(String::from_utf8_lossy(body).into_owned())
}

/// Looks through files on several threads. `unsaved` has what is in the editor
/// instead of on the disk. A newer search changes `current`, which stops this one.
fn search(files: &[PathBuf], unsaved: &HashMap<PathBuf, Rope>, pattern: &Pattern, current: &AtomicU64, mine: u64) -> Vec<Found> {
    let (next, count, all) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(vec![]));
    let work = || {
        loop {
            let n = next.fetch_add(1, Ordering::Relaxed);
            let Some(path) = files.get(n) else { break };
            if current.load(Ordering::Relaxed) != mine || count.load(Ordering::Relaxed) >= MOST {
                break;
            }
            let open = if unsaved.is_empty() { None } else { unsaved.get(&key(path)).map(|r| r.to_string()) };
            let Some(text) = open.or_else(|| read(path)) else { continue };
            let mut found = vec![];
            pattern.lines(&text, |line, l, at| {
                found.push(Found::new(path, line, l, at));
                found.len() < MOST
            });
            if !found.is_empty() {
                count.fetch_add(found.len(), Ordering::Relaxed);
                all.lock().unwrap().push((n, found));
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 12).min(files.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(work);
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|a| a.0);
    let mut out: Vec<Found> = all.into_iter().flat_map(|a| a.1).collect();
    out.truncate(MOST);
    out
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Scope {
    #[default]
    Project,
    Folder,
    Open,
}

/// "Find in project". What was searched for stays when it closes.
#[derive(Default)]
pub struct Finder {
    pub open: bool,
    pub query: String,
    case: bool,
    words: bool,
    regex: bool,
    mask: String,
    scope: Scope,
    folder: String,
    focus: bool,
    found: Vec<Found>,
    searching: bool,
    problem: String,
    selected: usize,
    /// The chosen row has to come into view.
    moved: bool,
    /// Enter was pressed before the results were there.
    go: bool,
    preview: Option<(PathBuf, Doc, Vec<Range<usize>>)>,
    generation: Arc<AtomicU64>,
}

impl App {
    pub fn open_finder(&mut self, query: Option<String>) {
        if self.root.is_none() {
            return self.say("Open a project first");
        }
        self.palette_close();
        let f = &mut self.finder;
        if let Some(q) = query.filter(|q| *q != f.query) {
            (f.query, f.selected) = (q, 0);
        }
        (f.open, f.focus, f.moved, f.go) = (true, true, true, false);
        self.find_in_project();
    }

    /// Searches again if the window is open, as there are other files now.
    pub fn files_changed(&mut self) {
        if self.finder.open {
            self.find_in_project();
        }
    }

    fn find_in_project(&mut self) {
        let mine = self.finder.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let f = &mut self.finder;
        f.problem.clear();
        f.searching = false;
        let pattern = match Pattern::new(&f.query, f.case, f.words, f.regex) {
            Ok(p) if !f.query.is_empty() => p,
            other => {
                f.found.clear();
                f.preview = None;
                f.problem = other.err().unwrap_or_default();
                return;
            }
        };
        let root = self.root.clone().unwrap_or_default();
        let mut within = None;
        if f.scope == Scope::Folder {
            let dir = root.join(f.folder.trim().trim_matches('"').trim_matches(['/', '\\']));
            let dir = if Path::new(f.folder.trim()).is_absolute() { PathBuf::from(f.folder.trim()) } else { dir };
            if !dir.is_dir() {
                f.found.clear();
                f.preview = None;
                f.problem = "There is no such folder in the project".into();
                return;
            }
            within = Some(key(&dir));
        }
        f.searching = true;
        let mask = Mask::new(&f.mask);
        let open = (f.scope == Scope::Open).then(|| self.docs.iter().filter_map(|d| d.path.clone()).collect::<Vec<_>>());
        let unsaved: HashMap<PathBuf, Rope> = self.docs.iter().filter(|d| d.dirty()).filter_map(|d| Some((key(d.path.as_ref()?), d.rope.clone()))).collect();
        let (index, current) = (self.index.clone(), self.finder.generation.clone());
        self.background(move || {
            let files: Vec<PathBuf> = (open.as_ref().unwrap_or(&index).iter())
                .filter(|p| within.as_ref().is_none_or(|w| key(p).starts_with(w)) && mask.takes(&p.strip_prefix(&root).unwrap_or(p).to_string_lossy()))
                .cloned()
                .collect();
            Msg::Search(mine, search(&files, &unsaved, &pattern, &current, mine))
        });
    }

    pub fn search_done(&mut self, id: u64, found: Vec<Found>) {
        let f = &mut self.finder;
        if id == f.generation.load(Ordering::Relaxed) {
            f.selected = f.selected.min(found.len().saturating_sub(1));
            (f.found, f.searching, f.moved, f.preview) = (found, false, true, None);
        }
    }

    /// The file of the chosen row, with everything that matches in it.
    fn preview(&self, f: &mut Finder) {
        let Some(hit) = f.found.get(f.selected) else {
            f.preview = None;
            return;
        };
        if f.preview.as_ref().is_none_or(|p| p.0 != hit.path) {
            f.preview = None;
            // As it is in the editor, if it is open.
            let open = self.docs.iter().find(|d| d.path.as_deref().is_some_and(|p| key(p) == key(&hit.path)));
            let mut d = match open {
                Some(d) => {
                    let mut new = Doc::scratch(u64::MAX, &d.title, "", d.lang);
                    new.rope = d.rope.clone();
                    new
                }
                None => match Doc::open(u64::MAX, &hit.path) {
                    Ok(d) => d,
                    Err(_) => return,
                },
            };
            d.readonly = Some("Only to look at".into());
            let mut marks = vec![];
            if let Ok(p) = Pattern::new(&f.query, f.case, f.words, f.regex) {
                p.lines(&d.rope.to_string(), |n, _, at| {
                    let start = d.rope.line_to_char(n);
                    marks.extend(at.into_iter().map(|r| start + r.start..start + r.end));
                    marks.len() < 20_000
                });
            }
            f.preview = Some((hit.path.clone(), d, marks));
            f.moved = true;
        }
        if f.moved && let Some((_, d, _)) = &mut f.preview {
            let at = d.at(hit.line, hit.col);
            d.set_cursor(at, false);
        }
    }

    pub fn finder_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        if !self.finder.open {
            return;
        }
        let mut f = std::mem::take(&mut self.finder);
        let (step, enter, esc) = list_keys(ctx);
        let alt = |k| ctx.input_mut(|i| crate::keys::take(i, Modifiers::ALT, k));
        let mut again = false;
        for (k, on) in [(Key::C, &mut f.case), (Key::W, &mut f.words), (Key::X, &mut f.regex)] {
            if alt(k) {
                (*on, again) = (!*on, true);
            }
        }
        f.moved |= choose(&mut f.selected, step, f.found.len());
        let screen = ctx.content_rect().size();
        let size = vec2((screen.x - 60.0).min(1000.0), (screen.y - 90.0).min(760.0));
        let (mut picked, mut go) = (None, false);
        let modal = egui::Modal::new(egui::Id::unique("finder")).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 12));
        let r = modal.show(ctx, |ui| {
            ui.set_width(size.x);
            ui.set_height(size.y);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Find in project").color(t.accent));
                let n = f.found.len();
                let some = f.found.chunk_by(|a, b| a.path == b.path).count();
                let note = if f.searching {
                    "searching…".to_owned()
                } else if n == MOST {
                    format!("first {MOST} lines")
                } else if n > 0 {
                    format!("{n} {} in {some} {}", if n == 1 { "line" } else { "lines" }, if some == 1 { "file" } else { "files" })
                } else {
                    String::new()
                };
                ui.label(RichText::new(note).color(t.muted()));
            });
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (text, tip, on) in [(".*", "Regular expression (Alt+X)", &mut f.regex), ("W", "Whole words (Alt+W)", &mut f.words), ("Cc", "Match case (Alt+C)", &mut f.case)] {
                        if toggle(ui, t, text, tip, *on) {
                            (*on, again) = (!*on, true);
                            f.focus = true;
                        }
                    }
                    let edit = ui.add(TextEdit::singleline(&mut f.query).id_salt("what to find").hint_text("Text in files").desired_width(f32::INFINITY));
                    if std::mem::take(&mut f.focus) {
                        edit.request_focus();
                        select_all(ui.ctx(), &edit, &f.query);
                    }
                    if edit.changed() {
                        f.selected = 0;
                        again = true;
                    }
                });
            });
            ui.horizontal(|ui| {
                for (s, text) in [(Scope::Project, "Project"), (Scope::Folder, "Folder"), (Scope::Open, "Open files")] {
                    if toggle(ui, t, text, "Where to look", f.scope == s) && f.scope != s {
                        (f.scope, again) = (s, true);
                        if s == Scope::Folder && f.folder.is_empty() {
                            // The folder of the open file is as good a start as any.
                            let here = self.docs.iter().find(|d| Some(d.id) == self.active).and_then(|d| Some(d.path.as_ref()?.parent()?.to_owned()));
                            f.folder = here.filter(|p| self.root.as_ref().is_some_and(|r| p.starts_with(r))).map(|p| self.rel(&p)).unwrap_or_default();
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mask = ui.add(TextEdit::singleline(&mut f.mask).id_salt("which files").hint_text("Files: *.cs, !*.g.cs").desired_width(200.0));
                    again |= mask.changed();
                    if f.scope == Scope::Folder {
                        let folder = ui.add(TextEdit::singleline(&mut f.folder).id_salt("which folder").hint_text("Folder in the project").desired_width(f32::INFINITY));
                        again |= folder.changed();
                    }
                });
            });
            let foot = 24.0;
            let list = ((ui.available_height() - foot) * 0.45).max(60.0);
            let none = if !f.problem.is_empty() {
                Some((f.problem.as_str(), t.red()))
            } else if f.found.is_empty() {
                Some((if f.query.is_empty() { "Type to search the text of all files" } else if f.searching { "" } else { "Nothing found" }, t.muted()))
            } else {
                None
            };
            if let Some((text, color)) = none {
                ui.allocate_ui(vec2(size.x, 60.0), |ui| ui.centered_and_justified(|ui| ui.label(RichText::new(text).color(color))));
                return;
            }
            let click = rows(ui, t, "found lines", list, f.found.len(), f.selected, f.moved, |ui, r, n| found_row(ui, t, r, &f.found[n]));
            if let Some((n, twice)) = click {
                // Clicked again, the code comes back into view.
                (f.selected, f.moved, f.focus) = (n, true, true);
                go = twice;
            }
            self.preview(&mut f);
            f.moved = false;
            let Some((path, d, marks)) = &mut f.preview else { return };
            ui.separator();
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 16.0), Sense::hover());
                look::file_icon(ui.painter(), r.center(), path, t, false);
                ui.add(egui::Label::new(RichText::new(self.rel(path)).color(t.muted())).truncate());
            });
            let view = editor::View { tab: self.cfg.tab_width, numbers: true, current_line: false, guides: self.cfg.indent_guides, palette: self.palette_of(path) };
            let font = FontId::new(self.cfg.font_size, FontFamily::Monospace);
            let room = vec2(size.x, (ui.available_height() - foot).max(40.0));
            ui.allocate_ui(room, |ui| {
                ui.set_min_size(room);
                editor::show(ui, d, t, &font, marks, false, view);
            });
            ui.label(RichText::new("↑↓ choose    Enter or double click opens    Esc closes").small().color(t.muted()));
        });
        go |= enter;
        if go || f.go {
            // Not one of an older search.
            f.go = again || f.searching;
            if !f.go {
                picked = f.found.get(f.selected).cloned();
            }
        }
        if esc || r.backdrop_response.clicked() {
            f.open = false;
            self.focus_editor = true;
        }
        if let Some(h) = &picked {
            f.open = false;
            self.at_home = false;
            self.goto(&h.path, h.line, h.col);
        }
        if !f.open {
            f.preview = None;
        }
        self.finder = f;
        if again && self.finder.open {
            self.find_in_project();
        }
    }
}

/// How far to go in the list, Enter and Escape, before a field gets them.
fn list_keys(ctx: &egui::Context) -> (isize, bool, bool) {
    ctx.input_mut(|i| {
        let mut n = |k| i.count_and_consume_key(Modifiers::NONE, k) as isize;
        (n(Key::ArrowDown) - n(Key::ArrowUp) + 10 * (n(Key::PageDown) - n(Key::PageUp)), n(Key::Enter) > 0, n(Key::Escape) > 0)
    })
}

/// Moves what is chosen. A single step at an end goes to the other one.
fn choose(selected: &mut usize, step: isize, len: usize) -> bool {
    let last = len.saturating_sub(1);
    let before = (*selected).min(last);
    *selected = match step {
        1 if before == last => 0,
        -1 if before == 0 => last,
        n => before.saturating_add_signed(n).min(last),
    };
    step != 0
}

fn select_all(ctx: &egui::Context, edit: &egui::Response, text: &str) {
    let mut s = egui::text_edit::TextEditState::load(ctx, edit.id).unwrap_or_default();
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
    s.cursor.set_char_range(Some(all));
    s.store(ctx, edit.id);
}

/// A word that is on or off.
fn toggle(ui: &mut Ui, t: &Theme, text: &str, tip: &str, on: bool) -> bool {
    let g = ui.painter().layout_no_wrap(text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(vec2((g.size().x + 14.0).max(28.0), 24.0), Sense::click());
    if on || resp.hovered() {
        ui.painter().rect_filled(r, t.small_radius(), if on { t.picked() } else { t.hover() });
    }
    let c = if on { t.accent } else if resp.hovered() { t.fg } else { t.muted() };
    ui.painter().galley(r.center() - g.size() / 2.0, g, c);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, text));
    resp.on_hover_text(tip).clicked()
}

/// A list of which only what can be seen is drawn. Returns the row that was
/// clicked, and whether it was twice.
#[allow(clippy::too_many_arguments)]
fn rows(ui: &mut Ui, t: &Theme, id: &str, height: f32, len: usize, selected: usize, moved: bool, draw: impl Fn(&Ui, Rect, usize)) -> Option<(usize, bool)> {
    let mut click = None;
    ScrollArea::vertical().id_salt(id).max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show_viewport(ui, |ui, view| {
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), len as f32 * ROW), Sense::hover());
        let place = |n: usize| Rect::from_min_size(pos2(all.min.x, all.min.y + n as f32 * ROW), vec2(all.width(), ROW));
        let first = (view.min.y / ROW).max(0.0) as usize;
        for n in first..((view.max.y / ROW).ceil().max(0.0) as usize).min(len) {
            let r = place(n);
            let resp = ui.interact(r, ui.scope_id().with((id, n)), Sense::click());
            if n == selected || resp.hovered() {
                ui.painter().rect_filled(r, t.row_radius(), if n == selected { t.picked() } else { t.hover() });
            }
            draw(ui, r, n);
            if resp.clicked() {
                click = Some((n, resp.double_clicked()));
            }
        }
        if moved && len > 0 {
            ui.scroll_to_rect_animation(place(selected), None, egui::style::ScrollAnimation::none());
        }
    });
    click
}

/// Text whose marked letters stand out.
fn marked(text: &str, marks: &[Range<usize>], font: &FontId, color: Color32, mark: TextFormat) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.break_on_newline = false;
    let mut part = String::new();
    let mut last = false;
    let mut add = |part: &mut String, on: bool| {
        job.append(&std::mem::take(part), 0.0, if on { mark.clone() } else { TextFormat::simple(font.clone(), color) });
    };
    for (i, c) in text.chars().enumerate() {
        let on = marks.iter().any(|m| m.contains(&i));
        if on != last {
            add(&mut part, last);
            last = on;
        }
        part.push(c);
    }
    add(&mut part, last);
    job
}

fn found_row(ui: &Ui, t: &Theme, r: Rect, f: &Found) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let name = format!("{} {}", f.path.file_name().unwrap_or_default().to_string_lossy(), f.line + 1);
    let p = ui.painter_at(r);
    let end = p.text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, name, font.clone(), t.muted());
    let code = FontId::new(font.size, FontFamily::Monospace);
    let g = p.layout_job(marked(&f.text, &f.marks, &code, t.fg, TextFormat { background: t.marked(), ..TextFormat::simple(code.clone(), t.fg) }));
    let p = p.with_clip_rect(p.clip_rect().intersect(r.with_max_x(end.min.x - 12.0)));
    p.galley(pos2(r.min.x + 8.0, r.center().y - g.size().y / 2.0), g, t.fg);
}

// ---- everywhere ----

const VIEWS: [&str; 4] = ["All", "Files", "Symbols", "Commands"];

/// A name in the code that a language server knows.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    name: String,
    kind: usize,
    /// What it belongs to.
    of: String,
    path: PathBuf,
    at: (usize, usize),
}

pub fn symbols(j: &Json) -> Vec<Symbol> {
    (j.arr().iter())
        .filter_map(|s| {
            let l = s.get("location");
            Some(Symbol {
                name: s.get("name").str()?.to_owned(),
                kind: s.get("kind").num().unwrap_or(0),
                of: s.get("containerName").str().unwrap_or("").to_owned(),
                path: lsp::from_uri(l.get("uri").str()?)?,
                at: lsp::point(l.get("range").get("start")),
            })
        })
        .collect()
}

#[derive(Clone)]
enum Target {
    /// A file, and a line if one was typed.
    File(PathBuf, Option<usize>),
    Symbol(Symbol),
    Command(Cmd),
    /// Goes on in "Find in project".
    Text,
}

#[derive(Clone)]
struct Row {
    name: String,
    hint: String,
    to: Target,
}

/// "Search everywhere".
#[derive(Default)]
pub struct Quick {
    pub query: String,
    view: usize,
    selected: usize,
    moved: bool,
    rows: Vec<Row>,
    /// What the rows were made for.
    made: Option<(String, usize, usize, usize)>,
    symbols: Vec<Symbol>,
    /// The query they came for, and how many answers there were.
    symbols_for: String,
    answers: usize,
    asked: String,
}

/// `app.rs:120` is a file and a line.
fn with_line(q: &str) -> (&str, Option<usize>) {
    q.rsplit_once(':').and_then(|(a, b)| Some((a, if b.is_empty() { None } else { Some(b.parse::<usize>().ok()?) }))).filter(|q| !q.0.is_empty() && !q.0.ends_with(':')).unwrap_or((q, None))
}

impl App {
    pub fn open_quick(&mut self, query: &str) {
        self.palette_close();
        self.quick = Some(Quick { query: query.into(), ..Default::default() });
    }

    pub fn got_symbols(&mut self, query: String, v: Vec<Symbol>) {
        if let Some(q) = self.quick.as_mut().filter(|q| q.query.trim() == query) {
            // Several servers can answer the same question.
            if q.symbols_for != query {
                q.symbols.clear();
            }
            q.symbols.extend(v);
            (q.symbols_for, q.answers) = (query, q.answers + 1);
        }
    }

    /// Files that were open or visited, the latest first, without the one in front.
    fn recent_files(&self) -> Vec<PathBuf> {
        let front = self.docs.iter().find(|d| Some(d.id) == self.active).and_then(|d| d.path.clone());
        let mut seen: std::collections::HashSet<PathBuf> = front.iter().map(|p| key(p)).collect();
        (self.nav.iter().rev().map(|n| &n.0)).chain(self.docs.iter().filter_map(|d| d.path.as_ref())).filter(|p| seen.insert(key(p))).cloned().collect()
    }

    fn quick_rows(&self, q: &Quick) -> Vec<Row> {
        let text = q.query.trim();
        let wants = |view: usize| q.view == 0 || q.view == view;
        let file = |p: &Path, line| {
            let rel = self.rel(p);
            let at = rel.rfind(['/', '\\']);
            Row { name: at.map_or(rel.as_str(), |i| &rel[i + 1..]).to_owned(), hint: at.map_or("", |i| &rel[..i]).to_owned(), to: Target::File(p.into(), line) }
        };
        if text.is_empty() && q.view < 2 {
            return self.recent_files().iter().take(50).map(|p| file(p, None)).collect();
        }
        let most = if q.view == 0 { 40 } else { 200 };
        let mut all: Vec<(i32, Row)> = vec![];
        let mut best = |mut v: Vec<(i32, Row)>| {
            v.sort_by_key(|r| std::cmp::Reverse(r.0));
            v.truncate(most);
            all.extend(v);
        };
        if wants(1) {
            let (name, line) = with_line(text);
            let name = name.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
            let mut v: Vec<(i32, &PathBuf)> = self.index.iter().filter_map(|p| Some((files::fuzzy_path(&name, &p.strip_prefix(self.root.as_ref()?).unwrap_or(p).to_string_lossy())?, p))).collect();
            v.sort_by_key(|r| std::cmp::Reverse(r.0));
            best(v.into_iter().take(most).map(|(s, p)| (s, file(p, line))).collect());
        }
        if wants(2) {
            // `Actor::Tick` is Tick in Actor.
            let name = text.rsplit([':', '.']).next().unwrap_or(text);
            best((q.symbols.iter()).filter_map(|s| Some((files::fuzzy(name, &s.name)? + 38 + if s.name.eq_ignore_ascii_case(name) { 100 } else { 0 }, Row { name: s.name.clone(), hint: format!("{}  {}", s.of, self.rel(&s.path)).trim().to_owned(), to: Target::Symbol(s.clone()) }))).collect());
        }
        if wants(3) {
            let menus = MENUS.iter().flat_map(|m| m.1).filter(|e| e.2 != Cmd::Everywhere).map(|(n, k, c)| (n.to_string(), self.keys_of(n, k), c.clone()));
            let plugins = self.plugin_commands().into_iter().map(|(name, k, id, n)| (name.clone(), self.keys_of(&name, &k), Cmd::Plugin(id, n)));
            // In between other things, only what is much alike.
            best((menus.chain(plugins)).filter_map(|(name, keys, c)| Some((files::fuzzy(text, &name)? + 36, Row { name, hint: keys, to: Target::Command(c) }))).filter(|r| q.view == 3 || r.0 > 40).collect());
        }
        // Equal ones stay in this order: files, symbols, commands.
        all.sort_by_key(|r| std::cmp::Reverse(r.0));
        let mut v: Vec<Row> = all.into_iter().map(|r| r.1).collect();
        if q.view == 0 && self.root.is_some() {
            v.push(Row { name: format!("Find \"{}\" in all files", look::short(text, 60)), hint: self.keys_of("Find in project", "Ctrl+Shift+F"), to: Target::Text });
        }
        v
    }

    pub fn quick_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut q) = self.quick.take() else { return };
        let (step, enter, esc) = list_keys(ctx);
        let tab = ctx.input_mut(|i| if i.consume_key(Modifiers::SHIFT, Key::Tab) { VIEWS.len() - 1 } else { i.consume_key(Modifiers::NONE, Key::Tab) as usize });
        if tab > 0 {
            (q.view, q.selected, q.moved) = ((q.view + tab) % VIEWS.len(), 0, true);
        }
        q.moved |= choose(&mut q.selected, step, q.rows.len());
        let mut chosen = None;
        let id = egui::Id::unique("everywhere window");
        // Its top stays where it is while the list grows.
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0));
        let modal = egui::Modal::new(id).area(area).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 12));
        let r = modal.show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.0).min(760.0));
            if let Some(n) = look::views(ui, t, "everywhere", &VIEWS, q.view) {
                (q.view, q.selected, q.moved) = (n, 0, true);
            }
            ui.add_space(4.0);
            let edit = ui.add(TextEdit::singleline(&mut q.query).id_salt("everywhere").hint_text("Files, symbols and commands").desired_width(f32::INFINITY).lock_focus(true));
            edit.request_focus();
            if edit.changed() {
                (q.selected, q.moved) = (0, true);
            }
            let text = q.query.trim().to_owned();
            if text != q.asked {
                if text.chars().count() > 1 {
                    let name = text.rsplit([':', '.']).next().unwrap_or("");
                    self.intel.servers.values_mut().for_each(|s| s.find_symbols(name, &text));
                }
                q.asked = text.clone();
            }
            let now = (text.clone(), q.view, Arc::as_ptr(&self.index) as usize, q.answers);
            if q.made.as_ref() != Some(&now) {
                q.rows = self.quick_rows(&q);
                q.made = Some(now);
                q.selected = q.selected.min(q.rows.len().saturating_sub(1));
            }
            if q.rows.is_empty() {
                let why = match q.view {
                    2 if self.intel.servers.is_empty() => "Symbols come from language servers. Open a file of a language that has one",
                    2 if text.chars().count() < 2 => "Type at least two letters of a name",
                    _ if text.is_empty() => "Type a name",
                    _ => "Nothing found",
                };
                ui.add_space(10.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(why).color(t.muted())));
                ui.add_space(10.0);
            } else {
                let height = (ctx.content_rect().height() - 220.0).clamp(80.0, 430.0);
                let click = rows(ui, t, "found names", height, q.rows.len(), q.selected, q.moved, |ui, r, n| quick_row(ui, t, r, &q.rows[n]));
                q.moved = false;
                chosen = click.map(|c| c.0);
            }
            ui.add_space(2.0);
            ui.label(RichText::new("Tab goes to the next list    name:12 opens a file at a line").small().color(t.muted()));
        });
        if enter {
            chosen = Some(q.selected);
        }
        match chosen.and_then(|n| q.rows.get(n)).map(|r| r.to.clone()) {
            Some(to) => {
                self.focus_editor = true;
                match to {
                    Target::File(p, line) => {
                        self.at_home = false;
                        match line {
                            Some(l) => self.goto(&p, l.saturating_sub(1), 0),
                            None => self.run(Cmd::File(p)),
                        }
                    }
                    Target::Symbol(s) => {
                        self.at_home = false;
                        self.goto_lsp(&s.path, s.at);
                    }
                    Target::Command(c) => self.run(c),
                    Target::Text => self.open_finder(Some(q.query.trim().to_owned())),
                }
            }
            None if esc || r.backdrop_response.clicked() => self.focus_editor = true,
            None => self.quick = Some(q),
        }
    }
}

/// A letter for what a symbol is, and its colour in the theme.
fn letter(kind: usize) -> (&'static str, usize) {
    match kind {
        2..=4 => ("N", 6),
        5 => ("C", 3),
        6 | 9 | 12 => ("F", 4),
        7 | 8 => ("P", 6),
        10 => ("E", 5),
        11 => ("I", 2),
        22 => ("e", 5),
        23 => ("S", 3),
        26 => ("T", 3),
        _ => ("v", 6),
    }
}

fn quick_row(ui: &Ui, t: &Theme, r: Rect, row: &Row) {
    let p = ui.painter_at(r);
    let at = r.left_center() + vec2(16.0, 0.0);
    match &row.to {
        Target::File(path, _) => look::file_icon(&p, at, path, t, false),
        Target::Symbol(s) => {
            let (l, c) = letter(s.kind);
            p.text(at, Align2::CENTER_CENTER, l, FontId::monospace(12.0), t.ansi[c]);
        }
        Target::Command(_) => look::icon(&p, at, 12.0, t.muted(), look::RIGHT),
        Target::Text => look::icon(&p, at, 12.0, t.accent, look::SEARCH),
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let name = p.text(r.left_center() + vec2(32.0, 0.0), Align2::LEFT_CENTER, &row.name, font.clone(), t.fg);
    // A long folder is cut off on its left, as its end says more.
    let p = p.with_clip_rect(p.clip_rect().intersect(r.with_min_x(name.max.x + 14.0)));
    p.text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, &row.hint, font, t.muted());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_choose_files() {
        let takes = |m: &str, p: &str| Mask::new(m).takes(p);
        assert!(takes("", "a/b.cs") && takes("*.cs", r"a\B.CS") && takes("cs", "a/b.cs") && takes(".cs", "b.cs"));
        assert!(takes("*.h, *.cpp", "a/b.cpp") && !takes("*.h, *.cpp", "a/b.cs"));
        assert!(!takes("*.cs !*.g.cs", "a/b.g.cs") && takes("*.cs !*.g.cs", "a/b.cs") && takes("!*.g.cs", "x.rs"));
        assert!(takes("src/*.rs", "src/app.rs") && takes("src/*.rs", "tool/src/app.rs") && !takes("src/*.rs", "app.rs"));
        assert!(takes("Makefile", "a/Makefile") && !takes("cs", "a/tics") && takes("a?c*", "abcdef") && !takes("a?c", "ac"));
        assert!(like("*a*b", "xaabab") && !like("*a*b", "xaaba") && like("***", ""));
    }

    #[test]
    fn long_lines_are_cut_around_the_match() {
        let f = Found::new(Path::new("a"), 3, "\t  let x = 1;  ", vec![7..8, 11..12]);
        assert_eq!((f.text.as_str(), f.col, f.marks), ("let x = 1;", 7, vec![4..5, 8..9]));
        let f = Found::new(Path::new("a"), 0, &("a".repeat(500) + "HIT" + &"b".repeat(500)), vec![500..503]);
        let c: String = f.text.chars().skip(f.marks[0].start).take(f.marks[0].len()).collect();
        assert_eq!((c.as_str(), f.col, f.text.chars().count()), ("HIT", 500, 301));
        // Only spaces were searched for.
        assert_eq!(Found::new(Path::new("a"), 0, "   x", vec![0..2, 2..3]).marks, [0..2, 2..3]);
    }

    #[test]
    fn searches_files_and_what_is_not_saved() {
        let dir = std::env::temp_dir().join(format!("codex-search-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = (0..50).map(|n| dir.join(format!("{n:02}.txt"))).collect();
        for f in &files {
            fs::write(f, "\u{feff}one\r\n  é Two two\r\n").unwrap();
        }
        let raw = dir.join("raw");
        fs::write(&raw, b"two\0").unwrap();
        let all: Vec<PathBuf> = files.iter().cloned().chain([raw, dir.join("gone")]).collect();
        let current = AtomicU64::new(1);
        let p = |t: &str| Pattern::new(t, false, false, false).unwrap();
        let h = search(&all, &HashMap::new(), &p("two"), &current, 1);
        assert_eq!(h.iter().map(|h| h.path.clone()).collect::<Vec<_>>(), files);
        assert_eq!((h[0].line, h[0].col, h[0].marks.len()), (1, 4, 2));
        assert_eq!(search(&all, &HashMap::new(), &p("one"), &current, 1)[0].col, 0);
        assert!(search(&all, &HashMap::new(), &p("two"), &current, 2).is_empty());
        let unsaved = HashMap::from([(key(&files[3]), Rope::from_str("new"))]);
        assert_eq!(search(&all, &unsaved, &p("new"), &current, 1).len(), 1);
        assert_eq!(search(&all, &unsaved, &p("two"), &current, 1).len(), 49);
        fs::write(&files[0], "x\n".repeat(3000)).unwrap();
        assert_eq!(search(&all, &unsaved, &p("x"), &current, 1).len(), MOST);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_choice_goes_around_but_pages_stop() {
        let go = |mut at: usize, step, len| {
            choose(&mut at, step, len);
            at
        };
        assert_eq!((go(4, 1, 5), go(0, -1, 5), go(2, 1, 5), go(2, 10, 5), go(2, -10, 5), go(0, 1, 0), go(9, 0, 5)), (0, 4, 3, 4, 0, 0, 4));
    }

    #[test]
    fn a_line_can_follow_a_name() {
        assert_eq!(with_line("app.rs:120"), ("app.rs", Some(120)));
        assert_eq!(with_line("app.rs:"), ("app.rs", None));
        assert_eq!((with_line("A::b"), with_line("A::"), with_line(":3")), (("A::b", None), ("A::", None), (":3", None)));
    }

    #[test]
    fn reads_symbols() {
        let j = Json::parse(r#"[{"name":"Tick","kind":6,"containerName":"Actor","location":{"uri":"file:///C:/a/b.cpp","range":{"start":{"line":3,"character":5},"end":{"line":3,"character":9}}}},{"name":"x"}]"#).unwrap();
        let v = symbols(&j);
        assert_eq!((v.len(), v[0].name.as_str(), v[0].kind, v[0].of.as_str(), v[0].at), (1, "Tick", 6, "Actor", (3, 5)));
    }
}
