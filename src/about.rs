//! What a name in the code is: how it is written, what its comment says and
//! where it is from. Opens beside a name that was clicked.

use crate::{
    app::App,
    doc::Doc,
    json::Json,
    look,
    lsp::Want,
    syntax::{Lang, Tok},
    theme::Theme,
};
use eframe::egui::{self, Align2, Id, Key, Modifiers, RichText, ScrollArea, Sense, Ui, text::LayoutJob, text::TextFormat, vec2};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// A second click may follow, which selects the word instead.
const PAUSE: Duration = Duration::from_millis(300);
/// How long the mouse can be away from the name and the card before it closes.
const AWAY: Duration = Duration::from_millis(400);
/// Longer than this, each parameter gets a line.
const LONG: usize = 64;

/// What a server says about a name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    /// Such as "function". Not every server tells.
    pub kind: String,
    /// The namespace, class or module it is in.
    pub within: String,
    pub code: String,
    pub text: String,
}

type Place = (PathBuf, (usize, usize));

pub struct Card {
    doc: u64,
    version: i32,
    /// Where the click was.
    at: usize,
    about: About,
    place: Option<Place>,
}

#[derive(Default)]
pub struct Asked {
    clicked: Option<(u64, usize, Instant)>,
    /// Waits for the place it is from, so that all of it appears at once.
    coming: Option<Card>,
    card: Option<Card>,
    /// Since when the mouse is away from it.
    left: Option<Instant>,
}

impl Asked {
    pub fn open(&self) -> bool {
        self.card.is_some()
    }
}

/// The answer of a server as one Markdown text, whichever of the forms it has.
fn markdown(j: &Json) -> String {
    let one = |c: &Json| match (c.str(), c.get("language").str(), c.get("value").str()) {
        (Some(s), ..) => s.to_owned(),
        (_, Some(l), Some(v)) => format!("```{l}\n{v}\n```"),
        (_, _, v) => v.unwrap_or("").to_owned(),
    };
    let c = j.get("contents");
    if let Json::Arr(v) = c { v.iter().map(one).collect::<Vec<_>>().join("\n") } else { one(c) }
}

/// Takes an answer apart. None if there is nothing in it.
pub fn read(j: &Json, cpp: bool) -> Option<About> {
    let all = markdown(j).replace("\r\n", "\n");
    let mut a = About::default();
    // clangd begins with a heading and ends with the code. Others begin with
    // the code, and what comes after may have examples.
    let clangd = all.starts_with("### ");
    let (mut blocks, mut text, mut inside): (Vec<String>, Vec<String>, bool) = (vec![], vec![], false);
    let (mut fence, mut parameters) = (false, false);
    for l in all.lines() {
        let t = l.trim();
        if t.starts_with("```") {
            fence = !fence;
            if fence {
                inside = clangd || text.iter().all(|t| t.is_empty());
                if inside {
                    blocks.push(String::new());
                }
            }
        } else if fence {
            if inside {
                let b = blocks.last_mut().unwrap();
                b.push_str(l);
                b.push('\n');
            } else {
                text.push(l.to_owned());
            }
        } else if clangd && let Some(h) = l.strip_prefix("### ") {
            a.kind = h.split('`').next().unwrap_or("").trim().to_owned();
        } else if t == "---" {
        } else if clangd && text.iter().all(|t| t.is_empty()) && {
            // The code says all of this as well.
            parameters = t == "Parameters:" || (parameters && (t.is_empty() || t.starts_with("- `")));
            parameters || t.starts_with("provided by `") || t.starts_with("\u{2192} `") || (t.starts_with("Type: `") && !t.contains("aka"))
        } {
        } else {
            text.push(tidy(t));
        }
    }
    let mut code = blocks.pop().unwrap_or_default();
    // rust-analyzer has the module before the code.
    if let Some(m) = blocks.first().filter(|b| !b.trim().contains(char::is_whitespace)) {
        a.within = m.trim().to_owned();
        blocks.remove(0);
    }
    if !clangd && !blocks.is_empty() {
        code = blocks.concat() + &code;
    }
    if let Some((first, rest)) = code.split_once('\n')
        && let Some(w) = first.strip_prefix("// In ")
    {
        (a.within, code) = (w.trim().to_owned(), rest.to_owned());
    }
    a.code = code.trim().to_owned();
    if cpp {
        for p in ["public: ", "protected: ", "private: "] {
            a.code = a.code.strip_prefix(p).unwrap_or(&a.code).to_owned();
        }
        a.code = a.code.strip_suffix(" {}").unwrap_or(&a.code).to_owned();
        if a.kind.contains("function") || a.kind.contains("method") || a.kind.contains("constructor") {
            a.code = stars(&a.code.split_whitespace().collect::<Vec<_>>().join(" ")).replace("( ", "(");
        }
    }
    a.code = spread(&a.code);
    a.text = join(&text);
    (!a.code.is_empty() || !a.text.is_empty()).then_some(a)
}

