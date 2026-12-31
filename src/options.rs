//! The settings window. A change counts at once, in every open Codex.

use crate::{
    app::{App, Cmd, MENUS, Msg, choice_button},
    config::{self, Config},
    gallery, keys,
    look::{self, Icon, icon_button},
    plugins::{self, Plugin},

    theme::Theme,
};
use eframe::egui::{self, Align, Event, Key, Layout, Modifiers, Popup, Rect, RichText, ScrollArea, Sense, Slider, Stroke, TextEdit, Ui, pos2, vec2};
use std::{path::PathBuf, sync::mpsc::Sender};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Projects,
    Look,
    Editor,

    Keys,
    Build,
    Data,
    Plugins,
    Updates,
}

impl Page {
    pub const ALL: [(Self, &str, Icon); 8] = [
        (Self::Projects, "Projects", look::HOME),
        (Self::Look, "Appearance", look::THEME),
        (Self::Editor, "Editor", Icon::Glyph('\u{E70F}')),

        (Self::Keys, "Keybinds", Icon::Glyph('\u{E765}')),
        (Self::Build, "Build and terminal", look::BUILD),
        (Self::Data, "Databases", Icon::Database),
        (Self::Plugins, "Plugins", Icon::Glyph('\u{EA86}')),
        (Self::Updates, "Updates", look::RERUN),
    ];
}

pub struct Options {
    pub page: Page,
    pub query: String,
    pub draft: Config,
    pub note: (String, bool),
    /// The command whose new keybind is being pressed.
    listening: Option<String>,
    /// What was pressed for it, while Ctrl is still held for a second step.
    first: Option<String>,
    database: (String, String),
    pub plugins: Vec<Plugin>,
    /// The one that is looked at.
    pub plugin: Option<gallery::Open>,
    /// What the list of plugins is searched for.
    pub find: String,
    /// No space for the list and a plugin beside each other.
    pub narrow: bool,
    /// Something behind this window wants to be seen.
    pub done: bool,
    themes: Vec<String>,
}

/// Draws rows, and only those that match what was searched for.
pub struct Form<'a> {
    pub t: &'a Theme,
    pub query: String,
    /// The page's name, shown above its first row in a search.
    pub head: Option<&'static str>,
    pub rows: usize,
    /// A text field has the keyboard, so what is in it isn't finished.
    typing: bool,
}

