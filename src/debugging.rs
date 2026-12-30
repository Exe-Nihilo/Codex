//! Breakpoints and what the window shows of a program that is debugged.

use crate::{
    app::{App, Bottom, Cmd, Msg, same},
    config::{read_json, write_json},
    debug::{Debugger, Frame, News, Order, Place, Start, Var},
    doc::Doc,
    editor::Gutter,
    json::{Json, obj},
    language,
    look::{self, Icon},
    plugins::{self, Plugin},
    project::{Kind, Task},
    run::{self, Config},
    runner::{self, Event, Job},
    theme::Theme,
};
use eframe::egui::{self, Align2, Popup, Pos2, RichText, ScrollArea, Sense, Ui, vec2};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Debugging {
    /// Sorted, for this project.
    pub points: Vec<Place>,
    pub session: Option<Session>,
    /// What the mouse is on, until the program says what it is worth.
    look: Option<(String, Pos2, usize)>,
}

pub struct Session {
    id: u64,
    debugger: Debugger,
    pid: Option<u32>,
    /// It ran before, so it goes on when we leave.
    attached: bool,
    /// Since when it runs. None: it stands still.
    running: Option<Instant>,
    why: String,
    threads: Vec<(u32, String)>,
    thread: u32,
    stack: Vec<Frame>,
    frame: usize,
    vars: Vec<Var>,
    set: Vec<(Place, usize)>,
    /// Text without its end yet.
    text: String,
}

impl Session {
    pub fn paused(&self) -> bool {
        self.running.is_none()
    }
}

/// Files that end up as native code with symbols.
pub fn native(d: &Doc) -> bool {
    d.path.as_deref().and_then(language::of_file).is_some_and(|l| l.1.debug)
}

fn file() -> PathBuf {
    crate::config::dir().join("breakpoints.json")
}

/// Where a line is after an edit that starts in line `at` (at its beginning or
/// not), takes `gone` line ends away and puts `new` ones in.
fn shifted(line: usize, (at, start, gone, new): (usize, bool, usize, usize)) -> usize {
    if line > at + gone || (line == at && start && gone == 0) {
        line + new - gone
    } else if line > at {
        at + new
    } else {
        line
    }
}

/// The name under the mouse with what it belongs to: `Hit.Actor->Name`.
fn expression(text: &str, col: usize) -> Option<String> {
    let c: Vec<char> = text.chars().collect();
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    if !c.get(col).is_some_and(word) {
        return None;
    }
    let end = col + c[col..].iter().take_while(|c| word(c)).count();
    let mut start = col - c[..col].iter().rev().take_while(|c| word(c)).count();
    loop {
        let link = if c[..start].ends_with(&['-', '>']) || c[..start].ends_with(&[':', ':']) { 2 } else { c[..start].ends_with(&['.']) as usize };
        let n = c[..start - link].iter().rev().take_while(|c| word(c)).count();
        if link == 0 || n == 0 {
            break;
        }
        start -= link + n;
    }
    (!c[start].is_ascii_digit()).then(|| c[start..end].iter().collect())
}

/// Files that say how to show the types of Unreal and of C++ itself.
fn natvis(kind: &Kind) -> Vec<PathBuf> {
    let list = |p: PathBuf| fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path());
    let mut v = vec![];
    if let Kind::Unreal { engine: Some(e), .. } = kind {
        v.extend(list(e.join("Engine/Extras/VisualStudioDebugging")).filter(|p| p.extension().is_some_and(|e| e == "natvis")));
    }
    let studio = list(r"C:\Program Files\Microsoft Visual Studio".into()).flat_map(list).map(|p| p.join(r"Common7\Packages\Debugger\Visualizers\stl.natvis"));
    v.extend(studio.filter(|p| p.is_file()).last());
    v
}

