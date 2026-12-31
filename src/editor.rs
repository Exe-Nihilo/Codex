//! The code editing widget. Only visible lines are laid out, so file size
//! barely matters.

use crate::{
    doc::Doc,
    syntax::{self, Tok},
    theme::Theme,
};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Event, EventFilter, FontId, Galley, ImeEvent, Key, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, pos2,
    style::ScrollAnimation,
    text::{CCursor, LayoutJob, TextFormat},
    vec2,
};
use std::{ops::Range, sync::Arc};

const MAX_LINE: usize = 5000;

/// How the settings want it to look.
#[derive(Clone, Copy)]
pub struct View {
    pub tab: usize,
    pub numbers: bool,
    pub current_line: bool,
    pub guides: bool,
}

/// What stands left of the line numbers.
#[derive(Clone, Default)]
pub struct Gutter {
    /// Whether this file can have breakpoints.
    pub on: bool,
    /// Their lines, and whether the program knows them.
    pub points: Vec<(usize, bool)>,
    /// Where the program stands, and whether that is the innermost function.
    pub at: Option<(usize, bool)>,
}

#[derive(Default)]
pub struct Out {
    /// A click beside this line.
    pub point: Option<usize>,
    pub focused: bool,
    pub clicked: bool,
    /// Ctrl+click position.
    pub follow: Option<usize>,
    pub hover: Option<(usize, Pos2)>,
    pub typed: Option<char>,
    pub caret: Option<Rect>,
}

struct Line {
    galley: Arc<Galley>,
    /// Screen column of each character, plus one past the end.
    cols: Vec<usize>,
    pos: Pos2,
    /// What it begins with, which tells changed lines in a diff.
    begins: Option<Tok>,
}

impl Line {
    fn x(&self, col: usize) -> f32 {
        let v = self.cols[col.min(self.cols.len() - 1)];
        self.pos.x + self.galley.pos_from_cursor(CCursor::new(v)).min.x
    }
    fn col(&self, x: f32) -> usize {
        let v = self.galley.cursor_from_pos(vec2(x - self.pos.x, 1.0)).index.0;
        let i = self.cols.partition_point(|c| *c < v).min(self.cols.len() - 1);
        // Inside a tab, go to whichever side is closer.
        if i > 0 && v - self.cols[i - 1] < self.cols[i].saturating_sub(v) { i - 1 } else { i }
    }
}

fn layout(ui: &Ui, doc: &mut Doc, line: usize, pos: Pos2, font: &FontId, theme: &Theme, tab: usize) -> Line {
    let mut text = doc.line_text(line);
    if let Some((i, _)) = text.char_indices().nth(MAX_LINE) {
        text.truncate(i);
    }
    let rope = doc.rope.clone(); // cheap: ropes share their contents
    let spans = doc.hl.line(&rope, doc.lang, line, &text);
    let begins = spans.first().map(|s| s.1);
    let (mut job, mut cols, mut col) = (LayoutJob::default(), vec![], 0);
    job.wrap.max_width = f32::INFINITY;
    job.break_on_newline = false;
    for (range, tok) in spans {
        let mut shown = String::new();
        for c in text[range].chars() {
            cols.push(col);
            match c {
                '\t' => {
                    let n = tab - col % tab;
                    shown.extend(std::iter::repeat_n(' ', n));
                    col += n;
                }
                '\r' => {}
                c => {
                    shown.push(if c.is_control() { '\u{b7}' } else { c });
                    col += 1;
                }
            }
        }
        job.append(&shown, 0.0, TextFormat::simple(font.clone(), syntax::color(theme, tok)));
    }
    cols.push(col);
    Line { galley: ui.painter().layout_job(job), cols, pos, begins }
}

