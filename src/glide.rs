//! Scrolling with the middle button: a click leaves a mark, and what is below it
//! scrolls towards the mouse, the faster the further away that is. The next click
//! ends it. Holding the button and letting go ends it as well.
//!
//! Until then the mouse stays on the mark as far as everything else knows, so
//! that nothing on the way lights up and the same thing goes on scrolling.

use crate::theme::Theme;
use eframe::egui::{Context, CursorIcon, Event, Id, Key, LayerId, Order, PointerButton, Pos2, RawInput, Response, Shape, Stroke, Vec2, vec2};

/// Around the mark, nothing moves.
const STILL: f32 = 12.0;
/// Too little to be seen. Whether something takes it tells if it can scroll.
const PROBE: f32 = 0.01;

struct Now {
    mark: Pos2,
    mouse: Pos2,
    /// The mouse left the window.
    gone: bool,
    held: bool,
    /// Pictures drawn to find out what can scroll, up and then down.
    probes: u8,
    /// Sideways, and up and down.
    can: [bool; 2],
}

#[derive(Default)]
pub struct Glide {
    now: Option<Now>,
    /// Pressed to end it, so letting go of it does nothing either.
    ends: Option<PointerButton>,
}

fn taken() -> Id {
    Id::unique("middle button taken")
}

/// For what does something else on a click with the middle button.
pub fn take_middle(r: &Response) {
    if r.contains_pointer() && r.ctx.input(|i| i.pointer.button_pressed(PointerButton::Middle)) {
        r.ctx.data_mut(|d| d.insert_temp(taken(), true));
    }
}

/// Points per second.
fn speed(away: f32) -> f32 {
    let far = (away.abs() - STILL).max(0.0);
    away.signum() * (4.0 * far + 0.03 * far * far)
}

impl Glide {
    pub fn on(&self) -> bool {
        self.now.as_ref().is_some_and(|n| n.probes == 2)
    }

    /// Before each picture, with what happened since the last one.
    pub fn input(&mut self, ctx: &Context, input: &mut RawInput) {
        let taken = ctx.data_mut(|d| d.remove_temp::<bool>(taken())).unwrap_or(false);
        let mut over = false;
        if let Some(n) = self.now.as_mut().filter(|n| n.probes < 2) {
            // Still that of the last picture. What scrolled set it to zero.
            let left = ctx.input(|i| i.smooth_scroll_delta());
            n.can = [n.can[0] || left.x == 0.0, n.can[1] || left.y == 0.0];
            n.probes += 1;
            over = taken || (n.probes == 2 && n.can == [false; 2]);
        }
        let mut events = vec![];
        if over && let Some(n) = self.now.take() {
            // The button is that of something else, which hears when it is let go.
            events.push(if n.gone { Event::PointerGone } else { Event::PointerMoved(n.mouse) });
        }
        for e in std::mem::take(&mut input.events) {
            if let Event::PointerButton { button, pressed: false, .. } = e
                && self.ends == Some(button)
            {
                self.ends = None;
                continue;
            }
            let on = self.on();
            let Some(n) = &mut self.now else {
                if let Event::PointerButton { pos, button: PointerButton::Middle, pressed: true, modifiers } = e
                    && modifiers.is_none()
                {
                    self.now = Some(Now { mark: pos, mouse: pos, gone: false, held: true, probes: 0, can: [false; 2] });
                }
                events.push(e);
                continue;
            };
            match e {
                Event::PointerMoved(p) => (n.mouse, n.gone) = (p, false),
                Event::PointerGone => n.gone = true,
                Event::PointerButton { button: PointerButton::Middle, pressed: false, modifiers, .. } => {
                    let dragged = n.held && (n.mouse - n.mark).length() > STILL;
                    n.held = false;
                    // Where it was pressed, or it would stay down for what is there.
                    events.push(Event::PointerButton { pos: n.mark, button: PointerButton::Middle, pressed: false, modifiers });
                    if dragged {
                        self.stop(&mut events);
                    }
                }
                Event::PointerButton { button, pressed: true, .. } => {
                    self.stop(&mut events);
                    if on {
                        self.ends = Some(button);
                    } else {
                        events.push(e);
                    }
                }
                Event::Key { key: Key::Escape, pressed: true, .. } if on => self.stop(&mut events),
                Event::Key { pressed: true, .. } | Event::MouseWheel { .. } | Event::WindowFocused(false) => {
                    self.stop(&mut events);
                    events.push(e);
                }
                e => events.push(e),
            }
        }
        input.events = events;
    }

    /// The mouse is where it really is again.
    fn stop(&mut self, events: &mut Vec<Event>) {
        if let Some(n) = self.now.take() {
            // Everything has to know that the button isn't held any more.
            if n.held {
                events.push(Event::PointerButton { pos: n.mark, button: PointerButton::Middle, pressed: false, modifiers: Default::default() });
                self.ends = Some(PointerButton::Middle);
            }
            events.push(if n.gone { Event::PointerGone } else { Event::PointerMoved(n.mouse) });
        }
    }

    /// Before anything is drawn.
    pub fn scroll(&self, ctx: &Context) {
        let Some(n) = &self.now else { return };
        let away = n.mark - n.mouse;
        ctx.input_mut(|i| {
            i.smooth_scroll_delta = match n.probes {
                0 => Vec2::splat(PROBE),
                1 => Vec2::splat(-PROBE),
                _ => vec2(if n.can[0] { speed(away.x) } else { 0.0 }, if n.can[1] { speed(away.y) } else { 0.0 }) * i.stable_dt.min(0.1),
            }
        });
        if n.probes < 2 || away.length() > STILL {
            ctx.request_repaint();
        }
    }