/// The program that a configuration starts in the end, or why it can't be
/// debugged.
fn direct(mut c: Config, root: &Path) -> Result<Config, String> {
    let program = Path::new(c.program.trim().trim_matches('"')).file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let reader = |p: &Plugin| p.project.as_ref().and_then(|j| j.reader).filter(|r| r.program() == program);
    if let Some(r) = language::on().iter().find_map(|p| reader(p)) {
        let args = run::split(&c.args);
        let (build, exe, rest) = r.built(&args, root).ok_or("Choose a program to debug it. Tests can't be debugged yet.")?;
        c.before = run::join(&[&[c.program.clone()], &build[..]].concat());
        (c.program, c.args) = (exe.display().to_string(), run::join(&rest));
    } else if let Some(p) = plugins::built_in(&Default::default()).iter().find(|p| reader(p).is_some()) {
        return Err(format!("Switch on {} in Settings > Plugins to debug what {program} starts", p.name));
    }
    match program.as_str() {
        "dotnet" => return Err(format!("The debugger only knows {} so far, not .NET", language::debugged())),
        "docker" | "cmd" | "powershell" => return Err(format!("{program} can't be debugged")),
        _ => {}
    }
    c.debug = true;
    Ok(c)
}

impl App {
    // ---- breakpoints ----

    pub fn load_points(&mut self) {
        let root = self.root.clone().unwrap_or_default();
        let j = read_json(&file());
        self.debug.points = j.get(&root.to_string_lossy()).arr().iter().filter_map(|p| Some((p.get("file").str()?.into(), p.get("line").num()? as usize - 1))).collect();
    }

    fn save_points(&mut self) {
        let Some(root) = &self.root else { return };
        let mut j = read_json(&file());
        let list = self.debug.points.iter().map(|p| obj([("file", p.0.to_string_lossy().as_ref().into()), ("line", (p.1 as f64 + 1.0).into())])).collect();
        j.set(&[&root.to_string_lossy()], Json::Arr(list));
        if let Err(e) = write_json(&file(), &j) {
            self.error(format!("Can't save the breakpoints: {e}"));
        }
    }

    fn points_changed(&mut self) {
        self.debug.points.sort();
        self.save_points();
        if let Some(s) = &self.debug.session {
            s.debugger.order(Order::Breakpoints(self.debug.points.clone()));
        }
    }

    /// Sets or removes one.
    pub fn toggle_point(&mut self, line: usize) {
        let Some(d) = self.doc() else { return };
        let Some(path) = d.path.clone() else { return };
        if !native(d) {
            return self.say(format!("Breakpoints work in {} so far", language::debugged()));
        }
        match self.debug.points.iter().position(|p| p.1 == line && same(&p.0, &path)) {
            Some(i) => _ = self.debug.points.remove(i),
            None => self.debug.points.push((path, line)),
        }
        self.points_changed();
    }

    /// Breakpoints stay with their code when lines come and go above them.
    pub fn follow_edits(&mut self) {
        let mut moved = false;
        for d in &mut self.docs {
            for e in std::mem::take(&mut d.shifts) {
                let Some(path) = &d.path else { continue };
                for p in self.debug.points.iter_mut().filter(|p| same(&p.0, path)) {
                    let to = shifted(p.1, e);
                    moved |= to != p.1;
                    p.1 = to;
                }
            }
        }
        if moved {
            self.debug.points.sort();
            self.debug.points.dedup();
            self.save_points();
        }
    }

    /// What the editor shows beside the code.
    pub fn gutter(&self) -> Gutter {
        let Some((d, path)) = self.docs.iter().find(|d| Some(d.id) == self.active).and_then(|d| Some((d, d.path.as_ref()?))) else { return Gutter::default() };
        let s = self.debug.session.as_ref();
        let points = self.debug.points.iter().filter(|p| same(&p.0, path)).map(|p| (p.1, s.is_none_or(|s| s.set.iter().any(|o| o.0 == *p)))).collect();
        // Steps are so short that the line would only flicker.
        let s = s.filter(|s| s.running.is_none_or(|t| t.elapsed() < Duration::from_millis(200)));
        let at = s.and_then(|s| s.stack.get(s.frame)?.place.as_ref().filter(|p| same(&p.0, path)).map(|p| (p.1, s.frame == 0)));
        Gutter { on: native(d), points, at }
    }

    // ---- the program ----

    pub fn debug_picked(&mut self) {
        let Some(root) = self.root.clone() else { return };
        let Some(c) = self.runs.current().cloned() else { return self.edit_runs() };
        match direct(c, &root) {
            Ok(c) => self.run_config(c),
            Err(e) => self.error(e),
        }
    }

