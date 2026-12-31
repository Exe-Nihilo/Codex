//! Turns the shared master theme into egui colours and styles.
//! The file format and loading live in the shared `theme` library.

use crate::icon::{self, Palette};
use eframe::{
    egui::{self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Pos2, Rect, Shape, Stroke, TextStyle, vec2},
    epaint::PathStroke,
};
pub use master::Store;
use master::Rgb;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub bg: Color32,
    pub fg: Color32,
    pub accent: Color32,
    pub accent2: Color32,
    pub accent3: Color32,
    pub cursor: Color32,
    pub selection: Color32,
    pub ansi: [Color32; 16],
    pub caret: Caret,
    pub shared: master::Theme,
}

/// How wide the line is where typed text goes, and how long it is seen or not
/// while it blinks, in seconds.
pub const CARET: f32 = 1.0;
pub const BLINK: f32 = 0.53;

/// The line where typed text goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Caret {
    /// One of `CARETS`.
    pub colour: String,
    /// The one for "custom", such as "#b4b4b4".
    pub custom: String,
    pub blink: bool,
}

pub const CARETS: [(&str, &str); 5] = [("gray", "Gray"), ("primary", "Primary of the theme"), ("secondary", "Secondary of the theme"), ("tertiary", "Tertiary of the theme"), ("custom", "Custom")];

/// The colours that Codex's icon can have.
pub const ICONS: [(&str, &str); 3] = [("leather", "Leather"), ("purple", "Purple"), ("theme", "Colours of the theme")];

impl Default for Caret {
    fn default() -> Self {
        Self { colour: CARETS[0].0.into(), custom: "#b4b4b4".into(), blink: true }
    }
}

/// A colour and how strongly it covers.
fn layer((c, a): (Rgb, f32)) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0, c.1, c.2, (a * 255.0).round() as u8)
}

/// A rounded rectangle with points close enough for a smooth change of colour.
fn outline(r: Rect, radius: f32) -> Vec<Pos2> {
    let radius = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    let i = r.shrink(radius);
    let mut v: Vec<Pos2> = vec![];
    for (n, c) in [i.left_top(), i.right_top(), i.right_bottom(), i.left_bottom()].into_iter().enumerate() {
        for k in 0..=8 {
            let a = std::f32::consts::FRAC_PI_2 * (n as f32 + 2.0 + k as f32 / 8.0);
            let to = c + radius * vec2(a.cos(), a.sin());
            if let Some(from) = v.last().copied() {
                let steps = (from.distance(to) / 24.0).ceil().max(1.0);
                v.extend((1..steps as usize).map(|s| from.lerp(to, s as f32 / steps)));
            }
            v.push(to);
            if radius == 0.0 {
                break;
            }
        }
    }
    let (from, to) = (v[v.len() - 1], v[0]);
    let steps = (from.distance(to) / 24.0).ceil().max(1.0);
    v.extend((1..steps as usize).map(|s| from.lerp(to, s as f32 / steps)));
    v
}

fn c32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    c32(Rgb(a.r(), a.g(), a.b()).mix(Rgb(b.r(), b.g(), b.b()), t))
}

/// How strongly red and green cover: as text, icons and dots, and behind an icon.
const INK: f32 = 0.85;
const FILL: f32 = 0.35;
/// How much more vivid they are behind an icon, as the theme shows through. 1 is as they are.
const VIVID: f32 = 1.8;

fn toned(c: Color32) -> Color32 {
    mix(c, Color32::BLACK, 0.15).gamma_multiply(INK)
}

/// `red` or `green` as the background of a button. What is on it takes `fg`.
pub fn filled(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let gray = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
    let [r, g, b] = [r, g, b].map(|v| (gray + (v as f32 - gray) * VIVID).round() as u8);
    layer((Rgb(r, g, b), FILL))
}

impl Default for Theme {
    fn default() -> Self {
        master::Theme::default().into()
    }
}