fn keys(ui: &Ui, doc: &mut Doc, page: usize, out: &mut Out) {
    let events = ui.input(|i| i.events.clone());
    for e in events {
        match e {
            Event::Text(t) | Event::Ime(ImeEvent::Commit(t)) => {
                doc.type_text(&t);
                out.typed = t.chars().last();
            }
            Event::Paste(t) => doc.insert(&t.replace("\r\n", "\n")),
            Event::Copy | Event::Cut => {
                let r = if doc.selection().is_empty() { doc.whole_line() } else { doc.selection() };
                ui.ctx().copy_text(doc.rope.slice(r.clone()).to_string());
                if matches!(e, Event::Cut) {
                    doc.replace(r, "");
                }
            }
            Event::Key { key, pressed: true, modifiers: m, .. } => key_press(doc, key, m, page),
            _ => {}
        }
    }
}

fn key_press(doc: &mut Doc, key: Key, m: egui::Modifiers, page: usize) {
    let (ctrl, shift) = (m.command, m.shift);
    if m.alt {
        return;
    }
    let line = doc.line_of(doc.cursor);
    let sel = doc.selection();
    let vertical = |doc: &mut Doc, to: isize| {
        let col = doc.want_col.unwrap_or(doc.cursor - doc.rope.line_to_char(line));
        let last = doc.rope.len_lines() as isize - 1;
        let at = if to < 0 {
            0
        } else if to > last {
            doc.rope.len_chars()
        } else {
            doc.at(to as usize, col)
        };
        doc.set_cursor(at, shift);
        doc.want_col = Some(col);
    };
    match key {
        Key::ArrowLeft if !shift && !ctrl && !sel.is_empty() => doc.set_cursor(sel.start, false),
        Key::ArrowRight if !shift && !ctrl && !sel.is_empty() => doc.set_cursor(sel.end, false),
        Key::ArrowLeft => doc.set_cursor(if ctrl { doc.word_step(doc.cursor, false) } else { doc.cursor.saturating_sub(1) }, shift),
        Key::ArrowRight => doc.set_cursor(if ctrl { doc.word_step(doc.cursor, true) } else { doc.cursor + 1 }, shift),
        Key::ArrowUp => vertical(doc, line as isize - 1),
        Key::ArrowDown => vertical(doc, line as isize + 1),
        Key::PageUp => vertical(doc, line as isize - page as isize),
        Key::PageDown => vertical(doc, line as isize + page as isize),
        Key::Home if ctrl => doc.set_cursor(0, shift),
        Key::End if ctrl => doc.set_cursor(doc.rope.len_chars(), shift),
        Key::Home => {
            let start = doc.rope.line_to_char(line);
            let text = doc.line_text(line);
            let first = start + text.chars().take_while(|c| c.is_whitespace()).count();
            doc.set_cursor(if doc.cursor == first { start } else { first }, shift);
        }
        Key::End => doc.set_cursor(doc.line_end(line), shift),
        Key::Backspace => doc.backspace(ctrl),
        Key::Delete => doc.delete(ctrl),
        Key::Enter if !ctrl => doc.newline(),
        Key::Tab if !ctrl => doc.indent(shift),
        Key::Z if ctrl && shift => doc.redo(),
        Key::Z if ctrl => doc.undo(),
        Key::Y if ctrl => doc.redo(),
        Key::D if ctrl => doc.duplicate(),
        Key::Slash if ctrl => doc.toggle_comment(),
        Key::A if ctrl => {
            doc.anchor = 0;
            doc.cursor = doc.rope.len_chars();
        }
        _ => {}
    }
}