/// Without the signs that keep text from being Markdown, and with words for the
/// tags of comments.
fn tidy(l: &str) -> String {
    let mut s = String::new();
    let mut c = l.chars().peekable();
    while let Some(x) = c.next() {
        if x == '\\' && c.peek().is_some_and(|n| n.is_ascii_punctuation()) {
            s.extend(c.next());
        } else {
            s.push(x);
        }
    }
    let s = s.replace("**", "");
    let s = s.trim_start_matches('#').trim();
    let Some((tag, rest)) = s.strip_prefix(['@', '\\']).map(|t| t.split_once(' ').unwrap_or((t, ""))) else { return s.to_owned() };
    match tag {
        "brief" | "details" => rest.to_owned(),
        "return" | "returns" => format!("- Returns: {rest}"),
        "note" => format!("- Note: {rest}"),
        "param" | "tparam" | "param[in]" | "param[out]" | "param[in,out]" => {
            let (name, about) = rest.trim().split_once(' ').unwrap_or((rest, ""));
            format!("- `{name}`: {}", about.trim())
        }
        _ => s.to_owned(),
    }
}

/// Lines that follow each other are one paragraph, unless they are of a list.
fn join(lines: &[String]) -> String {
    let mut s = String::new();
    for l in lines {
        if l.is_empty() {
            if !s.is_empty() && !s.ends_with("\n\n") {
                s.push_str("\n\n");
            }
        } else {
            if !s.is_empty() && !s.ends_with('\n') {
                s.push(if l.starts_with("- ") { '\n' } else { ' ' });
            }
            s.push_str(l);
        }
    }
    s.trim().replace("\n- ", "\n\u{2022} ")
}

/// `A *b` as `A* b`.
fn stars(code: &str) -> String {
    let c: Vec<char> = code.chars().collect();
    let (mut s, mut i) = (String::new(), 0);
    while i < c.len() {
        let end = (i + 1..c.len()).find(|n| !matches!(c[*n], '*' | '&')).unwrap_or(c.len());
        let before = i > 0 && (c[i - 1].is_alphanumeric() || matches!(c[i - 1], '_' | '>'));
        if c[i] == ' ' && before && end > i + 1 && c.get(end).is_some_and(|n| n.is_alphabetic() || *n == '_') {
            s.extend(&c[i + 1..end]);
            s.push(' ');
            i = end;
        } else {
            s.push(c[i]);
            i += 1;
        }
    }
    s
}

