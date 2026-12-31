//! Icons and small widgets that the whole window shares.

use crate::theme::Theme;
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use std::path::Path;

/// The font with Windows' own icons.
pub const ICONS: &str = "icons";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    Glyph(char),
    Branch,
    Commit,
    Database,
    Stop,
    Play,
    Hammer,
    Target,
    Dot,
    StepOver,
    StepInto,
    StepOut,
}

pub const MENU: Icon = Icon::Glyph('\u{E700}');
pub const BACK: Icon = Icon::Glyph('\u{E72B}');
pub const FORWARD: Icon = Icon::Glyph('\u{E72A}');
pub const BLUEPRINT: Icon = Icon::Glyph('\u{E943}');
pub const FOLDER: Icon = Icon::Glyph('\u{E8B7}');
pub const BUILD: Icon = Icon::Hammer;
pub const BUG: Icon = Icon::Glyph('\u{EBE8}');
pub const PAUSE: Icon = Icon::Glyph('\u{E769}');
pub const RERUN: Icon = Icon::Glyph('\u{E72C}');
pub const SEARCH: Icon = Icon::Glyph('\u{E721}');
pub const SETTINGS: Icon = Icon::Glyph('\u{E713}');
pub const TERMINAL: Icon = Icon::Glyph('\u{E756}');
pub const PROBLEMS: Icon = Icon::Glyph('\u{E7BA}');
pub const USAGES: Icon = Icon::Glyph('\u{E71B}');
pub const TABLE: Icon = Icon::Glyph('\u{E80A}');
pub const CLOSE: Icon = Icon::Glyph('\u{E8BB}');
pub const PIN: Icon = Icon::Glyph('\u{E734}');
pub const PINNED: Icon = Icon::Glyph('\u{E735}');
pub const MORE: Icon = Icon::Glyph('\u{E712}');
pub const ADD: Icon = Icon::Glyph('\u{E710}');
pub const REMOVE: Icon = Icon::Glyph('\u{E738}');
pub const COPY: Icon = Icon::Glyph('\u{E8C8}');
pub const CLEAR: Icon = Icon::Glyph('\u{E74D}');
pub const HIDE: Icon = Icon::Glyph('\u{E921}');
pub const TARGET: Icon = Icon::Target;
pub const COLLAPSE: Icon = Icon::Glyph('\u{E70E}');
pub const HOME: Icon = Icon::Glyph('\u{E80F}');
pub const THEME: Icon = Icon::Glyph('\u{E790}');
pub const UP: Icon = Icon::Glyph('\u{E70E}');
pub const DOWN: Icon = Icon::Glyph('\u{E70D}');
pub const RIGHT: Icon = Icon::Glyph('\u{E76C}');
pub const PACKAGE: Icon = Icon::Glyph('\u{E7B8}');
pub const SOLUTION: Icon = Icon::Glyph('\u{E8F1}');

