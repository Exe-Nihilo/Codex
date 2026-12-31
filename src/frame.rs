//! Everything around the editor: the bar on top, the strips with icons at the
//! sides, the solution, the status bar and the run configurations.

use crate::{
    app::{App, Ask, Bottom, Cmd, MENUS, Side, choice_button, same},
    files,
    home::Naming,
    look::{self, Icon, drop, icon_button},
    project::command,
    run::{self, Config, Runs},
    solution::{self, Row, What},
    theme::Theme,
    vcs::Vcs,
};
use eframe::egui::{self, Align, Align2, Layout, Popup, Pos2, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, vec2};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The window with all run configurations, and what was changed in it.
pub struct EditRuns {
    list: Vec<Config>,
    selected: usize,
    picked: usize,
}

/// How high the top row is.
pub const HEADER: f32 = 40.0;

/// How a program starts: without and with the debugger.
const MODES: [(Icon, &str, &str); 2] = [(Icon::Play, "Run", "Just starts it"), (look::BUG, "Debug", "Starts it under the debugger, so breakpoints stop it")];

/// Close, maximise and minimise, from right to left. Returns where maximise is.
/// Maximised they fill the corner of the screen, so the mouse can't miss them; in
/// a window they are as small as the other buttons of the header.
fn window_buttons(ui: &mut Ui, t: &Theme, all: egui::Rect) -> egui::Rect {
    if !cfg!(windows) {
        return egui::Rect::NOTHING;
    }
    ui.spacing_mut().item_spacing.x = 0.0;
    let zoomed = ui.input(|i| i.viewport().maximized == Some(true));
    let mut place = egui::Rect::NOTHING;
    if !zoomed {
        ui.add_space(6.0);
    }
    for (n, c, name) in [(0, '\u{E8BB}', "Close"), (1, if zoomed { '\u{E923}' } else { '\u{E922}' }, "Maximize"), (2, '\u{E921}', "Minimize")] {
        let (r, resp) = ui.allocate_exact_size(vec2(if zoomed { 46.0 } else { 30.0 }, all.height()), Sense::click());
        let r = r.with_min_y(all.min.y).with_max_y(all.max.y);
        let hot = resp.hovered() || (n == 1 && crate::sys::on_maximise());
        if hot {
            let (seen, round) = if zoomed { (r, 0.0.into()) } else { (egui::Rect::from_center_size(r.center(), vec2(28.0, 26.0)), t.small_radius()) };
            ui.painter().rect_filled(seen, round, if n == 0 { crate::theme::filled(t.red()) } else { t.hover() });
        }
        look::icon(ui.painter(), r.center(), 10.0, t.fg, Icon::Glyph(c));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        if n == 1 {
            place = r;
        }
        if resp.clicked() {
            ui.ctx().send_viewport_cmd(match n {
                0 => egui::ViewportCommand::Close,
                1 => egui::ViewportCommand::Maximized(!zoomed),
                _ => egui::ViewportCommand::Minimized(true),
            });
        }
    }
    ui.spacing_mut().item_spacing.x = 4.0;
    place
}

impl App {
    // ---- the bar on top ----

