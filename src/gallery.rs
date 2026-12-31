//! Settings > Plugins: a list with a card for each plugin, and beside it all
//! that the picked one does.

use crate::{
    app::{App, Cmd},
    home::Naming,
    look::{self, icon_button},
    options::{Form, Options, Page, picker},
    plugins::{self, Ask, LANGUAGE, Plugin},
    syntax::{Lang, PALETTES, Palette},
    theme::Theme,
    vcs,
};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextStyle, Ui, UiBuilder, pos2, text::LayoutJob, vec2};
use std::path::PathBuf;

const HIGH: f32 = 74.0;
const GAP: f32 = 6.0;


/// The plugin whose page is open.
pub struct Open {
    id: String,
    /// A folder may have the name of one that comes with Codex.
    built_in: bool,
    /// Whether its language server is there, looked up once.
    found: bool,
}

impl Open {
    fn is(&self, p: &Plugin) -> bool {
        self.id == p.id && self.built_in == p.built_in
    }
}

enum Press {
    Open,
    Switch(bool),
}

/// The picture of a plugin, if it has one that can be read.
#[derive(Clone)]
struct Logo(Option<egui::TextureHandle>);

/// Its picture, its letters in the colour of its language, or its initials.
fn badge(ui: &Ui, r: Rect, plugin: &Plugin, t: &Theme) {
    let (p, ctx) = (ui.painter(), ui.ctx());
    let key = egui::Id::unique(("logo", &plugin.id, plugin.built_in));
    // Read once. Looking for plugins again forgets them.
    let logo = ctx.data(|d| d.get_temp::<Logo>(key)).unwrap_or_else(|| {
        let picture = plugin.logo().and_then(|b| eframe::icon_data::from_png_bytes(&b).ok()).filter(|i| i.width.max(i.height) <= 1024);
        let l = Logo(picture.map(|i| {
            let smooth = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
            ctx.load_texture(format!("logo of {}", plugin.id), egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba), smooth)
        }));
        ctx.data_mut(|d| d.insert_temp(key, l.clone()));
        l
    });
    if let Some(l) = &logo.0 {
        let size = l.resolution_vec2();
        p.image(l.id(), Rect::from_center_size(r.center(), size * (r.width() / size.max_elem())), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        return;
    }
    match plugin.languages.iter().find_map(|l| l.icon.as_ref()) {
        Some((text, color)) => {
            let c = t.ansi[*color];
            p.rect(r, r.width() * 0.22, c.gamma_multiply(0.18), Stroke::new(1.0, c), StrokeKind::Inside);
            p.text(r.center(), Align2::CENTER_CENTER, text, FontId::monospace(r.width() * 0.42), c);
        }
        None => look::tile(p, r, &plugin.name, t),
    }
}

/// Small labels in a row, on more lines if they need them.
fn chips<'a>(ui: &mut Ui, t: &Theme, all: impl IntoIterator<Item = &'a str>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for text in all {
            chip(ui, t, text);
        }
    });
}

fn chip(ui: &mut Ui, t: &Theme, text: &str) {
    let g = ui.painter().layout_no_wrap(text.to_owned(), TextStyle::Small.resolve(ui.style()), t.muted());
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(14.0, 6.0), Sense::hover());
    ui.painter().rect_filled(r, r.height() / 2.0, t.hover());
    ui.painter().galley(r.center() - g.size() / 2.0, g, t.muted());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// A box with a tick.
fn check(ui: &mut Ui, t: &Theme, name: &str, on: &mut bool) -> bool {
    let (r, mut resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let edge = if *on || resp.hovered() || resp.has_focus() { t.accent } else { t.muted() };
    ui.painter().rect(r, 4.0, if *on { t.accent } else { Color32::TRANSPARENT }, Stroke::new(1.0, edge), StrokeKind::Inside);
    if *on {
        let c = r.center();
        ui.painter().add(egui::Shape::line(vec![c + vec2(-4.0, 0.2), c + vec2(-1.2, 3.2), c + vec2(4.2, -3.2)], Stroke::new(2.0, t.bg)));
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, name));
    resp.on_hover_text(if *on { "Switch it off" } else { "Switch it on" }).changed()
}