/// One line with many parameters as a line for each.
fn spread(code: &str) -> String {
    if code.contains('\n') || code.chars().count() <= LONG {
        return code.to_owned();
    }
    let Some(open) = code.find('(') else { return code.to_owned() };
    let (mut depth, mut parts, mut from) = (0, vec![], open + 1);
    for (i, c) in code.char_indices().skip_while(|c| c.0 <= open) {
        match c {
            '(' | '<' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                parts.push(code[from..i].trim());
                if parts == [""] {
                    break;
                }
                return format!("{}(\n    {}{}", &code[..open], parts.join(",\n    "), &code[i..]);
            }
            // Of an arrow, not of a pair.
            '>' if code[..i].ends_with(['-', '=']) => {}
            ')' | '>' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(code[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    code.to_owned()
}

/// Names of parameters and variables: what stands between a type and a sign. By
/// their looks alone they could be types.
fn named(code: &str) -> Vec<std::ops::Range<usize>> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut v = vec![];
    let mut at = 0;
    while let Some(from) = code[at..].find(word).map(|n| at + n) {
        let to = code[from..].find(|c| !word(c)).map_or(code.len(), |n| from + n);
        let (before, after) = (code[..from].trim_end(), code[to..].trim_start());
        let last = before.rsplit(|c| !word(c)).next().unwrap_or("");
        let typed = before.ends_with(['*', '&', '>', '?', ']']) || !(last.is_empty() || ["const", "class", "struct", "enum", "union", "namespace", "interface", "record", "typename"].contains(&last));
        if typed && (after.is_empty() || after.starts_with([',', ')', '=', ';'])) {
            v.push(from..to);
        }
        at = to;
    }
    v
}

fn is_name(d: &Doc, at: usize) -> bool {
    let w = d.word_at(at);
    !w.is_empty() && !d.rope.char(w.start).is_numeric()
}

impl App {
    /// The answer about a name.
    pub fn got_about(&mut self, doc: u64, at: usize, r: &Json) {
        let Some(d) = self.doc().filter(|d| d.id == doc && d.cursor == at) else { return };
        let (version, start) = (d.version, d.word_at(at).start);
        let Some(about) = read(r, d.lang == Lang::Cpp) else { return };
        self.intel.asked.coming = Some(Card { doc, version, at, about, place: None });
        self.ask(Want::Place { doc, at }, start, "");
    }

    /// Where it is from. None if that isn't known.
    pub fn got_place(&mut self, doc: u64, at: usize, place: Option<Place>) {
        // Being told that it is right here is no news.
        let here = self.doc().and_then(|d| Some((crate::intel::key(d.path.as_deref()?), d.line_of(d.cursor))));
        let place = place.filter(|p| here.as_ref().is_none_or(|h| (&h.0, h.1) != (&crate::intel::key(&p.0), p.1.0)));
        if let Some(c) = self.intel.asked.coming.take_if(|c| (c.doc, c.at) == (doc, at)) {
            self.intel.asked.card = Some(Card { place, ..c });
        }
    }

    /// Escape closes it before the code sees the key.
    pub fn about_keys(&mut self, ctx: &egui::Context) {
        if self.intel.asked.open() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.intel.asked = Asked::default();
            // egui takes the keyboard away from the code on Escape.
            self.focus_editor = true;
        }
    }

    pub fn about_ui(&mut self, ctx: &egui::Context, t: &Theme, out: &crate::editor::Out) {
        let id = Id::unique("about");
        let on_it = self.intel.asked.open() && ctx.memory(|m| m.area_rect(id)).zip(ctx.input(|i| i.pointer.latest_pos())).is_some_and(|(r, p)| r.contains(p));
        // A click elsewhere closes it. So does scrolling away.
        if out.clicked || (!on_it && ctx.input(|i| i.pointer.any_pressed() || i.smooth_scroll_delta.y != 0.0)) {
            self.intel.asked = Asked::default();
        }
        let wanted = self.cfg.hover_info;
        let Some((doc, version, cursor, alone, name)) = self.doc().map(|d| (d.id, d.version, d.cursor, d.selection().is_empty(), is_name(d, d.cursor))) else {
            self.intel.asked = Asked::default();
            return;
        };
        if out.named.is_some() && wanted && alone && name {
            self.intel.asked.clicked = Some((doc, cursor, Instant::now()));
        }
        if let Some((d, at, since)) = self.intel.asked.clicked {
            if (d, at) != (doc, cursor) || !alone {
                self.intel.asked.clicked = None;
            } else if let Some(left) = PAUSE.checked_sub(since.elapsed()).filter(|l| !l.is_zero()) {
                ctx.request_repaint_after(left);
            } else {
                self.intel.asked.clicked = None;
                let start = self.doc().map_or(at, |d| d.word_at(at).start);
                self.ask(Want::Hover { doc, at }, start, "");
            }
        }
        let busy = self.palette_open() || self.ask.is_some() || self.options.is_some() || self.intel.popup.is_some();
        self.intel.asked.card.take_if(|c| (c.doc, c.version, c.at) != (doc, version, cursor) || !alone || busy);
        let on_name = out.hover.is_some_and(|(at, _)| self.doc().is_some_and(|d| d.word_at(at) == d.word_at(cursor)));
        if !self.intel.asked.open() || on_it || on_name || ctx.input(|i| i.pointer.any_down()) {
            self.intel.asked.left = None;
        } else {
            let since = *self.intel.asked.left.get_or_insert_with(Instant::now);
            match AWAY.checked_sub(since.elapsed()).filter(|l| !l.is_zero()) {
                Some(left) => ctx.request_repaint_after(left),
                None => self.intel.asked = Asked::default(),
            }
        }
        let (Some(card), Some(caret)) = (self.intel.asked.card.take(), out.caret) else { return };
        // Below the line, or above it if there is no room.
        let high = ctx.memory(|m| m.area_rect(id)).map_or(0.0, |r| r.height());
        let below = caret.max.y + 6.0 + high < ctx.content_rect().max.y || caret.min.y - 6.0 < high;
        let (at, pivot) = if below { (caret.left_bottom() + vec2(-24.0, 6.0), Align2::LEFT_TOP) } else { (caret.left_top() + vec2(-24.0, -6.0), Align2::LEFT_BOTTOM) };
        let palette = self.doc_palette();
        let (lang, wrong) = self.doc().map_or((Lang::Plain, vec![]), |d| {
            let here = d.diags.iter().filter(|x| x.severity <= 2 && (d.from_lsp(x.start)..=d.from_lsp(x.end)).contains(&cursor));
            (d.lang, here.map(|x| (x.severity, x.message.clone())).collect())
        });
        let mut go = false;
        egui::Area::new(id).order(egui::Order::Foreground).pivot(pivot).fixed_pos(at).constrain(true).show(ctx, |ui| {
            t.little_frame(14).show(ui, |ui| {
                ui.set_max_width(width(ui, &card, &wrong));
                ui.spacing_mut().item_spacing.y = 4.0;
                go = show(ui, t, &card, &wrong, palette.color(t, Tok::Text), |code, font| crate::templates::coloured(code, lang, font, |tok: Tok| palette.color(t, tok)));
            });
        });
        match &card.place {
            Some((p, at)) if go => self.goto_lsp(&p.clone(), *at),
            _ => self.intel.asked.card = Some(card),
        }
        self.focus_editor |= go;
    }
}

/// Text with what is between backticks in another colour.
fn prose(ui: &Ui, t: &Theme, text: &str) -> LayoutJob {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut j = LayoutJob::default();
    for (n, s) in text.split('`').enumerate() {
        let color = if n % 2 == 1 { t.accent2 } else { crate::theme::mix(t.bg, t.fg, 0.85) };
        j.append(s, 0.0, TextFormat { line_height: Some(font.size * 1.5), ..TextFormat::simple(font.clone(), color) });
    }
    j
}

/// As wide as what is in it, up to where long text goes on in the next line.
fn width(ui: &Ui, card: &Card, wrong: &[(u8, String)]) -> f32 {
    let a = &card.about;
    let letter = ui.ctx().fonts_mut(|f| f.glyph_width(&egui::TextStyle::Monospace.resolve(ui.style()), 'm'));
    let place = card.place.iter().map(|p| p.0.file_name().map_or(0, |n| n.len()) + 12);
    let lines = a.code.lines().chain(a.text.lines()).chain(wrong.iter().flat_map(|w| w.1.lines()));
    let most = lines.map(|l| l.chars().count() + 1).chain(place).chain([a.within.len() + 4]).max().unwrap_or(0);
    (most as f32 * letter).clamp(200.0, 600.0)
}

/// True if where it is from was clicked.
fn show(ui: &mut Ui, t: &Theme, card: &Card, wrong: &[(u8, String)], plain: egui::Color32, code: impl Fn(&str, &egui::FontId) -> LayoutJob) -> bool {
    let a = &card.about;
    let line = |ui: &mut Ui| {
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
    };
    for (severity, text) in wrong {
        ui.label(RichText::new(text).color(if *severity == 1 { t.red() } else { t.yellow() }));
    }
    if !wrong.is_empty() {
        line(ui);
    }
    if !a.kind.is_empty() {
        ui.label(RichText::new(&a.kind).color(t.muted()));
    }
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    if !a.code.is_empty() {
        let (mut j, names) = (code(&a.code, &font), named(&a.code));
        for s in &mut j.sections {
            if names.contains(&(s.byte_range.start.0..s.byte_range.end.0)) {
                s.format.color = plain;
            }
        }
        ui.label(j);
    }
    if !a.within.is_empty() {
        ui.label(RichText::new(format!("in {}", a.within)).color(t.muted()));
    }
    if !a.text.is_empty() {
        if !a.code.is_empty() {
            line(ui);
        }
        ScrollArea::vertical().max_height(260.0).show(ui, |ui| ui.label(prose(ui, t, &a.text)));
    }
    let Some((path, at)) = &card.place else { return false };
    line(ui);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let g = ui.painter().layout_no_wrap(format!("{name}:{}", at.0 + 1), font, t.fg);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 36.0, 24.0), Sense::click());
    ui.painter().rect_filled(r, t.small_radius(), if resp.hovered() { t.picked() } else { t.hover() });
    look::file_icon(ui.painter(), r.left_center() + vec2(15.0, 0.0), path, t, false);
    ui.painter().galley(r.left_center() + vec2(28.0, -g.size().y / 2.0), g, t.fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(path.display().to_string()).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::obj;

    fn about(s: &str, cpp: bool) -> Option<About> {
        read(&obj([("contents", obj([("kind", "markdown".into()), ("value", s.into())]))]), cpp)
    }

    #[test]
    fn clangd_is_taken_apart() {
        let a = about(
            "### function `Find`\n\nprovided by `\"Debug.h\"`\n\n---\n\u{2192} `bool`\n\nParameters:\n\n- `const UWorld * World`\n- `APlayerState *& Out`\n\nFinds a player\\_state, and\nmore.  \n@param World where to look\n\n---\n```cpp\n// In namespace Debug\npublic: bool Find(const UWorld *World, TMap<FName, int> Names,\n                  APlayerState *&Out)\n```",
            true,
        )
        .unwrap();
        assert_eq!((a.kind.as_str(), a.within.as_str()), ("function", "namespace Debug"));
        assert_eq!(a.code, "bool Find(\n    const UWorld* World,\n    TMap<FName, int> Names,\n    APlayerState*& Out)");
        assert_eq!(a.text, "Finds a player_state, and more.\n\u{2022} `World`: where to look");
        let v = about("### variable `World`\n\n---\nType: `UWorld`\n\n---\n```cpp\n// In main\nUWorld World\n```", true).unwrap();
        assert_eq!((v.code.as_str(), v.within.as_str(), v.text.as_str()), ("UWorld World", "main", ""));
        assert_eq!(about("### class `A`\n\n---\n```cpp\nclass A {}\n```", true).unwrap().code, "class A");
    }

    #[test]
    fn others_are_taken_apart() {
        let r = about("```rust\nstd::vec\n```\n\n```rust\npub fn len(&self) -> usize\n```\n\n---\n\nHow many.\n\n# Examples\n\n```\nlet a = 1;\n```", false).unwrap();
        assert_eq!((r.within.as_str(), r.code.as_str()), ("std::vec", "pub fn len(&self) -> usize"));
        assert!(r.text.starts_with("How many.\n\nExamples") && r.text.contains("let a = 1;"));
        let c = read(&obj([("contents", Json::Arr(vec![obj([("language", "csharp".into()), ("value", "int A".into())]), "Text".into()]))]), false).unwrap();
        assert_eq!((c.code.as_str(), c.text.as_str()), ("int A", "Text"));
        assert_eq!(about("", false), None);
        assert_eq!(about("only words", false).unwrap().text, "only words");
    }

    #[test]
    fn names_are_no_types() {
        let all = |s: &str| named(s).into_iter().map(|r| s[r].to_owned()).collect::<Vec<_>>();
        assert_eq!(all("bool Find(const UWorld* World, TMap<FName, int> Names, APlayerState*& Out)"), ["World", "Names", "Out"]);
        assert_eq!(all("int Score = 5"), ["Score"]);
        assert_eq!(all("class APlayerState"), Vec::<String>::new());
    }

    #[test]
    fn long_code_is_spread() {
        let long = format!("fn {}(a: impl Fn(u8, u8) -> u8, b: u8) -> u8", "x".repeat(60));
        assert!(spread(&long).ends_with("(\n    a: impl Fn(u8, u8) -> u8,\n    b: u8) -> u8"));
        let none = format!("fn {}()", "x".repeat(80));
        assert_eq!(spread(&none), none);
        assert_eq!(stars("a * b, T *c = &d, V<T> &&e"), "a * b, T* c = &d, V<T>&& e");
    }
}