    /// The top row, with the window's buttons at its end. All of it moves the
    /// window: what is empty at once, buttons when they are dragged.
    pub fn header(&mut self, ui: &mut Ui, t: &Theme) {
        // Windows moves it, see `sys::fitted`; a menu or popup over it doesn't.
        let from = ui.input(|i| i.pointer.press_origin().filter(|_| i.pointer.primary_down()));
        crate::sys::may_move(from.is_some_and(|p| p.y < HEADER && ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id())));
        ui.spacing_mut().item_spacing.x = 4.0;
        let all = ui.max_rect();
        ui.horizontal_centered(|ui| {
            // The picture for this screen, pixel by pixel.
            const LOGO: f32 = 24.0;
            let want = (LOGO * ui.ctx().pixels_per_point()).round() as usize;
            let look = (t.icon(&self.cfg.icon), want);
            if self.logo.as_ref().is_none_or(|l| l.0 != look) {
                let px = crate::icon::draw(&look.0, want).concat();
                self.logo = Some((look, ui.ctx().load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([want, want], &px), egui::TextureOptions::LINEAR)));
            }
            if let Some((_, logo)) = &self.logo {
                let (r, resp) = ui.allocate_exact_size(vec2(LOGO, LOGO), if self.at_home { Sense::hover() } else { Sense::click() });
                if !self.at_home && resp.hovered() {
                    ui.painter().rect_filled(r.expand(3.0), t.small_radius(), t.hover());
                }
                egui::Image::new((logo.id(), r.size())).paint_at(ui, r);
                if !self.at_home {
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Start page"));
                    if resp.on_hover_text("Start page").clicked() {
                        self.ask = Some(crate::app::Ask::Home);
                    }
                }
            }
            ui.add_space(6.0);
            // A narrow window leaves out what the menu and keybinds have too.
            let width = all.width();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let max = window_buttons(ui, t, all);
                if !self.at_home {
                    ui.add_space(8.0);
                    self.header_right(ui, t, width);
                }
                let to = ui.min_rect().min.x - 4.0;
                // The left side gets what is left.
                let from = ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if !self.at_home {
                        self.header_left(ui, t, width);
                    }
                    ui.cursor().min.x + 4.0
                }).inner;
                // An open menu closes with a click beside it, so then the
                // click has to come here and not to Windows.
                let to = if Popup::is_any_open(ui.ctx()) { from } else { to };
                crate::sys::header([all.height(), from, to, max.min.x, max.max.x].map(|v| v * ui.ctx().pixels_per_point()));
            });
        });
    }

    fn header_left(&mut self, ui: &mut Ui, t: &Theme, width: f32) {
        let m = icon_button(ui, t, look::MENU, "Main menu", false, None);
        self.anchor("menu", &m);
        Popup::menu(&m).show(|ui| self.main_menu(ui));
        if width >= 740.0 {
            let can = (self.nav_at > 0, self.nav_at + 1 < self.nav.len());
            if ui.add_enabled_ui(can.0, |ui| icon_button(ui, t, look::BACK, &self.tip("Back", "Back"), false, None)).inner.clicked() {
                self.run(Cmd::Back);
            }
            if ui.add_enabled_ui(can.1, |ui| icon_button(ui, t, look::FORWARD, &self.tip("Forward", "Forward"), false, None)).inner.clicked() {
                self.run(Cmd::Forward);
            }
        }
        ui.add_space(6.0);

        let name = match &self.root {
            Some(r) => self.lib.projects.iter().find(|p| p.path == *r).map_or_else(|| self.solution.name.clone(), crate::home::title),
            None => "No project".into(),
        };
        if self.root.is_some() {
            let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            look::tile(ui.painter(), r, &name, t);
        }
        let name = if width < 500.0 { String::new() } else if width < 640.0 && name.chars().count() > 10 { name.chars().take(9).chain(['…']).collect() } else { name };
        let p = drop(ui, t, None, &name);
        self.anchor("project", &p);
        Popup::menu(&p).width(340.0).show(|ui| self.project_popup(ui, t));
        // Some of the bar stays empty, to move the window by.
        let room = ui.available_width() - 24.0;
        if room >= 90.0 && self.changes.vcs.is_some() {
            let b = if self.changes.status.branch.is_empty() { "…".to_owned() } else { self.changes.status.branch.clone() };
            let b = look::drop_within(ui, t, Some((Icon::Branch, t.muted())), &b, room).on_hover_text(&b);
            self.anchor("branch", &b);
            Popup::menu(&b).width(300.0).show(|ui| self.branch_popup(ui, t));
        }
    }

    /// Drawn from right to left.
    fn header_right(&mut self, ui: &mut Ui, t: &Theme, width: f32) {
        if width >= 640.0 && icon_button(ui, t, look::SETTINGS, &self.tip("Settings", "Settings"), false, None).clicked() {
            self.run(Cmd::Settings);
        }
        if width >= 640.0 && icon_button(ui, t, look::SEARCH, &self.tip("Search everywhere", "Search everywhere"), false, None).clicked() {
            self.run(Cmd::Everywhere);
        }
        if self.root.is_some() {
            ui.add_space(14.0);
            self.run_buttons(ui, t, width);
        }
    }

    /// Remembers where a menu's button is, for `--do "popup name"`.
    fn anchor(&mut self, name: &'static str, r: &egui::Response) {
        if self.popup == name {
            self.popup.clear();
            Popup::open_id(&r.ctx, Popup::default_response_id(r));
        }
    }

    fn main_menu(&mut self, ui: &mut Ui) {
        for (name, items) in MENUS {
            ui.menu_button(*name, |ui| {
                ui.set_min_width(260.0);
                for (text, keys, cmd) in *items {
                    if ui.add(egui::Button::new(*text).shortcut_text(self.keys_of(text, keys))).clicked() {
                        self.run(cmd.clone());
                        ui.close();
                    }
                }
            });
        }
        let more = self.plugin_commands();
        if !more.is_empty() {
            ui.menu_button("Plugins", |ui| {
                ui.set_min_width(260.0);
                for (text, keys, id, n) in more {
                    if ui.add(egui::Button::new(&text).shortcut_text(self.keys_of(&text, &keys))).clicked() {
                        self.run(Cmd::Plugin(id, n));
                        ui.close();
                    }
                }
            });
        }
    }

    fn project_popup(&mut self, ui: &mut Ui, t: &Theme) {
        if look::line(ui, t, Some((look::HOME, t.accent)), "All projects", "", false).clicked() {
            self.run(Cmd::Home);
            ui.close();
        }
        if look::line(ui, t, Some((look::FOLDER, t.muted())), "Open folder…", "", false).clicked() {
            self.run(Cmd::Browse);
            ui.close();
        }
        self.look_around();
        let mut open = None;
        let mut row = |ui: &mut Ui, name: &str, path: &Path, when: &str| {
            let r = look::line(ui, t, None, name, when, false);
            look::tile(ui.painter(), egui::Rect::from_center_size(r.rect.left_center() + vec2(14.0, 0.0), vec2(18.0, 18.0)), name, t);
            if r.on_hover_text(format!("{}\nCtrl+click opens a new window", path.display())).clicked() {
                open = Some((path.to_path_buf(), ui.input(|i| i.modifiers.command)));
            }
        };
        let recent = self.recent();
        if !recent.is_empty() {
            ui.separator();
            look::head(ui, t, "Recent projects");
            for (name, path, when) in recent.iter().take(8) {
                row(ui, name, path, when);
            }
        }
        // A short list leaves room for what Rider knows, used last first.
        let others = self.others();
        let room = 10usize.saturating_sub(recent.len()).min(6);
        if !others.is_empty() && room > 0 {
            ui.separator();
            look::head(ui, t, "On this computer");
            for (name, path) in others.iter().take(room) {
                row(ui, name, path, "");
            }
        }
        if let Some((path, new)) = open {
            if new { self.new_window(&path) } else { self.open_project(&path) }
            ui.close();
        }
    }

    fn branch_popup(&mut self, ui: &mut Ui, t: &Theme) {
        for (i, text, cmd) in [(Icon::Commit, "Commit…", Cmd::Show(Side::Changes)), (Icon::Branch, "Switch branch…", Cmd::PickBranch)] {
            if look::line(ui, t, Some((i, t.muted())), text, "", false).clicked() {
                self.run(cmd);
                ui.close();
            }
        }
        if look::line(ui, t, Some((Icon::Glyph('\u{E896}'), t.muted())), "Pull", "", false).clicked() {
            self.pull();
            ui.close();
        }
        if self.changes.vcs == Some(Vcs::Git) && look::line(ui, t, Some((Icon::Glyph('\u{E898}'), t.muted())), "Push", "", false).clicked() {
            self.push();
            ui.close();
        }
        ui.separator();
        if self.sources(ui, t) {
            ui.close();
        }
    }

    // ---- running ----

    /// Drawn from right to left.
    fn run_buttons(&mut self, ui: &mut Ui, t: &Theme, width: f32) {
        let running = self.running(&self.runs.picked);
        let held = self.debug.session.as_ref().is_some_and(|s| s.paused());
        let any = self.jobs.iter().any(|j| j.pid.is_some());
        let solid = |ui: &mut Ui, i: Icon, tip: &str, quiet: egui::Color32, on: Option<egui::Color32>| {
            let (r, resp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
            let c = match on {
                Some(c) => {
                    let c = crate::theme::filled(c);
                    ui.painter().rect_filled(r, t.small_radius(), if resp.hovered() { c.lerp_to_gamma(t.fg, 0.2) } else { c });
                    t.fg
                }
                None => quiet,
            };
            if on.is_none() && resp.hovered() {
                ui.painter().rect_filled(r, t.small_radius(), t.hover());
            }
            look::icon(ui.painter(), r.center(), 15.0, c, i);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            resp.on_hover_text(tip)
        };
        if solid(ui, Icon::Stop, &self.tip("Stop", "Stop"), t.muted().gamma_multiply(0.5), any.then_some(t.red())).clicked() {
            self.run(Cmd::Stop);
        }
        let (i, does) = match (held, running) {
            (true, _) => (Icon::Play, "Continue"),
            (_, true) => (look::RERUN, if self.runs.debug { "Restart and debug" } else { "Restart" }),
            _ => (Icon::Play, if self.runs.debug { "Debug" } else { "Run" }),
        };
        if solid(ui, i, &self.tip(does, "Run or restart"), t.green(), (running && !held).then_some(t.green())).clicked() {
            self.run(Cmd::Run);
        }
        ui.add_space(4.0);
        let name = self.runs.current().map_or("Add configuration…".to_owned(), |c| {
            let (target, way) = c.parts();
            let what = if way.is_empty() { target.to_owned() } else { format!("{target} · {way}") };
            format!("{} · {}", look::short(&what, 25), MODES[self.runs.debug as usize].1)
        });
        let web = self.runs.current().is_some_and(|c| !c.url.is_empty());
        let lead = if self.runs.debug { look::BUG } else if web { Icon::Glyph('\u{E774}') } else { look::TERMINAL };
        let r = drop(ui, t, Some((lead, if running { t.green() } else { t.muted() })), &name);
        self.anchor("run", &r);
        if self.runs.list.is_empty() {
            if r.clicked() {
                self.run(Cmd::EditRuns);
            }
        } else {
            // Each column is a choice of its own, so it stays open.
            let wide = (ui.ctx().content_rect().width() - 40.0).min(620.0);
            Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_width(wide);
                self.run_popup(ui, t);
            });
        }
        if width >= 560.0 && icon_button(ui, t, look::BUILD, &self.tip("Build", "Build"), false, None).clicked() {
            self.run(Cmd::Build);
        }
    }

    /// What to start, as what, and with or without the debugger.
    fn run_popup(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(now) = self.runs.current().cloned() else { return };
        let (target, way) = now.parts();
        let mut pick = None;
        let mut debug = self.runs.debug;
        let choice = |ui: &mut Ui, text: &str, on: bool, live: bool| {
            let icon = if on { Icon::Glyph('\u{E73E}') } else { Icon::Dot };
            let color = if live { t.green() } else if on { t.accent } else { egui::Color32::TRANSPARENT };
            look::line(ui, t, Some((icon, color)), text, "", on)
        };
        let gap = 14.0;
        let all = ui.available_width() - 2.0 * gap;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let mut lines = vec![];
            let mut column = |ui: &mut Ui, part: f32, title: &str, add: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui_with_layout(vec2(all * part, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(all * part);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        look::head(ui, t, title);
                    });
                    ui.add_space(2.0);
                    ScrollArea::vertical().id_salt(title).max_height(320.0).min_scrolled_height(320.0).auto_shrink([false, true]).show(ui, |ui| add(ui));
                });
                lines.push(ui.cursor().min.x + gap / 2.0);
                ui.add_space(gap);
            };
            column(ui, 0.36, "Target", &mut |ui| {
                for name in self.runs.targets() {
                    let live = self.runs.list.iter().any(|c| c.parts().0 == name && self.running(&c.name));
                    if choice(ui, name, name == target, live).on_hover_text(name).clicked() {
                        pick = self.runs.of_target(name).map(|c| c.name.clone());
                    }
                }
            });
            column(ui, 0.44, "Start as", &mut |ui| {
                for c in self.runs.list.iter().filter(|c| c.parts().0 == target) {
                    let name = if c.parts().1.is_empty() { "Default" } else { c.parts().1 };
                    if choice(ui, name, c.parts().1 == way && c.name == now.name, self.running(&c.name)).on_hover_text(&c.name).clicked() {
                        pick = Some(c.name.clone());
                    }
                }
            });
            let why = self.no_debugging();
            column(ui, 0.2, "Mode", &mut |ui| {
                for (on, (icon, name, tip)) in MODES.into_iter().enumerate() {
                    let on = on == 1;
                    let can = !on || why.is_none();
                    let r = ui.add_enabled_ui(can, |ui| look::line(ui, t, Some((icon, if debug == on { t.accent } else { t.muted() })), name, "", debug == on)).inner;
                    if r.on_hover_text(tip).on_disabled_hover_text(why.as_deref().unwrap_or("")).clicked() {
                        debug = on;
                    }
                }
            });
            let high = ui.min_rect().y_range();
            for x in &lines[..2] {
                ui.painter().vline(*x, high, Stroke::new(1.0, t.border()));
            }
        });
        if debug != self.runs.debug {
            self.runs.debug = debug;
            self.keep_runs();
        }
        // Last, as not everything can be debugged.
        if let Some(name) = pick {
            self.pick_run(&name);
        }
        ui.separator();
        for (i, text, keys, cmd) in [(look::SETTINGS, "Edit configurations…", "", Cmd::EditRuns), (look::BUILD, "Build and other tasks…", "Ctrl+F5", Cmd::PickTask)] {
            if look::line(ui, t, Some((i, t.muted())), text, keys, false).clicked() {
                self.run(cmd);
                ui.close();
            }
        }
    }

    pub fn find_runs(&mut self) {
        if let Some(root) = &self.root {
            self.runs = Runs::load(run::discover(&self.project, root, &self.solution), root);
            self.runs.debug &= self.no_debugging().is_none();
        }
    }

    fn keep_runs(&mut self) {
        if let Some(root) = self.root.clone()
            && let Err(e) = self.runs.save(&root)
        {
            self.error(format!("Can't save the run configurations: {e}"));
        }
    }

    pub fn pick_run(&mut self, name: &str) {
        if self.runs.picked != name {
            self.runs.picked = name.into();
            self.runs.debug &= self.no_debugging().is_none();
            self.keep_runs();
        }
    }

    pub fn edit_runs(&mut self) {
        if self.root.is_none() {
            return self.say("Open a project first");
        }
        let at = self.runs.list.iter().position(|c| c.name == self.runs.picked).unwrap_or(0);
        self.editing = Some(EditRuns { list: self.runs.list.clone(), selected: at, picked: at });
    }

    pub fn runs_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut e) = self.editing.take() else { return };
        let (mut ok, mut no) = (false, false);
        let names = Runs { list: e.list.clone(), ..Runs::default() };
        let r = egui::Modal::new(egui::Id::unique("runs")).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 14)).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 80.0).min(900.0));
            let height = (size.y - 200.0).clamp(200.0, 430.0);
            ui.label(RichText::new("Run configurations").strong().color(t.accent));
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(270.0, height), Layout::top_down(Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if icon_button(ui, t, look::ADD, "New", false, None).clicked() {
                            e.list.push(Config { name: names.free_name("New configuration"), own: true, ..Config::default() });
                            e.selected = e.list.len() - 1;
                        }
                        let now = e.list.get(e.selected).cloned();
                        if ui.add_enabled_ui(now.is_some(), |ui| icon_button(ui, t, look::COPY, "Copy", false, None)).inner.clicked()
                            && let Some(c) = now.clone()
                        {
                            e.list.push(Config { name: names.free_name(&c.name), own: true, target: String::new(), way: String::new(), ..c });
                            e.selected = e.list.len() - 1;
                        }
                        let own = now.is_some_and(|c| c.own);
                        if ui.add_enabled_ui(own, |ui| icon_button(ui, t, look::REMOVE, "Remove. One found in the project goes back to how it was", false, None)).inner.clicked() {
                            e.list.remove(e.selected);
                            e.picked = if e.picked > e.selected { e.picked - 1 } else { e.picked };
                            e.selected = e.selected.min(e.list.len().saturating_sub(1));
                        }
                    });
                    ScrollArea::vertical().id_salt("run list").auto_shrink(false).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        for (n, c) in e.list.iter().enumerate() {
                            let name = if c.name.is_empty() { "(no name)" } else { &c.name };
                            if look::line(ui, t, Some((if c.url.is_empty() { look::TERMINAL } else { Icon::Glyph('\u{E774}') }, t.muted())), name, if c.own { "yours" } else { "" }, n == e.selected).clicked() {
                                e.selected = n;
                            }
                        }
                    });
                });
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.set_height(height);
                    let Some(c) = e.list.get_mut(e.selected) else {
                        ui.label(RichText::new("Nothing here yet. Press + to make one.").color(t.muted()));
                        return;
                    };
                    let before = c.clone();
                    ScrollArea::vertical().id_salt("run form").auto_shrink(false).show(ui, |ui| form(ui, t, c, e.selected));
                    if *c != before {
                        c.own = true;
                    }
                });
            });
            ui.add_space(8.0);
            let bad = e.list.iter().enumerate().find_map(|(n, c)| {
                let twice = e.list[..n].iter().any(|o| o.name == c.name);
                if c.name.trim().is_empty() { Some("A configuration needs a name".to_owned()) } else if twice { Some(format!("Two are called {}", c.name)) } else if c.program.trim().is_empty() { Some(format!("{} has no program", c.name)) } else { None }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(bad.clone().unwrap_or_default()).color(t.yellow()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = ui.add_enabled(bad.is_none(), egui::Button::new(RichText::new("OK").color(t.bg)).fill(t.accent)).clicked();
                    no = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
        });
        if ok {
            let picked = e.list.get(e.picked).map_or(String::new(), |c| c.name.clone());
            self.runs = Runs { list: e.list, picked, debug: self.runs.debug };
            self.keep_runs();
            self.find_runs();
        } else if !no && !r.backdrop_response.clicked() {
            self.editing = Some(e);
        }
    }

    // ---- strips with icons ----

    pub fn left_strip(&mut self, ui: &mut Ui, t: &Theme) {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);
        for (s, i, tip) in [(Side::Files, look::FOLDER, self.tip("Solution and files", "Solution")), (Side::Changes, Icon::Commit, self.tip("Commit", "Commit")), (Side::Data, Icon::Database, self.tip("Databases", "Databases"))] {
            let on = self.sidebar && self.side == s;
            let r = icon_button(ui, t, i, &tip, on, None);
            if s == Side::Changes && !self.changes.status.changes.is_empty() {
                dot(ui, &r, t.yellow());
            }
            if r.clicked() {
                (self.side, self.sidebar) = (s, !on);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(4.0);
            let live = self.jobs.iter().any(|j| j.pid.is_some());
            let errors = self.intel.diags.values().flatten().any(|d| d.severity == 1);
            let mut v = vec![(Bottom::Usages, look::USAGES, self.tip("Usages", ""), None), (Bottom::Problems, look::PROBLEMS, self.tip("Problems", "Problems"), errors.then_some(t.red())), (Bottom::Terminal, look::TERMINAL, self.tip("Terminal", "Terminal"), None), (Bottom::Debug, look::BUG, self.tip("Debug", "Debug panel"), self.debug.session.as_ref().map(|s| if s.paused() { t.yellow() } else { t.green() })), (Bottom::Output, Icon::Play, self.tip("Run", "Run output"), live.then_some(t.green()))];
            if !self.data.connections.is_empty() {
                v.insert(0, (Bottom::Results, look::TABLE, "Query results".to_owned(), None));
            }
            for (b, i, tip, mark) in v {
                let on = self.bottom == Some(b);
                let r = icon_button(ui, t, i, &tip, on, None);
                if let Some(c) = mark {
                    dot(ui, &r, c);
                }
                if r.clicked() {
                    self.bottom = (!on).then_some(b);
                    self.focus_term = !on && b == Bottom::Terminal;
                }
            }
        });
    }

    pub fn status_bar(&mut self, ui: &mut Ui, t: &Theme) {
        ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let muted = |s: &str| RichText::new(s).color(t.muted());
            let path = self.doc().and_then(|d| d.path.clone()).map(|p| self.rel(&p));
            let mut parts = vec![self.solution.name.clone()];
            parts.extend(path.iter().flat_map(|p| p.split(['/', '\\'])).map(str::to_owned));
            parts.retain(|p| !p.is_empty());
            // The right side comes first, the path gets what is left.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                if ui.add(egui::Label::new(muted(&t.name)).sense(Sense::click())).on_hover_text("Change the theme").clicked() {
                    self.run(Cmd::PickTheme);
                }
                if let Some(d) = self.doc() {
                    let (ending, encoding) = d.format();
                    let indent = d.indent_unit();
                    let l = d.line_of(d.cursor);
                    let col = d.cursor - d.rope.line_to_char(l) + 1;
                    let indent = if indent.starts_with('\t') { "Tabs".into() } else { format!("{} spaces", indent.len()) };
                    for s in [indent, encoding.into(), ending.into(), format!("{}:{col}", l + 1)] {
                        ui.label(muted(&s));
                    }
                }
                let s = self.intel_status();
                if !s.is_empty() {
                    ui.label(muted(&s));
                }
                let mut busy: Vec<_> = self.updates.busy().map(|s| (s.to_owned(), None)).into_iter().collect();
                busy.extend(self.intel_busy());
                busy_ui(ui, t, &busy);
                let (text, bad) = self.status.clone();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let font = egui::TextStyle::Small.resolve(ui.style());
                    let wide = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), t.muted()).size().x;
                    // A message keeps some room, however long the path is.
                    let all = ui.available_width();
                    let message = if text.is_empty() { 0.0 } else { (wide(&text) + 20.0).min(0.4 * all) };
                    let room = all - message - if path.is_some() { 30.0 } else { 0.0 };
                    let widths: Vec<f32> = parts.iter().map(|p| wide(p)).collect();
                    let (first, from) = crumbs(&widths, 18.0, wide("…"), room);
                    let mut shown: Vec<&str> = vec![];
                    if first {
                        shown.push(&parts[0]);
                    }
                    if from > first as usize {
                        shown.push("…");
                    }
                    shown.extend(parts[from..].iter().map(String::as_str));
                    let left = ui.cursor().min.x;
                    for (n, p) in shown.iter().enumerate() {
                        if n > 0 {
                            let (r, _) = ui.allocate_exact_size(vec2(8.0, 12.0), Sense::hover());
                            look::icon(ui.painter(), r.center(), 7.0, t.muted(), look::RIGHT);
                        }
                        // Only a name that is too long by itself is cut off.
                        let most = (left + room - ui.cursor().min.x).max(0.0);
                        let r = ui.scope(|ui| {
                            ui.set_max_width(most.max(1.0));
                            ui.add(egui::Label::new(muted(p)).truncate())
                        });
                        if *p == "…" {
                            r.inner.on_hover_text(parts.join(" › "));
                        }
                    }
                    if path.is_some() && icon_small(ui, t, look::TARGET, "Show this file in the solution").clicked() {
                        self.run(Cmd::Reveal);
                    }
                    ui.add_space(12.0);
                    ui.add(egui::Label::new(RichText::new(&text).color(if bad { t.red() } else { t.fg })).truncate()).on_hover_text(&text);
                });
            });
        });
    }

    // ---- the solution ----

    /// Looks again when the solution file changed or a project came or went.
    pub fn follow_solution(&mut self) {
        if self.solution_at.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.solution_at = Instant::now();
        let Some(root) = self.root.clone() else { return };
        let new = solution::Solution::read(&self.project, &root);
        if new != self.solution {
            self.solution = new;
            self.find_runs();
        }
    }

    pub fn solution_panel(&mut self, ui: &mut Ui, t: &Theme) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if let Some(n) = look::views(ui, t, "files", &["Solution", "Files"], self.plain_files as usize) {
                self.plain_files = n == 1;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, t, look::HIDE, "Hide", false, None).clicked() {
                    self.sidebar = false;
                }
                if icon_button(ui, t, look::COLLAPSE, "Close all folders", false, None).clicked() {
                    self.open_dirs.clear();
                    self.open_dirs.extend(self.root.clone());
                }
                if icon_button(ui, t, look::TARGET, "Show the file being edited", false, None).clicked() {
                    self.run(Cmd::Reveal);
                }
            });
        });
        let Some(root) = self.root.clone() else { return };
        let mut rows = vec![];
        let open = std::mem::take(&mut self.open_dirs);
        let s = std::mem::take(&mut self.solution);
        if self.plain_files || s.items.is_empty() {
            solution::folder_rows(&root, 0, &open, &mut |d| self.listed(d), &mut rows);
        } else {
            rows = s.rows(&root, &open, &mut |d| self.listed(d));
        }
        (self.open_dirs, self.solution) = (open, s);

        let active = self.doc().and_then(|d| d.path.clone());
        let h = ui.text_style_height(&egui::TextStyle::Body) + 5.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if let Some(n) = self.scroll_to.take().and_then(|p| rows.iter().position(|r| r.key == p)) {
            area = area.vertical_scroll_offset((n as f32 * h - ui.available_height() / 2.0).max(0.0));
        } else if let Some(n) = self.tree_to {
            area = area.vertical_scroll_offset(n as f32 * h);
        }
        self.tree_to = None;
        let (mut toggle, mut show) = (None, None);
        let seen = area.show_rows(ui, h, rows.len(), |ui, range| {
            for row in &rows[range] {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                let on = active.as_deref() == Some(&row.key);
                if on || r.hovered() || r.context_menu_opened() {
                    ui.painter().rect_filled(rect, t.small_radius(), if on { t.picked() } else { t.hover() });
                }
                let p = ui.painter_at(rect);
                let at = rect.left_center() + vec2(10.0 + row.depth as f32 * 14.0, 0.0);
                let arrow = row.open.is_some();
                if let Some(o) = row.open {
                    look::icon(&p, at, 8.0, t.muted(), if o { look::DOWN } else { look::RIGHT });
                }
                row_icon(&p, at + vec2(18.0, 0.0), row, t);
                let color = match row.what {
                    What::File if files::is_binary(&row.key) => t.muted(),
                    What::Package | What::Dependencies => t.fg.gamma_multiply(0.8),
                    _ => t.fg,
                };
                let body = egui::TextStyle::Body.resolve(ui.style());
                let g = p.text(at + vec2(32.0, 0.0), Align2::LEFT_CENTER, &row.name, body.clone(), color);
                p.text(g.right_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, &row.hint, body, t.faint());
                if r.clicked() {
                    let on_arrow = r.interact_pointer_pos().is_some_and(|q| q.x < at.x + 9.0);
                    if row.what == What::File && !(arrow && on_arrow) {
                        show = Some(row.key.clone());
                    } else if arrow {
                        toggle = Some(row.key.clone());
                    }
                }
                r.context_menu(|ui| self.row_menu(ui, t, row));
            }
        });
        self.tree_top = (seen.state.clamped_offset().y / h).round() as usize;
        if let Some(k) = toggle
            && !self.open_dirs.remove(&k)
        {
            self.open_dirs.insert(k);
        }
        if let Some(p) = show {
            self.open(&p);
        }
    }

    fn listed(&mut self, dir: &Path) -> Vec<(PathBuf, bool)> {
        if !self.listing.get(dir).is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(2)) {
            self.listing.insert(dir.into(), (Instant::now(), files::children(dir)));
        }
        self.listing[dir].1.clone()
    }

    fn row_menu(&mut self, ui: &mut Ui, t: &Theme, row: &Row) {
        ui.set_min_width(220.0);
        let done = |ui: &mut Ui, text: &str| {
            let c = ui.button(text).clicked();
            if c {
                ui.close();
            }
            c
        };
        let (key, real) = (row.key.clone(), matches!(row.what, What::Solution | What::Project | What::Dir | What::File));
        if row.what == What::File && done(ui, "Open") {
            self.open(&key);
        }
        if row.what == What::Project {

            let runs: Vec<String> = self.runs.list.iter().map(|c| c.name.clone()).filter(|n| *n == row.name || n.starts_with(&format!("{}: ", row.name))).collect();
            for n in runs {
                if done(ui, &format!("Run {n}")) {
                    self.pick_run(&n);
                    self.run(Cmd::Run);
                }
            }
            let root = self.root.clone().unwrap_or_default();
            for task in self.project.row_tasks(&root, &key, &row.name) {
                if done(ui, &task.name) {
                    self.start(task);
                }
            }
            if done(ui, "Edit project file") {
                self.open(&key);
            }
            ui.separator();
        }
        if real {
            let dir = if matches!(row.what, What::Dir | What::Solution) { key.clone() } else { key.parent().unwrap_or(&key).to_path_buf() };
            if let Some(menu) = self.class_menu().map(str::to_owned)
                && done(ui, &menu)
            {
                self.create_class(&dir);
            }
            if done(ui, "New file…") {
                self.naming = Some((Naming::NewFile(dir.clone()), String::new()));
            }
            if self.has_templates() && done(ui, "New from template…") {
                self.create_from_template(&dir);
            }
            if done(ui, "New folder…") {
                self.naming = Some((Naming::NewFolder(dir.clone()), String::new()));
            }
            ui.separator();
            if done(ui, "Copy path") {
                ui.ctx().copy_text(key.display().to_string());
            }
            if done(ui, "Show in file manager") {
                self.show_in_folder(&key);
            }
        }
        if matches!(row.what, What::Dir | What::File) {
            ui.separator();
            if done(ui, "Rename…") {
                self.naming = Some((Naming::File(key.clone()), row.name.clone()));
            }
            if choice_button(ui, t, "Delete…", true) {
                self.ask = Some(Ask::Delete(key));
                ui.close();
            }
        }
        if !real {
            ui.label(RichText::new(&row.hint).color(t.muted()));
        }
    }

    pub fn reveal(&mut self) {
        let (Some(p), Some(root)) = (self.doc().and_then(|d| d.path.clone()), self.root.clone()) else { return };
        if !p.starts_with(&root) {
            return self.say("This file is not in the project");
        }
        self.solution.reveal(&root, &p, &mut self.open_dirs);
        (self.side, self.sidebar, self.scroll_to) = (Side::Files, true, Some(p));
    }

    // ---- files ----

    pub fn relist(&mut self) {
        self.listing.clear();
        self.reindex();
        self.refresh_changes();
    }

    pub fn make(&mut self, path: &Path, dir: bool) {
        if path.exists() {
            return self.error(format!("{} already exists", path.display()));
        }
        let r = if dir { fs::create_dir_all(path) } else { path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::File::create_new(path).map(std::mem::drop)) };
        match r {
            Ok(()) => {
                self.relist();
                self.open_dirs.extend(path.parent().map(Path::to_path_buf));
                if !dir {
                    self.open(path);
                }
            }
            Err(e) => self.error(format!("Can't make {}: {e}", path.display())),
        }
    }

    pub fn rename_file(&mut self, from: &Path, name: &str) {
        let to = from.with_file_name(name);
        // On Windows this also is how one changes only the case of a name.
        if to.exists() && !same(&to, from) {
            return self.error(format!("{name} already exists"));
        }
        match fs::rename(from, &to) {
            Ok(()) => {
                for d in &mut self.docs {
                    if let Some(rest) = d.path.as_ref().and_then(|p| p.strip_prefix(from).ok()).map(Path::to_path_buf) {
                        d.moved(if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) });
                    }
                }
                self.relist();
            }
            Err(e) => self.error(format!("Can't rename it: {e}")),
        }
    }

    pub fn delete(&mut self, path: &Path) {
        if !crate::sys::recycle(path) {
            return self.error(format!("{} could not be moved to the recycle bin", path.display()));
        }
        let gone: Vec<u64> = self.docs.iter().filter(|d| d.path.as_ref().is_some_and(|p| p.starts_with(path))).map(|d| d.id).collect();
        for id in gone {
            self.close(id, true);
        }
        self.say(format!("{} is in the recycle bin", path.file_name().unwrap_or_default().to_string_lossy()));
        self.relist();
    }

    pub fn show_in_folder(&mut self, path: &Path) {
        let r = if cfg!(windows) && path.is_file() { command("explorer").arg(format!("/select,{}", path.display())).spawn() } else { command(if cfg!(windows) { "explorer" } else { "xdg-open" }).arg(path).spawn() };
        if let Err(e) = r {
            self.error(format!("Can't open the file manager: {e}"));
        }
    }

    pub fn new_window(&mut self, folder: &Path) {
        if let Err(e) = std::env::current_exe().and_then(|exe| command(exe).arg(folder).spawn()) {
            self.error(format!("Can't open another window: {e}"));
        }
    }

    // ---- where one was before ----

    pub fn follow_place(&mut self) {
        let Some((path, line)) = self.doc().and_then(|d| Some((d.path.clone()?, d.line_of(d.cursor)))) else { return };
        match self.nav.get_mut(self.nav_at) {
            Some((p, l)) if *p == path && l.abs_diff(line) < 12 => *l = line,
            _ => {
                self.nav.truncate(self.nav_at + 1);
                self.nav.push((path, line));
                if self.nav.len() > 100 {
                    self.nav.remove(0);
                }
                self.nav_at = self.nav.len() - 1;
            }
        }
    }

    pub fn travel(&mut self, back: bool) {
        let to = if back { self.nav_at.checked_sub(1) } else { Some(self.nav_at + 1) };
        if let Some((n, (p, line))) = to.and_then(|n| Some((n, self.nav.get(n)?.clone()))) {
            self.nav_at = n;
            self.goto(&p, line, 0);
        }
    }
}