impl Form<'_> {
    pub fn fits(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.query.split_whitespace().all(|w| text.contains(w))
    }

    fn row<R>(&mut self, ui: &mut Ui, title: &str, note: &str, add: impl FnOnce(&mut Self, &mut Ui) -> R) -> Option<R> {
        if !self.fits(&format!("{title} {note}")) {
            return None;
        }
        self.rows += 1;
        if let Some(h) = self.head.take() {
            self.title(ui, h);
        }
        let wide = ui.available_width();
        let left = (wide * 0.5).max(wide - 380.0);
        let r = ui.horizontal(|ui| {
            // A name alone stands in the middle, beside what it names.
            let (high, layout) = if note.is_empty() { (26.0, Layout::left_to_right(Align::Center)) } else { (0.0, Layout::top_down(Align::Min)) };
            ui.allocate_ui_with_layout(vec2(left, high), layout, |ui| {
                ui.set_width(left);
                ui.set_min_height(high);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(title);
                if !note.is_empty() {
                    ui.add(egui::Label::new(RichText::new(note).small().color(self.t.muted())).wrap());
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                add(self, ui)
            })
            .inner
        });
        ui.add_space(8.0);
        Some(r.inner)
    }

    pub fn title(&self, ui: &mut Ui, text: &str) {
        ui.add_space(if self.rows > 1 { 10.0 } else { 0.0 });
        ui.label(RichText::new(text).strong().color(self.t.accent2));
        ui.add_space(6.0);
    }

    pub fn switch(&mut self, ui: &mut Ui, title: &str, note: &str, on: &mut bool) {
        let t = self.t;
        self.row(ui, title, note, |_, ui| switch(ui, t, title, on));
    }

    pub fn choice(&mut self, ui: &mut Ui, title: &str, note: &str, value: &mut String, all: &[(&str, &str)]) {
        let t = self.t;
        self.row(ui, title, note, |_, ui| {
            let now = all.iter().find(|a| a.0 == *value).map_or(value.as_str(), |a| a.1).to_owned();
            let d = look::drop(ui, t, None, &now);
            Popup::menu(&d).width(230.0).show(|ui| {
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (v, name) in all {
                        if look::line(ui, t, None, name, "", v == value).clicked() {
                            *value = (*v).to_owned();
                            ui.close();
                        }
                    }
                });
            });
        });
    }

    /// A line of text. `browse` is asked when the button for a file is pressed.
    pub fn text(&mut self, ui: &mut Ui, title: &str, note: &str, value: &mut String, hint: &str, browse: Option<&mut dyn FnMut()>) {
        let t = self.t;
        self.row(ui, title, note, |f, ui| {
            let mut wide = f32::min(340.0, ui.available_width());
            if let Some(b) = browse {
                if icon_button(ui, t, look::FOLDER, "Choose a file", false, None).clicked() {
                    b();
                }
                wide -= 34.0;
            }
            let r = ui.add(TextEdit::singleline(value).id_salt(title).hint_text(hint).desired_width(wide));
            f.typing |= r.has_focus();
        });
    }

    /// A colour to pick or to write.
    fn colour(&mut self, ui: &mut Ui, title: &str, note: &str, value: &mut String) {
        self.row(ui, title, note, |f, ui| {
            let c = master::Rgb::typed(value);
            let mut rgb = c.map_or([128; 3], |c| [c.0, c.1, c.2]);
            if crate::theme::plain(ui).color_edit_button_srgb(&mut rgb).changed() {
                *value = master::Rgb(rgb[0], rgb[1], rgb[2]).hex();
            }
            let color = if c.is_some() { f.t.fg } else { f.t.red() };
            let r = ui.add(TextEdit::singleline(value).id_salt(title).text_color(color).desired_width(90.0));
            f.typing |= r.has_focus();
        });
    }

    fn number(&mut self, ui: &mut Ui, title: &str, note: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>) {
        self.row(ui, title, note, |_, ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(40.0, 180.0);
            crate::theme::plain(ui).add(Slider::new(value, range).step_by(1.0).custom_formatter(|n, _| ((n * 10.0).round() / 10.0).to_string()));
        });
    }
}

pub fn switch(ui: &mut Ui, t: &Theme, name: &str, on: &mut bool) -> bool {
    let (r, mut resp) = ui.allocate_exact_size(vec2(34.0, 18.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let at = ui.ctx().animate_bool(resp.id, *on);
    ui.painter().rect_filled(r, 9.0, if *on { t.accent } else { crate::theme::mix(t.bg, t.fg, if resp.hovered() { 0.32 } else { 0.24 }) });
    ui.painter().circle_filled(pos2(r.min.x + 9.0 + at * 16.0, r.center().y), 6.0, if *on { t.bg } else { t.fg });
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), 11.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, name));
    resp.changed()
}

/// Keys as small caps. True when clicked.
fn caps(ui: &mut Ui, t: &Theme, text: &str, listening: bool) -> bool {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let shown = if listening { "press the new keys, Esc to stop" } else if text.is_empty() { "none" } else { text };
    let parts: Vec<&str> = if listening || text.is_empty() { vec![shown] } else { text.split_inclusive(", ").flat_map(|s| s.split('+')).collect() };
    let g: Vec<_> = parts.iter().map(|p| ui.painter().layout_no_wrap((*p).to_owned(), font.clone(), if listening { t.accent } else if text.is_empty() { t.faint() } else { t.fg })).collect();
    let wide: f32 = g.iter().map(|g| g.size().x + 18.0).sum();
    let (r, resp) = ui.allocate_exact_size(vec2(wide, 24.0), Sense::click());
    let mut x = r.min.x;
    for g in g {
        let c = Rect::from_min_size(pos2(x, r.min.y + 1.0), vec2(g.size().x + 14.0, 22.0));
        if !text.is_empty() || listening {
            ui.painter().rect(c, t.small_radius(), if resp.hovered() { t.picked() } else { t.hover() }, Stroke::new(1.0, if listening || resp.hovered() { t.accent } else { t.border() }), egui::StrokeKind::Inside);
        }
        x += g.size().x + 18.0;
        ui.painter().galley(c.center() - g.size() / 2.0, g, t.fg);
    }
    resp.on_hover_text("Click to change").clicked()
}