    /// Starts a task under the debugger. Its output goes to the job.
    pub fn start_debugger(&mut self, job: u64, task: &Task) {
        let dir = task.dir.clone().or(self.root.clone()).unwrap_or_default();
        self.new_session(job, Start::Run { program: task.program.clone(), args: task.args.clone(), dir, env: task.env.clone(), keep: task.keep });
    }

    fn new_session(&mut self, id: u64, start: Start) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let tell = move |n| {
            let _ = tx.send(Msg::Debug(id, n));
            ctx.request_repaint();
        };
        let attached = matches!(start, Start::Attach(_));
        let debugger = Debugger::start(start, self.root.clone().unwrap_or_default(), natvis(&self.project), self.debug.points.clone(), tell);
        self.debug.session = Some(Session { id, debugger, pid: None, attached, running: Some(Instant::now()), why: String::new(), threads: vec![], thread: 0, stack: vec![], frame: 0, vars: vec![], set: vec![], text: String::new() });
    }

    /// Whether this job is the one under the debugger.
    pub fn debugged(&self, job: u64) -> bool {
        self.debug.session.as_ref().is_some_and(|s| s.id == job)
    }

    pub fn pick_program(&mut self) {
        let mut list = crate::sys::programs();
        let own = match &self.project {
            Kind::Unreal { name, .. } => name.to_lowercase(),
            _ => self.root.as_ref().and_then(|r| r.file_name()).unwrap_or_default().to_string_lossy().to_lowercase(),
        };
        // What belongs to the project first, then what started last.
        list.reverse();
        list.sort_by_key(|p| {
            let n = p.1.to_lowercase();
            !(n.starts_with("unrealeditor") || (!own.is_empty() && n.starts_with(&own)))
        });
        let items = list.into_iter().map(|(pid, name)| (name.clone(), pid.to_string(), Cmd::AttachTo(pid, name))).collect();
        self.open_palette("Debug a program that runs", items);
    }

    pub fn attach(&mut self, pid: u32, name: &str) {
        if self.debug.session.is_some() {
            return self.error("Only one program can be debugged at a time");
        }
        let Some(root) = self.root.clone() else { return };
        self.job_id += 1;
        let id = self.job_id;
        let name = format!("{name} ({pid})");
        self.jobs.retain(|j| j.name != name);
        self.jobs.push(Job { id, name, lines: vec![runner::note("Connecting. \"Stop\" lets the program go on without the debugger.")], pid: Some(pid), started: Instant::now(), result: None, then: None, page: String::new(), config: None, keep: true, stopped: false, root });
        self.job = id;
        self.new_session(id, Start::Attach(pid));
        self.bottom = Some(Bottom::Debug);
    }

    /// Ends the program, or leaves it if it ran before. One with a window may
    /// save first; asked again, it has to go.
    pub fn stop_debugged(&mut self, again: bool) {
        let points = self.debug.points.clone();
        let Some(s) = &self.debug.session else { return };
        let keep = self.jobs.iter().any(|j| j.id == s.id && j.keep);
        match s.pid {
            _ if s.attached => s.debugger.order(Order::Detach),
            Some(pid) if keep && !again => {
                if !points.is_empty() {
                    s.debugger.order(Order::Breakpoints(vec![]));
                }
                if s.paused() {
                    s.debugger.order(Order::Go);
                }
                std::thread::spawn(move || runner::close(pid));
            }
            _ => s.debugger.order(Order::Stop),
        }
    }

    /// Before the window closes.
    pub fn leave_debugged(&mut self) {
        let Some(s) = self.debug.session.take() else { return };
        if !self.jobs.iter().any(|j| j.id == s.id && j.keep) {
            s.debugger.order(Order::Stop);
        }
        // The rest happens when it goes, see `Debugger`.
    }

    pub fn step(&mut self, o: Order) {
        let Some(s) = &mut self.debug.session else { return self.say("Nothing is debugged. Debug (Alt+F5) starts the chosen configuration.") };
        if (o == Order::Pause) != s.paused() {
            s.debugger.order(o);
        }
    }

    fn choose_frame(&mut self, n: usize) {
        let Some(s) = &mut self.debug.session else { return };
        s.frame = n;
        s.debugger.order(Order::Frame(n));
        if let Some((p, line)) = s.stack.get(n).and_then(|f| f.place.clone()) {
            if p.is_file() {
                self.goto(&p, line, 0);
            } else {
                self.say(format!("{} isn't on this computer", p.display()));
            }
        }
    }

    pub fn debug_news(&mut self, id: u64, n: News) {
        let Some(s) = self.debug.session.as_mut().filter(|s| s.id == id) else { return };
        match n {
            News::Started(pid) => {
                s.pid = Some(pid);
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                    j.pid = Some(pid);
                }
            }
            News::Text(t) => {
                s.text += &t;
                if let Some(end) = s.text.rfind('\n') {
                    let done: String = s.text.drain(..=end).collect();
                    self.job_event(id, Event::Lines(done.lines().map(runner::parse).collect()));
                }
            }
            News::Running => (s.running, self.debug.look) = (Some(Instant::now()), None),
            News::Paused { why, threads, thread } => {
                (s.running, s.threads, s.thread) = (None, threads, thread);
                s.why = if why == "Step" { String::new() } else { why.clone() };
                self.bottom = Some(Bottom::Debug);
                match why.as_str() {
                    "Step" => self.say(""),
                    "Breakpoint" | "Paused" => self.say(why),
                    _ => self.error(why),
                }
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            News::Stack(v) => {
                // The first place with code that is here.
                let n = v.iter().position(|f| f.place.as_ref().is_some_and(|p| p.0.is_file())).unwrap_or(0);
                (s.stack, s.frame) = (v, 0);
                if n > 0 {
                    return self.choose_frame(n);
                }
                if let Some((p, line)) = s.stack.first().and_then(|f| f.place.clone()).filter(|p| p.0.is_file()) {
                    self.goto(&p, line, 0);
                }
            }
            News::Vars(v) => s.vars = v,
            News::Set(v) => s.set = v,
            News::Look(e, v) => {
                let Some((_, pos, at)) = self.debug.look.take_if(|l| l.0 == e) else { return };
                match v {
                    Some(v) => self.intel.hover = Some((if v.value.is_empty() { format!("{e}: {}", v.kind) } else { format!("{e} = {}\n{}", v.value, v.kind) }, pos, at)),
                    None => self.hover_code(at),
                }
            }
            News::Ended(code) => self.debug_ended(id, code.map_or("The program runs on by itself".into(), |c| if c < 0x8000_0000 { format!("Exit code {c}") } else { format!("Exit code 0x{c:08x}") }), code.is_none_or(|c| c == 0)),
            News::Failed(e) => self.debug_ended(id, e, false),
        }
    }

    fn debug_ended(&mut self, id: u64, text: String, ok: bool) {
        let rest = self.debug.session.take().map_or(String::new(), |s| s.text);
        let mut lines: Vec<_> = rest.lines().map(runner::parse).collect();
        let stopped = self.jobs.iter().any(|j| j.id == id && j.stopped);
        if !stopped {
            lines.push(runner::Line { severity: !ok as u8, ..runner::note(&text) });
        }
        self.job_event(id, Event::Lines(lines));
        self.job_event(id, Event::Done(ok));
        if self.bottom == Some(Bottom::Debug) {
            self.bottom = Some(Bottom::Output);
        }
        if !ok && !stopped {
            self.error(text);
        }
    }

    /// Asks the program about the name under the mouse. False if it can't tell.
    pub fn hover_value(&mut self, at: usize, pos: Pos2) -> bool {
        let Some(d) = self.doc().filter(|d| native(d)) else { return false };
        let l = d.line_of(at);
        let Some(e) = expression(&d.line_text(l), at - d.rope.line_to_char(l)) else { return false };
        let Some(s) = self.debug.session.as_ref().filter(|s| s.paused()) else { return false };
        s.debugger.order(Order::Look(e.clone()));
        self.debug.look = Some((e, pos, at));
        true
    }

    // ---- the panel ----

    pub fn debug_panel(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(s) = &self.debug.session else { return self.points_panel(ui, t) };
        let (paused, attached) = (s.paused(), s.attached);
        let mut order = None;
        let mut stop = false;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(28.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                let mut button = |ui: &mut Ui, i: Icon, tip: &str, on: bool, color: Option<egui::Color32>, o: Order| {
                    if ui.add_enabled_ui(on, |ui| look::icon_button(ui, t, i, tip, false, color.filter(|_| on))).inner.clicked() {
                        order = Some(o);
                    }
                };
                if paused {
                    button(ui, Icon::Play, &self.tip("Continue", "Run or restart"), true, Some(t.green()), Order::Go);
                } else {
                    button(ui, look::PAUSE, &self.tip("Pause", "Pause"), true, None, Order::Pause);
                }
                button(ui, Icon::StepOver, &self.tip("Next line", "Step over"), paused, None, Order::Over);
                button(ui, Icon::StepInto, &self.tip("Into the function", "Step into"), paused, None, Order::Into);
                button(ui, Icon::StepOut, &self.tip("Out of the function", "Step out"), paused, None, Order::Out);
                stop = look::icon_button(ui, t, Icon::Stop, &self.tip(if attached { "Let it go on without the debugger" } else { "Stop" }, "Stop"), false, Some(t.red())).clicked();
            });
            let left = (ui.available_width() * 0.42).clamp(200.0, 560.0);
            ui.vertical(|ui| {
                ui.set_width(left);
                self.stack_list(ui, t);
            });
            ui.vertical(|ui| self.var_list(ui, t));
        });
        if let Some(o) = order {
            self.step(o);
        }
        if stop {
            self.run(Cmd::Stop);
        }
    }

    fn stack_list(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(s) = &self.debug.session else { return };
        let faint = |c: egui::Color32| if s.paused() { c } else { c.gamma_multiply(0.5) };
        let (mut thread, mut frame) = (None, None);
        ui.horizontal(|ui| {
            if s.stack.is_empty() {
                let text = if s.pid.is_none() { "Starting…" } else { "Running. It stops at breakpoints and errors." };
                ui.label(RichText::new(text).color(t.muted()));
                return;
            }
            let name = s.threads.iter().find(|x| x.0 == s.thread).map_or("", |x| x.1.as_str());
            let r = look::drop(ui, t, None, name);
            Popup::menu(&r).width(280.0).show(|ui| {
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (id, name) in &s.threads {
                        if look::line(ui, t, None, name, "", *id == s.thread).clicked() {
                            thread = Some(*id);
                            ui.close();
                        }
                    }
                });
            });
            let bad = !["", "Breakpoint", "Paused"].contains(&s.why.as_str());
            let why = if s.paused() { s.why.as_str() } else { "Running" };
            ui.add(egui::Label::new(RichText::new(why).color(if bad && s.paused() { t.red() } else { t.muted() })).truncate()).on_hover_text(why);
        });
        let h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().id_salt("stack").auto_shrink(false).show_rows(ui, h, s.stack.len(), |ui, range| {
            for n in range {
                let f = &s.stack[n];
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                if n == s.frame || r.hovered() {
                    ui.painter().rect_filled(rect, t.row_radius(), if n == s.frame { t.picked() } else { t.hover() });
                }
                let font = egui::TextStyle::Body.resolve(ui.style());
                let p = ui.painter_at(rect.shrink2(vec2(4.0, 0.0)));
                let here = f.place.as_ref().filter(|p| p.0.is_file());
                let (module, name) = f.name.split_once('!').unwrap_or(("", &f.name));
                let place = f.place.as_ref().map_or(module.to_owned(), |p| format!("{}:{}", p.0.file_name().unwrap_or_default().to_string_lossy(), p.1 + 1));
                let a = p.text(rect.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, name, font.clone(), faint(if here.is_some() { t.fg } else { t.muted() }));
                p.text(a.right_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, place, font, faint(t.muted()));
                let tip = f.place.as_ref().map_or(f.name.clone(), |p| format!("{}\n{}:{}", f.name, p.0.display(), p.1 + 1));
                if r.on_hover_text(tip).clicked() {
                    frame = Some(n);
                }
            }
        });
        let Some(s) = self.debug.session.as_mut().filter(|s| s.paused()) else { return };
        if let Some(id) = thread {
            s.thread = id;
            s.debugger.order(Order::Thread(id));
        }
        if let Some(n) = frame {
            self.choose_frame(n);
        }
    }

    fn var_list(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(s) = &self.debug.session else { return };
        let faint = |c: egui::Color32| if s.paused() { c } else { c.gamma_multiply(0.5) };
        let h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut open = None;
        ScrollArea::vertical().id_salt("variables").auto_shrink(false).show_rows(ui, h, s.vars.len(), |ui, range| {
            for n in range {
                let v = &s.vars[n];
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                if r.hovered() {
                    ui.painter().rect_filled(rect, t.row_radius(), t.hover());
                }
                let font = egui::TextStyle::Body.resolve(ui.style());
                let p = ui.painter_at(rect);
                let x = rect.left_center() + vec2(8.0 + v.depth as f32 * 14.0, 0.0);
                if let Some(o) = v.open {
                    look::icon(&p, x, 8.0, faint(t.muted()), if o { look::DOWN } else { look::RIGHT });
                }
                let a = p.text(x + vec2(10.0, 0.0), Align2::LEFT_CENTER, &v.name, font.clone(), faint(t.accent));
                let value = if v.value.is_empty() { String::new() } else { format!(" = {}", v.value) };
                let a = p.text(a.right_center(), Align2::LEFT_CENTER, value, font.clone(), faint(t.fg));
                p.text(a.right_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, &v.kind, font, faint(t.muted()));
                r.context_menu(|ui| {
                    if ui.button("Copy value").clicked() {
                        ui.ctx().copy_text(v.value.clone());
                        ui.close();
                    }
                });
                if r.clicked() && v.open.is_some() {
                    open = Some(n);
                }
            }
        });
        if let Some(n) = open.filter(|_| s.paused()) {
            s.debugger.order(Order::Expand(n));
        }
    }

    /// All breakpoints, while nothing is debugged.
    fn points_panel(&mut self, ui: &mut Ui, t: &Theme) {
        if self.debug.points.is_empty() {
            ui.label(RichText::new(format!("No breakpoints. Click left of a line number in {}, or press F9, then choose Debug.", language::debugged().replace(" and ", " or "))).color(t.muted()));
            return;
        }
        let (mut go, mut gone) = (None, None);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (n, p) in self.debug.points.iter().enumerate() {
                let r = look::line(ui, t, Some((Icon::Dot, t.red())), &format!("{}:{}", self.rel(&p.0), p.1 + 1), "", false);
                let x = egui::Rect::from_center_size(r.rect.right_center() - vec2(16.0, 0.0), vec2(20.0, 20.0));
                let b = ui.interact(x, r.id.with("x"), Sense::click()).on_hover_text("Remove");
                look::icon(ui.painter(), x.center(), 8.0, if b.hovered() { t.fg } else { t.muted() }, look::CLOSE);
                if b.clicked() {
                    gone = Some(n);
                } else if r.clicked() {
                    go = Some(p.clone());
                }
            }
        });
        if let Some(n) = gone {
            self.debug.points.remove(n);
            self.points_changed();
        }
        if let Some((p, line)) = go {
            self.goto(&p, line, 0);
        }
    }

    pub fn clear_points(&mut self) {
        self.debug.points.clear();
        self.points_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoints_stay_with_their_line() {
        // Enter at the start of the line, at its end, and above it.
        assert_eq!(shifted(5, (5, true, 0, 1)), 6);
        assert_eq!(shifted(5, (5, false, 0, 1)), 5);
        assert_eq!(shifted(5, (2, false, 0, 3)), 8);
        // Lines above go, the line itself goes, lines below go.
        assert_eq!(shifted(5, (2, true, 2, 0)), 3);
        assert_eq!(shifted(5, (3, false, 4, 0)), 3);
        assert_eq!(shifted(5, (6, true, 2, 0)), 5);
    }

    #[test]
    fn the_expression_under_the_mouse_includes_its_owner() {
        let l = "  if (Hit.Actor->Health > 3 && A::B)";
        let at = |s: &str| expression(l, l.find(s).unwrap());
        assert_eq!(at("Health").as_deref(), Some("Hit.Actor->Health"));
        assert_eq!(at("Actor").as_deref(), Some("Hit.Actor"));
        assert_eq!(at("Hit").as_deref(), Some("Hit"));
        assert_eq!(at("B)").as_deref(), Some("A::B"));
        assert_eq!((at("3"), at("> 3"), expression(l, 99)), (None, None, None));
    }
}