fn dot(ui: &Ui, r: &egui::Response, c: egui::Color32) {
    ui.painter().circle_filled(r.rect.right_top() + vec2(-6.0, 6.0), 3.0, c);
}

fn icon_small(ui: &mut Ui, t: &Theme, i: Icon, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
    look::icon(ui.painter(), r.center(), 11.0, if resp.hovered() { t.accent } else { t.muted() }, i);
    resp.on_hover_text(tip)
}

/// Which parts of a path fit: whether the first does, and from which one on
/// the rest does. What is between them becomes "…". The last always stays.
fn crumbs(widths: &[f32], gap: f32, dots: f32, room: f32) -> (bool, usize) {
    let n = widths.len();
    let sum = |w: &[f32]| w.iter().map(|w| w + gap).sum::<f32>();
    if n < 2 || sum(widths) - gap <= room {
        return (false, 0);
    }
    let fits = |from: usize, before: f32| before + dots + gap + sum(&widths[from..]) - gap <= room;
    if let Some(from) = (2..n).find(|from| fits(*from, widths[0] + gap)) {
        return (true, from);
    }
    (false, n - 1)
}

/// The first thing that goes on in the background with its bar, and how many
/// more there are. For a row from right to left.
pub fn busy_ui(ui: &mut Ui, t: &Theme, all: &[(String, Option<f32>)]) {
    let Some((what, part)) = all.first() else { return };
    let short = if what.chars().count() > 50 { what.chars().take(49).chain(['…']).collect() } else { what.clone() };
    let r = ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if all.len() > 1 {
            ui.label(RichText::new(format!("+{}", all.len() - 1)).color(t.muted()));
        }
        let (r, _) = ui.allocate_exact_size(vec2(90.0, 4.0), Sense::hover());
        let (from, to) = if let Some(part) = part {
            (r.left(), r.left() + part * r.width())
        } else {
            // How far it is isn't known, so a piece runs through again and again.
            ui.ctx().request_repaint_after(Duration::from_millis(30));
            let piece = 0.35 * r.width();
            let turn = (ui.input(|i| i.time) / 1.4).fract() as f32;
            let from = r.left() - piece + turn * (r.width() + piece);
            (from.max(r.left()), (from + piece).min(r.right()))
        };
        ui.painter().rect_filled(r, 2.0, t.hover());
        ui.painter().rect_filled(egui::Rect::from_x_y_ranges(from..=to, r.y_range()), 2.0, t.accent);
        ui.label(RichText::new(short).color(t.muted()));
    });
    // On top of the text, which would keep the pointer to itself.
    ui.interact(r.response.rect, ui.scope_id().with("busy"), Sense::hover()).on_hover_ui(|ui| {
        for (what, part) in all {
            ui.label(part.map_or(what.clone(), |p| format!("{what} ({:.0}%)", p * 100.0)));
        }
        ui.label(RichText::new("You can go on working").color(t.muted()));
    });
}