impl From<master::Theme> for Theme {
    fn from(s: master::Theme) -> Self {
        Self {
            name: s.name.clone(),
            bg: c32(s.bg),
            fg: c32(s.fg),
            accent: c32(s.accent),
            accent2: c32(s.accent2),
            accent3: c32(s.accent3),
            cursor: c32(s.cursor),
            selection: c32(s.selection),
            ansi: s.ansi.map(c32),
            caret: Caret::default(),
            shared: s,
        }
    }
}

impl Theme {
    pub fn is_light(&self) -> bool {
        self.shared.is_light()
    }
    /// The colours of Codex's icon, by one of `ICONS`.
    pub fn icon(&self, which: &str) -> Palette {
        match which {
            "purple" => icon::PURPLE,
            "theme" => {
                let c = |c: Color32| [c.r(), c.g(), c.b()].map(f32::from);
                let (bg, fg, accent) = (c(self.bg), c(self.fg), c(self.accent));
                let sum = |c: icon::Rgb| c.iter().sum::<f32>();
                let (dark, light) = if sum(bg) < sum(fg) { (bg, fg) } else { (fg, bg) };
                // What is written can be read on the background, so the knot
                // can as well.
                Palette {
                    leather: [accent, icon::mix(accent, bg, 0.35)],
                    spine: icon::mix(accent, dark, 0.55),
                    panel: [icon::mix(bg, accent, 0.3), icon::mix(bg, accent, 0.12)],
                    dark,
                    knot: fg,
                    metal: [icon::mix(light, dark, 0.15), icon::mix(light, dark, 0.45)],
                    pages: light,
                    lines: icon::mix(light, dark, 0.55),
                    ribbon: c(self.ansi[1]),
                    tabs: [2, 6, 3].map(|n| c(self.ansi[n])),
                }
            }
            _ => icon::LEATHER,
        }
    }

