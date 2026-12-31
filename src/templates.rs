//! New files from templates. Plugins bring the templates and, for a framework,
//! the classes one can build on. One window asks for the name, the class and the
//! template, and shows what comes out.

use crate::{
    app::{App, Msg},
    files,
    json::Json,
    language::Reader,
    look,
    plugins::{Plugin, fill, list, text},
    project::Kind,
    syntax::{self, Lang, Palette, State, Tok},
    theme::Theme,
};
use eframe::egui::{self, Align, Color32, Frame, Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, text::{LayoutJob, TextFormat}, vec2};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

/// The most classes that a search lists.
const MOST: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    pub name: String,
    pub about: String,
    /// The classes it is for, with all that build on them. Empty: any folder.
    bases: Vec<String>,
    /// Not for these, nor for what builds on them.
    not: Vec<String>,
    /// Name and text of each file it makes.
    files: Vec<(String, String)>,
}

impl Template {
    pub fn read(j: &Json) -> Result<Vec<Self>, String> {
        let mut v = vec![];
        for t in j.get("templates").arr() {
            let name = text(t, "name");
            // A list has one line in each text, which reads better in JSON.
            let body = |f: &Json| f.get("text").str().map_or_else(|| list(f, "text").iter().map(|l| format!("{l}\n")).collect(), str::to_owned);
            let files: Vec<_> = t.get("files").arr().iter().map(|f| (text(f, "name"), body(f))).collect();
            if name.is_empty() || files.is_empty() || files.iter().any(|f| f.0.is_empty()) {
                return Err("A template needs a \"name\", and \"files\" that have one too".into());
            }
            v.push(Self { name, about: text(t, "about"), bases: list(t, "for"), not: list(t, "not_for"), files });
        }
        Ok(v)
    }

    /// How far up the class is that it is for. `chain` is a class and all above it.
    fn rank(&self, chain: &[String]) -> Option<usize> {
        if self.not.iter().any(|n| chain.contains(n)) {
            return None;
        }
        chain.iter().position(|c| self.bases.contains(c))
    }

    /// The files it makes, in full.
    fn make(&self, spot: &Spot, words: &[(&str, String)]) -> Vec<(PathBuf, String)> {
        // What starts with an empty placeholder starts with nothing.
        self.files.iter().map(|(name, text)| (spot.folder(name).join(fill(name, words)), fill(text, words).trim_start_matches('\n').to_owned())).collect()
    }

    /// Whether the name ends up in code, so that it has to be fit for it.
    fn names_code(&self) -> bool {
        self.files.iter().any(|f| f.1.contains("{name}"))
    }

    fn endings(&self) -> impl Iterator<Item = &str> {
        self.files.iter().filter_map(|f| f.0.rsplit_once('.')).map(|f| f.1)
    }
}

/// Something that a new file can build on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Base {
    pub name: String,
    pub about: String,
    pub include: String,
    pub module: String,
    /// Itself and all above it.
    chain: Vec<String>,
}

/// The classes that a framework offers, and what its menu calls that.
#[derive(Clone, Debug, PartialEq)]
pub struct Classes {
    pub menu: String,
    common: Vec<Base>,
    more: Vec<Base>,
}

impl Classes {
    pub fn read(j: &Json) -> Result<Option<Self>, String> {
        let j = j.get("classes");
        if j.is_null() {
            return Ok(None);
        }
        let read = |k: &str| -> Vec<Base> {
            let one = |b: &Json| {
                let name = text(b, "name");
                Base { chain: [name.clone()].into_iter().chain(list(b, "is")).collect(), name, about: text(b, "about"), include: text(b, "include"), module: text(b, "module") }
            };
            j.get(k).arr().iter().map(one).collect()
        };
        let c = Self { menu: text(j, "menu"), common: read("common"), more: read("more") };
        if c.menu.is_empty() || c.common.is_empty() || c.all().any(|b| b.name.is_empty()) {
            return Err("\"classes\" need a \"menu\", and \"common\" ones that each have a \"name\"".into());
        }
        Ok(Some(c))
    }

    fn all(&self) -> impl Iterator<Item = &Base> {
        self.common.iter().chain(&self.more)
    }
}

/// A class that was found in code.
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub name: String,
    pub parent: String,
    pub module: String,
    pub include: String,
}

/// Where new files go, and what templates can say about that place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    /// What to call it, where there is a choice.
    pub name: String,
    pub headers: PathBuf,
    pub sources: PathBuf,
    /// Leads from a source to its header.
    pub from_source: String,
    pub module: String,
    /// The modules that it can use already, as its file lists them.
    pub rules: String,
    pub api: String,
    pub copyright: String,
}

/// Ways to place new files, which one suits best, and why.
pub type Places = (Vec<Spot>, usize, String);