pub fn icon(p: &Painter, at: Pos2, size: f32, color: Color32, icon: Icon) {
    let u = size / 16.0;
    let line = Stroke::new((1.2 * u).max(1.0), color);
    let to = |x: f32, y: f32| at + vec2(x, y) * u;
    match icon {
        Icon::Glyph(c) => {
            p.text(at, Align2::CENTER_CENTER, c, FontId::new(size, FontFamily::Name(ICONS.into())), color);
        }
        Icon::Branch => {
            for c in [(-3.5, -5.0), (-3.5, 5.0), (4.0, -3.5)] {
                p.circle_stroke(to(c.0, c.1), 1.9 * u, line);
            }
            p.line_segment([to(-3.5, -3.0), to(-3.5, 3.0)], line);
            p.add(Shape::line(vec![to(4.0, -1.5), to(3.4, 0.4), to(1.8, 1.4), to(-0.8, 1.7), to(-3.0, 3.1)], line));
        }
        Icon::Commit => {
            p.circle_stroke(at, 3.2 * u, line);
            p.line_segment([to(-7.5, 0.0), to(-3.2, 0.0)], line);
            p.line_segment([to(3.2, 0.0), to(7.5, 0.0)], line);
        }
        Icon::Database => {
            let arc = |y: f32, from: f32, to_: f32| Shape::line((0..=12).map(|n| from + (to_ - from) * n as f32 / 12.0).map(|a| to(5.5 * a.cos(), y + 2.2 * a.sin())).collect(), line);
            p.add(arc(-4.5, 0.0, std::f32::consts::TAU));
            for y in [0.0, 4.5] {
                p.add(arc(y, 0.0, std::f32::consts::PI));
            }
            for x in [-5.5, 5.5] {
                p.line_segment([to(x, -4.5), to(x, 4.5)], line);
            }
        }
        Icon::Stop => {
            p.rect_stroke(Rect::from_center_size(at, vec2(10.0, 10.0) * u), 1.5 * u, line, StrokeKind::Inside);
        }
        Icon::Target => {
            p.circle_stroke(at, 5.0 * u, line);
            p.circle_filled(at, 1.4 * u, color);
            for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                p.line_segment([to(x * 5.0, y * 5.0), to(x * 7.5, y * 7.5)], line);
            }
        }
        Icon::Dot => {
            p.circle_filled(at, 4.5 * u, color);
        }
        // An arrow over, down to or up from a dot.
        Icon::StepOver => {
            p.circle_filled(to(0.0, 4.5), 2.0 * u, color);
            p.add(Shape::line((0..=10).map(|n| std::f32::consts::PI * (1.0 + n as f32 / 10.0)).map(|a| to(6.0 * a.cos(), 1.0 + 6.0 * a.sin())).collect(), line));
            p.add(Shape::line(vec![to(2.8, -1.2), to(6.0, 1.4), to(7.6, -2.2)], line));
        }
        Icon::StepInto | Icon::StepOut => {
            let (tip, way) = if icon == Icon::StepInto { (2.0, 1.0) } else { (-7.0, -1.0) };
            p.circle_filled(to(0.0, 5.5), 2.0 * u, color);
            p.line_segment([to(0.0, -7.0), to(0.0, 2.0)], line);
            p.add(Shape::line(vec![to(-3.5, tip - 3.5 * way), to(0.0, tip), to(3.5, tip - 3.5 * way)], line));
        }
        // Drawn upright, then leaned to the right. The head is thinner at one end.
        Icon::Hammer => {
            let lean = |v: &[(f32, f32)]| v.iter().map(|(x, y)| to((x - y) * 0.707 + 0.6, (x + y) * 0.707 - 0.6)).collect::<Vec<_>>();
            p.add(Shape::closed_line(lean(&[(-5.0, -5.6), (1.6, -5.6), (5.4, -3.4), (5.4, -2.2), (1.6, -1.8), (-5.0, -1.8)]), line));
            p.add(Shape::line(lean(&[(-1.6, -1.8), (-1.6, 8.6), (1.0, 8.6), (1.0, -1.8)]), line));
        }
        Icon::Play => {
            p.add(Shape::closed_line(vec![to(-4.0, -5.5), to(5.5, 0.0), to(-4.0, 5.5)], line));
        }
    }
}

/// A square button that only shows its background under the mouse or when on.
pub fn icon_button(ui: &mut Ui, t: &Theme, i: Icon, tip: &str, on: bool, color: Option<Color32>) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let live = ui.is_enabled();
    if on || (resp.hovered() && live) {
        ui.painter().rect_filled(r, t.small_radius(), if on { t.picked() } else { t.hover() });
    }
    let c = color.unwrap_or(if on { t.accent } else if resp.hovered() { t.fg } else { t.muted() });
    icon(ui.painter(), r.center(), 14.0, if live { c } else { t.muted().gamma_multiply(0.5) }, i);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, live, tip));
    resp.on_hover_text(tip)
}

/// An icon, a text and an arrow: opens a list.
pub fn drop(ui: &mut Ui, t: &Theme, i: Option<(Icon, Color32)>, text: &str) -> Response {
    drop_within(ui, t, i, text, f32::INFINITY)
}