    /// After everything else is drawn.
    pub fn show(&self, ctx: &Context, t: &Theme) {
        let Some(n) = self.now.as_ref().filter(|n| n.probes == 2) else { return };
        ctx.set_cursor_icon(match n.can {
            [true, true] => CursorIcon::AllScroll,
            [true, false] => CursorIcon::ResizeHorizontal,
            _ => CursorIcon::ResizeVertical,
        });
        let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("middle button")));
        p.circle(n.mark, 14.0, t.popup(), Stroke::new(1.0, t.muted()));
        p.circle_filled(n.mark, 1.5, t.fg);
        for (can, d) in [(n.can[0], vec2(1.0, 0.0)), (n.can[1], vec2(0.0, 1.0))] {
            for d in [d, -d].into_iter().filter(|_| can) {
                let (tip, foot, side) = (n.mark + d * 10.0, n.mark + d * 6.0, d.rot90() * 4.0);
                p.add(Shape::convex_polygon(vec![tip, foot + side, foot - side], t.fg, Stroke::NONE));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, Rect, ScrollArea, Sense, pos2};

    #[derive(Default)]
    struct Rig {
        ctx: Context,
        glide: Glide,
        time: f64,
        tall: f32,
        takes: bool,
        offset: f32,
        middle: bool,
        primary: bool,
    }

    impl Rig {
        fn new(tall: f32) -> Self {
            let mut r = Self { tall, ..Default::default() };
            r.frame(vec![Event::PointerMoved(pos2(100.0, 100.0))]);
            r.frame(vec![]);
            r
        }
        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.02;
            let mut input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), time: Some(self.time), events, ..Default::default() };
            let ctx = self.ctx.clone();
            self.glide.input(&ctx, &mut input);
            let mut full = ctx.run_ui(input, |ui| {
                self.glide.scroll(ui.ctx());
                let out = ScrollArea::vertical().auto_shrink(false).max_height(200.0).show(ui, |ui| {
                    let (_, r) = ui.allocate_exact_size(vec2(300.0, self.tall), Sense::click());
                    if self.takes {
                        take_middle(&r);
                    }
                    self.middle |= r.middle_clicked();
                    self.primary |= r.clicked();
                });
                self.offset = out.state.clamped_offset().y;
                self.glide.show(ui.ctx(), &Theme::default());
            });
            full.textures_delta.clear();
        }
        fn button(&mut self, button: PointerButton, y: f32, pressed: bool) {
            self.frame(vec![Event::PointerButton { pos: pos2(100.0, y), button, pressed, modifiers: Modifiers::NONE }]);
        }
        fn to(&mut self, y: f32) {
            self.frame(vec![Event::PointerMoved(pos2(100.0, y))]);
        }
        fn wait(&mut self) {
            for _ in 0..10 {
                self.frame(vec![]);
            }
        }
    }

    #[test]
    fn a_click_scrolls_until_the_next() {
        let mut r = Rig::new(5000.0);
        r.button(PointerButton::Middle, 100.0, true);
        r.button(PointerButton::Middle, 100.0, false);
        r.wait();
        assert!(r.glide.on() && r.offset < 0.1);
        // Also from outside of what scrolls, and back.
        r.to(350.0);
        r.wait();
        let down = r.offset;
        assert!(down > 100.0, "{down}");
        r.to(20.0);
        r.wait();
        assert!(r.offset < down);
        r.button(PointerButton::Primary, 20.0, true);
        r.button(PointerButton::Primary, 20.0, false);
        let end = r.offset;
        r.wait();
        assert!(!r.glide.on() && !r.primary && r.offset == end);
        // The one after that is a usual click.
        r.button(PointerButton::Primary, 20.0, true);
        r.button(PointerButton::Primary, 20.0, false);
        assert!(r.primary);
    }

    #[test]
    fn letting_go_ends_it_if_the_mouse_moved() {
        let mut r = Rig::new(5000.0);
        r.button(PointerButton::Middle, 100.0, true);
        r.to(180.0);
        r.wait();
        assert!(r.glide.on() && r.offset > 10.0);
        r.button(PointerButton::Middle, 180.0, false);
        let end = r.offset;
        r.wait();
        assert!(!r.glide.on() && r.offset == end);
        assert!(!r.ctx.input(|i| i.pointer.any_down()));
        // Escape ends it with the button still down.
        r.button(PointerButton::Middle, 100.0, true);
        r.wait();
        r.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert!(!r.glide.on() && !r.ctx.input(|i| i.pointer.any_down()));
        r.button(PointerButton::Middle, 100.0, false);
        assert!(r.glide.ends.is_none());
    }

    #[test]
    fn only_what_can_scroll_does() {
        let mut r = Rig::new(100.0);
        r.button(PointerButton::Middle, 60.0, true);
        r.wait();
        assert!(r.glide.now.is_none());
        r.button(PointerButton::Middle, 60.0, false);
        // Tabs close with this button.
        let mut r = Rig { takes: true, ..Rig::new(5000.0) };
        r.button(PointerButton::Middle, 100.0, true);
        r.wait();
        assert!(r.glide.now.is_none());
    }

    #[test]
    fn a_tab_still_closes() {
        let mut r = Rig { takes: true, ..Rig::new(5000.0) };
        r.button(PointerButton::Middle, 100.0, true);
        r.button(PointerButton::Middle, 100.0, false);
        r.frame(vec![]);
        assert!(r.middle && r.glide.now.is_none());
    }
}
