//! The code editing widget. Only visible lines are laid out, so file size
//! barely matters.

use crate::{
    doc::Doc,
    fold::Kind,
    syntax::{Palette, Tok},
    theme::{BLINK, CARET, Theme},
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
    pub palette: Palette,
}

/// What stands left of the line numbers.
#[derive(Clone, Default)]
pub struct Gutter {
    /// Whether this file can have breakpoints.
    pub on: bool,
    /// Their lines, whether the program knows them, and their conditions.
    pub points: Vec<(usize, bool, String)>,
    /// Where the program stands, and whether that is the innermost function.
    pub at: Option<(usize, bool)>,
}

#[derive(Default)]
pub struct Out {
    /// A click beside this line.
    pub point: Option<usize>,
    /// The same with the right button.
    pub condition: Option<usize>,
    pub focused: bool,
    pub clicked: bool,
    /// Ctrl+click position.
    pub follow: Option<usize>,
    pub hover: Option<(usize, Pos2)>,
    /// A click on what stands above a line: where the name it is about begins.
    pub note: Option<usize>,
    /// A click on something in the text that selected nothing.
    pub named: Option<usize>,
    pub typed: Option<char>,
    pub caret: Option<Rect>,
    /// A click with the right button, for the menu.
    pub menu: bool,
    pub response: Option<egui::Response>,
}