/// The same, no wider than `most`: a longer text ends in "…".
pub fn drop_within(ui: &mut Ui, t: &Theme, i: Option<(Icon, Color32)>, text: &str, most: f32) -> Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let lead = if i.is_some() { 24.0 } else { 8.0 };
    let mut job = egui::text::LayoutJob::simple_singleline(short(text, 34), font, t.fg);
    job.wrap = egui::text::TextWrapping::truncate_at_width((most - lead - 24.0).max(0.0));
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(vec2(lead + g.size().x + 24.0, 26.0), Sense::click());
    if resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
        ui.painter().rect_filled(r, t.small_radius(), t.hover());
    }
    if let Some((i, c)) = i {
        icon(ui.painter(), r.left_center() + vec2(13.0, 0.0), 14.0, c, i);
    }
    ui.painter().galley(pos2(r.min.x + lead, r.center().y - g.size().y / 2.0), g, t.fg);
    icon(ui.painter(), r.right_center() - vec2(12.0, 0.0), 9.0, t.muted(), DOWN);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp
}

/// What is at the right end of a tab.
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    Nothing,
    Close,
    /// A dot for changes that aren't saved. Under the mouse it's the cross.
    Changed,
}

pub struct Tab<'a> {
    /// Its own, so nothing jumps when a tab before it closes.
    pub id: egui::Id,
    pub text: &'a str,
    pub on: bool,
    pub end: End,
    /// Something small in front of the name.
    pub lead: Option<&'a dyn Fn(&Painter, Pos2)>,
}

pub const TAB_HEIGHT: f32 = 30.0;
const TAB_GAP: f32 = 2.0;
/// The room before the first tab, so its foot has a line to stand on.
const TAB_START: f32 = 6.0;

impl Tab<'_> {
    /// The room before and after the name.
    fn around(&self) -> (f32, f32) {
        (if self.lead.is_some() { 32.0 } else { 14.0 }, if self.end == End::Nothing { 14.0 } else { 30.0 })
    }

    /// How wide it is with its whole name, but not wider than `most`.
    pub fn width(&self, ui: &Ui, most: f32) -> f32 {
        let (a, b) = self.around();
        let g = ui.painter().layout_no_wrap(self.text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), Color32::PLACEHOLDER);
        (a + g.size().x.ceil() + 1.0 + b).min(most)
    }

    /// Draws it. True if it should close: by its cross or a click with the middle
    /// button.
    pub fn show(&self, ui: &mut Ui, t: &Theme, r: Rect) -> (Response, bool) {
        let (id, on) = (self.id, self.on);
        let (before, after) = self.around();
        let mut job = egui::text::LayoutJob::simple_singleline(self.text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), Color32::PLACEHOLDER);
        job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - before - after).max(1.0));
        let g = ui.painter().layout_job(job);
        let resp = ui.interact(r, id, Sense::click());
        if self.end != End::Nothing {
            crate::glide::take_middle(&resp);
        }
        let over = ui.rect_contains_pointer(r);
        let front = ui.ctx().animate_bool_with_time(id.with("on"), on, 0.16);
        let lit = ui.ctx().animate_bool_with_time(id.with("over"), over, 0.12);
        let color = t.tab(ui.painter(), r, front, lit);
        let mid = r.center().y + 1.0;
        if let Some(lead) = self.lead {
            let mut p = ui.painter().clone();
            p.multiply_opacity(0.65 + 0.35 * front.max(lit));
            lead(&p, pos2(r.min.x + 18.0, mid));
        }
        ui.painter().galley(pos2(r.min.x + before, mid - g.size().y / 2.0), g, color);
        let mut close = false;
        if self.end != End::Nothing {
            let x = Rect::from_center_size(pos2(r.max.x - 16.0, mid), vec2(18.0, 18.0));
            let cross = ui.interact(x, id.with("x"), Sense::click());
            if cross.hovered() {
                ui.painter().rect_filled(x, t.small_radius(), t.hover());
            }
            if self.end == End::Changed && !over {
                ui.painter().circle_filled(x.center(), 3.5, t.accent3);
            } else if on || over {
                icon(ui.painter(), x.center(), 8.0, if cross.hovered() { t.fg } else { t.muted() }, CLOSE);
            }
            close = cross.clicked() || resp.middle_clicked();
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, self.text));
        (resp, close)
    }
}