/// What a plugin is, beside its name. A language stands out.
fn tag(ui: &mut Ui, t: &Theme, text: &str) {
    let color = if text == LANGUAGE { t.accent } else { t.muted() };
    let g = ui.painter().layout_no_wrap(text.to_owned(), TextStyle::Small.resolve(ui.style()), color);
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(14.0, 4.0), Sense::hover());
    ui.painter().rect_filled(r, r.height() / 2.0, color.gamma_multiply(0.18));
    ui.painter().galley(r.center() - g.size() / 2.0, g, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// One plugin in the list, as wide as the list.
fn card(ui: &mut Ui, t: &Theme, p: &Plugin, mut on: bool, picked: bool) -> Option<Press> {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HIGH), Sense::click());
    if !ui.is_rect_visible(r) {
        return None;
    }
    let bad = !p.problem.is_empty();
    let edge = if picked || resp.has_focus() { t.accent } else { t.border() };
    let fill = if picked { t.picked() } else if resp.hovered() { t.hover() } else { t.see_through(t.surface()) };
    ui.painter().rect(r, t.small_radius(), fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, picked, &p.name));
    let mut press = resp.clicked().then_some(Press::Open);
    let r = r.shrink2(vec2(12.0, 10.0));
    let tile = Rect::from_center_size(pos2(r.min.x + 20.0, r.center().y), vec2(40.0, 40.0));
    badge(ui, tile, p, t);
    let (x, right) = (tile.max.x + 12.0, r.max.x - 52.0);
    let line = |text: &str, style: TextStyle, color: Color32, width: f32, rows: usize| {
        let mut j = LayoutJob::simple(text.to_owned(), style.resolve(ui.style()), color, width);
        j.wrap.max_rows = rows;
        ui.painter().layout_job(j)
    };
    let tags = p.brings();
    let name = line(&p.name, TextStyle::Body, t.fg, right - x - if tags.is_empty() { 0.0 } else { 110.0 }, 1);
    let (about, color) = if bad { (&p.problem, t.red()) } else { (&p.about, t.muted()) };
    let about = line(about, TextStyle::Small, color, right - x, 2);
    let y = r.center().y - (name.size().y + 3.0 + about.size().y) / 2.0;
    let (after, high) = (x + name.size().x + 8.0, name.size().y);
    ui.painter().galley(pos2(x, y), name, t.fg);
    ui.painter().galley(pos2(x, y + high + 3.0), about, color);
    // Children of their own leave alone where the next card goes. They come
    // after the card, so a click on them isn't one on the card.
    let beside = Rect::from_min_max(pos2(after, y), pos2(right, y + high));
    let mut row = ui.new_child(UiBuilder::new().max_rect(beside).layout(Layout::left_to_right(Align::Center)));
    row.shrink_clip_rect(beside.expand2(vec2(0.0, 4.0)));
    row.spacing_mut().item_spacing.x = 6.0;
    tags.into_iter().for_each(|b| tag(&mut row, t, b));
    let end = Rect::from_min_max(pos2(right, r.min.y), r.max);
    let mut end = ui.new_child(UiBuilder::new().max_rect(end).layout(Layout::right_to_left(Align::Center)));
    if (!bad || on) && check(&mut end, t, &p.name, &mut on) {
        press = Some(Press::Switch(on));
    }
    press
}
/// A name on the left and what belongs to it on the right.
fn part(ui: &mut Ui, t: &Theme, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(120.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(120.0);
            ui.label(RichText::new(name).color(t.muted()));
        });
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    });
    ui.add_space(10.0);
}

