//! Turns the shared master theme into egui colours and styles.
//! The file format and loading live in the shared `theme` library.

use eframe::{
    egui::{self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Pos2, Rect, Shape, Stroke, TextStyle, vec2},
    epaint::PathStroke,
};
pub use master::Store;
use master::Rgb;
use std::time::Duration;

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
    pub shared: master::Theme,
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
            shared: s,
        }
    }
}

impl Theme {
    pub fn is_light(&self) -> bool {
        self.shared.is_light()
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
        let (line, radius) = if self.glass() { (Stroke::new(1.0, self.border()), if radius == CornerRadius::ZERO { self.small_radius() } else { radius }) } else { (line, radius) };
        Frame::new().fill(self.popup()).stroke(line).corner_radius(radius).inner_margin(Margin::same(margin))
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
        v.window_stroke = Stroke::new(self.shared.border, self.accent);
        v.window_corner_radius = self.radius();
        v.menu_corner_radius = self.small_radius();
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.selection.bg_fill = self.selected();
        v.selection.stroke = Stroke::new(1.0, self.fg);
        v.hyperlink_color = self.accent;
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
            v.window_stroke = Stroke::new(1.0, self.border());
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

pub struct Live {
    pub theme: Theme,
    live: master::Live,
}

impl Live {
    pub const EVERY: Duration = master::Live::EVERY;

    pub fn start(store: Store) -> Self {
        let live = master::Live::start(store);
        Self { theme: live.theme.clone().into(), live }
    }

    /// True when the look changed.
    pub fn poll(&mut self) -> bool {
        let changed = self.live.poll();
        if changed {
            self.theme = self.live.theme.clone().into();
        }
        changed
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