impl Spot {
    fn folder(&self, name: &str) -> &Path {
        if name.ends_with(".h") { &self.headers } else { &self.sources }
    }

    /// The module of a class that this place doesn't say it uses.
    fn lacks<'a>(&self, b: &'a Base) -> Option<&'a str> {
        let known = b.module.is_empty() || b.module == self.module || ["Core", "CoreUObject", "Engine"].contains(&b.module.as_str());
        (!known && !self.rules.contains(&format!("\"{}\"", b.module))).then_some(&b.module)
    }

    fn words(&self, name: &str, base: Option<&Base>) -> Vec<(&'static str, String)> {
        let parent = base.map_or("", |b| &b.name);
        let above = parent.strip_prefix('U').filter(|_| parent != "UInterface").map_or(String::new(), |p| format!(" : public I{p}"));
        vec![
            ("{name}", name.to_owned()),
            ("{parent}", parent.to_owned()),
            // Actors begin with an A, everything else with a U.
            ("{prefix}", parent.chars().take(1).collect()),
            ("{include}", base.map_or(String::new(), |b| b.include.clone())),
            ("{interface_parent}", above),
            ("{header}", format!("{}{name}.h", self.from_source)),
            ("{module}", self.module.clone()),
            ("{api}", self.api.clone()),
            ("{copyright}", self.copyright.clone()),
        ]
    }
}

/// A class and all above it. What isn't known is guessed by its first letter.
fn chain(name: &str, found: &HashMap<&str, &str>, listed: &Classes) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    let mut at = name;
    while v.len() < 50 {
        if let Some(b) = listed.all().find(|b| b.name == at) {
            v.extend(b.chain.iter().cloned());
            return v;
        }
        v.push(at.to_owned());
        let Some(p) = found.get(at) else { break };
        at = p;
    }
    if at.starts_with('A') {
        v.push("AActor".into());
    }
    v.push("UObject".into());
    v
}

/// How well a class fits what was typed. Its first letter needn't be.
fn score(query: &str, name: &str) -> Option<i32> {
    let bare = name.get(1..).unwrap_or("");
    let one = |n: &str| {
        let starts = n.get(..query.len()).is_some_and(|s| s.eq_ignore_ascii_case(query));
        files::fuzzy(query, n).map(|s| s + if starts { 40 } else { 0 } + if starts && n.len() == query.len() { 100 } else { 0 })
    };
    one(name).max(one(bare))
}

/// The window, from the menu until the files are there.
pub struct Create {
    /// Ways to place the files, the one in use, and why it was taken.
    spots: Vec<Spot>,
    spot: usize,
    why: String,
    by_hand: bool,
    /// Without them there are only templates.
    classes: Option<Classes>,
    /// Classes of the project itself.
    own: Vec<Class>,
    query: String,
    /// The query changed, so its best answer is taken.
    typed: bool,
    /// The less common ones are shown.
    more: bool,
    /// Puts the keyboard on the name.
    focus: bool,
    /// What a search found, and what it was made for.
    found: Option<((String, usize), Vec<Base>)>,
    /// What the new file builds on.
    base: Option<Base>,
    templates: Vec<Template>,
    template: usize,
    name: String,
    /// Which file is shown.
    view: usize,
    problem: String,
}

impl Create {
    fn new((spots, spot, why): Places, classes: Option<Classes>) -> Self {
        Self { spots, spot, why, by_hand: false, classes, own: vec![], query: String::new(), typed: false, more: false, focus: true, found: None, base: None, templates: vec![], template: 0, name: String::new(), view: 0, problem: String::new() }
    }
}

/// Classes of the engine in use. Looked up once, since it takes seconds.
#[derive(Default)]
pub struct Known {
    engine: PathBuf,
    list: Arc<Vec<Class>>,
    busy: bool,
}

/// Plugins that count in this project. Those of a framework don't elsewhere.
fn here<'a>(plugins: &'a [Arc<Plugin>], project: &'a Kind) -> impl Iterator<Item = &'a Template> {
    plugins.iter().filter(move |p| !p.framework || matches!(project, Kind::Plugin { plugin, .. } if plugin.id == p.id)).flat_map(|p| &p.templates)
}

impl App {
    /// What the menu of a folder calls the window with the classes.
    pub fn class_menu(&self) -> Option<&str> {
        let Kind::Plugin { plugin, .. } = &self.project else { return None };
        plugin.classes.as_ref().map(|c| c.menu.as_str())
    }