    pub fn surface(&self) -> Color32 {
        c32(self.shared.surface())
    }
    pub fn raised(&self) -> Color32 {
        c32(self.shared.raised())
    }
    pub fn border(&self) -> Color32 {
        c32(self.shared.line())
    }
    pub fn muted(&self) -> Color32 {
        c32(if self.glass() { self.shared.quiet() } else { self.shared.muted() })
    }
    /// The colour of the caret. Gray is without the tint of the theme.
    pub fn caret(&self) -> Color32 {
        match self.caret.colour.as_str() {
            "primary" => return self.accent,
            "secondary" => return self.accent2,
            "tertiary" => return self.accent3,
            "custom" if let Some(c) = Rgb::typed(&self.caret.custom) => return c32(c),
            _ => {}
        }
        let c = mix(self.bg, self.fg, 0.72);
        Color32::from_gray((Rgb(c.r(), c.g(), c.b()).luma() * 255.0).round() as u8)
    }
    /// For what may be overlooked: counts and examples in empty fields.
    pub fn faint(&self) -> Color32 {
        self.muted().gamma_multiply(0.62)
    }
    /// The two bands behind text in the editor.
    pub fn selected_text(&self) -> Color32 {
        if self.glass() { self.selection.gamma_multiply(0.45) } else { self.selected() }
    }
    pub fn marked(&self) -> Color32 {
        if self.glass() { self.yellow().gamma_multiply(0.25) } else { mix(self.bg, self.yellow(), 0.3) }
    }
    /// Behind the added and removed lines of a diff.
    pub fn changed(&self, t: crate::syntax::Tok) -> Option<Color32> {
        match t {
            crate::syntax::Tok::Added => Some(self.green().gamma_multiply(0.12)),
            crate::syntax::Tok::Removed => Some(self.red().gamma_multiply(0.12)),
            _ => None,
        }
    }
    /// Kept faint so syntax colors stay readable on top of it.
    pub fn selected(&self) -> Color32 {
        mix(self.bg, self.selection, 0.35)
    }
    /// Red and green for buttons, marks and messages: a little darker than in
    /// code and the terminal, and slightly see-through.
    pub fn red(&self) -> Color32 {
        toned(self.ansi[1])
    }
    pub fn green(&self) -> Color32 {
        toned(self.ansi[2])
    }
    pub fn yellow(&self) -> Color32 {
        self.ansi[3]
    }
    pub fn radius(&self) -> CornerRadius {
        CornerRadius::same(self.shared.radius as u8)
    }
    /// Buttons and fields are smaller than tiles, so they round less.
    pub fn small_radius(&self) -> CornerRadius {
        CornerRadius::same((self.shared.radius * 0.5).min(8.0) as u8)
    }
    /// The shell's clear look: soft patches of light instead of lines.
    pub fn glass(&self) -> bool {
        self.shared.blur == master::Blur::Glass
    }
    /// What the whole window is painted with.
    pub fn window(&self) -> Color32 {
        // Without glass the gaps between tiles show a slightly deeper shade.
        let c = if self.glass() { self.bg } else { mix(self.bg, Color32::BLACK, if self.is_light() { 0.06 } else { 0.25 }) };
        c.gamma_multiply(self.shared.window())
    }
    /// The chosen row or tab.
    pub fn picked(&self) -> Color32 {
        if self.glass() { layer(self.shared.picked()) } else { self.selected() }
    }
    /// What the mouse is on.
    pub fn hover(&self) -> Color32 {
        if self.glass() { layer(self.shared.hover()) } else { self.surface() }
    }
    pub fn row_radius(&self) -> CornerRadius {
        if self.glass() { self.small_radius() } else { CornerRadius::ZERO }
    }
    /// Pop-ups lie on our own text, which can't be blurred, so they are solid.
    pub fn popup(&self) -> Color32 {
        if self.glass() { mix(self.bg, self.fg, 0.05) } else { self.bg }
    }
    /// The frame of a pop-up. `line` is its colour outside the glass look.
    pub fn popup_frame(&self, line: Stroke, radius: CornerRadius, margin: i8) -> Frame {
        let line = if self.glass() { Stroke::new(1.0, self.border()) } else { line };
        Frame::new().fill(self.popup()).stroke(line).corner_radius(radius).inner_margin(Margin::same(margin))
    }
    /// For what appears beside the code or the mouse: quieter than a dialog.
    pub fn little_frame(&self, margin: i8) -> Frame {
        self.popup_frame(Stroke::new(1.0, self.border()), self.small_radius(), margin)
    }
    /// Light on the edge of a glass pane, brightest at its top left corner.
    /// The one in use catches the accent colour.
    pub fn light(&self, p: &egui::Painter, r: Rect, active: bool) {
        let c = master::Theme::edge_color(self.shared.line());
        let c = if active { c.mix(self.shared.accent, 0.7) } else { c };
        let more = if active { 1.6 } else { 1.0 };
        let line = PathStroke::new_uv(1.0, move |b, at| layer((c, (master::Theme::edge_light((at.x - b.min.x).max(0.0) + (at.y - b.min.y).max(0.0)) * more).min(1.0))));
        p.add(Shape::closed_line(outline(r.shrink(0.5), self.shared.radius), line));
    }
    /// A tab without what is on it, from the look all programs share. Returns the
    /// colour for its text. Draw the one in front last, then `tab_line`.
    pub fn tab(&self, p: &egui::Painter, r: Rect, on: f32, over: f32) -> Color32 {
        let look = self.shared.tab(on, over);
        let r = Rect::from_min_max(r.min + vec2(0.5, 0.5 + look.drop), r.max - vec2(0.5, 0.5));
        let (radius, foot) = (look.radius.min(r.width() / 2.0), look.foot);
        let arc = |c: Pos2, size: f32, from: f32, to: f32| (0..=8).map(move |k| (from + (to - from) * k as f32 / 8.0).to_radians()).map(move |a| c + size * vec2(a.cos(), a.sin()));
        let top: Vec<Pos2> = arc(r.left_top() + vec2(radius, radius), radius, 180.0, 270.0).chain(arc(r.right_top() + vec2(-radius, radius), radius, 270.0, 360.0)).collect();
        // The colour only changes downwards, so a fan from one corner is exact.
        let (above, below) = (egui::Rgba::from(layer(look.top)), egui::Rgba::from(layer(look.bottom)));
        let mut m = egui::Mesh::default();
        for q in [r.left_bottom()].iter().chain(&top).chain([&r.right_bottom()]) {
            m.colored_vertex(*q, Color32::from(egui::lerp(above..=below, ((q.y - r.min.y) / r.height()).clamp(0.0, 1.0))));
        }
        (1..top.len() as u32 + 1).for_each(|k| m.add_triangle(0, k, k + 1));
        p.add(m);
        let left = arc(r.left_bottom() - vec2(foot, foot), foot, 90.0, 0.0);
        let right = arc(r.right_bottom() + vec2(foot, -foot), foot, 180.0, 90.0);
        p.add(Shape::line(left.chain(top).chain(right).collect(), Stroke::new(1.0, layer(look.edge))));

        c32(look.text)
    }
    /// The line that tabs stand on, open under the one in front.
    pub fn tab_line(&self, p: &egui::Painter, x: egui::Rangef, bottom: f32, front: Option<Rect>) {
        let (line, foot) = (Stroke::new(1.0, layer(self.shared.tab_line())), self.shared.tab(1.0, 0.0).foot);
        let (a, b) = front.map_or((x.max, x.max), |f| (f.min.x + 0.5 - foot, f.max.x - 0.5 + foot));
        for (l, r) in [(x.min, a.min(x.max)), (b.max(x.min), x.max)] {
            if r > l {
                p.hline(l..=r, bottom - 0.5, line);
            }
        }
    }
    pub fn see_through(&self, c: Color32) -> Color32 {
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (self.shared.opacity * 255.0) as u8)
    }

    pub fn apply(&self, ctx: &egui::Context, font_size: f32) {
        let mut v = if self.is_light() { egui::Visuals::light() } else { egui::Visuals::dark() };
        v.override_text_color = None;
        v.panel_fill = self.bg;
        v.window_fill = self.bg;
        v.extreme_bg_color = self.surface();
        v.faint_bg_color = self.surface();
        // Around menus and tips.
        v.window_stroke = Stroke::new(1.0, self.border());
        v.window_corner_radius = self.radius();
        v.menu_corner_radius = self.small_radius();
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.selection.bg_fill = self.selected();
        v.selection.stroke = Stroke::new(1.0, self.fg);
        v.hyperlink_color = self.accent;
        v.text_cursor.stroke = Stroke::new(CARET, self.caret());
        (v.text_cursor.blink, v.text_cursor.on_duration, v.text_cursor.off_duration) = (self.caret.blink, BLINK, BLINK);
        v.warn_fg_color = self.yellow();
        v.error_fg_color = self.red();
        v.weak_text_color = Some(self.faint());
        let w = &mut v.widgets;
        for (s, fill, line, text) in [
            (&mut w.noninteractive, self.bg, self.border(), self.fg),
            (&mut w.inactive, self.raised(), self.border(), self.fg),
            (&mut w.hovered, self.raised(), self.accent, self.fg),
            (&mut w.active, self.selected(), self.accent, self.fg),
            (&mut w.open, self.raised(), self.accent, self.fg),
        ] {
            s.bg_fill = fill;
            s.weak_bg_fill = fill;
            s.bg_stroke = Stroke::new(1.0, line);
            s.fg_stroke = Stroke::new(1.0, text);
            s.corner_radius = self.small_radius();
            s.expansion = 0.0;
        }
        if self.glass() {
            let field = layer(self.shared.field());
            v.window_fill = self.popup();
            v.extreme_bg_color = field;
            v.text_edit_bg_color = Some(field);
            v.faint_bg_color = field;
            v.selection.bg_fill = self.picked();
            // The colour is for chosen text; the width would outline fields.
            v.selection.stroke = Stroke::new(0.0, self.fg);
            let w = &mut v.widgets;
            for (s, fill) in [(&mut w.inactive, field), (&mut w.hovered, self.hover()), (&mut w.active, self.picked()), (&mut w.open, self.picked())] {
                s.bg_fill = fill;
                s.weak_bg_fill = fill;
                s.bg_stroke = Stroke::NONE;
            }
        }
        // Scroll bars take this fill. So do checkboxes and sliders: see `plain`.
        let w = &mut v.widgets;
        for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            s.bg_fill = self.accent;
        }
        ctx.all_styles_mut(|s| {
            s.visuals = v.clone();
            s.spacing.scroll = egui::style::ScrollStyle { bar_width: 8.0, floating_width: 4.0, floating_allocated_width: 6.0, foreground_color: false, dormant_handle_opacity: 0.35, active_handle_opacity: 0.35, interact_handle_opacity: 0.75, ..egui::style::ScrollStyle::floating() };

            s.animation_time = 0.08;
            s.interaction.selectable_labels = false;
            s.spacing.item_spacing = egui::vec2(6.0, 4.0);
            for (style, size) in [
                (TextStyle::Small, font_size - 2.0),
                (TextStyle::Body, font_size),
                (TextStyle::Button, font_size),
                (TextStyle::Monospace, font_size),
                (TextStyle::Heading, font_size + 4.0),
            ] {
                s.text_styles.insert(style, FontId::new(size, FontFamily::Monospace));
            }
        });
    }
}