/// Where tabs of these widths are when they stand next to each other from `at`.
pub fn tab_places(at: Pos2, widths: impl IntoIterator<Item = f32>) -> Vec<Rect> {
    let mut x = at.x + TAB_START;
    widths
        .into_iter()
        .map(|w| {
            let r = Rect::from_min_size(pos2(x, at.y), vec2(w, TAB_HEIGHT));
            x += w + TAB_GAP;
            r
        })
        .collect()
}

/// How much room all of them take.
pub fn tabs_width(widths: &[f32]) -> f32 {
    TAB_START * 2.0 + widths.iter().map(|w| w + TAB_GAP).sum::<f32>()
}

/// The tabs that fit in a row, in their order. The one in front always does: it
/// takes the last place if its own is too far.
pub fn tabs_that_fit(widths: &[f32], room: f32, front: Option<usize>) -> Vec<usize> {
    let mut left = room - TAB_START * 2.0;
    let mut v = vec![];
    for (n, w) in widths.iter().enumerate() {
        left -= w + TAB_GAP;
        if left < 0.0 {
            left += w + TAB_GAP;
            break;
        }
        v.push(n);
    }
    if let Some(f) = front.filter(|f| !v.contains(f)) {
        while left < widths[f] + TAB_GAP && let Some(n) = v.pop() {
            left += widths[n] + TAB_GAP;
        }
        v.push(f);
    }
    v
}

/// The tabs in as many rows as it takes.
pub fn tab_rows(widths: &[f32], room: f32) -> Vec<Vec<usize>> {
    let (mut rows, mut left) = (vec![vec![]], room - TAB_START * 2.0);
    for (n, w) in widths.iter().enumerate() {
        if left < w + TAB_GAP && !rows[rows.len() - 1].is_empty() {
            rows.push(vec![]);
            left = room - TAB_START * 2.0;
        }
        left -= w + TAB_GAP;
        rows.last_mut().unwrap().push(n);
    }
    rows
}

/// A few views of the same thing as tabs, on a line as wide as the panel.
/// Returns the one clicked.
pub fn views(ui: &mut Ui, t: &Theme, id: &str, names: &[&str], now: usize) -> Option<usize> {
    let wide = ui.max_rect().x_range();
    let tabs: Vec<Tab> = names.iter().enumerate().map(|(n, text)| Tab { id: egui::Id::unique(("view", id, n)), text, on: n == now, end: End::Nothing, lead: None }).collect();
    let widths: Vec<f32> = tabs.iter().map(|v| v.width(ui, f32::INFINITY)).collect();
    let (_, area) = ui.allocate_space(vec2(tabs_width(&widths), TAB_HEIGHT));
    let places = tab_places(area.min, widths);
    let mut clicked = None;
    for n in (0..tabs.len()).filter(|n| *n != now).chain([now]) {
        if tabs[n].show(ui, t, places[n]).0.clicked() {
            clicked = Some(n);
        }
    }
    t.tab_line(ui.painter(), wide, area.max.y, places.get(now).copied());
    clicked
}

/// Letters that stand for a kind of file, and their colour in the theme.
fn letters(path: &Path) -> Option<(String, usize)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let (text, color) = match name.rsplit('.').next().unwrap_or("") {

        "css" | "scss" => ("#", 4),
        "js" => ("JS", 3),
        "ts" => ("TS", 4),
        "json" => ("{}", 3),
        "sql" | "sqlproj" => ("SQ", 6),

        "md" => ("M", 4),
        "html" | "xml" | "props" | "targets" | "xaml" | "svg" => ("<>", 3),
        "yml" | "yaml" | "toml" | "ini" | "config" | "env" | "editorconfig" | "gitignore" | "dockerignore" => ("=", 6),
        "ps1" | "sh" | "bat" | "py" => (">_", 2),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" => ("im", 5),
        "dcproj" => ("dk", 4),
        e => return crate::language::of(e)?.1.icon,
    };
    Some((text.to_owned(), color))
}