fn row_icon(p: &egui::Painter, at: Pos2, row: &Row, t: &Theme) {
    match row.what {
        What::Solution => look::icon(p, at, 14.0, t.accent, look::SOLUTION),
        What::Group | What::Dir => look::icon(p, at, 14.0, if row.what == What::Group { t.accent } else { t.muted() }, look::FOLDER),
        What::Project if row.key.extension().is_some_and(|e| e == "sqlproj") => look::icon(p, at, 14.0, t.ansi[6], Icon::Database),

        What::Project => {
            // Cargo.toml and the like look like the language they are for.
            let own = crate::language::project_file(&row.key).filter(|_| crate::language::of_file(&row.key).is_none()).and_then(|p| Some(format!("a.{}", p.languages.first()?.ending)));
            look::file_icon(p, at, own.as_deref().map_or(&row.key, Path::new), t, true)
        }
        What::Dependencies => look::icon(p, at, 13.0, t.muted(), look::USAGES),
        What::Package => look::icon(p, at, 13.0, t.muted(), look::PACKAGE),
        What::File => look::file_icon(p, at, &row.key, t, false),
    }
}

/// The fields of one configuration.
fn form(ui: &mut Ui, t: &Theme, c: &mut Config, id: usize) {
    let wide = ui.available_width() - 10.0;
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.border());
    let field = |ui: &mut Ui, name: &str, value: &mut String, hint: &str, lines: usize| {
        ui.label(RichText::new(name).color(t.muted()));
        let e = if lines > 1 { TextEdit::multiline(value).desired_rows(lines) } else { TextEdit::singleline(value) };
        ui.add(e.id_salt((id, name)).hint_text(hint).desired_width(wide));
        ui.add_space(4.0);
    };
    field(ui, "Name", &mut c.name, "", 1);
    field(ui, "Program", &mut c.program, "dotnet, or the path of a program", 1);
    field(ui, "Arguments", &mut c.args, "", 1);
    let mut v = run::split(&c.args);
    if c.program == "dotnet" && v.first().is_some_and(|a| a == "run" || a == "watch") {
        let mut watch = v[0] == "watch";
        if crate::theme::plain(ui).checkbox(&mut watch, "Reload when files change (dotnet watch)").changed() {
            if watch {
                v.splice(0..1, ["watch", "--non-interactive", "run"].map(str::to_owned));
            } else {
                let n = v.iter().position(|a| a == "run").unwrap_or(0);
                v.splice(0..=n, ["run".to_owned()]);
            }
            c.args = run::join(&v);
        }
        ui.add_space(4.0);
    }
    field(ui, "Working folder", &mut c.dir, "the project's folder", 1);
    field(ui, "Run this first", &mut c.before, "a build command, for example", 1);
    field(ui, "Open in the browser once it listens", &mut c.url, "https://localhost:5001", 1);
    field(ui, "Environment, one NAME=value per line", &mut c.env, "ASPNETCORE_ENVIRONMENT=Development", 3);
    crate::theme::plain(ui).checkbox(&mut c.keep, "A program of its own: it stays open when Codex closes, and shows no output here");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_loses_its_middle() {
        let w = [50.0; 5];
        let at = |room| crumbs(&w, 10.0, 8.0, room);
        assert_eq!(at(290.0), (false, 0));
        assert_eq!(at(289.0), (true, 2));
        assert_eq!(at(200.0), (true, 3));
        assert_eq!(at(130.0), (true, 4));
        assert_eq!(at(100.0), (false, 4));
        assert_eq!(at(-5.0), (false, 4));
        assert_eq!(crumbs(&[50.0], 10.0, 8.0, 5.0), (false, 0));
    }
}