/// What Codex has of its own, instead of the look every app shares.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    /// The name of a theme. Empty: the shared one.
    pub theme: String,
    /// One of `BACKGROUNDS`.
    pub background: String,
    pub opacity: Option<f32>,
    pub caret: Caret,
}

pub const BACKGROUNDS: [(&str, &str); 5] = [("", "As the theme"), ("solid", "Solid"), ("soft", "Soft blur"), ("strong", "Strong blur"), ("glass", "Glass")];

impl Own {
    pub fn of(c: &crate::config::Config) -> Self {
        Self { theme: c.theme.clone(), background: c.background.clone(), opacity: c.opacity, caret: c.caret.clone() }
    }

    fn read(&self, store: &Store) -> Option<master::Theme> {
        if self.theme.is_empty() { store.current() } else { store.load(&self.theme) }
    }

    /// The theme with what is different here.
    fn wear(&self, mut t: master::Theme) -> Theme {
        let solid = self.background == "solid";
        if let Some(b) = master::Blur::ALL.iter().find(|b| b.1 == self.background) {
            t.blur = b.0;
        } else if solid {
            t.blur = master::Blur::None;
        }
        if let Some(o) = if solid { Some(1.0) } else { self.opacity } {
            (t.opacity, t.window_opacity, t.unfocused_opacity) = (o, None, None);
        }
        Theme { caret: self.caret.clone(), ..t.into() }
    }
}