/// Lets people pick a file for the setting of this name.
pub fn picker(tx: &Sender<Msg>, ctx: &egui::Context, what: &str) -> impl FnMut() + use<> {
    let (tx, ctx, what) = (tx.clone(), ctx.clone(), what.to_owned());
    move || {
        let (tx, ctx, what) = (tx.clone(), ctx.clone(), what.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::PickedFile(what, crate::sys::pick_file()));
            ctx.request_repaint();
        });
    }
}

/// How a command is called in the settings file.
pub fn id(label: &str) -> &str {
    label.trim_end_matches('…')
}

impl App {
    pub fn open_options(&mut self, page: Page) {
        // Another window may have changed something a moment ago.
        self.reload_config();
        self.options = Some(Options { page, query: String::new(), draft: self.cfg.clone(), note: Default::default(), listening: None, first: None, database: Default::default(), plugins: plugins::all(&self.cfg.plugin_settings), plugin: None, find: String::new(), narrow: false, done: false, themes: self.theme_root.list() });
    }

    /// Follows the file: other windows write it, and people do.
    pub fn reload_config(&mut self) {
        self.config_stamp = config::stamp();
        match config::load() {
            (c, None) => self.apply_config(c),
            (_, Some(e)) => self.error(e),
        }
    }

    /// Makes changed settings count.
    fn apply_config(&mut self, new: Config) {
        let old = std::mem::replace(&mut self.cfg, new);
        let c = &self.cfg;
        if old.font != c.font {
            crate::app::load_font(&self.ctx, c);
        }
        let own = crate::theme::Own::of(c);
        let look = own != crate::theme::Own::of(&old);
        if look {
            self.live.change(own);
        }
        if look || old.interface_size != c.interface_size {
            self.live.theme.apply(&self.ctx, c.interface_size);
        }
        let tools = |c: &Config| (c.no_help.clone(), c.programs.clone());
        let (tools, data, plugins) = (tools(&old) != tools(c), old.databases != c.databases, (&old.plugins, &old.plugin_settings) != (&c.plugins, &c.plugin_settings));
        if tools {
            self.run(Cmd::RestartIntel);
        }
        if data {
            self.load_connections();
        }

        if plugins {
            self.load_plugins();
        }
    }

    /// Changes one or more settings and writes them down.
    pub fn set_config(&mut self, new: Config) -> Result<(), String> {
        config::save(&new)?;
        self.config_stamp = config::stamp();
        self.apply_config(new);
        Ok(())
    }

    /// The keybind of a command now, given its usual one.
    pub fn keys_of(&self, label: &str, usual: &str) -> String {
        self.cfg.keys.get(id(label)).cloned().unwrap_or_else(|| usual.to_owned())
    }

    /// "Build (Ctrl+Shift+B)": for a button that does what `label` says.
    pub fn tip(&self, text: &str, label: &str) -> String {
        let usual = MENUS.iter().flat_map(|m| m.1).find(|e| id(e.0) == label).map_or("", |e| e.1);
        let k = self.keys_of(label, usual);
        if k.is_empty() { text.to_owned() } else { format!("{text} ({k})") }
    }