    /// Templates for any folder. In a project, only for files it has already.
    fn plain_templates(&self) -> impl Iterator<Item = &Template> {
        let all = self.project == Kind::Folder;
        let has = |e: &str| self.index.iter().any(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e)));
        here(&self.plugins, &self.project).filter(move |t| t.bases.is_empty() && (all || t.endings().any(has)))
    }

    pub fn has_templates(&self) -> bool {
        self.plain_templates().next().is_some()
    }

    fn places(&self, dir: &Path) -> Result<Places, String> {
        match &self.project {
            Kind::Plugin { file, .. } if self.project.reader() == Some(Reader::Unreal) => crate::unreal::places(dir, file, &self.index),
            _ => Ok((vec![Spot { headers: dir.into(), sources: dir.into(), ..Spot::default() }], 0, String::new())),
        }
    }

    pub fn create_from_template(&mut self, dir: &Path) {
        // Without a module in Unreal, plain files can still go anywhere.
        let mut spot = self.places(dir).ok().and_then(|p| p.0.into_iter().next_back()).unwrap_or_default();
        (spot.headers, spot.sources, spot.from_source) = (dir.into(), dir.into(), String::new());
        let templates: Vec<_> = self.plain_templates().cloned().collect();
        self.creating = Some(Create { templates, ..Create::new((vec![spot], 0, String::new()), None) });
    }

    pub fn create_class(&mut self, dir: &Path) {
        let Kind::Plugin { plugin, .. } = &self.project else { return };
        let Some(classes) = plugin.classes.clone() else { return };
        let places = match self.places(dir) {
            Ok(s) => s,
            Err(e) => return self.error(e),
        };
        if self.project.reader() == Some(Reader::Unreal) {
            let (index, module) = (self.index.clone(), places.0[0].module.clone());
            self.background(move || Msg::Classes(None, crate::unreal::own_classes(&index, &module), true));
            if let Some(engine) = self.project.fact(crate::language::ENGINE).map(PathBuf::from) {
                self.read_engine(engine);
            }
        }
        let first = classes.common[0].clone();
        let mut c = Create::new(places, Some(classes));
        self.build_on(&mut c, first);
        self.creating = Some(c);
    }

    fn read_engine(&mut self, engine: PathBuf) {
        if self.known.engine == engine {
            return;
        }
        self.known = Known { engine: engine.clone(), busy: true, ..Known::default() };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            crate::unreal::engine_classes(&engine, &mut |v, done| {
                let _ = tx.send(Msg::Classes(Some(engine.clone()), v, done));
                ctx.request_repaint();
            });
        });
    }

    /// Classes were found, those of the project without an engine.
    pub fn got_classes(&mut self, engine: Option<PathBuf>, v: Vec<Class>, done: bool) {
        match engine {
            Some(e) if e == self.known.engine => (self.known.list, self.known.busy) = (Arc::new(v), !done),
            Some(_) => return,
            None => {
                if let Some(c) = &mut self.creating {
                    c.own = v;
                }
            }
        }
        if let Some(mut c) = self.creating.take() {
            c.found = None;
            // What it builds on may be known only now.
            if let Some(b) = c.base.clone() {
                self.build_on(&mut c, b);
            }
            self.creating = Some(c);
        }
    }

    pub fn create_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut c) = self.creating.take() else { return };
        if self.create_window(ctx, t, &mut c) {
            self.creating = Some(c);
        } else {
            self.focus_editor = true;
        }
    }

    /// Takes a class to build on, with the templates for it, the closest first.
    fn build_on(&self, c: &mut Create, mut b: Base) {
        let Some(classes) = &c.classes else { return };
        if !classes.all().any(|l| l.name == b.name) {
            let known: HashMap<&str, &str> = self.known.list.iter().chain(&c.own).map(|k| (k.name.as_str(), k.parent.as_str())).collect();
            b.chain = chain(&b.name, &known, classes);
        }
        let mut v: Vec<_> = here(&self.plugins, &self.project).filter_map(|x| Some((x.rank(&b.chain)?, x.clone()))).collect();
        v.sort_by_key(|x| x.0);
        let v: Vec<_> = v.into_iter().map(|x| x.1).collect();
        // More may be known about the same class now. That changes no choice.
        if v != c.templates {
            (c.template, c.view) = (0, 0);
        }
        (c.templates, c.base) = (v, Some(b));
    }

    /// The classes to list: what was searched for, or else the usual ones.
    fn class_rows(&self, c: &mut Create) -> Vec<Base> {
        let Some(classes) = &c.classes else { return vec![] };
        let query = c.query.trim().to_owned();
        if query.is_empty() {
            let mut v: Vec<Base> = classes.common.iter().chain(classes.more.iter().filter(|_| c.more)).cloned().collect();
            // The chosen one can always be seen.
            v.splice(0..0, c.base.clone().filter(|b| !v.iter().any(|x| x.name == b.name)));
            return v;
        }
        let key = (query.clone(), self.known.list.len() + c.own.len());
        if c.found.as_ref().is_none_or(|f| f.0 != key) {
            let listed = classes.all().filter_map(|b| Some((score(&query, &b.name)? + 20, b.clone())));
            let others = c.own.iter().map(|k| (k, 10)).chain(self.known.list.iter().map(|k| (k, 0))).filter(|k| !classes.all().any(|b| b.name == k.0.name));
            let others = others.filter_map(|(k, more)| Some((score(&query, &k.name)? + more, Base { name: k.name.clone(), about: format!("{} · {}", k.parent, k.module), include: k.include.clone(), module: k.module.clone(), chain: vec![] })));
            let mut v: Vec<_> = listed.chain(others).collect();
            v.sort_by(|a, b| (b.0, &a.1.name).cmp(&(a.0, &b.1.name)));
            v.truncate(MOST);
            c.found = Some((key, v.into_iter().map(|b| b.1).collect()));
        }
        c.found.as_ref().map_or(vec![], |f| f.1.clone())
    }

    /// Why files can't be made like this, if there is a reason.
    fn why_not(&self, c: &Create, x: &Template, made: &[(PathBuf, String)]) -> Option<String> {
        let name = c.name.trim();
        if x.names_code() && (name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            return Some("Only letters, digits and _ can be in this name, and no digit first".into());
        }
        if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.starts_with('.') {
            return Some("A file can't be called that".into());
        }
        if let Some((p, _)) = made.iter().find(|f| f.0.exists()) {
            return Some(format!("{} already exists", self.rel(p)));
        }
        // Unreal refuses two headers of one name, wherever they are.
        let header = made.iter().filter(|_| c.base.is_some()).find(|f| f.0.extension().is_some_and(|e| e == "h"))?.0.file_name()?;
        let other = self.index.iter().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(header)))?;
        Some(format!("Unreal needs another name, because of {}", self.rel(other)))
    }

    /// False once it is closed.
    fn create_window(&mut self, ctx: &egui::Context, t: &Theme, c: &mut Create) -> bool {
        let (up, down, enter, esc) = arrows(ctx);
        let (name_id, search_id) = (egui::Id::unique("new file's name"), egui::Id::unique("new file's class"));
        let searching = ctx.memory(|m| m.has_focus(search_id));
        let mut rows = self.class_rows(c);
        let at = |c: &Create, rows: &[Base]| c.base.as_ref().and_then(|b| rows.iter().position(|r| r.name == b.name));
        // What fits best is chosen while one types.
        let mut pick = if std::mem::take(&mut c.typed) && !c.query.trim().is_empty() { (!rows.is_empty()).then_some(0) } else { None };
        if searching && (up || down) {
            let now = at(c, &rows);
            // Further down than the usual ones are the others.
            if down && c.query.trim().is_empty() && !c.more && now.is_some_and(|n| n + 1 == rows.len()) {
                c.more = true;
                rows = self.class_rows(c);
            }
            let now = at(c, &rows);
            pick = Some(now.map_or(0, |n| if down { n + 1 } else { n.saturating_sub(1) }).min(rows.len().saturating_sub(1)));
        } else {
            c.template = (c.template + down as usize).saturating_sub(up as usize).min(c.templates.len().saturating_sub(1));
        }
        let follow = pick.is_some();
        if let Some(b) = pick.and_then(|n| rows.get(n)) {
            self.build_on(c, b.clone());
        }
        let chosen = at(c, &rows);

        let name = c.name.trim().to_owned();
        let shown = if name.is_empty() { "Name" } else { &name };
        let spot = c.spots[c.spot].clone();
        let template = c.templates.get(c.template).cloned();
        let made = template.as_ref().map_or(vec![], |x| x.make(&spot, &spot.words(shown, c.base.as_ref())));
        c.view = c.view.min(made.len().saturating_sub(1));
        let problem = if name.is_empty() { None } else { template.as_ref().and_then(|x| self.why_not(c, x, &made)) };
        let room = ctx.content_rect().size();
        let (wide, tall) = ((room.x - 60.0).clamp(480.0, 900.0), (room.y - 330.0).clamp(220.0, 480.0));
        let left = (wide * 0.36).min(310.0);
        let (mut ok, mut close, mut clicked, mut focus) = (false, esc, None, std::mem::take(&mut c.focus));
        close |= window(ctx, t, |ui| {
            ui.set_width(wide);
            let head = c.base.as_ref().map_or("New from template".into(), |b| format!("New file from {}", b.name));
            ui.label(RichText::new(head).color(t.accent));
            ui.add_space(4.0);
            if field(ui, t, name_id, &mut c.name, "Name", 19.0, vec2(14.0, 12.0)).changed() {
                c.problem.clear();
            }
            ui.add_space(10.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = CARD;
                card(ui, t, vec2(left, tall), |ui| {
                    // In a small window fewer are seen at once.
                    let most = ((tall - 214.0 - 2.0 * CARD) / 26.0).floor().clamp(2.0, 5.0);
                    let lines = most.min(c.templates.len() as f32) * 26.0;
                    if let Some(classes) = &c.classes {
                        c.typed |= field(ui, t, search_id, &mut c.query, "Search every class", 14.0, vec2(10.0, 7.0)).changed();
                        ui.add_space(2.0);
                        let usual = c.query.trim().is_empty();
                        ScrollArea::vertical().id_salt(("classes", usual)).max_height((tall - lines - 136.0 - 2.0 * CARD).max(78.0)).auto_shrink([false, true]).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            // The others fold out below the common ones.
                            let fold = rows.len() - if c.more { classes.more.len() } else { 0 };
                            for n in 0..=rows.len() {
                                if usual && n == fold && !classes.more.is_empty() {
                                    let i = if c.more { look::DOWN } else { look::RIGHT };
                                    if look::line(ui, t, Some((i, t.muted())), "More classes", "", false).clicked() {
                                        c.more = !c.more;
                                    }
                                }
                                let Some(b) = rows.get(n) else { break };
                                let r = look::line(ui, t, None, &look::short(&b.name, ((left - 40.0 - 2.0 * CARD) / 8.5) as usize), "", chosen == Some(n)).on_hover_text(format!("{}\n{}", b.name, b.about));
                                if follow && chosen == Some(n) {
                                    r.scroll_to_me(None);
                                }
                                if r.clicked() {
                                    clicked = Some(b.clone());
                                }
                            }
                            if rows.is_empty() {
                                ui.label(RichText::new(if self.known.busy { "Nothing yet" } else { "No class is called that" }).color(t.muted()));
                            }
                        });
                        if self.known.busy {
                            ui.label(RichText::new("Still reading the engine's classes").small().color(t.muted()));
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                        }
                        ui.add_space(8.0);
                    }
                    look::head(ui, t, "Template");
                    let most = if c.classes.is_some() { lines } else { tall - 70.0 - 2.0 * CARD };
                    ScrollArea::vertical().id_salt("templates").max_height(most).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (n, x) in c.templates.iter().enumerate() {
                            let r = look::line(ui, t, None, &x.name, "", n == c.template);
                            if n == c.template && !searching && (up || down) {
                                r.scroll_to_me(None);
                            }
                            if r.clicked() {
                                (c.template, focus) = (n, true);
                            }
                        }
                    });
                    if let Some(x) = &template {
                        ui.label(RichText::new(&x.about).small().color(t.muted()));
                    }
                });
                let palette = made.get(c.view).map_or(Palette::Theme, |f| self.palette_of(&f.0));
                let size = vec2(ui.available_width(), tall);
                card(ui, t, size, |ui| preview(ui, t, c, &made, palette));
            });
            ui.add_space(8.0);
            if c.spots.len() > 1 {
                ui.horizontal(|ui| {
                    let names: Vec<&str> = c.spots.iter().map(|s| s.name.as_str()).collect();
                    if let Some(n) = segments(ui, t, &names, c.spot) {
                        (c.spot, c.by_hand, focus) = (n, true, true);
                    }
                    if !c.by_hand {
                        ui.add_space(4.0);
                        ui.label(RichText::new(&c.why).small().color(t.muted()));
                    }
                });
                ui.add_space(2.0);
            }
            for (p, _) in &made {
                let new = if p.parent().is_some_and(|d| !d.is_dir()) { "  (new folder)" } else { "" };
                ui.label(RichText::new(format!("{}{new}", self.rel(p))).color(t.muted()));
            }
            if let Some(m) = c.base.as_ref().and_then(|b| spot.lacks(b)) {
                ui.label(RichText::new(format!("{}.Build.cs doesn't list the module {m}. Add it there if the build asks for it", spot.module)).color(t.yellow()));
            }
            if let Some(p) = problem.as_ref().or(Some(&c.problem).filter(|p| !p.is_empty())) {
                ui.label(RichText::new(p).color(t.red()));
            }
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.add_enabled_ui(!name.is_empty() && problem.is_none() && !made.is_empty(), |ui| ok |= ui.button("Create").clicked());
                close |= ui.button("Cancel").clicked();
            });
        });
        if close {
            return false;
        }
        if let Some(b) = clicked {
            self.build_on(c, b);
            focus = true;
        }
        // After a class was found, the name is what is missing.
        focus |= enter && name.is_empty();
        if focus {
            ctx.memory_mut(|m| m.request_focus(name_id));
        }
        // What was typed just now isn't in these files yet.
        ok |= enter && c.name.trim() == name && !c.typed;
        if !ok || name.is_empty() || problem.is_some() || made.is_empty() {
            return true;
        }
        match write(&made) {
            Ok(()) => {
                self.relist();
                self.open(&made[0].0);
                self.reveal();
                self.say(format!("Made {}", made.iter().map(|f| f.0.file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(" and ")));
                false
            }
            Err(e) => {
                c.problem = e;
                true
            }
        }
    }
}