/// Whether Sanctum was ever used here. It keeps its settings beside the themes.
pub fn has_shell(store: &Store) -> bool {
    !cfg!(windows) || store.current_file().ancestors().nth(2).is_some_and(|c| c.join("sanctum/config.json").is_file())
}

pub struct Live {
    pub theme: Theme,
    own: Own,
    store: Store,
    /// As it is in the file.
    read: master::Theme,
    checked: Instant,
}

impl Live {
    pub const EVERY: Duration = master::Live::EVERY;

    pub fn start(store: Store, own: Own) -> Self {
        // One that is gone by now gives way to the shared one.
        let read = own.read(&store).or_else(|| store.current()).unwrap_or_default();
        Self { theme: own.wear(read.clone()), own, store, read, checked: Instant::now() }
    }

    /// Takes another look on at once.
    pub fn change(&mut self, own: Own) {
        *self = Self::start(self.store.clone(), own);
    }

    /// True when the look changed. A file with a mistake in it changes nothing.
    pub fn poll(&mut self) -> bool {
        if self.checked.elapsed() < Self::EVERY {
            return false;
        }
        self.checked = Instant::now();
        let Some(t) = self.own.read(&self.store).filter(|t| *t != self.read) else { return false };
        self.theme = self.own.wear(t.clone());
        self.read = t;
        true
    }
}