pub fn show(ui: &mut Ui, doc: &mut Doc, theme: &Theme, font: &FontId, marks: &[Range<usize>], focus: bool, view_: View) -> Out {
    let mut out = Out::default();
    let (glyph_h, cw) = ui.ctx().fonts_mut(|f| (f.row_height(font), f.glyph_width(font, 'm')));
    let row = (glyph_h * 1.3).round();
    let id = ui.scope_id().with(("editor", doc.id));
    if focus {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let height = ui.available_height();
    out.focused = ui.memory(|m| m.has_focus(id));
    if out.focused {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
        keys(ui, doc, (height / row) as usize, &mut out);
    }
    if doc.widest == 0 {
        doc.measure();
    }
    let lines = doc.rope.len_lines();
    let gutter = if !view_.numbers { cw * if doc.gutter.on { 3.0 } else { 1.5 } } else { (lines.to_string().len().max(3) as f32 + 3.0) * cw };

    // Room at both ends of the bars, if they have some beside them.
    let s = ui.spacing().scroll;
    let mut bars = ui.available_rect_before_wrap();
    bars.min.x += s.bar_outer_margin;
    bars.max -= vec2(s.floating_allocated_width, s.floating_allocated_width);
    ScrollArea::both().id_salt(("scroll", doc.id)).auto_shrink(false).scroll_bar_rect(bars).show_viewport(ui, |ui, view| {
        let size = vec2((gutter + ((doc.widest + if view_.tab > 4 { 40 } else { 0 }).min(MAX_LINE) + 8) as f32 * cw).max(view.width()), (lines as f32 * row + view.height() * 0.5).max(view.height()));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let clip = ui.clip_rect();
        let resp = ui.interact(clip.intersect(rect), id, Sense::click_and_drag());
        let text_x = rect.min.x + gutter;
        let first = ((view.min.y / row) as usize).min(lines - 1);
        let last = (first + (view.height() / row) as usize + 2).min(lines);
        let shown: Vec<Line> = (first..last)
            .map(|l| {
                let y = rect.min.y + l as f32 * row + (row - glyph_h) / 2.0;
                layout(ui, doc, l, pos2(text_x, y), font, theme, view_.tab)
            })
            .collect();
        let hit = |doc: &Doc, p: Pos2| {
            let l = (((p.y - rect.min.y) / row).max(0.0) as usize).clamp(first, last - 1);
            doc.at(l, shown[l - first].col(p.x))
        };

        // Mouse
        let ctrl = ui.input(|i| i.modifiers.command);
        let left_edge = if doc.gutter.on { clip.min.x + gutter - cw } else { f32::MIN };
        let beside = |p: Pos2| p.x < left_edge;
        let from_beside = ui.input(|i| i.pointer.press_origin()).is_some_and(beside);
        if let Some(p) = resp.interact_pointer_pos() {
            let at = hit(doc, p);
            if from_beside || beside(p) && !resp.dragged() {
                if ui.input(|i| i.pointer.primary_pressed()) {
                    out.point = Some(((p.y - rect.min.y) / row) as usize).filter(|l| *l < lines);
                }
            } else if resp.triple_clicked() {
                doc.select(doc.rope.line_to_char(doc.line_of(at))..doc.line_end(doc.line_of(at)));
            } else if resp.double_clicked() {
                doc.select(doc.word_at(at));
            } else if ui.input(|i| i.pointer.primary_pressed()) {
                ui.memory_mut(|m| m.request_focus(id));
                out.clicked = true;
                if ctrl {
                    out.follow = Some(at);
                }
                doc.set_cursor(at, ui.input(|i| i.modifiers.shift));
                doc.reveal = false;
            } else if resp.dragged() {
                doc.set_cursor(at, true);
            }
        }
        let near = resp.hover_pos().filter(|p| beside(*p)).map(|p| ((p.y - rect.min.y) / row) as usize);
        if let Some(p) = resp.hover_pos() {
            ui.ctx().set_cursor_icon(if ctrl || near.is_some() { CursorIcon::PointingHand } else { CursorIcon::Text });
            let l = ((p.y - rect.min.y) / row) as usize;
            if p.x > clip.min.x + gutter && (first..last).contains(&l) && p.x < shown[l - first].x(usize::MAX) {
                out.hover = Some((hit(doc, p), p));
            }
        }

        // Painting, back to front
        let painter = ui.painter_at(clip);
        let caret_line = doc.line_of(doc.cursor);
        let row_rect = |l: usize| Rect::from_min_size(pos2(clip.min.x, rect.min.y + l as f32 * row), vec2(clip.width(), row));
        if out.focused && view_.current_line {
            painter.rect_filled(row_rect(caret_line), theme.row_radius(), theme.hover());
        }
        // See-through, so that the current line stays visible below.
        for (i, line) in shown.iter().enumerate() {
            if let Some(color) = line.begins.and_then(|t| theme.changed(t)) {
                painter.rect_filled(row_rect(first + i), 0.0, color);
            }
        }
        if let Some((l, top)) = doc.gutter.at {
            painter.rect_filled(row_rect(l), theme.row_radius(), if top { theme.yellow() } else { theme.green() }.gamma_multiply(0.22));
        }
        // Line numbers stay put while scrolling sideways, so text ends there.
        let numbers = Rect::from_min_size(clip.min, vec2(gutter - cw, clip.height()));
        let painter = painter.with_clip_rect(clip.with_min_x(numbers.max.x));
        let band = |r: &Range<usize>, color: Color32| {
            for (i, line) in shown.iter().enumerate() {
                let l = first + i;
                let (start, end) = (doc.rope.line_to_char(l), doc.line_end(l));
                if r.start <= end && r.end > start {
                    let x0 = line.x(r.start.saturating_sub(start));
                    let x1 = if r.end > end { line.x(end - start) + cw * 0.6 } else { line.x(r.end - start) };
                    let y = row_rect(l).y_range();
                    painter.rect_filled(Rect::from_x_y_ranges(x0..=x1, y), 0.0, color);
                }
            }
        };
        let visible = doc.rope.line_to_char(first)..doc.line_end(last - 1) + 1;
        for m in marks.iter().filter(|m| m.start < visible.end && m.end > visible.start) {
            band(m, theme.marked());
        }
        if !doc.selection().is_empty() {
            band(&doc.selection(), theme.selected_text());
        }
        if view_.guides {
            let color = crate::theme::mix(theme.bg, theme.fg, 0.16);
            for (i, line) in shown.iter().enumerate() {
                let text = doc.line_text(first + i);
                let lead = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                // Empty lines go on as the ones around them would.
                let columns = if lead == text.chars().count() { 0 } else { line.cols[lead] };
                for c in (view_.tab..columns).step_by(view_.tab) {
                    painter.vline(line.pos.x + c as f32 * cw, row_rect(first + i).y_range(), Stroke::new(1.0, color));
                }
            }
        }
        for line in &shown {
            painter.galley(line.pos, line.galley.clone(), theme.fg);
        }
        for d in &doc.diags {
            let color = match d.severity {
                1 => theme.red(),
                2 => theme.yellow(),
                _ => theme.muted(),
            };
            for l in d.start.0.max(first)..(d.end.0 + 1).min(last) {
                let start = doc.rope.line_to_char(l);
                let a = if l == d.start.0 { doc.from_lsp(d.start) - start } else { 0 };
                let b = if l == d.end.0 { doc.from_lsp(d.end) - start } else { doc.line_end(l) - start };
                let line = &shown[l - first];
                let (x0, x1) = (line.x(a), line.x(b).max(line.x(a) + cw));
                painter.hline(x0..=x1, row_rect(l).max.y - 1.5, Stroke::new(1.5, color));
            }
        }

        // Caret
        let caret_x = if (first..last).contains(&caret_line) {
            shown[caret_line - first].x(doc.cursor - doc.rope.line_to_char(caret_line))
        } else {
            text_x + (doc.cursor - doc.rope.line_to_char(caret_line)) as f32 * cw
        };
        let caret = Rect::from_min_size(pos2(caret_x, row_rect(caret_line).min.y + 1.0), vec2(2.0, row - 2.0));
        if out.focused {
            painter.rect_filled(caret, 0.0, theme.cursor);
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Normal, rect: clip, cursor_rect: caret, should_interrupt_composition: false });
            });
        }
        out.caret = Some(caret);

        let painter = ui.painter_at(clip);
        let dot = |l: usize| pos2(clip.min.x + cw * 0.9, row_rect(l).center().y);
        let size = (cw * 0.55).max(4.0);
        if let Some(l) = near.filter(|l| *l < lines && !doc.gutter.points.iter().any(|p| p.0 == *l)) {
            painter.circle_filled(dot(l), size, theme.red().gamma_multiply(0.35));
        }
        for (l, known) in doc.gutter.points.iter().filter(|p| (first..last).contains(&p.0)) {
            if *known { painter.circle_filled(dot(*l), size, theme.red()) } else { painter.circle_stroke(dot(*l), size - 0.75, Stroke::new(1.5, theme.red())) };
        }
        if let Some((l, top)) = doc.gutter.at.filter(|a| (first..last).contains(&a.0)) {
            let (c, s) = (dot(l), size * 0.8);
            painter.add(egui::Shape::convex_polygon(vec![c + vec2(-s * 0.6, -s), c + vec2(s, 0.0), c + vec2(-s * 0.6, s)], if top { theme.yellow() } else { theme.green() }, Stroke::new(1.0, theme.bg)));
        }
        for l in (first..last).filter(|_| view_.numbers) {
            let worst = doc.diags.iter().filter(|d| d.start.0 == l).map(|d| d.severity).min();
            let color = match worst {
                Some(1) => theme.red(),
                Some(2) => theme.yellow(),
                _ if l == caret_line => theme.accent2,
                _ if theme.glass() => theme.muted(),
                _ => crate::theme::mix(theme.bg, theme.fg, 0.35),
            };
            painter.text(pos2(numbers.max.x - cw * 0.5, row_rect(l).center().y), Align2::RIGHT_CENTER, l + 1, font.clone(), color);
        }

        if std::mem::take(&mut doc.reveal) {
            let around = caret.expand2(vec2(cw * 4.0, row * 3.0));
            let r = Rect::from_min_max(pos2(around.min.x - gutter, around.min.y), around.max);
            ui.scroll_to_rect_animation(r, None, ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::Lang;
    use eframe::egui::{Context, Modifiers, PointerButton, RawInput};

    struct Rig {
        ctx: Context,
        doc: Doc,
        time: f64,
    }

    impl Rig {
        fn new(text: &str) -> Self {
            let mut r = Self { ctx: Context::default(), doc: Doc::scratch(1, "t", text, Lang::Cpp), time: 0.0 };
            r.frame(vec![], true);
            r.frame(vec![], false);
            r
        }
        fn frame(&mut self, mut events: Vec<Event>, focus: bool) -> Out {
            self.time += 1.0;
            let modifiers = events.iter().find_map(|e| if let Event::Key { modifiers, .. } = e { Some(*modifiers) } else { None }).unwrap_or_default();
            events.insert(0, Event::ModifiersChanged(modifiers));
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))), time: Some(self.time), events, ..Default::default() };
            let (doc, mut out) = (&mut self.doc, Out::default());
            let mut full = self.ctx.run_ui(input, |ui| out = show(ui, doc, &Theme::default(), &FontId::monospace(14.0), &[], focus, View { tab: 4, numbers: true, current_line: true, guides: true }));
            full.textures_delta.clear();
            out
        }
        fn key(&mut self, key: Key, modifiers: Modifiers) {
            self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }], false);
        }
        fn text(&mut self, s: &str) {
            for c in s.chars() {
                self.frame(vec![Event::Text(c.into())], false);
            }
        }
        fn mouse(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }], false);
        }
    }

    #[test]
    fn keyboard_and_mouse_edit_the_text() {
        let mut r = Rig::new("\tint a;\nsecond line\n");
        r.key(Key::End, Modifiers::NONE);
        r.key(Key::Enter, Modifiers::NONE);
        r.text("f(1);");
        assert_eq!(r.doc.rope.to_string(), "\tint a;\n\tf(1);\nsecond line\n");
        r.key(Key::ArrowDown, Modifiers::NONE);
        r.key(Key::ArrowLeft, Modifiers { ctrl: true, command: true, shift: true, ..Default::default() });
        assert_eq!(r.doc.selected_text(), "second");
        r.frame(vec![Event::Paste("a\r\nb".into())], false);
        assert_eq!(r.doc.line_text(2), "a");
        for _ in 0..40 {
            r.key(Key::Z, Modifiers::COMMAND);
        }
        assert_eq!(r.doc.rope.to_string(), "\tint a;\nsecond line\n");

        // Click exactly on the drawn position of a character, after a tab.
        r.doc.set_cursor(5, false);
        let target = r.frame(vec![], false).caret.unwrap().center();
        r.doc.set_cursor(0, false);
        r.frame(vec![], false);
        r.mouse(target, true);
        r.mouse(target, false);
        assert_eq!((r.doc.cursor, r.doc.anchor), (5, 5));
    }

    #[test]
    fn a_click_beside_the_code_is_for_breakpoints() {
        let mut r = Rig::new("a\nb\nc\n");
        r.doc.set_cursor(3, false);
        let y = r.frame(vec![], false).caret.unwrap().center().y;
        let press = |r: &mut Rig, x: f32| {
            let pos = pos2(x, y);
            let out = r.frame(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], false);
            r.mouse(pos2(x + 60.0, y), false);
            out.point
        };
        r.doc.set_cursor(0, false);
        assert_eq!(press(&mut r, 12.0), None);
        r.doc.gutter.on = true;
        r.doc.set_cursor(0, false);
        assert_eq!((press(&mut r, 12.0), r.doc.cursor, r.doc.selection().is_empty()), (Some(1), 0, true));
        assert_eq!(press(&mut r, 200.0), None);
        assert_eq!(r.doc.line_of(r.doc.cursor), 1);
    }

    #[test]
    fn changed_lines_of_a_diff_are_tinted() {
        let ctx = Context::default();
        let mut doc = Doc::scratch(1, "t", "--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n fn a() {}\n-let b;\n+let c;\n", Lang::Diff);
        let theme = Theme::default();
        let mut shapes = vec![];
        for _ in 0..2 {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))), ..Default::default() };
            let mut full = ctx.run_ui(input, |ui| {
                show(ui, &mut doc, &theme, &FontId::monospace(14.0), &[], false, View { tab: 4, numbers: true, current_line: true, guides: true });
            });
            full.textures_delta.clear();
            shapes = full.shapes;
        }
        let rows = |t: Tok| -> Vec<Rect> { shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { (Some(r.fill) == theme.changed(t)).then_some(r.rect) } else { None }).collect() };
        let (red, green) = (rows(Tok::Removed), rows(Tok::Added));
        assert_eq!((red.len(), green.len()), (1, 1));
        assert!(red[0].width() > 700.0 && red[0].max.y == green[0].min.y);
    }

    #[test]
    fn a_large_file_stays_fast() {
        let text = "\tUPROPERTY(EditAnywhere) float Speed = 600.f; // units\n".repeat(50_000);
        let mut r = Rig::new(&text);
        let end = r.doc.rope.len_chars();
        r.doc.set_cursor(end, false);
        r.frame(vec![], false);
        r.frame(vec![], false);
        let mut times = vec![];
        for c in "abcdefghij".chars() {
            let start = std::time::Instant::now();
            r.text(&c.to_string());
            times.push(start.elapsed().as_millis());
        }
        times.sort();
        println!("ms per key in a 50,000 line file: {times:?}");
        assert!(times[5] < 30, "{times:?}");
    }
}