    pub fn options_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut o) = self.options.take() else { return };
        // Questions and names come first, on top of this window.
        let busy = self.ask.is_some() || self.naming.is_some() || self.palette_open();
        if let Some(command) = o.listening.clone() {
            let pressed = ctx.input_mut(|i| {
                let k = i.events.iter().find_map(|e| match e {
                    Event::Key { key, pressed: true, modifiers, .. } if !keys::is_held(*key) => Some((*modifiers, Some(*key))),
                    Event::MouseWheel { modifiers, .. } if command == keys::ZOOM.0 => Some((*modifiers, None)),
                    _ => None,
                });
                i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_)));
                k
            });
            match pressed {
                Some((Modifiers::NONE, Some(Key::Escape))) => (o.listening, o.first) = (None, None),
                Some((m, None)) if let Some(keys) = keys::wheel_name(m) => {
                    o.listening = None;
                    self.give_keys(&mut o, &command, &keys);
                }
                Some(_) if command == keys::ZOOM.0 => o.note = ("Hold Ctrl, Alt or Shift and turn the mouse wheel".into(), true),
                Some((m, Some(k))) if keys::usable(m, k) => {
                    let keys = keys::name(m, k);
                    match o.first.take() {
                        Some(first) => {
                            o.listening = None;
                            self.give_keys(&mut o, &command, &format!("{first}, {keys}"));
                        }
                        None => o.first = Some(keys),
                    }
                }
                // Let go without a second step, as almost always.
                None if o.first.is_some() && ctx.input(|i| i.modifiers.is_none()) => {
                    o.listening = None;
                    let keys = o.first.take().unwrap_or_default();
                    self.give_keys(&mut o, &command, &keys);
                }
                Some(_) => o.note = ("A keybind needs Ctrl or Alt, or one of F1 to F12".into(), true),
                None => {}
            }
        }
        let mut close = !busy && !Popup::is_any_open(ctx) && o.listening.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        // Back to the other plugins first.
        if close && o.narrow && o.page == Page::Plugins && o.query.trim().is_empty() && o.plugin.take().is_some() {
            close = false;
        }
        let mut act: Option<Cmd> = None;
        let mut typing = false;
        let screen = ctx.content_rect().size();
        let r = egui::Modal::new(egui::Id::unique("options")).frame(t.popup_frame(Stroke::new(t.shared.border, t.border()), t.radius(), 14)).show(ctx, |ui| {
            ui.set_width((screen.x - 60.0).min(1180.0));
            let height = (screen.y - 150.0).clamp(180.0, 620.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").strong().size(self.cfg.interface_size + 2.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close |= icon_button(ui, t, look::CLOSE, "Close (Esc)", false, None).clicked();
                    ui.add(TextEdit::singleline(&mut o.query).id_salt("find a setting").hint_text("Search the settings").desired_width(250.0));
                });
            });
            ui.add_space(8.0);
            // In a small window only the icons are left of the pages.
            let side = if ui.available_width() < 700.0 { 34.0 } else { 200.0 };
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(side, height), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(side);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (p, name, i) in Page::ALL {
                        let on = o.page == p && o.query.trim().is_empty();
                        let r = look::line(ui, t, Some((i, if on { t.accent } else { t.muted() })), if side < 100.0 { "" } else { name }, "", on);
                        if (if side < 100.0 { r.on_hover_text(name) } else { r }).clicked() {
                            (o.page, o.listening, o.plugin) = (p, None, None);
                            o.first = None;
                            o.query.clear();
                            o.note.0.clear();
                        }
                    }
                });
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_height(height);
                    let q = o.query.trim().to_lowercase();
                    let mut f = Form { t, query: q.clone(), head: None, rows: 0, typing: false };
                    let page = if q.is_empty() { Some(o.page) } else { None };
                    // It scrolls its list and what is beside it by itself.
                    if page == Some(Page::Plugins) {
                        return self.plugins_page(ui, &mut f, &mut o, &mut act);
                    }
                    ScrollArea::vertical().id_salt(("options", page.map(|p| p as u8))).auto_shrink(false).show(ui, |ui| {
                        // What a row is for stays close to its name.
                        ui.set_max_width(ui.available_width().min(760.0));
                        for (p, name, _) in Page::ALL.into_iter().filter(|p| page.is_none_or(|o| o == p.0)) {
                            f.head = page.is_none().then_some(name);
                            self.options_page(ui, &mut f, &mut o, p, &mut act);
                        }
                        if f.rows == 0 && !q.is_empty() {
                            ui.label(RichText::new("No setting is called that").color(t.muted()));
                        }
                    });
                    typing = f.typing;
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&o.note.0).small().color(if o.note.1 { t.yellow() } else { t.muted() }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::app::flat(ui, RichText::new("Open the settings file").small().color(t.muted())).clicked() {
                        act = Some(Cmd::SettingsFile);
                        close = true;
                    }
                });
            });
        });
        close |= !busy && !Popup::is_any_open(ctx) && r.backdrop_response.clicked();
        close |= std::mem::take(&mut o.done);
        // Not while a slider moves or a path is being typed.
        if o.draft != self.cfg && (close || (!typing && !ctx.input(|i| i.pointer.any_down()))) {
            if let Err(e) = self.set_config(o.draft.clone()) {
                o.note = (e.clone(), true);
                self.error(e);
                o.draft = self.cfg.clone();
                // Stays open, so that the reason can be read.
                close = false;
            }
        }
        if !close {
            self.options = Some(o);
        } else {
            self.focus_editor = true;
        }
        if let Some(a) = act {
            self.run(a);
        }
    }

    /// A picked file for the setting of this name.
    pub fn picked_file(&mut self, what: &str, path: PathBuf) {
        let Some(o) = &mut self.options else { return };
        let p = path.to_string_lossy().into_owned();
        match what {
            "font" => o.draft.font = p,


            "shell" => o.draft.shell = p,
            "database" => {
                if o.database.0.is_empty() {
                    o.database.0 = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                }
                o.database.1 = p;
            }
            // A plugin's own setting, or its server.
            name => match name.strip_prefix("set ") {
                Some(key) => _ = o.draft.plugin_settings.insert(key.to_owned(), p),
                None => _ = o.draft.programs.insert(name.to_owned(), p),
            },
        }
    }

    fn give_keys(&mut self, o: &mut Options, command: &str, keys: &str) {
        let mut lost = None;
        for (label, usual, ..) in self.all_keys() {
            let now = o.draft.keys.get(id(&label)).cloned().unwrap_or_else(|| usual.clone());
            if id(&label) != command && keys::clash(&now, keys) {
                o.draft.keys.insert(id(&label).to_owned(), String::new());
                lost = Some(id(&label).to_owned());
            }
            if id(&label) == command {
                if keys == usual { o.draft.keys.remove(command) } else { o.draft.keys.insert(command.to_owned(), keys.to_owned()) };
            }
        }
        o.note = lost.map_or_else(Default::default, |l| (format!("{keys} was the keybind of \"{l}\", which has none now"), true));
    }

    /// (command, usual keys, menu) of everything that can have a keybind.
    fn all_keys(&self) -> Vec<(String, String, String)> {
        let mut v: Vec<_> = MENUS.iter().flat_map(|(m, e)| e.iter().map(|e| (e.0.to_owned(), e.1.to_owned(), (*m).to_owned()))).collect();
        v.push((keys::ZOOM.0.into(), keys::ZOOM.1.into(), "Mouse".into()));
        v.extend(self.plugins.iter().flat_map(|p| p.commands.iter().map(|c| (format!("{}: {}", p.name, c.name), c.keys.clone(), "Plugins".to_owned()))));
        v
    }

    fn options_page(&mut self, ui: &mut Ui, f: &mut Form, o: &mut Options, page: Page, act: &mut Option<Cmd>) {
        let t = f.t;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let pick = |what: &str| picker(&tx, &ctx, what);
        let c = &mut o.draft;
        match page {
            Page::Projects => {
                f.choice(ui, "Open another project", "Ctrl+click on a project always takes a new window", &mut c.open_in, &config::OPEN_IN);
                f.choice(ui, "Start with", "When Codex is opened without a folder", &mut c.start, &config::START);
                f.switch(ui, "Open the files from last time", "Each project remembers its tabs", &mut c.reopen_files);
                f.switch(ui, "Ask before stopping programs", "When you close Codex while something it started still runs. Otherwise they stop with it", &mut c.ask_running);
            }
            Page::Look => {
                let all: Vec<(&str, &str)> = [("", self.shared_name())].into_iter().chain(o.themes.iter().map(|n| (n.as_str(), n.as_str()))).collect();
                f.choice(ui, "Theme", "Only of Codex. Each can be changed in Sanctum's settings", &mut c.theme, &all);
                f.choice(ui, "Background", "What is seen behind the code", &mut c.background, &crate::theme::BACKGROUNDS);
                if c.background != "solid" {
                    let mut on = c.opacity.is_some();
                    f.switch(ui, "Own opacity", "Otherwise it is as the theme says", &mut on);
                    let mut percent = (c.opacity.unwrap_or(self.live.theme.shared.window()) * 100.0).round().clamp(20.0, 100.0);
                    if on {
                        f.number(ui, "Opacity", "In percent. At 100 nothing shows through", &mut percent, 20.0..=100.0);
                    }
                    c.opacity = on.then_some(percent / 100.0);
                }
                f.choice(ui, "Icon", "Of Codex, in its top bar and on the taskbar while it is open", &mut c.icon, &crate::theme::ICONS);
                f.number(ui, "Size of code", "", &mut c.font_size, 8.0..=40.0);
                f.number(ui, "Size of everything else", "Menus, lists and tabs", &mut c.interface_size, 8.0..=24.0);
                f.choice(ui, "When tabs don't fit", "Of the open files", &mut c.tabs, &config::TABS);
                f.number(ui, "Widest tab", "Longer names are cut off. The whole name shows under the mouse", &mut c.tab_most, 80.0..=600.0);
                f.text(ui, "Font", "A .ttf file. Empty: JetBrains Mono", &mut c.font, "JetBrains Mono", Some(&mut pick("font")));
                if f.query.is_empty() {
                    f.title(ui, "Caret");
                }
                f.choice(ui, "Colour", "Of the caret, the line where typed text goes", &mut c.caret.colour, &crate::theme::CARETS);
                if c.caret.colour == "custom" {
                    f.colour(ui, "Custom colour", "Of the caret, such as #b4b4b4", &mut c.caret.custom);
                }
                f.switch(ui, "Flashing", "Otherwise the caret is always there", &mut c.caret.blink);
            }
            Page::Editor => {
                f.number(ui, "Scroll speed", "Lines of code for each notch of the mouse wheel. Lists and the terminal follow", &mut c.scroll_lines, 1.0..=20.0);
                f.switch(ui, "Suggest while typing", "Otherwise only with the keybind for \"Complete\"", &mut c.auto_complete);
                f.switch(ui, "Explain a name when it is clicked", "How it is written, its comment and where it is from. Problems are always explained under the mouse", &mut c.hover_info);
                f.switch(ui, "Line numbers", "", &mut c.line_numbers);
                f.switch(ui, "Highlight the current line", "", &mut c.current_line);
                f.switch(ui, "Indentation guides", "Thin lines that show which block a line belongs to", &mut c.indent_guides);
                f.switch(ui, "Blueprints above code", "In headers of Unreal projects: how many Blueprints mention a class or function", &mut c.blueprint_notes);
                let mut tab = c.tab_width as f32;
                f.number(ui, "Width of a tab", "How wide it looks. New lines follow the style of the file", &mut tab, 1.0..=8.0);
                c.tab_width = tab as usize;

                f.switch(ui, "Save when leaving the window", "Saves every changed file as soon as another program is in front", &mut c.autosave);
                f.switch(ui, "Remove spaces at the end of lines when saving", "Except in Markdown, where they mean something", &mut c.trim_spaces);
                f.switch(ui, "End files with a new line when saving", "", &mut c.final_newline);
            }

            Page::Build => {

                f.choice(ui, "Terminal", "For new terminals", &mut c.shell, &[("powershell.exe", "Windows PowerShell"), ("pwsh.exe", "PowerShell 7"), ("cmd.exe", "Command prompt"), ("wsl.exe", "Linux (WSL)")]);
                f.text(ui, "Terminal command", "Or any other program, with its arguments", &mut c.shell, "powershell.exe", Some(&mut pick("shell")));
                if self.root.is_some() && f.row(ui, "Run configurations", "Of this project", |_, ui| ui.button("Edit…").clicked()) == Some(true) {
                    *act = Some(Cmd::EditRuns);
                }
            }
            Page::Keys => self.keys_page(ui, f, o),
            Page::Data => {
                let mut gone = None;
                for (name, value) in &c.databases {
                    // What a connection string holds isn't for everyone to see.
                    let kind = if value.contains('=') { "A server. Its connection string is in the settings file" } else { value.as_str() };
                    if f.row(ui, name, kind, |_, ui| choice_button(ui, t, "Remove", true)) == Some(true) {
                        gone = Some(name.clone());
                    }
                }
                if let Some(g) = gone {
                    c.databases.remove(&g);
                }
                if f.query.is_empty() {
                    ui.label(RichText::new("Those in a project's appsettings files are found by themselves.").small().color(t.muted()));
                    ui.add_space(12.0);
                }
                f.row(ui, "Add a database: its name", "", |_, ui| ui.add(TextEdit::singleline(&mut o.database.0).id_salt("db name").desired_width(ui.available_width().min(340.0))));
                f.row(ui, "Its SQLite file or connection string", "Kept as plain text in config.toml on this computer", |_, ui| {
                    if icon_button(ui, t, look::FOLDER, "Choose a file", false, None).clicked() {
                        pick("database")();
                    }
                    let hidden = o.database.1.contains('=');
                    ui.add(TextEdit::singleline(&mut o.database.1).id_salt("db value").password(hidden).desired_width(ui.available_width().min(306.0)));
                });
                let ready = !o.database.0.trim().is_empty() && !o.database.1.trim().is_empty() && !o.draft.databases.contains_key(o.database.0.trim());
                if f.row(ui, "", "", |_, ui| ui.add_enabled(ready, egui::Button::new("Add this database")).clicked()) == Some(true) {
                    let (n, v) = std::mem::take(&mut o.database);
                    o.draft.databases.insert(n.trim().into(), v.trim().into());
                }
            }
            Page::Plugins => self.plugins_page(ui, f, o, act),
            Page::Updates => {
                let (note, button) = self.version_note();
                let (name, does) = button.unwrap_or(("Check for updates", None));
                if f.row(ui, concat!("Version ", env!("CARGO_PKG_VERSION")), &note, |_, ui| ui.add_enabled(does.is_some(), egui::Button::new(name)).clicked()) == Some(true) {
                    *act = does;
                }
                f.switch(ui, "Check for updates automatically", "Shows a notice when there is a new version. Nothing is installed before you say so", &mut c.updates);
            }
        }
    }

    fn keys_page(&mut self, ui: &mut Ui, f: &mut Form, o: &mut Options) {
        let t = f.t;
        let mut menu = String::new();
        let mut set: Option<(String, String)> = None;
        for (label, usual, m) in self.all_keys() {
            let name = id(&label).to_owned();
            let now = o.draft.keys.get(&name).cloned().unwrap_or_else(|| usual.clone());
            if !f.fits(&format!("{name} {now} {m}")) {
                continue;
            }
            if menu != m && f.query.is_empty() {
                f.title(ui, &m);
                menu = m;
            }
            // The row has matched already, also by its keys.
            let q = std::mem::take(&mut f.query);
            f.row(ui, &name, "", |_, ui| {
                let changed = o.draft.keys.contains_key(&name);
                if changed && icon_button(ui, t, Icon::Glyph('\u{E7A7}'), &format!("Back to {}", if usual.is_empty() { "none" } else { &usual }), false, None).clicked() {
                    set = Some((name.clone(), usual.clone()));
                }
                if !now.is_empty() && crate::app::flat(ui, RichText::new("×").color(t.muted())).on_hover_text("No keybind").clicked() {
                    set = Some((name.clone(), String::new()));
                }
                if caps(ui, t, &now, o.listening.as_ref() == Some(&name)) {
                    (o.listening, o.first) = (Some(name.clone()), None);
                    o.note.0.clear();
                }
            });
            f.query = q;
        }
        if let Some((name, keys)) = set {
            self.give_keys(o, &name, &keys);
        }
    }
}