/// A roomy box to type in. Its edge lights up while it has the keyboard.
fn field(ui: &mut Ui, t: &Theme, id: egui::Id, value: &mut String, hint: &str, size: f32, margin: egui::Vec2) -> egui::Response {
    let font = egui::FontId::proportional(size);
    let space = Margin::symmetric(margin.x as i8, margin.y as i8);
    let frame = Frame::new().fill(t.surface()).corner_radius(t.small_radius()).inner_margin(space);
    let hint = RichText::new(hint).font(font.clone()).color(t.faint());
    let r = ui.add(TextEdit::singleline(value).id(id).font(font).hint_text(hint).frame(frame).desired_width(f32::INFINITY));
    let on = ui.ctx().animate_bool_with_time(id.with("lit"), r.has_focus(), 0.12);
    let line = crate::theme::mix(t.border(), t.accent, if r.hovered() { on.max(0.35) } else { on });
    ui.painter().rect_stroke(r.rect, t.small_radius(), Stroke::new(1.0 + 0.5 * on, line), egui::StrokeKind::Inside);
    r
}

/// A few choices side by side, of which one is on. Returns the one clicked.
fn segments(ui: &mut Ui, t: &Theme, names: &[&str], now: usize) -> Option<usize> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let texts: Vec<_> = names.iter().enumerate().map(|(n, s)| ui.painter().layout_no_wrap((*s).to_owned(), font.clone(), if n == now { t.fg } else { t.muted() })).collect();
    let wide: f32 = texts.iter().map(|g| g.size().x + 28.0).sum();
    let (all, _) = ui.allocate_exact_size(vec2(wide + 6.0, 32.0), Sense::hover());
    ui.painter().rect(all, t.small_radius(), t.surface(), Stroke::new(1.0, t.border()), egui::StrokeKind::Inside);
    let (mut x, mut clicked) = (all.left() + 3.0, None);
    for (n, g) in texts.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, all.top() + 3.0), vec2(g.size().x + 28.0, 26.0));
        x = r.right();
        let resp = ui.interact(r, ui.scope_id().with(("segment", n)), Sense::click());
        if n == now || resp.hovered() {
            ui.painter().rect_filled(r, t.small_radius(), if n == now { t.picked() } else { t.hover() });
        }
        if n == now || resp.has_focus() {
            ui.painter().rect_stroke(r, t.small_radius(), Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        ui.painter().galley(r.center() - g.size() / 2.0, g, t.fg);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, n == now, names[n]));
        if resp.clicked() {
            clicked = Some(n);
        }
    }
    clicked
}

