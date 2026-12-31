//! What the function that is being called takes, shown above the cursor.

use crate::{
    app::App,
    json::Json,
    lsp::Want,
    theme::Theme,
};
use eframe::egui::{self, Align2, FontId, Key, Modifiers, text::LayoutJob, text::TextFormat, vec2};
use std::{ops::Range, time::Duration};

pub struct Hint {
    doc: u64,
    /// The cursor and the version it was last asked for.
    asked: (usize, i32),
    calls: Vec<Call>,
    /// Which of them fits best so far.
    active: usize,
}

/// One way to call it.
#[derive(Debug, PartialEq)]
struct Call {
    label: String,
    /// Where the parameter that is being written is in it, in bytes.
    now: Range<usize>,
    about: String,
}

/// At most this many ways are shown at once.
const MOST: usize = 6;

/// The byte in a text that is `n` UTF-16 units from its start.
fn byte(s: &str, n: usize) -> usize {
    let mut units = 0;
    s.char_indices().find(|(_, c)| (units >= n, units += c.len_utf16()).0).map_or(s.len(), |(i, _)| i)
}

fn read(j: &Json) -> (Vec<Call>, usize) {
    let part = j.get("activeParameter").num();
    let calls = j.get("signatures").arr().iter().map(|s| {
        let label = s.get("label").str().unwrap_or("").to_owned();
        let all = s.get("parameters").arr();
        let n = s.get("activeParameter").num().or(part).unwrap_or(0);
        // Parameters are named by their text or by where they are.
        let mut from = label.find('(').map_or(0, |i| i + 1);
        let mut now = 0..0;
        for p in all.iter().take(n + 1) {
            now = match p.get("label") {
                Json::Str(t) => label[from..].find(t.as_str()).map_or(0..0, |i| from + i..from + i + t.len()),
                at => {
                    let end = |i: usize| at.arr().get(i).and_then(Json::num).map_or(0, |n| byte(&label, n));
                    end(0)..end(1)
                }
            };
            from = now.end.max(from);
        }
        let about = s.get("documentation");
        let about = about.str().or(about.get("value").str()).unwrap_or("").trim();
        Call { now: if n < all.len() { now } else { 0..0 }, about: about.lines().take(3).collect::<Vec<_>>().join("\n"), label }
    });
    let calls: Vec<_> = calls.filter(|c| !c.label.is_empty()).collect();
    let active = j.get("activeSignature").num().unwrap_or(0).min(calls.len().saturating_sub(1));
    (calls, active)
}

impl App {
    /// Asks what the call around the cursor takes.
    pub fn ask_hint(&mut self) {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let (doc, at) = (d.id, d.cursor);
        self.ask(Want::Hint { doc, at }, at, "");
    }

    pub fn got_hint(&mut self, doc: u64, at: usize, j: &Json) {
        let (calls, active) = read(j);
        let version = self.doc().filter(|d| d.id == doc).map(|d| d.version);
        self.intel.hint = version.filter(|_| !calls.is_empty()).map(|version| Hint { doc, asked: (at, version), calls, active });
    }

    /// Takes Escape before the editor sees it.
    pub fn hint_keys(&mut self, ctx: &egui::Context) {
        if self.intel.hint.is_some() && self.intel.popup.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.intel.hint = None;
            self.focus_editor = true;
        }
    }

    pub fn hint_ui(&mut self, ctx: &egui::Context, t: &Theme, caret: Option<egui::Rect>) {
        let Some(h) = &mut self.intel.hint else { return };
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active && d.id == h.doc) else {
            self.intel.hint = None;
            return;
        };
        // It goes along with the cursor, and away when that leaves the call.
        if h.asked != (d.cursor, d.version) {
            const PAUSE: Duration = Duration::from_millis(80);
            if self.last_edit.elapsed() < PAUSE {
                ctx.request_repaint_after(PAUSE);
            } else {
                h.asked = (d.cursor, d.version);
                self.ask_hint();
            }
        }
        let (Some(h), Some(caret)) = (&self.intel.hint, caret) else { return };
        let font = FontId::monospace((self.cfg.font_size - 1.0).max(9.0));
        let area = egui::Area::new(egui::Id::unique("hint")).order(egui::Order::Foreground).pivot(Align2::LEFT_BOTTOM).fixed_pos(caret.left_top() - vec2(8.0, 4.0));
        area.constrain(true).interactable(false).show(ctx, |ui| {
            t.little_frame(8).show(ui, |ui| {
                ui.set_max_width(760.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                let first = h.active.saturating_sub(MOST - 1);
                for (n, c) in h.calls.iter().enumerate().skip(first).take(MOST) {
                    let on = n == h.active;
                    let mut job = LayoutJob::default();
                    job.wrap.max_width = 740.0;
                    let plain = TextFormat::simple(font.clone(), if on { t.fg } else { t.muted() });
                    let now = TextFormat { background: if on { t.picked() } else { egui::Color32::TRANSPARENT }, ..TextFormat::simple(font.clone(), if on { t.accent } else { t.muted() }) };
                    for (r, f) in [(0..c.now.start, &plain), (c.now.clone(), &now), (c.now.end..c.label.len(), &plain)] {
                        job.append(&c.label[r], 0.0, f.clone());
                    }
                    ui.label(job);
                    if on && !c.about.is_empty() {
                        ui.label(egui::RichText::new(&c.about).color(t.muted()));
                    }
                }
                if h.calls.len() > MOST {
                    ui.label(egui::RichText::new(format!("{} more", h.calls.len() - MOST)).color(t.faint()));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parameter_that_is_written_is_marked() {
        let now = |j: &str| {
            let (calls, active) = read(&Json::parse(j).unwrap());
            calls.get(active).map(|c| c.label[c.now.clone()].to_owned())
        };
        // By text, also if an earlier one contains it.
        let text = |n: usize| format!(r#"{{"activeParameter":{n},"activeSignature":1,"signatures":[{{"label":"F()"}},{{"label":"F(int ab, int a) -> int","parameters":[{{"label":"int ab"}},{{"label":"int a"}}]}}]}}"#);
        assert_eq!(now(&text(0)).as_deref(), Some("int ab"));
        assert_eq!(read(&Json::parse(&text(1)).unwrap()).0[1].now, 10..15);
        // More than it takes: none.
        assert_eq!(now(&text(2)).as_deref(), Some(""));
        // By place, in UTF-16 units.
        assert_eq!(now(r#"{"signatures":[{"label":"é𝄞(int a, B b)","activeParameter":1,"parameters":[{"label":[4,9]},{"label":[11,14]}]}]}"#).as_deref(), Some("B b"));
        assert_eq!(now("null"), None);
    }
}