struct Line {
    /// Which line of the text it is.
    n: usize,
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

/// The height of a line of code.
pub fn row_height(ctx: &egui::Context, font: &FontId) -> f32 {
    (ctx.fonts_mut(|f| f.row_height(font)) * 1.3).round()
}

fn layout(ui: &Ui, doc: &mut Doc, line: usize, pos: Pos2, font: &FontId, theme: &Theme, view: View) -> Line {
    let tab = view.tab;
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
    let gray: Vec<Range<usize>> = (doc.diags.iter().filter(|d| d.faded && (d.start.0..=d.end.0).contains(&line)))
        .map(|d| {
            let start = doc.rope.line_to_char(line);
            let from = if d.start.0 == line { doc.from_lsp(d.start) - start } else { 0 };
            from..if d.end.0 == line { doc.from_lsp(d.end) - start } else { usize::MAX }
        })
        .collect();
    let names = doc.names_in(line, &text);
    for (range, guess) in spans {
        let mut shown = String::new();
        // A server knows better what a name is, but calls a struct a class.
        let real = |i: usize| match names.iter().find(|n| guess.is_name() && n.0.contains(&i)) {
            Some((_, Tok::Type)) if guess == Tok::Value => guess,
            Some((_, tok)) => *tok,
            None => guess,
        };
        let color = |(tok, faded): (Tok, bool)| if faded { theme.muted().gamma_multiply(0.7) } else { view.palette.color(theme, tok) };
        let mut last = (guess, false);
        for c in text[range].chars() {
            let now = (real(cols.len()), gray.iter().any(|g| g.contains(&cols.len())));
            if now != last {
                job.append(&std::mem::take(&mut shown), 0.0, TextFormat::simple(font.clone(), color(last)));
                last = now;
            }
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
        job.append(&shown, 0.0, TextFormat::simple(font.clone(), color(last)));
    }
    cols.push(col);
    Line { n: line, galley: ui.painter().layout_job(job), cols, pos, begins }
}

fn keys(ui: &Ui, doc: &mut Doc, page: usize, out: &mut Out) {
    let (events, held) = ui.input(|i| (i.events.clone(), i.modifiers));
    for e in events {
        match e {
            // Alt with a letter is a keybind, or nothing. AltGr comes with Ctrl.
            Event::Text(_) if held.alt && !held.ctrl && !cfg!(target_os = "macos") => {}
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
    // Over what is collapsed.
    let rows = doc.rows();
    let up_down = |doc: &mut Doc, by: isize| {
        let (row, last) = (rows.row(line) as isize + by, rows.count(doc.rope.len_lines()) as isize - 1);
        vertical(doc, if row < 0 { -1 } else if row > last { isize::MAX } else { rows.line(row as usize) as isize });
    };
    let step = |doc: &mut Doc, to: usize, forward: bool| {
        let to = doc.seen(to, forward);
        doc.set_cursor(to, shift);
    };
    match key {
        Key::ArrowLeft if !shift && !ctrl && !sel.is_empty() => doc.set_cursor(sel.start, false),
        Key::ArrowRight if !shift && !ctrl && !sel.is_empty() => doc.set_cursor(sel.end, false),
        Key::ArrowLeft => step(doc, if ctrl { doc.word_step(doc.cursor, false) } else { doc.cursor.saturating_sub(1) }, false),
        Key::ArrowRight => step(doc, if ctrl { doc.word_step(doc.cursor, true) } else { doc.cursor + 1 }, true),
        Key::ArrowUp => up_down(doc, -1),
        Key::ArrowDown => up_down(doc, 1),
        Key::PageUp => up_down(doc, -(page as isize)),
        Key::PageDown => up_down(doc, page as isize),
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

/// How wide the marks of problems on the scroll bar are.
const MARK: f32 = 10.0;

pub fn show(ui: &mut Ui, doc: &mut Doc, theme: &Theme, font: &FontId, marks: &[Range<usize>], focus: bool, view_: View) -> Out {
    let mut out = Out::default();
    let (glyph_h, cw) = ui.ctx().fonts_mut(|f| (f.row_height(font), f.glyph_width(font, 'm')));
    let row = row_height(ui.ctx(), font);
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
    // What the cursor was sent to can be seen.
    if doc.reveal {
        doc.open_at(doc.line_of(doc.cursor));
    }
    let (rows, lines) = (doc.rows().with(doc.notes.iter().map(|n| n.line)), doc.rope.len_lines());
    let count = rows.count(lines);
    let numbers_w = if !view_.numbers { cw * if doc.gutter.on { 3.0 } else { 1.5 } } else { (lines.to_string().len().max(3) as f32 + 3.0) * cw };

    // The arrows of what can be collapsed are right of the numbers.
    let gutter = numbers_w + if doc.foldable { cw * 1.6 } else { 0.0 };

    // Room at both ends of the bars, if they have some beside them.
    let s = ui.spacing().scroll;
    let edge = ui.available_rect_before_wrap().max.x - s.bar_outer_margin;
    let mut bars = ui.available_rect_before_wrap();
    bars.max -= vec2(s.floating_allocated_width, s.floating_allocated_width);
    // The one below starts where the text does, if that leaves room for its handle.
    bars.min.x = (bars.min.x + gutter).min(bars.max.x - s.handle_min_length).max(bars.min.x + s.bar_outer_margin);
    let mut area = ScrollArea::both().id_salt(("scroll", doc.id)).auto_shrink(false).scroll_bar_rect(bars);
    if std::mem::take(&mut doc.to_top) {
        area = area.vertical_scroll_offset(rows.row(doc.top) as f32 * row);
    }
    let scrolled = area.show_viewport(ui, |ui, view| {
        // Rounded, or it would be the line before now and then.
        doc.top = rows.line(((view.min.y / row).round().max(0.0) as usize).min(count - 1));
        let size = vec2((gutter + ((doc.widest + if view_.tab > 4 { 40 } else { 0 }).min(MAX_LINE) + 8) as f32 * cw).max(view.width()), (count as f32 * row + view.height() * 0.5).max(view.height()));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let clip = ui.clip_rect();
        let resp = ui.interact(clip.intersect(rect), id, Sense::click_and_drag());
        let text_x = rect.min.x + gutter;
        let first_row = ((view.min.y / row) as usize).min(count - 1);
        let last_row = (first_row + (view.height() / row) as usize + 2).min(count);
        // What is above a line comes with it.
        let last_row = last_row + rows.is_above(last_row - 1) as usize;
        let shown: Vec<Line> = (first_row..last_row)
            .filter(|r| !rows.is_above(*r))
            .map(|r| {
                let y = rect.min.y + r as f32 * row + (row - glyph_h) / 2.0;
                layout(ui, doc, rows.line(r), pos2(text_x, y), font, theme, view_)
            })
            .collect();
        let (first, last) = (shown[0].n, shown[shown.len() - 1].n + 1);
        let row_at = |p: Pos2| ((p.y - rect.min.y) / row).max(0.0) as usize;
        let line_at = |p: Pos2| Some(row_at(p)).filter(|r| *r < count).map(|r| rows.line(r));
        let seen = |l: usize| shown.binary_search_by_key(&l, |s| s.n).ok().map(|i| &shown[i]);
        let hit = |doc: &Doc, p: Pos2| {
            let l = rows.line(row_at(p).clamp(first_row, last_row - 1));
            let line = &shown[shown.partition_point(|s| s.n < l).min(shown.len() - 1)];
            doc.at(line.n, line.col(p.x))
        };
        // What stands for hidden lines, behind the line that is left.
        let mut chips = vec![];
        for f in doc.folds.iter().filter(|f| f.closed) {
            let Some(line) = seen(f.from) else { continue };
            let text = match f.kind {
                Kind::Region => "…",
                _ if doc.line_text(f.from).trim_end().ends_with('{') => "… }",
                _ => "{ … }",
            };
            let g = ui.painter().layout_no_wrap(text.into(), font.clone(), theme.muted());
            let r = Rect::from_min_size(pos2(line.x(usize::MAX) + cw * 0.7, line.pos.y), g.size()).expand2(vec2(cw * 0.4, 1.0));
            chips.push((r, g, f.from));
        }
        let mut above = vec![];
        for n in &doc.notes {
            let Some(line) = seen(n.line) else { continue };
            let lead = doc.line_text(n.line).chars().take_while(|c| c.is_whitespace()).count();
            let g = ui.painter().layout_no_wrap(n.text.clone(), FontId::new(font.size * 0.85, font.family.clone()), theme.muted());
            above.push((Rect::from_min_size(pos2(line.x(lead), line.pos.y - row + glyph_h - g.size().y), g.size()), g, n.at));
        }
        let note_at = |p: Pos2| above.iter().find(|a| a.0.expand2(vec2(cw * 0.5, 2.0)).contains(p) && p.x > clip.min.x + gutter).map(|a| a.2);
        let arrows = clip.min.x + numbers_w - cw * 0.8..clip.min.x + gutter - cw * 0.3;
        // The line whose arrow or sign is there.
        let fold_at = |doc: &Doc, p: Pos2| {
            let arrow = || line_at(p).filter(|l| arrows.contains(&p.x) && doc.folds.iter().any(|f| f.from == *l));
            chips.iter().find(|c| c.0.contains(p) && p.x > clip.min.x + gutter).map(|c| c.2).or_else(arrow)
        };

        // Mouse
        let ctrl = ui.input(|i| i.modifiers.command);
        let left_edge = if doc.gutter.on { clip.min.x + numbers_w - cw } else { f32::MIN };
        // Until the button is up again, a click on an arrow selects nothing.
        let folding = id.with("folding");
        if ui.input(|i| i.pointer.primary_pressed()) {
            let p = ui.input(|i| i.pointer.interact_pos()).filter(|p| clip.contains(*p) && resp.contains_pointer());
            out.note = p.and_then(note_at);
            let on = p.and_then(|p| fold_at(doc, p)).filter(|_| out.note.is_none());
            ui.data_mut(|d| d.insert_temp(folding, on.is_some() || out.note.is_some()));
            if let Some(l) = on {
                let closed = doc.folds.iter().any(|f| f.from == l && f.closed);
                doc.fold(!closed, |f| f.from == l);
                doc.reveal = false;
                ui.memory_mut(|m| m.request_focus(id));
                ui.ctx().request_repaint();
            }
        }
        let folding = ui.data(|d| d.get_temp(folding).unwrap_or(false));
        let beside = |p: Pos2| p.x < left_edge;
        let from_beside = ui.input(|i| i.pointer.press_origin()).is_some_and(beside);
        if resp.secondary_clicked() && resp.interact_pointer_pos().is_some_and(beside) {
            out.condition = resp.interact_pointer_pos().and_then(line_at);
        } else if resp.secondary_clicked() {
            out.menu = true;
            // What is chosen stays chosen if the click is on it.
            if let Some(at) = resp.interact_pointer_pos().map(|p| hit(doc, p)).filter(|at| !doc.selection().contains(at)) {
                doc.set_cursor(at, false);
                doc.reveal = false;
            }
        } else if let Some(p) = resp.interact_pointer_pos().filter(|_| !folding) {
            let at = hit(doc, p);
            if from_beside || beside(p) && !resp.dragged() {
                if ui.input(|i| i.pointer.primary_pressed()) {
                    out.point = line_at(p);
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
            } else if resp.dragged_by(egui::PointerButton::Primary) {
                doc.set_cursor(at, true);
            }
        }
        if resp.clicked() && !ctrl && !folding && !from_beside && doc.selection().is_empty() {
            let on = resp.interact_pointer_pos().filter(|p| line_at(*p).and_then(seen).is_some_and(|l| p.x < l.x(usize::MAX)));
            out.named = on.map(|p| hit(doc, p));
        }
        let near = resp.hover_pos().filter(|p| beside(*p)).and_then(line_at);
        let over = resp.hover_pos().and_then(|p| fold_at(doc, p));
        let over_note = resp.hover_pos().and_then(note_at);
        if let Some(p) = resp.hover_pos() {
            ui.ctx().set_cursor_icon(if ctrl || near.is_some() || over.is_some() || over_note.is_some() { CursorIcon::PointingHand } else { CursorIcon::Text });
            if !rows.is_above(row_at(p)) && p.x > clip.min.x + gutter && line_at(p).and_then(seen).is_some_and(|l| p.x < l.x(usize::MAX)) {
                out.hover = Some((hit(doc, p), p));
            }
        }

        // Painting, back to front
        let painter = ui.painter_at(clip);
        let caret_line = doc.line_of(doc.cursor);
        let row_rect = |l: usize| Rect::from_min_size(pos2(clip.min.x, rect.min.y + rows.row(l) as f32 * row), vec2(clip.width(), row));
        if out.focused && view_.current_line {
            painter.rect_filled(row_rect(caret_line), theme.row_radius(), theme.hover());
        }
        // See-through, so that the current line stays visible below.
        for line in &shown {
            if let Some(color) = line.begins.and_then(|t| theme.changed(t)) {
                painter.rect_filled(row_rect(line.n), 0.0, color);
            }
        }
        if let Some((l, top)) = doc.gutter.at {
            painter.rect_filled(row_rect(l), theme.row_radius(), if top { theme.yellow() } else { theme.green() }.gamma_multiply(0.22));
        }
        // Line numbers stay put while scrolling sideways, so text ends there.
        let numbers = Rect::from_min_size(clip.min, vec2(gutter - cw, clip.height()));
        let painter = painter.with_clip_rect(clip.with_min_x(numbers.max.x));
        let band = |r: &Range<usize>, color: Color32| {
            for line in &shown {
                let l = line.n;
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
            for line in &shown {
                let text = doc.line_text(line.n);
                let lead = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                // Empty lines go on as the ones around them would.
                let columns = if lead == text.chars().count() { 0 } else { line.cols[lead] };
                for c in (view_.tab..columns).step_by(view_.tab) {
                    painter.vline(line.pos.x + c as f32 * cw, row_rect(line.n).y_range(), Stroke::new(1.0, color));
                }
            }
        }
        for line in &shown {
            painter.galley(line.pos, line.galley.clone(), theme.fg);
        }
        for (r, g, at) in &above {
            let color = if over_note == Some(*at) { theme.accent } else { theme.muted() };
            painter.galley_with_override_text_color(r.min, g.clone(), color);
        }
        for (r, g, from) in &chips {
            painter.rect_filled(*r, theme.small_radius(), if over == Some(*from) { theme.picked() } else { theme.hover() });
            painter.galley(r.center() - g.size() / 2.0, g.clone(), theme.muted());
        }
        // What is only not needed is gray, without a line.
        for d in doc.diags.iter().filter(|d| !d.faded || d.severity <= 2) {
            let color = match d.severity {
                1 => theme.red(),
                2 => theme.yellow(),
                _ => theme.muted(),
            };
            for line in shown.iter().filter(|s| (d.start.0..=d.end.0).contains(&s.n)) {
                let l = line.n;
                let start = doc.rope.line_to_char(l);
                let a = if l == d.start.0 { doc.from_lsp(d.start) - start } else { 0 };
                let b = if l == d.end.0 { doc.from_lsp(d.end) - start } else { doc.line_end(l) - start };
                let (x0, x1) = (line.x(a), line.x(b).max(line.x(a) + cw));
                painter.hline(x0..=x1, row_rect(l).max.y - 1.5, Stroke::new(1.5, color));
            }
        }

        // Caret
        let caret_x = if let Some(line) = seen(caret_line) {
            line.x(doc.cursor - doc.rope.line_to_char(caret_line))
        } else {
            text_x + (doc.cursor - doc.rope.line_to_char(caret_line)) as f32 * cw
        };
        let caret = Rect::from_min_size(pos2(caret_x, row_rect(caret_line).min.y + 1.0), vec2(CARET, row - 2.0));
        if out.focused {
            // It stays on while it moves, and blinks from then on.
            let (now, key, here) = (ui.input(|i| i.time), ui.scope_id().with("caret"), (doc.id, doc.cursor, doc.version));
            let since = ui.data_mut(|d| {
                let (at, since) = d.get_temp_mut_or(key, (here, now));
                if *at != here {
                    (*at, *since) = (here, now);
                }
                *since
            });
            let (turn, blink) = ((now - since).max(0.0), BLINK as f64);
            if !theme.caret.blink || (turn / blink) as u64 % 2 == 0 {
                painter.rect_filled(caret, 0.0, theme.caret());
            }
            if theme.caret.blink {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(blink - turn % blink));
            }
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Normal, rect: clip, cursor_rect: caret, should_interrupt_composition: false });
            });
        }
        out.caret = Some(caret);
        if let Some(p) = near.and_then(|l| doc.gutter.points.iter().find(|p| p.0 == l && !p.2.is_empty())) {
            resp.clone().on_hover_text_at_pointer(format!("Stops if {}", p.2));
        }
        out.response = Some(resp);

        let painter = ui.painter_at(clip);
        let dot = |l: usize| pos2(clip.min.x + cw * 0.9, row_rect(l).center().y);
        let size = (cw * 0.55).max(4.0);
        if let Some(l) = near.filter(|l| !doc.gutter.points.iter().any(|p| p.0 == *l)) {
            painter.circle_filled(dot(l), size, theme.red().gamma_multiply(0.35));
        }
        for (l, known, when) in doc.gutter.points.iter().filter(|p| seen(p.0).is_some()) {
            if *known { painter.circle_filled(dot(*l), size, theme.red()) } else { painter.circle_stroke(dot(*l), size - 0.75, Stroke::new(1.5, theme.red())) };
            // Two bars, for "only if".
            if !when.is_empty() {
                for y in [-0.3, 0.3] {
                    let at = dot(*l) + vec2(0.0, y * size);
                    painter.hline(at.x - size * 0.5..=at.x + size * 0.5, at.y, Stroke::new(1.2, if *known { theme.bg } else { theme.red() }));
                }
            }
        }
        if let Some((l, top)) = doc.gutter.at.filter(|a| seen(a.0).is_some()) {
            let (c, s) = (dot(l), size * 0.8);
            painter.add(egui::Shape::convex_polygon(vec![c + vec2(-s * 0.6, -s), c + vec2(s, 0.0), c + vec2(-s * 0.6, s)], if top { theme.yellow() } else { theme.green() }, Stroke::new(1.0, theme.bg)));
        }
        for f in doc.folds.iter().filter(|f| seen(f.from).is_some()) {
            let at = pos2((arrows.start + arrows.end) / 2.0, row_rect(f.from).center().y);
            let color = if over == Some(f.from) { theme.fg } else if f.closed { theme.accent } else { theme.muted().gamma_multiply(0.7) };
            crate::look::icon(&painter, at, 8.0, color, if f.closed { crate::look::RIGHT } else { crate::look::DOWN });
        }
        for l in shown.iter().map(|s| s.n).filter(|_| view_.numbers) {
            let worst = doc.diags.iter().filter(|d| d.start.0 == l).map(|d| d.severity).min();
            let color = match worst {
                Some(1) => theme.red(),
                Some(2) => theme.yellow(),
                _ if l == caret_line => theme.accent2,
                _ if theme.glass() => theme.muted(),
                _ => crate::theme::mix(theme.bg, theme.fg, 0.35),
            };
            painter.text(pos2(clip.min.x + numbers_w - cw * 1.5, row_rect(l).center().y), Align2::RIGHT_CENTER, l + 1, font.clone(), color);
        }

        if std::mem::take(&mut doc.reveal) {
            let around = caret.expand2(vec2(cw * 4.0, row * 3.0));
            let r = Rect::from_min_max(pos2(around.min.x - gutter, around.min.y), around.max);
            ui.scroll_to_rect_animation(r, None, ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
    });
    // Where the errors and warnings of the whole file are, on the scroll bar.
    let place = |line: usize| bars.min.y + ((rows.row(line.min(lines - 1)) as f32 + 0.5) * row / scrolled.content_size.y).min(1.0) * bars.height();
    let mut spots: Vec<_> = doc.diags.iter().filter(|d| d.severity <= 2).map(|d| (d, place(d.start.0))).collect();
    // Errors last, on top of warnings.
    spots.sort_by_key(|(d, _)| std::cmp::Reverse(d.severity));
    let near = ui.input(|i| i.pointer.latest_pos()).filter(|p| (edge - MARK..=edge).contains(&p.x));
    let over = near.and_then(|p| spots.iter().rev().filter(|(_, y)| (y - p.y).abs() <= 4.0).min_by(|a, b| (a.1 - p.y).abs().total_cmp(&(b.1 - p.y).abs())));
    let mut go = None;
    if let Some((d, y)) = over {
        let mark = id.with(("mark", d.start));
        if ui.ctx().read_response(mark).is_none() {
            // Only the next picture knows that the mouse is on it.
            ui.ctx().request_repaint();
        }
        // Only clicks: what drags the bar still does.
        let r = ui.interact(Rect::from_x_y_ranges(edge - MARK..=edge, y - 4.0..=y + 4.0), mark, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            go = Some(doc.from_lsp(d.start));
        }
        // At once, unlike other tips.
        if r.hovered() {
            r.show_tooltip_ui(|ui| {
                let line = d.start.0.min(lines - 1);
                let code: String = doc.rope.line(line).chars().skip_while(|c| c.is_whitespace()).take_while(|c| !matches!(c, '\r' | '\n')).take(100).collect();
                ui.label(egui::RichText::new(format!("{}  {code}", line + 1)).color(theme.fg));
                ui.label(egui::RichText::new(&d.message).color(if d.severity == 1 { theme.red() } else { theme.yellow() }));
            });
        }
    }
    for (d, y) in &spots {
        let color = if d.severity == 1 { theme.red() } else { theme.yellow() };
        ui.painter().rect_filled(Rect::from_x_y_ranges(edge - MARK..=edge, y - 1.0..=y + 1.0), 0.0, color);
    }
    if let Some(at) = go {
        doc.set_cursor(at, false);
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx().request_repaint();
    }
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
            let mut full = self.ctx.run_ui(input, |ui| out = show(ui, doc, &Theme::default(), &FontId::monospace(14.0), &[], focus, View { tab: 4, numbers: true, current_line: true, guides: true, palette: Palette::Theme }));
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
    fn a_file_opens_where_it_was() {
        let text = "int a;\n".repeat(500);
        // The cursor may be out of sight.
        for place in [[0, 0, 0], [130, 4, 123], [3, 2, 377]] {
            let mut r = Rig::new(&text);
            r.doc.put(place);
            // Also when it is closed again before it was seen.
            assert_eq!(r.doc.place(), place);
            for _ in 0..3 {
                r.frame(vec![], false);
                assert_eq!(r.doc.place(), place);
            }
        }
        // The file got shorter.
        let mut r = Rig::new("a\nb");
        r.doc.put([90, 9, 80]);
        r.frame(vec![], false);
        assert_eq!(r.doc.place()[..2], [1, 1]);
    }

    #[test]
    fn code_can_be_collapsed() {
        let text = "void f() {\n\tone();\n\ttwo();\n}\nint a;\n#pragma region X\nint b;\n#pragma endregion\nint c;\n";
        let mut r = Rig::new(text);
        r.doc.foldable = true;
        let marks = ("#pragma region".to_owned(), "#pragma endregion".to_owned());
        r.doc.set_folds(crate::fold::find(&r.doc.rope, Lang::Cpp, Some(&marks)));
        let line = |r: &Rig| r.doc.line_of(r.doc.cursor);
        let closed = |r: &Rig| r.doc.folds.iter().map(|f| f.closed).collect::<Vec<_>>();
        // The cursor comes out in front of what is hidden, and goes past it.
        r.doc.set_cursor(r.doc.at(2, 3), false);
        r.doc.collapse();
        assert_eq!((closed(&r), r.doc.cursor), (vec![true, false], 10));
        r.key(Key::ArrowRight, Modifiers::NONE);
        assert_eq!((line(&r), closed(&r)[0]), (4, true));
        r.key(Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(r.doc.cursor, 10);
        r.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(line(&r), 4);
        r.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!((line(&r), closed(&r)[0]), (0, true));
        r.doc.collapse_all(Kind::Region);
        r.doc.set_cursor(r.doc.at(4, 0), false);
        r.key(Key::PageDown, Modifiers::NONE);
        assert_eq!((line(&r), closed(&r)), (9, vec![true, true]));
        // Clicks count the rows that are left: the third one is the region.
        let y = |r: &mut Rig, l: usize| {
            r.doc.set_cursor(r.doc.at(l, 0), false);
            r.frame(vec![], false);
            r.frame(vec![], false).caret.unwrap().center().y
        };
        let (top, third) = (y(&mut r, 0), y(&mut r, 5));
        assert!((third - top - 2.0 * row_height(&r.ctx, &FontId::monospace(14.0))).abs() < 0.1);
        // Its arrow opens it and leaves the cursor alone, also when the mouse moves.
        r.doc.set_cursor(0, false);
        let x = r.frame(vec![], false).caret.unwrap().min.x - 14.0;
        r.mouse(pos2(x, third), true);
        r.frame(vec![Event::PointerMoved(pos2(x + 80.0, third + 30.0))], false);
        r.mouse(pos2(x + 80.0, third + 30.0), false);
        assert_eq!((closed(&r), r.doc.cursor, r.doc.selection().is_empty()), (vec![true, false], 0, true));
        // Going to something in it opens it, and so does writing there.
        r.doc.set_cursor(r.doc.at(2, 1), false);
        r.frame(vec![], false);
        assert_eq!((closed(&r)[0], line(&r)), (false, 2));
        r.doc.fold(true, |_| true);
        r.key(Key::End, Modifiers::NONE);
        r.key(Key::Delete, Modifiers::NONE);
        assert_eq!(r.doc.line_text(0), "void f() {\tone();");
        assert_eq!(r.doc.folds[0].to, 2);
    }

    #[test]
    fn what_stands_above_a_line_can_be_clicked() {
        let mut r = Rig::new("one\n  two\nthree");
        r.doc.notes = vec![crate::blueprints::Note { line: 1, text: "2 Blueprints".into(), at: 6 }];
        r.frame(vec![], true);
        let h = r.frame(vec![], true).caret.unwrap().height() + 2.0;
        // Down goes over it.
        r.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(r.doc.line_of(r.doc.cursor), 1);
        r.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(r.doc.line_of(r.doc.cursor), 0);
        let x = r.frame(vec![], true).caret.unwrap().min.x + 30.0;
        let mut press = |row: f32| {
            let at = pos2(x, h * (row + 0.5));
            let out = r.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], false);
            r.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], false);
            (out.note, r.doc.line_of(r.doc.cursor))
        };
        assert_eq!(press(1.0), (Some(6), 0));
        assert_eq!(press(2.0), (None, 1));
        assert_eq!(press(3.0), (None, 2));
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
                show(ui, &mut doc, &theme, &FontId::monospace(14.0), &[], false, View { tab: 4, numbers: true, current_line: true, guides: true, palette: Palette::Theme });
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

    #[test]
    fn a_mark_on_the_scroll_bar_leads_to_its_problem() {
        let mut r = Rig::new(&"line\n".repeat(200));
        let diag = |line, severity| crate::doc::Diag { start: (line, 2), end: (line, 4), severity, message: "wrong".into(), faded: false, unused: false, raw: crate::json::Json::Null };
        r.doc.diags = vec![diag(150, 1), diag(50, 2), diag(100, 3)];
        r.frame(vec![], false);
        let mut found = vec![];
        for y in (2..398).step_by(4) {
            let p = pos2(796.0, y as f32);
            r.frame(vec![Event::PointerMoved(p)], false);
            r.doc.set_cursor(0, false);
            r.mouse(p, true);
            // Longer than this isn't a click.
            r.time -= 0.9;
            r.mouse(p, false);
            let at = r.doc.cursor;
            if at > 0 && found.last() != Some(&at) {
                found.push(at);
            }
        }
        // A hint has none.
        assert_eq!(found, [50 * 5 + 2, 150 * 5 + 2]);
        // What is wrong is told at once.
        let tip = |r: &Rig| r.ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.order == eframe::egui::Order::Tooltip));
        r.frame(vec![Event::PointerMoved(pos2(300.0, 200.0))], false);
        r.frame(vec![], false);
        assert!(!tip(&r));
        let y = (2..398).map(|y| y as f32).find(|y| {
            r.frame(vec![Event::PointerMoved(pos2(796.0, *y))], false);
            r.time -= 0.98;
            r.frame(vec![], false);
            tip(&r)
        });
        assert!(y.is_some());
    }
}
