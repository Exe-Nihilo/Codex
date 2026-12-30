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
    Target,
    Dot,
    StepOver,
    StepInto,
    StepOut,
}

pub const MENU: Icon = Icon::Glyph('\u{E700}');
pub const BACK: Icon = Icon::Glyph('\u{E72B}');
pub const FORWARD: Icon = Icon::Glyph('\u{E72A}');
pub const FOLDER: Icon = Icon::Glyph('\u{E8B7}');
pub const BUILD: Icon = Icon::Glyph('\u{E90F}');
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
    let font = egui::TextStyle::Body.resolve(ui.style());
    let short: String = if text.chars().count() > 34 { text.chars().take(33).chain(['…']).collect() } else { text.to_owned() };
    let g = ui.painter().layout_no_wrap(short, font, t.fg);
    let lead = if i.is_some() { 24.0 } else { 8.0 };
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

/// Letters that stand for a kind of file, and their colour in the theme.
fn letters(path: &Path) -> Option<(&'static str, usize)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    Some(match name.rsplit('.').next().unwrap_or("") {
        "cs" => ("C#", 2),
        "razor" | "cshtml" => ("@", 5),
        "csproj" | "fsproj" | "sln" | "slnx" => ("C#", 5),
        "cpp" | "cc" | "c" => ("C+", 4),
        "h" | "hpp" | "inl" => ("H", 5),
        "usf" | "ush" | "hlsl" => ("fx", 6),
        "css" | "scss" => ("#", 4),
        "js" => ("JS", 3),
        "ts" => ("TS", 4),
        "json" | "uproject" | "uplugin" => ("{}", 3),
        "sql" | "sqlproj" => ("SQ", 6),
        "rs" => ("Rs", 1),
        "md" => ("M", 4),
        "html" | "xml" | "props" | "targets" | "xaml" | "svg" => ("<>", 3),
        "yml" | "yaml" | "toml" | "ini" | "config" | "env" | "editorconfig" | "gitignore" | "dockerignore" => ("=", 6),
        "ps1" | "sh" | "bat" | "py" => (">_", 2),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" => ("im", 5),
        "dcproj" => ("dk", 4),
        _ => return None,
    })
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
    let p = ui.painter_at(r);
    p.text(r.left_center() + vec2(28.0, 0.0), Align2::LEFT_CENTER, text, font.clone(), t.fg);
    p.text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, hint, font, t.muted());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp
}