/// A file's icon: a short label in the colour of its language.
pub fn file_icon(p: &Painter, at: Pos2, path: &Path, t: &Theme, boxed: bool) {
    let Some((text, color)) = letters(path) else { return icon(p, at, 13.0, t.muted(), Icon::Glyph('\u{E8A5}')) };
    let c = t.ansi[color];
    if boxed {
        p.rect_stroke(Rect::from_center_size(at, vec2(18.0, 14.0)), 3.0, Stroke::new(1.0, c), StrokeKind::Inside);
    }
    p.text(at, Align2::CENTER_CENTER, text, FontId::monospace(if boxed { 9.0 } else { 11.0 }), c);
}

/// A coloured square with a project's initials.
pub fn tile(p: &Painter, r: Rect, name: &str, t: &Theme) {
    let n = name.bytes().fold(7usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    let c = [t.accent, t.ansi[2], t.ansi[3], t.ansi[4], t.ansi[5], t.ansi[6]][n % 6];
    // Capitals of a name like NihiloPluginHost, or its first letter.
    let mut l: String = name.chars().filter(|c| c.is_uppercase()).take(2).collect();
    if l.is_empty() {
        l = name.chars().take(1).flat_map(char::to_uppercase).collect();
    }
    p.rect_filled(r, r.width() * 0.22, c);
    p.text(r.center(), Align2::CENTER_CENTER, l, FontId::monospace(r.width() * 0.42), t.bg);
}

/// A section name with a line behind it.
pub fn head(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(RichText::new(text).small().color(t.accent2));
}

/// Text of at most `most` letters.
pub fn short(text: &str, most: usize) -> String {
    if text.chars().count() > most { text.chars().take(most - 1).chain(['…']).collect() } else { text.to_owned() }
}

/// One line of a list that fills the width, with an icon in front.
pub fn line(ui: &mut Ui, t: &Theme, i: Option<(Icon, Color32)>, text: &str, hint: &str, on: bool) -> Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if on || resp.hovered() {
        ui.painter().rect_filled(r, t.small_radius(), if on { t.picked() } else { t.hover() });
    }
    if let Some((i, c)) = i {
        icon(ui.painter(), r.left_center() + vec2(14.0, 0.0), 13.0, c, i);
    }
    let h = ui.painter_at(r).text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, hint, font.clone(), t.muted());
    // A long name ends before the hint.
    let room = if hint.is_empty() { r } else { r.with_max_x(h.min.x - 6.0) };
    ui.painter_at(room).text(r.left_center() + vec2(28.0, 0.0), Align2::LEFT_CENTER, text, font, t.fg);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_in_front_is_always_in_the_row() {
        let w = [100.0; 6];
        assert_eq!(tabs_that_fit(&w, 1000.0, Some(5)), [0, 1, 2, 3, 4, 5]);
        assert_eq!(tabs_that_fit(&w, 330.0, Some(1)), [0, 1, 2]);
        assert_eq!(tabs_that_fit(&w, 330.0, Some(5)), [0, 1, 5]);
        // A wide one pushes out as many as it takes, and stays when alone.
        assert_eq!(tabs_that_fit(&[100.0, 100.0, 100.0, 210.0], 330.0, Some(3)), [0, 3]);
        assert_eq!(tabs_that_fit(&w, 50.0, Some(2)), [2]);
        assert_eq!(tabs_that_fit(&[], 50.0, None), [0usize; 0]);
        for n in 0..6 {
            assert!(tabs_width(&tabs_that_fit(&w, 330.0, Some(n)).iter().map(|n| w[*n]).collect::<Vec<_>>()) <= 330.0);
        }
    }

    #[test]
    fn rows_hold_every_tab_once() {
        let w = [100.0, 100.0, 100.0, 250.0, 100.0, 900.0, 50.0];
        assert_eq!(tab_rows(&w, 330.0), [vec![0, 1, 2], vec![3], vec![4], vec![5], vec![6]]);
        assert_eq!(tab_rows(&w[..3], 1000.0), [vec![0, 1, 2]]);
    }
}
