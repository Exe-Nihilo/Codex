//! Side and bottom panels: changes, databases, output and the terminal.

use crate::{
    app::{App, Ask, Bottom, Cmd, Msg, flat},
    look::{self, Icon},
    run::Config,
    db::{self, Connection, Table},
    project::Task,
    runner::{self, Event, Job},
    syntax::Lang,
    sys::Pty,
    theme::{self, Theme},
    vcs::{self, Change, Status, Vcs},
    vt::{Color, Screen},
};
use eframe::egui::{self, Align2, Color32, EventFilter, FontId, Key, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, pos2, text::LayoutJob, text::TextFormat, vec2};
use std::{
    collections::HashSet,
    io::{Read, Write},
    sync::mpsc::{Sender, channel},
    time::Instant,
};

#[derive(Default)]
pub struct Changes {
    pub vcs: Option<Vcs>,
    pub status: Status,
    pub skipped: HashSet<String>,
    pub message: String,
    pub busy: Option<&'static str>,
}

pub struct Data {
    pub connections: Vec<Connection>,
    pub active: usize,
    /// schema, table, columns
    pub schema: Vec<(String, String, Vec<(String, String)>)>,
    pub open: HashSet<usize>,
    pub filter: String,
    pub results: Result<Vec<Table>, String>,
    /// The database those results are from.
    pub from: String,
    /// A query runs.
    pub busy: bool,
    pub run: u64,
    /// The list of tables is on its way.
    pub loading: bool,
    pub schema_run: u64,
}

pub struct Term {
    pub id: u64,
    pty: Pty,
    input: Sender<Vec<u8>>,
    pub screen: Screen,
    scroll: usize,
    /// What the wheel moved that isn't a whole line yet.
    part: f32,
}

impl Default for Data {
    fn default() -> Self {
        Self { connections: vec![], active: 0, schema: vec![], open: HashSet::new(), filter: String::new(), results: Ok(vec![]), from: String::new(), busy: false, run: 0, loading: false, schema_run: 0 }
    }
}

impl App {
    // ---- source control ----

    pub fn refresh_changes(&self) {
        if let (Some(v), Some(root)) = (self.changes.vcs, self.root.clone()) {
            let s = self.session;
            self.background(move || Msg::Status(s, v, v.status(&root)));
        }
    }

    /// Looks again which source control this project uses.
    pub fn find_source(&mut self) {
        let Some(root) = &self.root else { return };
        let vcs = Vcs::detect(root);
        if vcs != self.changes.vcs {
            self.changes = Changes { vcs, message: std::mem::take(&mut self.changes.message), ..Changes::default() };
        }
        self.refresh_changes();
    }

    /// The choice of source control for this project. True when one was made.
    pub fn sources(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        let Some(root) = self.root.clone() else { return false };
        let mut pick = None;
        crate::look::head(ui, t, "Source control of this project");
        for (p, s) in vcs::sources() {
            let here = s.holds(&root);
            let r = ui.add_enabled_ui(here, |ui| crate::look::line(ui, t, None, &p.name, if here { "" } else { "no repository here" }, self.changes.vcs == Some(s.kind)));
            if r.inner.clicked() {
                pick = Some(p.id.clone());
            }
        }
        if crate::look::line(ui, t, None, "None", "", self.changes.vcs.is_none()).clicked() {
            pick = Some(String::new());
        }
        let Some(id) = pick else { return false };
        if self.changes.busy.is_some() {
            self.say("Wait until source control is done");
        } else if let Err(e) = vcs::choose(&root, &id) {
            self.error(format!("Can't save the source control of this project: {e}"));
        } else {
            self.find_source();
        }
        true
    }

    fn source_button(&mut self, ui: &mut Ui, t: &Theme) {
        let name = self.changes.vcs.map_or("None", |v| v.name());
        let d = crate::look::drop(ui, t, None, name);
        egui::Popup::menu(&d).width(300.0).show(|ui| {
            if self.sources(ui, t) {
                ui.close();
            }
        });
    }

    fn vcs_job(&mut self, what: &'static str, f: impl FnOnce(Vcs, &std::path::Path) -> Result<String, String> + Send + 'static) {
        if let (Some(v), Some(root), None) = (self.changes.vcs, self.root.clone(), self.changes.busy) {
            self.changes.busy = Some(what);
            let s = self.session;
            self.background(move || Msg::Vcs(s, what, f(v, &root)));
        }
    }

    pub fn vcs_done(&mut self, what: &'static str, r: Result<String, String>) {
        self.changes.busy = None;
        match (what, r) {
            ("diff", Ok(t)) => self.show_text("Diff", &t, Lang::Diff),
            ("history", Ok(t)) => self.show_text("History", &t, Lang::Plain),
            (_, Ok(t)) => {
                if what == "commit" {
                    self.changes.message.clear();
                    self.changes.skipped.clear();
                }
                let last = t.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_owned();
                self.say(format!("{what} finished. {last}"));
                self.refresh_changes();
            }
            (_, Err(e)) => {
                self.error(format!("{what} failed: {}", e.lines().next().unwrap_or("")));
                if e.lines().count() > 1 {
                    self.show_text(&format!("{what} failed"), &e, Lang::Plain);
                }
                self.refresh_changes();
            }
        }
    }