fn preview(ui: &mut Ui, t: &Theme, c: &mut Create, made: &[(PathBuf, String)], palette: Palette) {
    let names: Vec<_> = made.iter().map(|f| f.0.file_name().unwrap_or_default().to_string_lossy()).collect();
    if let Some(n) = look::views(ui, t, "made", &names.iter().map(|n| &**n).collect::<Vec<_>>(), c.view) {
        c.view = n;
    }
    let Some((path, text)) = made.get(c.view) else { return };
    ScrollArea::both().id_salt(("preview", c.view, c.template)).auto_shrink(false).show(ui, |ui| {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        ui.add(egui::Label::new(coloured(text, Lang::of(path), &font, |tok| palette.color(t, tok))).extend());
    });
}

/// Code in the colours that the editor gives it.
pub fn coloured(text: &str, lang: Lang, font: &egui::FontId, color: impl Fn(Tok) -> Color32) -> LayoutJob {
    let (mut job, mut state) = (LayoutJob::default(), State::default());
    for (n, line) in text.lines().enumerate() {
        let mut add = |s: &str, tok| job.append(s, 0.0, TextFormat::simple(font.clone(), color(tok)));
        if n > 0 {
            add("\n", Tok::Text);
        }
        let (spans, next) = syntax::scan(lang, state, line);
        spans.into_iter().for_each(|(r, tok)| add(&line[r].replace('\t', "    "), tok));
        state = next;
    }
    job
}