impl App {
    /// The list with a search on the left, what is picked in it on the right.
    pub fn plugins_page(&mut self, ui: &mut Ui, f: &mut Form, o: &mut Options, act: &mut Option<Cmd>) {
        let t = f.t;
        let all = self.sections(o);
        // Found by the search of all settings: only the cards that fit.
        if !f.query.is_empty() {
            let fit: Vec<_> = all.into_iter().map(|(title, v)| (title, v.into_iter().filter(|p| f.fits(&format!("plugin {}", p.words()))).collect::<Vec<_>>())).filter(|s| !s.1.is_empty()).collect();
            if !fit.is_empty() {
                f.rows += 1;
                if let Some(h) = f.head.take() {
                    f.title(ui, h);
                }
                if self.cards(ui, t, o, &fit) {
                    o.query.clear();
                    o.page = Page::Plugins;
                }
            }
            return;
        }
        f.rows += 1;
        let words = o.find.trim().to_lowercase();
        let fit: Vec<_> = all.iter().map(|(title, v)| (*title, v.iter().filter(|p| words.split_whitespace().all(|w| p.words().contains(w))).cloned().collect::<Vec<_>>())).filter(|s| !s.1.is_empty()).collect();
        let (room, high) = (ui.available_width(), ui.available_height());
        o.narrow = room < 620.0;
        // There is always one to look at, if there is space for it.
        let shown = |o: &Options| o.plugin.as_ref().and_then(|open| fit.iter().flat_map(|s| &s.1).find(|p| open.is(p))).cloned();
        if !o.narrow && shown(o).is_none() {
            o.plugin = fit.first().and_then(|s| s.1.first()).map(|p| self.look_into(p));
        }
        let list = if o.narrow { room } else { (room * 0.53).clamp(340.0, 480.0) };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if !o.narrow || o.plugin.is_none() {
                egui::Frame::new().fill(t.see_through(t.bg)).stroke(Stroke::new(1.0, t.border())).corner_radius(t.radius()).inner_margin(10).show(ui, |ui| {
                    ui.set_width(list - 22.0);
                    ui.set_height(high - 22.0);
                    ui.vertical(|ui| {
                        self.list_head(ui, t, o);
                        ui.add_space(8.0);
                        ScrollArea::vertical().id_salt("plugins").auto_shrink(false).show(ui, |ui| {
                            ui.set_width(ui.available_width() - 8.0);
                            if fit.is_empty() {
                                ui.label(RichText::new("No plugin fits that").color(t.muted()));
                            }
                            self.cards(ui, t, o, &fit);
                        });
                    });
                });
            }
            let Some(p) = shown(o) else { return };
            if !o.narrow {
                ui.add_space(20.0);
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if o.narrow && crate::app::flat(ui, RichText::new("‹ All plugins").color(t.accent)).clicked() {
                    o.plugin = None;
                    return;
                }
                ScrollArea::vertical().id_salt(("plugin", &p.id)).auto_shrink(false).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    self.plugin_page(ui, f, o, &p, act);
                });
            });
        });
    }

    /// Those that are on first. Languages lead both parts.
    fn sections(&self, o: &Options) -> [(&'static str, Vec<Plugin>); 2] {
        let mut all = o.plugins.clone();
        all.sort_by_key(|p| (!p.is_language(), !p.framework, p.source.is_none(), p.name.to_lowercase()));
        let (on, off) = all.into_iter().partition(|p| is_on(o, p));
        [("Enabled", on), ("Disabled", off)]
    }

    fn list_head(&mut self, ui: &mut Ui, t: &Theme, o: &mut Options) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let wide = ui.available_width() - 3.0 * 32.0;
            ui.add(TextEdit::singleline(&mut o.find).id_salt("find a plugin").hint_text("Search the plugins").desired_width(wide));
            if icon_button(ui, t, look::ADD, "Make a new plugin", false, None).clicked() {
                self.naming = Some((Naming::Plugin, String::new()));
            }
            if icon_button(ui, t, look::FOLDER, "Open the folder", false, None).clicked() {
                let _ = std::fs::create_dir_all(plugins::dir());
                self.show_in_folder(&plugins::dir());
            }
            if icon_button(ui, t, look::RERUN, "Look again, after changing a plugin", false, None).clicked() {
                ui.data_mut(|d| d.remove_by_type::<Logo>());
                o.plugins = plugins::all(&self.cfg.plugin_settings);
                o.plugin = None;
                self.load_plugins();
            }
        });
    }

    /// The cards under their titles. True when one was picked.
    fn cards(&self, ui: &mut Ui, t: &Theme, o: &mut Options, all: &[(&'static str, Vec<Plugin>)]) -> bool {
        let mut picked = false;
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, (title, list)) in all.iter().enumerate() {
            ui.add_space(if n > 0 { 10.0 } else { 0.0 });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(*title).strong().color(t.accent2));
                ui.label(RichText::new(list.len().to_string()).color(t.muted()));
            });
            ui.add_space(6.0);
            for p in list {
                match card(ui, t, p, is_on(o, p), o.plugin.as_ref().is_some_and(|x| x.is(p))) {
                    Some(Press::Open) => (o.plugin, picked) = (Some(self.look_into(p)), true),
                    Some(Press::Switch(on)) => o.switch_plugin(p, on),

                    None => {}
                }
                ui.add_space(GAP);
            }
        }
        picked
    }
    fn look_into(&self, p: &Plugin) -> Open {
        let run = p.server.as_ref().map(|s| self.cfg.programs.get(&s.name).unwrap_or(&s.run)).or(p.source.as_ref().map(|s| &s.run));
        let found = run.is_some_and(|r| find_program(&vcs::at_home(r).to_string_lossy()).is_some());
        Open { id: p.id.clone(), built_in: p.built_in, found }
    }

    /// Everything about one plugin.
    fn plugin_page(&mut self, ui: &mut Ui, f: &mut Form, o: &mut Options, p: &Plugin, act: &mut Option<Cmd>) {
        let t = f.t;
        // Its text, if it isn't a file in the folder.
        let text = plugins::BUILT_IN.iter().find(|b| p.built_in && b.0 == p.id);
        let found = o.plugin.as_ref().is_some_and(|x| x.found);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            badge(ui, r, p, t);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(&p.name).strong().size(self.cfg.interface_size + 5.0)).wrap());
                ui.horizontal(|ui| {

                    p.brings().into_iter().for_each(|b| tag(ui, t, b));
                });
            });
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let mut on = is_on(o, p);

            if p.problem.is_empty() || on {
                let changed = check(ui, t, &p.name, &mut on);
                if changed | ui.add(egui::Label::new("Enabled").sense(Sense::click())).clicked() {
                    o.switch_plugin(p, if changed { on } else { !on });
                }
                ui.add_space(8.0);
            }
            if let Some((_, text, _)) = text {
                if ui.button("Look at its file").clicked() {
                    self.show_text(&format!("{} plugin.json", p.id), text, Lang::Json);
                    self.at_home = false;
                    o.done = true;
                }
            } else {
                if ui.button("Edit its file").clicked() {
                    *act = Some(Cmd::File(plugins::dir().join(&p.id).join("plugin.json")));
                    self.at_home = false;
                    o.done = true;
                }
                if icon_button(ui, t, look::FOLDER, "Open its folder", false, None).clicked() {
                    self.show_in_folder(&plugins::dir().join(&p.id));
                }
            }
        });
        ui.add_space(12.0);
        if !p.about.is_empty() {
            ui.add(egui::Label::new(RichText::new(&p.about).color(t.muted())).wrap());
            ui.add_space(14.0);
        }
        if !p.problem.is_empty() {
            ui.add(egui::Label::new(RichText::new(format!("Can't be used: {}", p.problem)).color(t.red())).wrap());
            ui.add_space(10.0);
        }
        self.plugin_settings(ui, f, o, p);
        if !p.languages.is_empty() {
            let all: Vec<_> = p.languages.iter().map(|l| format!(".{}", l.ending)).collect();
            part(ui, t, "Files", |ui| chips(ui, t, all.iter().map(|s| s.as_str())));
        }
        let missing = p.server.as_ref().map(|s| (format!("{} wasn't found, so there is no code help", s.name), &s.get)).or(p.source.as_ref().map(|s| (format!("{} wasn't found", s.run), &s.get)));
        if let Some((what, get)) = missing.filter(|_| !found) {
            part(ui, t, "Missing", |ui| {
                ui.label(RichText::new(what).color(t.yellow()));
                if !get.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(get).small().monospace());
                        if icon_button(ui, t, look::COPY, "Copy this command. It installs the program", false, None).clicked() {
                            ui.ctx().copy_text(get.clone());
                            o.say("Copied. Run it in a terminal");
                        }
                    });
                }
            });
        }
        if let Some(j) = &p.project {
            part(ui, t, "Projects", |ui| _ = ui.label(format!("Folders with {}", j.signs().join(" or "))));
            let tasks = j.labels();
            if !tasks.is_empty() {
                part(ui, t, "Build and run", |ui| chips(ui, t, tasks.iter().map(|s| s.as_str())));
            }
        }
        if p.languages.iter().any(|l| l.debug) {
            part(ui, t, "Debugging", |ui| _ = ui.label("Breakpoints, steps and variables"));
        }
        if !p.commands.is_empty() {
            part(ui, t, "Commands", |ui| chips(ui, t, p.commands.iter().map(|c| c.name.as_str())));
        }
        if !p.snippets.is_empty() && !p.built_in {
            part(ui, t, "Snippets", |ui| chips(ui, t, p.snippets.iter().map(|c| c.key.as_str())));
        }
        let programs = p.programs();
        if !programs.is_empty() {
            part(ui, t, "Programs", |ui| {
                chips(ui, t, programs.iter().copied());
                if text.is_none() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("It can do whatever these programs can. Switch it on only if you know where it is from").small().color(t.muted()));
                }
            });
        }
    }

    /// What its file asks for, after what everyone with a server has.
    fn plugin_settings(&self, ui: &mut Ui, f: &mut Form, o: &mut Options, p: &Plugin) {
        if p.languages.is_empty() && p.server.is_none() && p.settings.is_empty() {
            return;
        }
        let t = f.t;
        ui.label(RichText::new("Settings").strong().color(t.accent2));
        ui.add_space(6.0);
        let c = &mut o.draft;
        if let Some(s) = &p.server {
            let mut on = !c.no_help.contains(&p.id);
            f.switch(ui, "Code help", "Suggestions, errors, definitions and usages", &mut on);
            if on { c.no_help.remove(&p.id) } else { c.no_help.insert(p.id.clone()) };
            let mut path = c.programs.get(&s.name).cloned().unwrap_or_default();
            f.text(ui, &s.name, "The program behind it", &mut path, &s.run, Some(&mut picker(&self.tx, &self.ctx, &s.name)));
            keep(&mut c.programs, &s.name, path, "");
        }
        if !p.languages.is_empty() {
            let mut v = c.code_colours.get(&p.id).filter(|n| Palette::by_name(n).is_some()).cloned().unwrap_or_else(|| p.palette.name().into());
            f.choice(ui, "Colours of code", "Of the files below", &mut v, &PALETTES);
            keep(&mut c.code_colours, &p.id, v, p.palette.name());
        }
        for s in &p.settings {
            let key = format!("{}.{}", p.id, s.key);
            let mut v = c.plugin_settings.get(&key).unwrap_or(&s.usual).clone();
            match &s.ask {
                Ask::Switch => {
                    let mut on = v == "true";
                    f.switch(ui, &s.name, &s.about, &mut on);
                    v = on.to_string();
                }
                Ask::Text => f.text(ui, &s.name, &s.about, &mut v, "", None),
                Ask::File => f.text(ui, &s.name, &s.about, &mut v, &s.usual, Some(&mut picker(&self.tx, &self.ctx, &format!("set {key}")))),
                Ask::Choice(all) => f.choice(ui, &s.name, &s.about, &mut v, &all.iter().map(|a| (a.0.as_str(), a.1.as_str())).collect::<Vec<_>>()),
            }
            keep(&mut c.plugin_settings, &key, v, &s.usual);
        }
        ui.add_space(4.0);
        ui.label(RichText::new("What it does").strong().color(t.accent2));
        ui.add_space(6.0);
    }
}