    pub fn discard(&mut self, c: Change) {
        self.vcs_job("discard", move |v, r| v.discard(r, &c));
    }
    pub fn switch_branch(&mut self, b: String) {
        self.vcs_job("switch", move |v, r| v.switch(r, &b));
    }
    pub fn pick_branch(&mut self) {
        let (Some(v), Some(root)) = (self.changes.vcs, self.root.clone()) else { return };
        match v.branches(&root) {
            Ok(b) => self.open_palette("Switch branch", b.into_iter().map(|b| (b.clone(), String::new(), Cmd::Branch(b))).collect()),
            Err(e) => self.say(e),
        }
    }

    pub fn changes_panel(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(vcs) = self.changes.vcs else {
            if self.root.is_some() {
                self.source_button(ui, t);
            }
            let why = if vcs::sources().is_empty() { "Switch on Git or Diversion in Settings > Plugins" } else { "No source control here" };
            ui.label(RichText::new(why).color(t.muted()));
            return;
        };
        ui.horizontal(|ui| {
            let b = if self.changes.status.branch.is_empty() { "..." } else { &self.changes.status.branch };
            if flat(ui, RichText::new(b.to_owned()).color(t.accent3)).on_hover_text("Switch branch").clicked() {
                self.pick_branch();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.source_button(ui, t));
        });
        let picked: Vec<Change> = self.changes.status.changes.iter().filter(|c| !self.changes.skipped.contains(&c.path)).cloned().collect();
        ui.add(TextEdit::multiline(&mut self.changes.message).hint_text("commit message").desired_rows(3).desired_width(f32::INFINITY));
        ui.horizontal_wrapped(|ui| {
            let ready = self.changes.busy.is_none();
            let can = ready && !picked.is_empty() && !self.changes.message.trim().is_empty();
            if ui.add_enabled(can, egui::Button::new(format!("Commit {}", picked.len()))).clicked() {
                let m = self.changes.message.trim().to_owned();
                self.vcs_job("commit", move |v, r| v.commit(r, &picked, &m));
            }
            if ui.add_enabled(ready, egui::Button::new("Pull")).clicked() {
                self.vcs_job("pull", |v, r| v.pull(r));
            }
            if vcs == Vcs::Git && ui.add_enabled(ready, egui::Button::new("Push")).clicked() {
                self.vcs_job("push", |v, r| v.push(r));
            }
            if ui.add_enabled(ready, egui::Button::new("Log")).clicked() {
                self.vcs_job("history", |v, r| v.log(r));
            }
        });
        let n = self.changes.status.changes.len();
        ui.horizontal(|ui| {
            let mut all = self.changes.skipped.is_empty();
            // A large repository can take a minute the first time.
            if self.changes.status.branch.is_empty() && n == 0 {
                ui.label(RichText::new("Looking for changes…").color(t.muted()));
            } else if crate::theme::plain(ui).checkbox(&mut all, format!("{n} changed files")).changed() {
                self.changes.skipped = if all { HashSet::new() } else { self.changes.status.changes.iter().map(|c| c.path.clone()).collect() };
            }
            if let Some(b) = self.changes.busy {
                ui.label(RichText::new(format!("{b}...")).color(t.yellow()));
            } else if flat(ui, RichText::new("refresh").color(t.muted())).clicked() {
                self.refresh_changes();
            }
        });
        let h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let (mut toggle, mut show, mut ask, mut open) = (None, None, None, None);
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, h, n, |ui, range| {
            for c in &self.changes.status.changes[range] {
                ui.horizontal(|ui| {
                    let mut on = !self.changes.skipped.contains(&c.path);
                    if crate::theme::plain(ui).checkbox(&mut on, "").changed() {
                        toggle = Some(c.path.clone());
                    }
                    let color = match c.kind {
                        'A' => t.green(),
                        'D' => t.red(),
                        _ => t.yellow(),
                    };
                    let name = c.path.rsplit('/').next().unwrap_or(&c.path);
                    let r = ui.add(egui::Label::new(RichText::new(format!("{} {name}", c.kind)).color(color)).truncate().sense(Sense::click())).on_hover_text(&c.path);
                    if r.clicked() {
                        show = Some(c.clone());
                    }
                    r.context_menu(|ui| {
                        if ui.button("Open file").clicked() {
                            open = Some(c.path.clone());
                            ui.close();
                        }
                        if matches!(c.kind, 'M' | 'D') && crate::app::choice_button(ui, t, "Discard changes...", true) {
                            ask = Some(c.clone());
                            ui.close();
                        }
                    });
                });
            }
        });
        if let Some(p) = toggle
            && !self.changes.skipped.remove(&p)
        {
            self.changes.skipped.insert(p);
        }
        if let Some(c) = show {
            self.vcs_job("diff", move |v, r| v.diff(r, &c));
        }
        if let Some(c) = ask {
            self.ask = Some(Ask::Discard(c));
        }
        if let (Some(p), Some(root)) = (open, self.root.clone()) {
            self.open(&root.join(p));
        }
    }

    // ---- builds ----

    pub fn tasks(&self) -> Vec<Task> {
        self.root.as_ref().map_or(vec![], |r| self.project.tasks(r))
    }

    pub fn start(&mut self, task: Task) {
        if self.save_all() {
            self.launch(task, None, None, vec![]);
        }
    }

    pub fn running(&self, config: &str) -> bool {
        self.jobs.iter().any(|j| j.pid.is_some() && Some(&j.root) == self.root.as_ref() && j.config.as_ref().is_some_and(|c| c.name == config))
    }

    /// Starts the chosen configuration, or starts it again.
    pub fn run_picked(&mut self) {
        let Some(c) = self.runs.current().cloned() else { return self.edit_runs() };
        self.run_config(c);
    }

    pub fn run_config(&mut self, c: Config) {
        let Some(root) = self.root.clone() else { return };
        let running = self.jobs.iter().find(|j| j.pid.is_some() && j.root == root && j.config.as_ref().is_some_and(|o| o.name == c.name)).map(|j| j.id);
        if c.debug && self.debug.session.is_some() && !running.is_some_and(|id| self.debugged(id)) {
            return self.error("Only one program can be debugged at a time");
        }
        if let Some(id) = running {
            self.stop_one(id);
            self.again = Some(c);
            return;
        }
        if !self.save_all() {
            return;
        }
        match c.first(&root) {
            Some(first) => self.launch(first, Some(c.clone()), Some(c), vec![]),
            None => self.launch(c.task(&root), None, Some(c), vec![]),
        }
    }

    /// `then` starts once this has worked. `lines` are what the tab says already.
    fn launch(&mut self, task: Task, then: Option<Config>, config: Option<Config>, mut lines: Vec<runner::Line>) {
        let Some(root) = self.root.clone() else { return };
        if self.jobs.iter().any(|j| j.name == task.name && j.root == root && j.pid.is_some()) {
            return self.say(format!("{} is already running", task.name));
        }
        self.job_id += 1;
        let (id, tx, ctx) = (self.job_id, self.tx.clone(), self.ctx.clone());
        let emit = move |e| {
            let _ = tx.send(Msg::Job(id, e));
            ctx.request_repaint();
        };
        lines.push(runner::note(&format!("> {} {}", task.program.display(), crate::run::join(&task.args))));
        // The debugger starts it below and tells its number later.
        let debug = then.is_none() && config.as_ref().is_some_and(|c| c.debug);
        let started = if debug { Ok(0) } else { runner::start(&task, &root, emit) };
        if task.keep && started.is_ok() && !debug {
            lines.push(runner::note("It runs on its own. Its output is not shown here."));
        }
        // A program that isn't there is worth a line in the tab as well.
        let (pid, result) = match &started {
            Ok(pid) => (Some(*pid), None),
            Err(e) => {
                lines.push(runner::Line { severity: 1, ..runner::note(&format!("Can't run {}: {e}", task.program.display())) });
                self.error(format!("Can't run {}: {e}", task.program.display()));
                (None, Some((false, 0.0)))
            }
        };
        // `dotnet watch` opens the page itself.
        let page = config.as_ref().filter(|c| then.is_none() && !c.args.starts_with("watch")).map_or(String::new(), |c| c.url.trim().to_owned());
        let job = Job { id, name: task.name.clone(), lines, pid, started: Instant::now(), result, then, page, config, keep: task.keep, stopped: false, root };
        match self.jobs.iter().position(|j| j.name == job.name && j.root == job.root) {
            Some(i) => self.jobs[i] = job,
            None => self.jobs.push(job),
        }
        self.job = id;
        self.bottom = Some(Bottom::Output);
        if debug {
            self.start_debugger(id, &task);
        }
    }

    /// Stops the chosen configuration, or else what the panel shows.
    pub fn stop_job(&mut self) {
        let live = |j: &&Job| j.pid.is_some();
        let picked = self.jobs.iter().filter(live).find(|j| Some(&j.root) == self.root.as_ref() && j.config.as_ref().is_some_and(|c| c.name == self.runs.picked));
        let shown = self.jobs.iter().filter(live).find(|j| j.id == self.job);
        if let Some(id) = picked.or(shown).or(self.jobs.iter().find(live)).map(|j| j.id) {
            self.again = None;
            self.stop_one(id);
        }
    }

    fn stop_one(&mut self, id: u64) {
        let debugged = self.debugged(id);
        let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else { return };
        let again = std::mem::replace(&mut j.stopped, true);
        j.then = None;
        if debugged {
            self.stop_debugged(again);
        } else if let Some(pid) = j.pid {
            let keep = j.keep;
            std::thread::spawn(move || if keep { runner::close(pid) } else { runner::stop(pid) });
        }
    }

    pub fn job_event(&mut self, id: u64, e: Event) {
        let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else { return };
        match e {
            Event::Lines(l) => {
                if !j.page.is_empty() && l.iter().any(|l| l.text.contains("Now listening on") || l.text.contains("istening on http")) {
                    browse(&std::mem::take(&mut j.page));
                }
                j.lines.extend(l);
                if j.lines.len() > 50_000 {
                    j.lines.drain(..10_000);
                }
            }
            Event::Done(ok) => {
                let took = j.started.elapsed().as_secs_f32();
                (j.pid, j.result) = (None, Some((ok || j.stopped, took)));
                let (name, stopped) = (j.name.clone(), j.stopped);
                let root = j.root.clone();
                if let Some(c) = j.then.take().filter(|_| ok) {
                    let lines = std::mem::take(&mut j.lines);
                    return self.launch(c.task(&root), None, Some(c), lines);
                }
                let text = format!("{name} {} {took:.0} s", if stopped { "stopped after" } else if ok { "finished in" } else { "failed after" });
                j.lines.push(runner::Line { severity: if ok || stopped { 0 } else { 1 }, ..runner::note(&text) });
                if ok || stopped { self.say(text) } else { self.error(text) }
                self.intel.off.clear();
                if let Some(c) = self.again.take_if(|c| c.name == name && self.root.as_ref() == Some(&root)) {
                    self.run_config(c);
                }
            }
        }
    }

    /// On a line from one side of the panel to the other, `wide`.
    pub fn job_tabs(&mut self, ui: &mut Ui, t: &Theme, wide: egui::Rangef) {
        let (mut close, mut front, mut bottom) = (None, None, None);
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(8.0);
        for j in &self.jobs {
            let color = match j.result {
                None => t.green(),
                Some((true, _)) => t.muted(),
                Some(_) => t.red(),
            };
            let end = if j.pid.is_some() { look::End::Nothing } else { look::End::Close };
            let lead = |p: &egui::Painter, at| {
                p.circle_filled(at, 3.5, color);
            };
            let tab = look::Tab { id: egui::Id::unique(("job", j.id)), text: &j.name, on: j.id == self.job, end, lead: Some(&lead) };
            let (_, r) = ui.allocate_space(vec2(tab.width(ui, self.cfg.tab_most), look::TAB_HEIGHT));
            let (resp, shut) = tab.show(ui, t, r);
            bottom = Some(r.max.y);
            if tab.on {
                front = Some(r);
            }
            let resp = resp.on_hover_text(&j.name);
            if shut {
                close = Some(j.id);
            }
            if resp.clicked() {
                self.job = j.id;
            }
        }
        if let Some(y) = bottom {
            // The line is wider than the room for the tabs.
            t.tab_line(&ui.painter().with_clip_rect(egui::Rect::everything_above(y + 1.0)), wide, y, front);
        }
        if let Some(id) = close {
            self.jobs.retain(|j| j.id != id);
            if self.job == id {
                self.job = self.jobs.last().map_or(0, |j| j.id);
            }
        }
    }

    pub fn output_panel(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(j) = self.jobs.iter().find(|j| j.id == self.job) else {
            ui.label(RichText::new("Nothing has run yet. Choose a configuration at the top and press the green arrow.").color(t.muted()));
            return;
        };
        let (id, live, config) = (j.id, j.pid.is_some(), j.config.clone());
        let (mut again, mut stop, mut clear, mut copy) = (false, false, false, false);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(28.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                if config.is_some() {
                    again = look::icon_button(ui, t, if live { look::RERUN } else { Icon::Play }, if live { "Restart" } else { "Run again" }, false, Some(t.green())).clicked();
                }
                stop = ui.add_enabled_ui(live, |ui| look::icon_button(ui, t, Icon::Stop, "Stop", false, live.then_some(t.red()))).inner.clicked();
                copy = look::icon_button(ui, t, look::COPY, "Copy everything", false, None).clicked();
                clear = look::icon_button(ui, t, look::CLEAR, "Clear", false, None).clicked();
            });
            ui.vertical(|ui| self.console(ui, t));
        });
        if again && let Some(c) = config {
            self.run_config(c);
        }
        if stop {
            self.again = None;
            self.stop_one(id);
        }
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            if copy {
                ui.ctx().copy_text(j.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"));
            }
            if clear {
                j.lines.clear();
            }
        }
    }

    fn console(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(j) = self.jobs.iter().find(|j| j.id == self.job) else { return };
        let h = ui.text_style_height(&egui::TextStyle::Body) + 3.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        let (mut go, mut page) = (None, None);
        let font = egui::TextStyle::Body.resolve(ui.style());
        ScrollArea::vertical().id_salt(j.id).auto_shrink(false).stick_to_bottom(true).show_rows(ui, h, j.lines.len(), |ui, range| {
            for l in &j.lines[range] {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                let link = l.link.is_some() || l.url.is_some();
                let color = if l.note { t.muted() } else { [if link { t.accent } else { t.fg }, t.red(), t.yellow()][l.severity as usize] };
                if link && r.hovered() {
                    ui.painter().rect_filled(rect, t.row_radius(), t.hover());
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                ui.painter_at(rect).text(rect.left_center(), Align2::LEFT_CENTER, &l.text, font.clone(), color);
                if r.clicked() {
                    (go, page) = (l.link.clone(), l.url.clone().filter(|_| l.link.is_none()));
                }
                r.context_menu(|ui| {
                    if ui.button("Copy line").clicked() {
                        ui.ctx().copy_text(l.text.clone());
                        ui.close();
                    }
                });
            }
        });
        let root = j.root.clone();
        if let Some((p, line, col)) = go {
            // Cargo counts from the workspace, which may be further up.
            let file = root.ancestors().map(|a| a.join(&p)).find(|f| f.is_file()).unwrap_or_else(|| root.join(&p));
            self.goto(&file, line, col);
        }
        if let Some(u) = page {
            browse(&u);
        }
    }

    // ---- terminal ----

    pub fn new_terminal(&mut self) {
        let dir = self.root.clone().unwrap_or_else(crate::config::home);
        match Pty::start(&self.cfg.shell, &dir, 100, 20) {
            Ok((pty, mut into, mut from)) => {
                self.job_id += 1;
                let (id, tx, ctx) = (self.job_id, self.tx.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    let mut b = [0; 16384];
                    while let Ok(n @ 1..) = from.read(&mut b) {
                        if tx.send(Msg::Term(id, b[..n].to_vec())).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                });
                let (input, keys) = channel::<Vec<u8>>();
                std::thread::spawn(move || {
                    for k in keys {
                        if into.write_all(&k).is_err() {
                            break;
                        }
                    }
                });
                self.term = Some(Term { id, pty, input, screen: Screen::new(100, 20), scroll: 0, part: 0.0 });
                self.focus_term = true;
            }
            Err(e) => self.error(format!("Can't start the terminal: {e}")),
        }
    }

    pub fn term_output(&mut self, id: u64, b: &[u8]) {
        if let Some(t) = self.term.as_mut().filter(|t| t.id == id) {
            t.screen.feed(b);
            if !t.screen.reply.is_empty() {
                let _ = t.input.send(std::mem::take(&mut t.screen.reply));
            }
        }
    }

    pub fn term_type(&mut self, text: &str) {
        if let Some(t) = &self.term {
            let _ = t.input.send(text.as_bytes().to_vec());
        }
    }

    pub fn terminal_panel(&mut self, ui: &mut Ui, t: &Theme) {
        self.term_focused = false;
        if self.term.is_none() {
            self.new_terminal();
        }
        let focus = std::mem::take(&mut self.focus_term);
        let font = FontId::monospace(self.cfg.font_size - 1.0);
        let Some(term) = &mut self.term else { return };
        let (h, w) = ui.ctx().fonts_mut(|f| (f.row_height(&font).ceil(), f.glyph_width(&font, 'm')));
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let (cols, rows) = (((rect.width() / w) as usize).max(10), ((rect.height() / h) as usize).max(2));
        if (cols, rows) != (term.screen.cols, term.screen.rows) {
            term.screen.resize(cols, rows);
            term.pty.resize(cols, rows);
        }
        if resp.clicked() || focus {
            resp.request_focus();
        }
        if resp.has_focus() {
            self.term_focused = true;
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
            let bytes = ui.input(|i| i.events.iter().flat_map(|e| key_bytes(e, &term.screen)).collect::<Vec<u8>>());
            if !bytes.is_empty() {
                term.scroll = 0;
                let _ = term.input.send(bytes);
            }
        }
        if resp.hovered() {
            let d = ui.input(|i| i.smooth_scroll_delta().y);
            term.part += d / h;
            if !term.screen.history.is_empty() {
                // Taken, so that the middle button knows it can scroll here.
                ui.input_mut(|i| i.smooth_scroll_delta.y = 0.0);
            }
            // A bit less than a whole one counts, as parts of a line don't add up exactly.
            let lines = (term.part + 0.01 * term.part.signum()).trunc();
            term.part -= lines;
            term.scroll = term.scroll.saturating_add_signed(lines as isize);
        }
        term.scroll = term.scroll.min(term.screen.history.len());
        let s = &term.screen;
        let p = ui.painter_at(rect);
        let start = s.history.len() - term.scroll;
        for r in 0..rows {
            let Some(line) = s.history.get(start + r).or_else(|| s.grid.get((start + r).wrapping_sub(s.history.len()))) else { continue };
            let y = rect.min.y + r as f32 * h;
            let mut x = 0;
            while x < line.len() {
                let c = line[x];
                let mut end = x + 1;
                while end < line.len() && (line[end].fg, line[end].bg, line[end].inverse) == (c.fg, c.bg, c.inverse) {
                    end += 1;
                }
                let (mut fg, mut bg) = (color(t, c.fg, t.fg), color(t, c.bg, t.bg));
                if c.inverse {
                    (fg, bg) = (bg, fg);
                }
                let at = pos2(rect.min.x + x as f32 * w, y);
                if bg != t.bg {
                    p.rect_filled(Rect::from_min_size(at, vec2((end - x) as f32 * w, h)), 0.0, bg);
                }
                let text: String = line[x..end].iter().map(|c| c.c).filter(|c| *c != '\0').collect();
                if !text.trim().is_empty() {
                    let mut job = LayoutJob::single_section(text, TextFormat::simple(font.clone(), fg));
                    job.wrap.max_width = f32::INFINITY;
                    p.galley(at, p.layout_job(job), fg);
                }
                x = end;
            }
        }
        if !s.hide_cursor && term.scroll == 0 {
            let c = Rect::from_min_size(pos2(rect.min.x + s.x as f32 * w, rect.min.y + s.y as f32 * h), vec2(w, h));
            if self.term_focused {
                p.rect_filled(c, 0.0, t.cursor.gamma_multiply(0.6));
            } else {
                p.rect_stroke(c, 0.0, egui::Stroke::new(1.0, t.muted()), egui::StrokeKind::Inside);
            }
        }
    }

    // ---- databases ----

    pub fn load_connections(&mut self) {
        let Some(root) = self.root.clone() else { return };
        // Counting on drops answers that were asked for before.
        self.data = Data { run: self.data.run + 1, schema_run: self.data.schema_run + 1, ..Data::default() };
        self.data.connections = self.cfg.databases.iter().map(|(k, v)| db::connection(k, v, &root)).collect();
        self.data.connections.extend(db::discover(&root));
    }

    pub fn load_schema(&mut self) {
        let Some(c) = self.data.connections.get(self.data.active).cloned() else { return };
        self.data.schema_run += 1;
        self.data.loading = true;
        self.data.schema.clear();
        self.data.open.clear();
        let run = self.data.schema_run;
        self.background(move || Msg::Schema(run, c.run(c.schema_query(), 50_000)));
    }

    pub fn schema_done(&mut self, r: Result<Vec<Table>, String>) {
        self.data.loading = false;
        match r {
            Ok(tables) => {
                for row in tables.into_iter().flat_map(|t| t.rows) {
                    let mut v = row.into_iter().map(Option::unwrap_or_default);
                    let mut next = || v.next().unwrap_or_default();
                    let (schema, table, column) = (next(), next(), (next(), next()));
                    match self.data.schema.last_mut() {
                        Some(l) if l.0 == schema && l.1 == table => l.2.push(column),
                        _ => self.data.schema.push((schema, table, vec![column])),
                    }
                }
                self.say(format!("{} tables", self.data.schema.len()));
            }
            Err(e) => self.error(format!("Database: {e}")),
        }
    }

    /// Runs the selected text, or the whole tab.
    pub fn run_query(&mut self) {
        let Some(sql) = self.doc().filter(|d| d.lang == Lang::Sql).map(|d| if d.selection().is_empty() { d.rope.to_string() } else { d.selected_text() }) else {
            return self.say("Open a .sql file or a query tab first");
        };
        let Some(c) = self.query_target() else { return self.say("Pick a database above the query first") };
        match db::risk(&sql, c.remote) {
            Some(why) => self.ask = Some(Ask::Query(format!("{why}\n\nDatabase: {}", c.name), sql, c)),
            None => self.send_query(sql, c),
        }
    }

    /// Where the tab in front runs its queries. One whose database is gone
    /// has none, rather than another one.
    fn query_target(&mut self) -> Option<Connection> {
        match self.doc().and_then(|d| d.database.clone()) {
            Some(c) => self.data.connections.contains(&c).then_some(c),
            None => self.data.connections.get(self.data.active).cloned(),
        }
    }

    pub fn send_query(&mut self, sql: String, c: Connection) {
        self.data.run += 1;
        self.data.busy = true;
        self.data.from = c.name.clone();
        self.bottom = Some(Bottom::Results);
        let run = self.data.run;
        self.background(move || Msg::Results(run, c.query(&sql)));
    }

    /// An empty tab for queries to the database chosen in the panel.
    pub fn new_query(&mut self) {
        let taken = |n: &str| self.docs.iter().any(|d| d.path.is_none() && d.title == n);
        let title = std::iter::once("query".to_owned()).chain((2..).map(|n| format!("query {n}"))).find(|n| !taken(n)).unwrap_or_default();
        let mut d = crate::doc::Doc::scratch(self.next_id, &title, "", Lang::Sql);
        d.database = self.data.connections.get(self.data.active).cloned();
        self.add(d);
    }

    /// Puts a query in a tab of that database, below what is there.
    pub fn query_tab(&mut self, sql: &str, c: Option<Connection>) {
        match self.docs.iter().find(|d| d.path.is_none() && d.lang == Lang::Sql && d.database == c).map(|d| d.id) {
            Some(id) => self.show_doc(id),
            None => {
                self.new_query();
                if let Some(d) = self.doc() {
                    d.database = c;
                }
            }
        }
        if let Some(d) = self.doc()
            && !sql.is_empty()
        {
            // Selected, so it's what runs.
            let end = d.rope.len_chars();
            let text = if end == 0 { sql.to_owned() } else { format!("\n{sql}") };
            d.replace(end..end, &text);
            let len = d.rope.len_chars();
            d.select(len - sql.chars().count()..len);
        }
    }

    /// Above SQL: runs it, and says where.
    pub fn query_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(part) = self.doc().filter(|d| d.lang == Lang::Sql).map(|d| !d.selection().is_empty()) else { return };
        let target = self.query_target();
        let (mut pick, mut add) = (None, false);
        ui.scope(|ui| {
            // As high as the picker, so both are on one line.
            ui.spacing_mut().interact_size.y = 26.0;
            self.query_row(ui, t, part, target.as_ref(), &mut pick, &mut add);
        });
        if let Some(c) = pick {
            if let Some(d) = self.doc() {
                d.database = Some(c);
            }
            self.focus_editor = true;
        }
        if add {
            self.open_options(crate::options::Page::Data);
        }
    }

    fn query_row(&mut self, ui: &mut Ui, t: &Theme, part: bool, target: Option<&Connection>, pick: &mut Option<Connection>, add: &mut bool) {
        ui.horizontal(|ui| {
            let can = target.is_some() && !self.data.busy;
            let tip = self.tip(if part { "Run the selected text" } else { "Run everything in this tab" }, "Run query");
            if ui.add_enabled(can, egui::Button::new(RichText::new(if part { "Run selection" } else { "Run" }).color(t.green()))).on_hover_text(tip).clicked() {
                self.run_query();
            }
            let name = target.map_or("Pick a database", |c| c.name.as_str());
            let color = if target.is_some_and(|c| c.remote) { t.yellow() } else { t.muted() };
            let r = look::drop(ui, t, Some((Icon::Database, color)), name);
            egui::Popup::menu(&r).width(300.0).show(|ui| {
                for c in &self.data.connections {
                    let color = if c.remote { t.yellow() } else { t.muted() };
                    if look::line(ui, t, Some((Icon::Database, color)), &c.name, if c.remote { "remote" } else { "" }, target == Some(c)).clicked() {
                        *pick = Some(c.clone());
                        ui.close();
                    }
                }
                if !self.data.connections.is_empty() {
                    ui.separator();
                }
                if look::line(ui, t, Some((look::ADD, t.muted())), "Add a database…", "", false).clicked() {
                    *add = true;
                    ui.close();
                }
            });
            if self.data.busy {
                ui.label(RichText::new("running...").color(t.yellow()));
            }
        });
    }

    pub fn data_panel(&mut self, ui: &mut Ui, t: &Theme) {
        if self.data.connections.is_empty() {
            ui.label(RichText::new("No databases found.\n\nCodex looks for ConnectionStrings in appsettings files. You can also add one yourself: a SQLite file or a connection string.").color(t.muted()));
            ui.horizontal(|ui| {
                if ui.button("Add a database…").clicked() {
                    self.open_options(crate::options::Page::Data);
                }
                if ui.button("New query").clicked() {
                    self.new_query();
                }
            });
            return;
        }
        let mut pick = None;
        for (i, c) in self.data.connections.iter().enumerate() {
            let text = RichText::new(format!("{}{}", c.name, if c.remote { "  remote" } else { "" })).color(if c.remote { t.yellow() } else { t.fg });
            if ui.selectable_label(i == self.data.active, text).clicked() {
                pick = Some(i);
            }
        }
        if let Some(i) = pick {
            self.data.active = i;
            self.data.schema.clear();
            // What is still on its way belongs to the other one.
            self.data.schema_run += 1;
            self.data.loading = false;
        }
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            if ui.add_enabled(!self.data.loading, egui::Button::new("Connect")).clicked() {
                self.load_schema();
            }
            if ui.button("New query").clicked() {
                self.new_query();
            }
            if look::icon_button(ui, t, look::ADD, "Add a database", false, None).clicked() {
                self.open_options(crate::options::Page::Data);
            }
            if self.data.loading {
                ui.label(RichText::new("working...").color(t.yellow()));
            }
        });
        if self.data.schema.is_empty() {
            return;
        }
        ui.add(TextEdit::singleline(&mut self.data.filter).hint_text("filter tables").desired_width(f32::INFINITY));
        let want = self.data.filter.to_lowercase();
        let (mut toggle, mut preview) = (None, None);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, (schema, table, columns)) in self.data.schema.iter().enumerate().filter(|(_, s)| s.1.to_lowercase().contains(&want)) {
                let on = self.data.open.contains(&i);
                let name = if schema.is_empty() || schema == "dbo" { table.clone() } else { format!("{schema}.{table}") };
                let r = flat(ui, RichText::new(format!("{} {name}", if on { "-" } else { "+" })).color(t.accent)).on_hover_text("Double-click for the first 100 rows");
                if r.double_clicked() {
                    preview = Some((schema.clone(), table.clone()));
                } else if r.clicked() {
                    toggle = Some(i);
                }
                if on {
                    for (c, kind) in columns {
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            ui.label(c);
                            ui.label(RichText::new(kind).color(t.muted()));
                        });
                    }
                }
            }
        });
        if let Some(i) = toggle
            && !self.data.open.remove(&i)
        {
            self.data.open.insert(i);
        }
        if let (Some((s, table)), Some(c)) = (preview, self.data.connections.get(self.data.active).cloned()) {
            let sql = c.preview(&s, &table);
            self.query_tab(&sql, Some(c.clone()));
            self.send_query(sql, c);
        }
    }

    pub fn results_panel(&mut self, ui: &mut Ui, t: &Theme) {
        if self.data.busy {
            ui.label(RichText::new("running...").color(t.yellow()));
            return;
        }
        let tables = match &self.data.results {
            Ok(v) => v,
            Err(e) => {
                ui.label(RichText::new(e).color(t.red()));
                return;
            }
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let (h, cw) = ui.ctx().fonts_mut(|f| (f.row_height(&font) + 4.0, f.glyph_width(&font, 'm')));
        let each = (ui.available_height() / tables.len().max(1) as f32).max(160.0);
        ScrollArea::vertical().id_salt("results").auto_shrink(false).show(ui, |ui| {
            for (n, table) in tables.iter().enumerate() {
                ui.label(RichText::new(&table.note).color(t.muted()));
                if table.columns.is_empty() {
                    continue;
                }
                let widths: Vec<f32> = (0..table.columns.len())
                    .map(|i| {
                        let longest = table.rows.iter().take(200).map(|r| r[i].as_ref().map_or(4, |s| s.chars().take(40).count())).max().unwrap_or(0);
                        (longest.max(table.columns[i].chars().count()).min(40) + 2) as f32 * cw
                    })
                    .collect();
                let total: f32 = widths.iter().sum();
                ScrollArea::both().id_salt(("table", n)).max_height(each - 30.0).auto_shrink([false, true]).show_viewport(ui, |ui, view| {
                    ui.set_min_size(vec2(total, (table.rows.len() + 1) as f32 * h));
                    let origin = ui.min_rect().min;
                    let p = ui.painter().clone();
                    let first = (view.min.y / h) as usize;
                    let cell = |x: f32, y: f32, w: f32, s: &str, c: Color32| {
                        let one: String = s.chars().take(120).map(|c| if c.is_control() { ' ' } else { c }).collect();
                        let r = Rect::from_min_size(pos2(x, y), vec2(w - cw * 0.5, h));
                        p.with_clip_rect(r.intersect(p.clip_rect())).text(r.left_center() + vec2(cw * 0.5, 0.0), Align2::LEFT_CENTER, one, font.clone(), c);
                    };
                    for r in first..(first + (view.height() / h) as usize + 2).min(table.rows.len()) {
                        let y = origin.y + (r + 1) as f32 * h;
                        let row = Rect::from_min_size(pos2(origin.x, y), vec2(total.max(view.width()), h));
                        if r % 2 == 1 {
                            p.rect_filled(row, 0.0, t.hover());
                        }
                        let mut x = origin.x;
                        for (v, w) in table.rows[r].iter().zip(&widths) {
                            cell(x, y, *w, v.as_deref().unwrap_or("NULL"), if v.is_some() { t.fg } else { t.muted() });
                            let area = Rect::from_min_size(pos2(x, y), vec2(*w, h));
                            if let Some(v) = v
                                && ui.rect_contains_pointer(area)
                                && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
                            {
                                ui.ctx().copy_text(v.clone());
                            }
                            x += w;
                        }
                    }
                    // Header stays at the top.
                    let y = origin.y + view.min.y;
                    p.rect_filled(Rect::from_min_size(pos2(origin.x, y), vec2(total.max(view.width()), h)), 0.0, t.raised());
                    let mut x = origin.x;
                    for (c, w) in table.columns.iter().zip(&widths) {
                        cell(x, y, *w, c, t.accent);
                        x += w;
                    }
                });
            }
        });
    }

    /// The name of a panel, and the button that hides it.
    pub fn panel_head(&mut self, ui: &mut Ui, t: &Theme, name: &str) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if look::icon_button(ui, t, look::HIDE, "Hide", false, None).clicked() {
                    self.sidebar = false;
                }
            });
        });
    }

    pub fn pull(&mut self) {
        self.vcs_job("pull", |v, r| v.pull(r));
    }
    pub fn push(&mut self) {
        self.vcs_job("push", |v, r| v.push(r));
    }
}