/// Space between the edge of a card and what is in it.
const CARD: f32 = 10.0;

/// A part of the window with a ground and an edge of its own. `size` is all of it.
fn card(ui: &mut Ui, t: &Theme, size: egui::Vec2, add: impl FnOnce(&mut Ui)) {
    let ground = crate::theme::mix(t.popup(), Color32::BLACK, if t.is_light() { 0.03 } else { 0.22 });
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(r, t.small_radius(), ground, Stroke::new(1.0, t.border()), egui::StrokeKind::Inside);
    // On its own, so that what comes next keeps its distance from the edge.
    add(&mut ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(CARD)).layout(Layout::top_down(Align::Min))));
}

/// Up, down, Enter and Escape, taken from what is typed into.
fn arrows(ctx: &egui::Context) -> (bool, bool, bool, bool) {
    ctx.input_mut(|i| {
        let mut k = |key| i.consume_key(Modifiers::NONE, key);
        (k(Key::ArrowUp), k(Key::ArrowDown), k(Key::Enter), k(Key::Escape))
    })
}

/// True if someone clicked beside it.
fn window(ctx: &egui::Context, t: &Theme, add: impl FnOnce(&mut Ui)) -> bool {
    egui::Modal::new(egui::Id::unique("create")).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 14)).show(ctx, add).backdrop_response.clicked()
}