/// For checkboxes, sliders and color buttons: gives them back the fill of other
/// fields, as `Theme::apply` has the one they use in the color of scroll bars.
pub fn plain(ui: &mut egui::Ui) -> &mut egui::Ui {
    let w = &mut ui.visuals_mut().widgets;
    for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        s.bg_fill = s.weak_bg_fill;
    }
    ui
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_stays_on_the_edge() {
        let r = Rect::from_min_size(Pos2::new(10.0, 20.0), vec2(300.0, 100.0));
        for radius in [0.0, 12.0, 500.0] {
            let v = outline(r, radius);
            assert!(v.iter().all(|p| r.expand(0.01).contains(*p)));
            assert!(v.iter().zip(v.iter().cycle().skip(1)).all(|(a, b)| a.distance(*b) <= 24.01));
        }
        assert_eq!(outline(r, 0.0)[0], r.left_top());
    }

    #[test]
    fn codex_can_look_different() {
        let dir = std::env::temp_dir().join(format!("codex-look-{}", std::process::id()));
        let store = Store::at(&dir);
        store.seed().unwrap();
        assert!(!has_shell(&store) || !cfg!(windows));
        let shared = store.current().unwrap();
        let own = |theme: &str, background: &str, opacity| Own { theme: theme.into(), background: background.into(), opacity, ..Own::default() };
        let mut live = Live::start(store.clone(), Own::default());
        assert_eq!(live.theme.shared, shared);
        live.change(own("nord", "", None));
        assert_eq!(live.theme.shared, store.load("nord").unwrap());
        // The shared one doesn't matter then, and is left alone.
        store.set("gruvbox").unwrap();
        std::thread::sleep(Live::EVERY);
        assert!(!live.poll() && live.theme.name == "nord");
        live.change(own("", "glass", Some(0.9)));
        assert_eq!((live.theme.name.as_str(), live.theme.glass(), live.theme.shared.window(), live.theme.shared.unfocused()), ("gruvbox", true, 0.9, 0.9));
        store.set("nord").unwrap();
        std::thread::sleep(Live::EVERY);
        assert!(live.poll() && live.theme.name == "nord" && live.theme.glass());
        live.change(own("gone", "solid", Some(0.3)));
        assert!(live.theme.name == "nord" && !live.theme.shared.see_through());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_caret_has_the_colour_that_was_chosen() {
        let look = |colour: &str, custom: &str| Own { caret: Caret { colour: colour.into(), custom: custom.into(), blink: false }, ..Own::default() }.wear(master::Theme::default());
        let t = look("primary", "");
        assert!(t.caret() == t.accent && !t.caret.blink);
        assert_eq!((look("secondary", "").caret(), look("tertiary", "").caret()), (t.accent2, t.accent3));
        assert_eq!(look("custom", "#102030").caret(), Color32::from_rgb(16, 32, 48));
        // Until a colour is written to its end, it is gray.
        assert_eq!(look("custom", "#10").caret(), look("gray", "").caret());
    }

    #[test]
    fn the_caret_is_gray_and_can_be_seen() {
        let s = std::env::temp_dir().join(format!("codex-caret-{}", std::process::id()));
        let store = Store::at(&s);
        store.seed().unwrap();
        for name in store.list() {
            let t = Theme::from(store.load(&name).unwrap());
            let c = t.caret();
            assert!(c.r() == c.g() && c.g() == c.b(), "{name}");
            assert!(Rgb(c.r(), c.g(), c.b()).contrast(t.shared.bg) > 3.0, "{name}");
        }
        let _ = std::fs::remove_dir_all(s);
    }

    #[test]
    fn only_glass_is_see_through() {
        let mut s = master::Theme::default();
        (s.opacity, s.blur) = (1.0, master::Blur::None);
        let t = Theme::from(s.clone());
        assert!([t.window(), t.picked(), t.hover(), t.popup()].iter().all(|c| c.is_opaque()));
        (s.opacity, s.blur) = (0.6, master::Blur::Glass);
        let t = Theme::from(s);
        assert!([t.window(), t.picked(), t.hover(), t.selected_text(), t.marked()].iter().all(|c| !c.is_opaque()));
        assert!(t.popup().is_opaque());
    }
}