/// Opens a page in the browser, and nothing that isn't one.
fn browse(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = if cfg!(windows) { crate::project::command("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn() } else { crate::project::command("xdg-open").arg(url).spawn() };
    }
}

fn color(t: &Theme, c: Color, default: Color32) -> Color32 {
    match c {
        Color::Default => default,
        Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        Color::Ansi(n @ 0..=15) => t.ansi[n as usize],
        Color::Ansi(n @ 16..=231) => {
            let n = n - 16;
            let l = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
            Color32::from_rgb(l(n / 36), l(n / 6 % 6), l(n % 6))
        }
        Color::Ansi(n) => theme::mix(t.bg, t.fg, (n - 232) as f32 / 23.0),
    }
}

fn key_bytes(e: &egui::Event, s: &Screen) -> Vec<u8> {
    use egui::Event as E;
    match e {
        E::Text(t) | E::Ime(egui::ImeEvent::Commit(t)) => t.as_bytes().to_vec(),
        E::Copy => vec![3],
        E::Cut => vec![24],
        E::Paste(t) => {
            let t = t.replace("\r\n", "\r").replace('\n', "\r").replace('\u{1b}', "");
            if s.paste_marks { format!("\x1b[200~{t}\x1b[201~").into_bytes() } else { t.into_bytes() }
        }
        E::Key { key, pressed: true, modifiers: m, .. } => {
            let arrow = |c: char| if s.app_keys { format!("\x1bO{c}") } else if m.ctrl { format!("\x1b[1;5{c}") } else { format!("\x1b[{c}") }.into_bytes();
            match key {
                Key::Enter => vec![b'\r'],
                Key::Backspace => vec![if m.ctrl { 8 } else { 127 }],
                Key::Tab if m.shift => b"\x1b[Z".to_vec(),
                Key::Tab => vec![b'\t'],
                Key::Escape => vec![27],
                Key::ArrowUp => arrow('A'),
                Key::ArrowDown => arrow('B'),
                Key::ArrowRight => arrow('C'),
                Key::ArrowLeft => arrow('D'),
                Key::Home => b"\x1b[H".to_vec(),
                Key::End => b"\x1b[F".to_vec(),
                Key::Insert => b"\x1b[2~".to_vec(),
                Key::Delete => b"\x1b[3~".to_vec(),
                Key::PageUp => b"\x1b[5~".to_vec(),
                Key::PageDown => b"\x1b[6~".to_vec(),
                k if m.ctrl && !m.alt => match k.name().as_bytes() {
                    [c @ b'A'..=b'Z'] => vec![c & 0x1f],
                    _ => vec![],
                },
                _ => vec![],
            }
        }
        _ => vec![],
    }
}