/// All of the files or none. Never touches one that exists.
fn write(made: &[(PathBuf, String)]) -> Result<(), String> {
    for (n, (path, text)) in made.iter().enumerate() {
        let mut fresh = false;
        let r = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::File::create_new(path)).and_then(|mut f| {
            fresh = true;
            f.write_all(text.as_bytes())
        });
        if let Err(e) = r {
            for (p, _) in &made[..n + fresh as usize] {
                let _ = fs::remove_file(p);
            }
            return Err(format!("Can't make {}: {e}", path.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unreal() -> Plugin {
        crate::plugins::built_in(&Default::default()).remove(0)
    }

    fn fitting(p: &Plugin, chain: &[String]) -> Vec<String> {
        let mut v: Vec<_> = p.templates.iter().filter_map(|t| Some((t.rank(chain)?, t.name.clone()))).collect();
        v.sort_by_key(|x| x.0);
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn every_listed_class_has_templates() {
        let p = unreal();
        let c = p.classes.as_ref().unwrap();
        assert_eq!(c.common.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["UObject", "UStruct", "UEnum", "UInterface", "AActor", "UActorComponent"]);
        for b in c.all() {
            assert!(!fitting(&p, &b.chain).is_empty() && !b.about.is_empty(), "{}", b.name);
            // Only these two aren't classes that have a header of their own.
            assert_eq!(b.include.is_empty(), ["UStruct", "UEnum"].contains(&b.name.as_str()), "{}", b.name);
        }
        for t in &p.templates {
            assert!(!t.about.is_empty() && !t.bases.is_empty(), "{}", t.name);
            let base = Base { name: "AActor".into(), include: "x.h".into(), ..Base::default() };
            for (_, text) in t.make(&Spot::default(), &Spot::default().words("Hero", Some(&base))) {
                // Nothing that was meant to be filled in is left.
                let left = text.split('{').skip(1).find(|s| s.split_once('}').is_some_and(|s| !s.0.is_empty() && s.0.chars().all(|c| c.is_ascii_lowercase() || c == '_')));
                assert_eq!((left, text.starts_with('\n')), (None, false), "{}", t.name);
            }
        }
    }

    #[test]
    fn the_closest_template_comes_first() {
        let p = unreal();
        let c = p.classes.as_ref().unwrap();
        let found = [("ABoss", "AEnemy"), ("AEnemy", "ACharacter"), ("UOdd", "UGone"), ("ALost", "AGone"), ("UTalks", "UInterface")].into();
        let of = |n: &str| fitting(&p, &chain(n, &found, c));
        assert_eq!(chain("ABoss", &found, c), ["ABoss", "AEnemy", "ACharacter", "APawn", "AActor", "UObject"]);
        assert_eq!(of("ABoss")[0], "Pawn");
        assert!(!of("ABoss").contains(&"Actor with a mesh".to_owned()) && of("AActor").contains(&"Actor with a mesh".to_owned()));
        assert_eq!(of("UOdd"), ["Class", "Class with a constructor"]);
        assert_eq!(of("ALost")[0], "Actor");
        assert_eq!(of("UTalks"), ["Interface"]);
        // Two that claim to be above each other end somewhere.
        assert!(chain("UA", &[("UA", "UB"), ("UB", "UA")].into(), c).len() < 60);
    }

    #[test]
    fn templates_become_files() {
        let p = unreal();
        let spot = Spot { headers: "m/Public/Ai".into(), sources: "m/Private/Ai".into(), from_source: "Ai/".into(), module: "Hero".into(), api: "HERO_API ".into(), rules: "\"Core\", \"UMG\"".into(), ..Spot::default() };
        let base = p.classes.as_ref().unwrap().all().find(|b| b.name == "AActor").unwrap();
        let t = p.templates.iter().find(|t| t.name == "Actor").unwrap();
        let v = t.make(&spot, &spot.words("Door", Some(base)));
        assert_eq!((v[0].0.as_path(), v[1].0.as_path()), (Path::new("m/Public/Ai/Door.h"), Path::new("m/Private/Ai/Door.cpp")));
        assert!(v[0].1.starts_with("#pragma once\n") && v[0].1.contains("class HERO_API ADoor : public AActor\n") && v[0].1.contains("#include \"GameFramework/Actor.h\"\n#include \"Door.generated.h\"\n"));
        assert!(v[1].1.starts_with("#include \"Ai/Door.h\"\n") && v[1].1.contains("void ADoor::BeginPlay()"));
        let i = p.templates.iter().find(|t| t.name == "Interface").unwrap();
        let of = |n: &str| i.make(&spot, &spot.words("Usable", Some(&Base { name: n.into(), ..Base::default() }))).remove(0).1;
        assert!(of("UInterface").contains("class HERO_API IUsable\n") && of("UTalks").contains("class HERO_API IUsable : public ITalks\n"));
        let needs = |m: &str| spot.lacks(&Base { module: m.into(), ..Base::default() }).is_some();
        assert_eq!(["Engine", "UMG", "Hero", "AIModule", ""].map(needs), [false, false, false, true, false]);
    }

    #[test]
    fn the_preview_has_the_colours_of_code() {
        let text = "/* a\n\tb */\n\n#include \"x.h\"\nclass A;\n";
        let color = |tok| match tok {
            Tok::Comment => Color32::GREEN,
            Tok::Keyword => Color32::BLUE,
            _ => Color32::WHITE,
        };
        let j = coloured(text, Lang::Cpp, &egui::FontId::monospace(12.0), color);
        assert_eq!(j.text, text.trim_end().replace('\t', "    "));
        let of = |s: &str| j.sections.iter().find(|x| x.byte_range.contains(&egui::text::ByteIndex(j.text.find(s).unwrap()))).unwrap().format.color;
        // The second line is still inside of the comment.
        assert_eq!((of("b */"), of("class"), of("A;")), (Color32::GREEN, Color32::BLUE, Color32::WHITE));
    }

    #[test]
    fn searching_finds_the_plain_name() {
        let best = |q: &str| ["ACharacter", "UCharacterMovementComponent", "APaperCharacter", "ACharacterBase"].into_iter().max_by_key(|n| score(q, n)).unwrap();
        assert_eq!((best("character"), best("ACharacter"), best("charmove")), ("ACharacter", "ACharacter", "UCharacterMovementComponent"));
        assert!(score("xyz", "AActor").is_none() && score("é", "AActor").is_none());
    }

    #[test]
    fn files_are_made_together_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("codex-made-{}", std::process::id()));
        let (a, b) = (dir.join("x/A.h"), dir.join("A.cpp"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(&b, "mine").unwrap();
        let made = [(a.clone(), "a".to_owned()), (b.clone(), "b".to_owned())];
        assert!(write(&made).is_err() && !a.exists());
        assert_eq!(fs::read_to_string(&b).unwrap(), "mine");
        fs::remove_file(&b).unwrap();
        write(&made).unwrap();
        assert_eq!((fs::read_to_string(&a).unwrap(), fs::read_to_string(&b).unwrap()), ("a".into(), "b".into()));
        fs::remove_dir_all(dir).unwrap();
    }

    /// Writes a module with each template for each listed class, for Unreal's
    /// own compiler: `OUT=folder cargo test all_templates -- --ignored`
    #[test]
    #[ignore]
    fn all_templates_as_a_module() {
        let p = unreal();
        let out = PathBuf::from(std::env::var("OUT").expect("the folder of the module"));
        let spot = Spot { headers: out.join("Public"), sources: out.join("Private"), api: "CHECK_API ".into(), copyright: "// Me".into(), ..Spot::default() };
        for b in p.classes.as_ref().unwrap().all() {
            for (n, t) in p.templates.iter().filter(|t| t.rank(&b.chain).is_some()).enumerate() {
                write(&t.make(&spot, &spot.words(&format!("My{}{n}", &b.name[1..]), Some(b)))).unwrap();
            }
        }
    }

    #[test]
    fn mistakes_are_named() {
        let of = |t: &str| Plugin::read("x", &Json::parse(t).unwrap());
        assert!(of(r#"{"templates": [{"name": "a"}]}"#).problem.contains("template"));
        assert!(of(r#"{"classes": {"menu": "a"}}"#).problem.contains("common"));
        let p = of(r#"{"templates": [{"name": "a", "files": [{"name": "{name}.md", "text": "x\ny"}, {"name": "b", "text": ["x", "y"]}]}]}"#);
        assert_eq!((p.problem.as_str(), p.templates[0].files[0].1.as_str(), p.templates[0].files[1].1.as_str()), ("", "x\ny", "x\ny\n"));
        assert!(!p.templates[0].names_code() && p.summary().contains("1 template"));
    }
}