/// Writes down only what isn't as usual.
fn keep(all: &mut plugins::Answers, key: &str, value: String, usual: &str) {
    if value.trim() == usual { all.remove(key) } else { all.insert(key.to_owned(), value) };
}

fn is_on(o: &Options, p: &Plugin) -> bool {
    o.draft.plugin_on(&p.id, p.built_in) && (p.built_in || !plugins::taken(&p.id))
}

impl Options {
    fn say(&mut self, text: &str) {
        self.note = (text.into(), false);
    }

    fn switch_plugin(&mut self, p: &Plugin, on: bool) {

        self.draft.switch_plugin(&p.id, p.built_in, on);
    }
}

/// Where a program is that is started by name.
fn find_program(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    let with = |p: PathBuf| [format!("{}{}", p.display(), std::env::consts::EXE_SUFFIX).into(), p].into_iter().find(|p: &PathBuf| p.is_file());
    if name.is_empty() {
        return None;
    }
    if name.contains(['/', '\\']) {
        return with(name.into());
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|d| with(d.join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_found_by_name_or_place() {
        // Cargo runs these tests, so it is there.
        let at = find_program("cargo").unwrap();
        assert!(at.is_absolute());
        assert_eq!(find_program(&at.to_string_lossy()), Some(at));
        assert_eq!((find_program(""), find_program("there-is-no-such-program")), (None, None));
    }
}
