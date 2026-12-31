//! The start page: every project, in groups, and the small windows that ask
//! for a name.

use crate::{
    app::{App, Cmd, Msg},
    config, files,
    json::{Json, obj},
    look::{self, Icon},
    options::Page,
    project, solution,
    theme::Theme,
    vcs::Vcs,
};
use eframe::egui::{self, Align, Align2, FontId, Frame, Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Project {
    pub path: PathBuf,
    /// Empty: the name of its folder.
    pub name: String,
    pub group: String,
    pub pinned: bool,
    /// Seconds since 1970, 0 = never.
    pub opened: u64,
    /// Files that were open, and which one was in front.
    pub files: Vec<PathBuf>,
    pub front: usize,
    /// For each of the files: line and column of the cursor, and the first
    /// line that was seen.
    pub places: Vec<[usize; 3]>,
    pub tree: Tree,
}

/// How the solution panel looked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    /// The rows that are open. None: nothing is known yet.
    pub open: Option<Vec<PathBuf>>,
    /// Shows the files as they are on disk.
    pub plain: bool,
    /// The first row that was seen.
    pub top: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub projects: Vec<Project>,
    pub groups: Vec<String>,
}

/// What a typed name is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Naming {
    /// Puts this project in it as well.
    NewGroup(Option<PathBuf>),
    Group(String),
    Project(PathBuf),
    Plugin,
    NewFile(PathBuf),
    NewFolder(PathBuf),
    File(PathBuf),
}

#[derive(Default)]
pub struct Home {
    pub query: String,
    selected: usize,
    closed: HashSet<String>,
    /// Kind and branch of each project.
    about: HashMap<PathBuf, (String, String)>,
    /// Projects Rider knows and ones next to those in the list.
    found: Vec<PathBuf>,
    asked: bool,
    focus: bool,
    adding: Option<Adding>,
    filter: Filter,
}

/// Which projects the list shows, picked at the left.
#[derive(Clone, Debug, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Pinned,
    Group(String),
    /// Unreal, .NET and so on, of any version.
    Kind(String),
}

/// How high a line at the left is.
const LINE: f32 = 26.0;

/// The window that adds projects of this computer to the list.
#[derive(Default)]
struct Adding {
    query: String,
    selected: usize,
}

fn file() -> PathBuf {
    config::dir().join("projects.json")
}

pub fn title(p: &Project) -> String {
    if p.name.is_empty() { folder(&p.path) } else { p.name.clone() }
}
fn folder(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    let n = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match s {
        _ if then == 0 => String::new(),
        0..60 => "just now".into(),
        60..3600 => n(s / 60, "minute"),
        3600..86400 => n(s / 3600, "hour"),
        86400..2_592_000 => n(s / 86400, "day"),
        2_592_000..31_536_000 => n(s / 2_592_000, "month"),
        _ => n(s / 31_536_000, "year"),
    }
}

/// Whether a project is meant by what was typed.
fn fits(query: &str, name: &str, path: &Path) -> bool {
    query.is_empty() || files::fuzzy(query, name).is_some() || path.to_string_lossy().to_lowercase().contains(&query.to_lowercase())
}

/// "Unreal" for "Unreal 5.6". Nothing for a folder that is gone.
fn family(kind: &str) -> &str {
    match kind.rsplit_once(' ') {
        _ if kind == "missing" => "",
        Some((name, v)) if v.starts_with(|c: char| c.is_ascii_digit()) => name,
        _ => kind,
    }
}

impl Library {
    fn read(j: &Json) -> Self {
        let s = |j: &Json, k: &str| j.get(k).str().unwrap_or("").to_owned();
        let projects = j.get("projects").arr().iter().map(|p| Project {
            path: s(p, "path").into(),
            name: s(p, "name"),
            group: s(p, "group"),
            pinned: p.get("pinned").bool().unwrap_or(false),
            opened: p.get("opened").num().unwrap_or(0) as u64,
            files: p.get("files").arr().iter().filter_map(|f| f.str()).map(PathBuf::from).collect(),
            front: p.get("front").num().unwrap_or(0),
            places: p.get("places").arr().iter().map(|v| [0, 1, 2].map(|n| v.arr().get(n).and_then(Json::num).unwrap_or(0))).collect(),
            tree: Tree {
                open: Some(p.get("open")).filter(|o| !o.is_null()).map(|o| o.arr().iter().filter_map(|f| f.str()).map(PathBuf::from).collect()),
                plain: p.get("plain").bool().unwrap_or(false),
                top: p.get("top").num().unwrap_or(0),
            },
        });
        let projects: Vec<_> = projects.filter(|p| !p.path.as_os_str().is_empty()).collect();
        let mut groups: Vec<String> = j.get("groups").arr().iter().filter_map(|g| g.str()).map(str::to_owned).collect();
        for p in &projects {
            if !p.group.is_empty() && !groups.contains(&p.group) {
                groups.push(p.group.clone());
            }
        }
        Self { projects, groups }
    }

    fn json(&self) -> Json {
        let text = |p: &Path| Json::from(p.to_string_lossy().into_owned());
        let projects = self.projects.iter().map(|p| {
            obj([
                ("path", text(&p.path)),
                ("name", p.name.as_str().into()),
                ("group", p.group.as_str().into()),
                ("pinned", p.pinned.into()),
                ("opened", Json::Num(p.opened as f64)),
                ("files", Json::Arr(p.files.iter().map(|f| text(f)).collect())),
                ("front", p.front.into()),
                ("places", Json::Arr(p.places.iter().map(|v| Json::Arr(v.iter().map(|n| (*n).into()).collect())).collect())),
                ("open", p.tree.open.as_ref().map_or(Json::Null, |o| Json::Arr(o.iter().map(|f| text(f)).collect()))),
                ("plain", p.tree.plain.into()),
                ("top", p.tree.top.into()),
            ])
        });
        obj([("groups", Json::Arr(self.groups.iter().map(|g| g.as_str().into()).collect())), ("projects", Json::Arr(projects.collect()))])
    }

    pub fn load() -> Self {
        let mut l = Self::read(&config::read_json(&file()));
        // The list of earlier versions.
        if !file().exists() {
            let old = fs::read_to_string(config::dir().join("recent.txt")).unwrap_or_default();
            l.projects.extend(old.lines().filter(|l| !l.is_empty()).map(|p| Project { path: p.into(), ..Project::default() }));
        }
        l
    }

    pub fn get(&mut self, path: &Path) -> &mut Project {
        let i = self.projects.iter().position(|p| crate::app::same(&p.path, path)).unwrap_or_else(|| {
            self.projects.push(Project { path: path.into(), ..Project::default() });
            self.projects.len() - 1
        });
        &mut self.projects[i]
    }

    fn rename_group(&mut self, old: &str, new: &str) {
        for p in self.projects.iter_mut().filter(|p| p.group == old) {
            p.group = new.into();
        }
        self.groups.retain(|g| g != new);
        for g in &mut self.groups {
            if g == old {
                *g = new.into();
            }
        }
        self.groups.retain(|g| !g.is_empty());
    }
}

/// Solutions the newest Rider has in its list. Only reads.
fn from_rider() -> Vec<PathBuf> {
    let Some(base) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("JetBrains")) else { return vec![] };
    let mut v: Vec<PathBuf> = fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| folder(p).starts_with("Rider")).collect();
    v.sort();
    let home = config::home().to_string_lossy().replace('\\', "/");
    v.iter()
        .rev()
        .filter_map(|d| fs::read_to_string(d.join("options/recentSolutions.xml")).ok())
        .map(|t| known(&t, &home))
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

fn known(xml: &str, home: &str) -> Vec<PathBuf> {
    let mut found: Vec<(u64, String)> = vec![];
    for (tag, mut a) in solution::tags(xml) {
        if tag == "entry" {
            found.extend(a.remove("key").map(|k| (0, k)));
        } else if a.get("name").is_some_and(|n| n == "activationTimestamp")
            && let (Some(f), Some(when)) = (found.last_mut(), a.get("value").and_then(|v| v.parse().ok()))
        {
            f.0 = when;
        }
    }
    // Used last comes first.
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut v: Vec<PathBuf> = vec![];
    for (_, p) in found {
        let p = PathBuf::from(p.replace("$USER_HOME$", home));
        let p = if p.extension().is_some_and(|e| ["sln", "slnx", "uproject", "csproj", "slnf"].iter().any(|x| e.eq_ignore_ascii_case(x))) { p.parent().unwrap_or(&p).to_path_buf() } else { p };
        if p.is_absolute() && !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

/// Read from the file, as asking every project's version control takes long.
fn branch(root: &Path) -> String {
    if Vcs::detect(root) != Some(Vcs::Git) {
        return String::new();
    }
    fs::read_to_string(root.join(".git/HEAD")).ok().and_then(|t| t.trim().strip_prefix("ref: refs/heads/").map(str::to_owned)).unwrap_or_default()
}

/// What the start page shows about projects, and ones it could add.
pub fn survey(listed: Vec<PathBuf>) -> (Vec<PathBuf>, HashMap<PathBuf, (String, String)>) {
    let real = |p: &Path| !matches!(project::describe(p).as_str(), "Folder" | "missing");
    let has = |v: &[PathBuf], p: &Path| v.iter().any(|o| crate::app::same(o, p));
    let mut found = vec![];
    for p in from_rider().into_iter().map(|p| p.components().collect::<PathBuf>()) {
        if p.is_dir() && !has(&listed, &p) && !has(&found, &p) {
            found.push(p);
        }
    }
    // Folders next to those are likely to be projects as well.
    let mut near: Vec<PathBuf> = listed.iter().chain(&found).filter_map(|p| p.parent()).map(Path::to_path_buf).collect();
    near.sort();
    near.dedup();
    for p in near.iter().filter(|n| n.parent().is_some()).flat_map(|n| files::children(n)).filter(|c| c.1).map(|c| c.0) {
        if real(&p) && !has(&listed, &p) && !has(&found, &p) {
            found.push(p);
        }
    }
    let about = listed.iter().chain(&found).map(|p| (p.clone(), (project::describe(p), branch(p)))).collect();
    (found, about)
}

impl App {
    /// Changes the list of projects, on top of what other windows saved.
    pub fn library(&mut self, f: impl FnOnce(&mut Library)) {
        let mut l = Library::load();
        f(&mut l);
        if let Err(e) = config::write_json(&file(), &l.json()) {
            self.error(format!("Can't save the list of projects: {e}"));
        }
        self.lib = l;
    }

    pub fn go_home(&mut self) {
        self.keep_tabs();
        self.home.asked = false;
        self.home.focus = true;
        self.at_home = true;
    }

    /// Remembers which files are open and where, and how the solution looks,
    /// for the next time.
    pub fn keep_tabs(&mut self) {
        let Some(root) = self.root.clone() else { return };
        let files: Vec<PathBuf> = self.docs.iter().filter_map(|d| d.path.clone()).collect();
        let front = self.doc().and_then(|d| d.path.clone()).and_then(|p| files.iter().position(|f| *f == p)).unwrap_or(0);
        let places: Vec<[usize; 3]> = self.docs.iter().filter(|d| d.path.is_some()).map(|d| d.place()).collect();
        // Not what is gone by now. Groups and the like are never on disk.
        let made_up = |p: &Path| p.components().any(|c| c.as_os_str().to_string_lossy().starts_with(':'));
        let mut open: Vec<PathBuf> = self.open_dirs.iter().filter(|p| made_up(p) || p.exists()).cloned().collect();
        open.sort();
        let tree = Tree { open: Some(open), plain: self.plain_files, top: self.tree_top };
        let same = self.lib.projects.iter().any(|p| p.path == root && p.files == files && p.front == front && p.places == places && p.tree == tree);
        if !same {
            self.library(|l| {
                let p = l.get(&root);
                (p.files, p.front, p.places, p.tree) = (files, front, places, tree);
            });
        }
    }

    pub fn opened(&mut self, root: &Path) {
        self.home.asked = false;
        self.library(|l| l.get(root).opened = now());
    }

    pub fn surveyed(&mut self, found: Vec<PathBuf>, about: HashMap<PathBuf, (String, String)>) {
        (self.home.found, self.home.about) = (found, about);
    }

    /// Reads the list of projects again and looks for others, once until
    /// something asks for it anew.
    pub fn look_around(&mut self) {
        if !std::mem::replace(&mut self.home.asked, true) {
            self.lib = Library::load();
            let listed = self.lib.projects.iter().map(|p| p.path.clone()).collect();
            self.background(move || {
                let (found, about) = survey(listed);
                Msg::Survey(found, about)
            });
        }
    }

    /// Projects to go back to: (name, folder, when), newest first. What is
    /// open now isn't among them.
    pub fn recent(&self) -> Vec<(String, PathBuf, String)> {
        let time = now();
        let mut v: Vec<&Project> = self.lib.projects.iter().filter(|p| p.opened > 0 && self.root.as_ref().is_none_or(|r| !crate::app::same(r, &p.path))).collect();
        v.sort_by_key(|p| std::cmp::Reverse(p.opened));
        v.into_iter().map(|p| (title(p), p.path.clone(), ago(p.opened, time))).collect()
    }

    /// Projects of this computer that aren't in the list yet.
    pub fn others(&self) -> Vec<(String, PathBuf)> {
        self.home.found.iter().map(|p| (folder(p), p.clone())).collect()
    }

    pub fn home_ui(&mut self, ui: &mut Ui, t: &Theme) {
        self.look_around();
        ui.horizontal_top(|ui| {
            let h = ui.available_height();
            ui.allocate_ui_with_layout(vec2(210.0, h), Layout::top_down(Align::Min), |ui| {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Codex").size(self.cfg.interface_size + 8.0).strong().color(t.accent));
                });
                ui.add_space(14.0);
                self.home_sidebar(ui, t);
            });
            ui.add_space(14.0);
            ui.vertical(|ui| self.project_list(ui, t));
        });
    }

    fn kind_of(&self, p: &Project) -> &str {
        self.home.about.get(&p.path).map_or("", |a| family(&a.0))
    }

    /// Whether the list shows a project, apart from what is searched for.
    fn passes(&self, p: &Project) -> bool {
        match &self.home.filter {
            Filter::All => true,
            Filter::Pinned => p.pinned,
            Filter::Group(g) => p.group == *g,
            Filter::Kind(k) => self.kind_of(p) == k,
        }
    }

    fn home_sidebar(&mut self, ui: &mut Ui, t: &Theme) {
        let mut kinds: Vec<(String, usize)> = vec![];
        for k in self.lib.projects.iter().map(|p| self.kind_of(p)).filter(|k| !k.is_empty()) {
            match kinds.iter_mut().find(|o| o.0 == k) {
                Some(o) => o.1 += 1,
                None => kinds.push((k.to_owned(), 1)),
            }
        }
        kinds.sort();
        // One kind alone would only say what the whole list does.
        if kinds.len() < 2 {
            kinds.clear();
        }
        // What was picked may be gone by now.
        let there = match &self.home.filter {
            Filter::Group(g) => self.lib.groups.contains(g),
            Filter::Kind(k) => kinds.iter().any(|o| o.0 == *k),
            _ => true,
        };
        if !there {
            self.home.filter = Filter::All;
        }

        let gap = ui.spacing().item_spacing.y;
        let below = 3.0 * (LINE + gap) + 16.0;
        let high = (ui.available_height() - below).max(LINE);
        ScrollArea::vertical().id_salt("home sidebar").max_height(high).min_scrolled_height(high).auto_shrink(false).show(ui, |ui| {
            if let Some(r) = self.root.clone() {
                look::head(ui, t, "  Open now");
                if look::line(ui, t, Some((look::BACK, t.accent)), &folder(&r), "", false).clicked() {
                    self.at_home = false;
                }
                ui.add_space(14.0);
            }
            let pinned = self.lib.projects.iter().filter(|p| p.pinned).count();
            self.filter_line(ui, t, look::HOME, "All projects", self.lib.projects.len(), Filter::All);
            self.filter_line(ui, t, look::PIN, "Pinned", pinned, Filter::Pinned);

            ui.add_space(14.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), LINE), Layout::left_to_right(Align::Center), |ui| {
                look::head(ui, t, "  Groups");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if look::icon_button(ui, t, look::ADD, "New group", false, None).clicked() {
                        self.naming = Some((Naming::NewGroup(None), String::new()));
                    }
                });
            });
            for g in self.lib.groups.clone() {
                let n = self.lib.projects.iter().filter(|p| p.group == g).count();
                self.filter_line(ui, t, look::FOLDER, &g, n, Filter::Group(g.clone()));
            }

            if !kinds.is_empty() {
                ui.add_space(14.0);
                look::head(ui, t, "  Kinds");
                for (k, n) in &kinds {
                    self.filter_line(ui, t, look::PACKAGE, k, *n, Filter::Kind(k.clone()));
                }
            }
        });
        ui.add_space(8.0);
        if look::line(ui, t, Some((Icon::Glyph('\u{EA86}'), t.muted())), "Plugins", "", false).clicked() {
            self.open_options(Page::Plugins);
        }
        let settings = self.tip("Settings", "Settings");
        if look::line(ui, t, Some((look::SETTINGS, t.muted())), "Settings", "", false).on_hover_text(settings).clicked() {
            self.run(Cmd::Settings);
        }
        let news = self.updates.ready();
        let color = if news.is_some() { t.accent } else { t.muted() };
        if look::line(ui, t, Some((look::RERUN, color)), concat!("Version ", env!("CARGO_PKG_VERSION")), news.unwrap_or(""), false).on_hover_text("Updates").clicked() {
            self.open_options(Page::Updates);
        }
    }

    /// A line that picks what the list shows. Projects can be dropped on
    /// "Pinned" and on groups.
    fn filter_line(&mut self, ui: &mut Ui, t: &Theme, icon: Icon, text: &str, n: usize, to: Filter) {
        let on = self.home.filter == to;
        let resp = look::line(ui, t, Some((icon, if on { t.accent } else { t.muted() })), text, &n.to_string(), on);
        if matches!(to, Filter::Pinned | Filter::Group(_)) {
            if resp.dnd_hover_payload::<PathBuf>().is_some() {
                ui.painter().rect_stroke(resp.rect, t.small_radius(), Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            }
            if let Some(p) = resp.dnd_release_payload::<PathBuf>() {
                self.library(|l| match &to {
                    Filter::Group(g) => l.get(&p).group = g.clone(),
                    _ => l.get(&p).pinned = true,
                });
            }
        }
        if let Filter::Group(g) = &to {
            resp.context_menu(|ui| self.group_menu(ui, g));
        }
        if resp.clicked() {
            (self.home.filter, self.home.selected) = (to, 0);
        }
    }

    fn group_menu(&mut self, ui: &mut Ui, g: &str) {
        if ui.button("Rename group…").clicked() {
            self.naming = Some((Naming::Group(g.into()), g.into()));
            ui.close();
        }
        if ui.button("Dissolve group").on_hover_text("Its projects stay in the list").clicked() {
            self.library(|l| l.rename_group(g, ""));
            ui.close();
        }
    }

    fn project_list(&mut self, ui: &mut Ui, t: &Theme) {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if ui.add(egui::Button::new(RichText::new("Open folder…").color(t.bg)).fill(t.accent)).clicked() {
                    self.run(Cmd::Browse);
                }
                if ui.button("Add…").on_hover_text("Add projects found on this computer").clicked() {
                    self.home.adding = Some(Adding::default());
                }
                let r = ui.add(TextEdit::singleline(&mut self.home.query).hint_text("Search projects").desired_width(f32::INFINITY).margin(Margin::symmetric(10, 5)));
                if r.changed() {
                    self.home.selected = 0;
                }
                if std::mem::take(&mut self.home.focus) {
                    r.request_focus();
                }
            });
        });
        ui.add_space(8.0);

        // Sections: pinned, the user's groups and the rest. Or what was picked.
        let q = self.home.query.trim().to_owned();
        let mut all: Vec<&Project> = self.lib.projects.iter().filter(|p| self.passes(p) && fits(&q, &title(p), &p.path)).collect();
        all.sort_by_key(|p| (std::cmp::Reverse(p.opened), title(p).to_lowercase()));
        let pick = |f: &dyn Fn(&Project) -> bool| all.iter().filter(|p| f(p)).map(|p| (*p).clone()).collect::<Vec<_>>();
        let mut sections: Vec<(String, Option<String>, Vec<Project>)> = vec![("Pinned".into(), None, pick(&|p| p.pinned))];
        sections.extend(self.lib.groups.iter().map(|g| (g.clone(), Some(g.clone()), pick(&|p| !p.pinned && p.group == *g))));
        sections.push((if self.lib.groups.is_empty() { "Projects" } else { "Other projects" }.into(), Some(String::new()), pick(&|p| !p.pinned && p.group.is_empty())));
        sections.retain(|(n, g, v)| !v.is_empty() || (q.is_empty() && g.as_ref().is_some_and(|g| !g.is_empty()) && n != "Pinned"));
        let picked = match &self.home.filter {
            Filter::All => None,
            Filter::Pinned => Some(("Pinned", "Nothing is pinned yet. The star of a project pins it.")),
            Filter::Group(g) => Some((g.as_str(), "Empty. Drag projects onto this group at the left.")),
            Filter::Kind(k) => Some((k.as_str(), "")),
        };
        let mut empty = "Empty. Drag projects here.";
        if let Some((name, why)) = picked {
            empty = why;
            sections = vec![(name.to_owned(), None, pick(&|_| true))];
            sections.retain(|s| q.is_empty() || !s.2.is_empty());
        }
        let picked = picked.is_some();
        let shown: Vec<PathBuf> = sections.iter().filter(|s| !q.is_empty() || !self.home.closed.contains(&s.0)).flat_map(|s| s.2.iter().map(|p| p.path.clone())).collect();

        let free = self.home.adding.is_none() && self.naming.is_none() && self.ask.is_none() && !self.palette_open();
        let (up, down, enter) = if free { ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::Enter))) } else { Default::default() };
        let sel = &mut self.home.selected;
        *sel = (*sel + down as usize).saturating_sub(up as usize).min(shown.len().saturating_sub(1));
        let sel = *sel;
        let mut act: Option<Box<dyn FnOnce(&mut App)>> = None;
        if enter && let Some(p) = shown.get(sel).cloned() {
            act = Some(Box::new(move |a| a.open_project(&p)));
        }
        if all.is_empty() && !(picked && q.is_empty()) {
            let elsewhere = self.lib.projects.iter().filter(|p| picked && fits(&q, &title(p), &p.path)).count();
            let n = self.home.found.iter().filter(|p| fits(&q, &folder(p), p)).count();
            ui.add_space(20.0);
            ui.label(RichText::new(if q.is_empty() { "No projects yet. Open a folder with a solution, an Unreal project or any code." } else if picked { "Nothing here matches." } else { "None of your projects match." }).color(t.muted()));
            if elsewhere > 0 && ui.button(format!("Show {elsewhere} in all projects")).clicked() {
                (self.home.filter, self.home.selected) = (Filter::All, 0);
            }
            if n > 0 && ui.button(format!("Show {n} found on this computer…")).clicked() {
                self.home.adding = Some(Adding { query: q.clone(), selected: 0 });
            }
        }
        let time = now();
        let mut row = 0;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (name, group, list) in &sections {
                let closed = q.is_empty() && self.home.closed.contains(name);
                ui.add_space(6.0);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 26.0), Sense::click());
                let carried = resp.dnd_hover_payload::<PathBuf>().is_some() && group.is_some();
                if resp.hovered() || carried {
                    ui.painter().rect_filled(r, t.small_radius(), if carried { t.picked() } else { t.hover() });
                }
                look::icon(ui.painter(), r.left_center() + vec2(12.0, 0.0), 9.0, t.muted(), if closed { look::RIGHT } else { look::DOWN });
                let body = egui::TextStyle::Body.resolve(ui.style());
                let a = ui.painter().text(r.left_center() + vec2(26.0, 0.0), Align2::LEFT_CENTER, name, body.clone(), t.accent);
                ui.painter().text(a.right_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, list.len(), body.clone(), t.faint());
                if resp.clicked() && !self.home.closed.remove(name) {
                    self.home.closed.insert(name.clone());
                }
                let drop_here = |p: Option<std::sync::Arc<PathBuf>>, act: &mut Option<Box<dyn FnOnce(&mut App)>>| {
                    if let (Some(p), Some(g)) = (p, group.clone()) {
                        *act = Some(Box::new(move |a| {
                            a.library(|l| {
                                let e = l.get(&p);
                                (e.group, e.pinned) = (g, false);
                            });
                        }));
                    }
                };
                drop_here(resp.dnd_release_payload(), &mut act);
                if let Some(g) = group.as_ref().filter(|g| !g.is_empty()) {
                    resp.context_menu(|ui| self.group_menu(ui, g));
                }
                if closed {
                    continue;
                }
                if list.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(26.0);
                        ui.label(RichText::new(empty).color(t.muted()));
                    });
                }
                for p in list {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 50.0), Sense::click_and_drag());
                    let on = row == sel;
                    row += 1;
                    if on && (up || down) {
                        resp.scroll_to_me(None);
                    }
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let hot = resp.hovered() || ui.rect_contains_pointer(r);
                    let above = resp.dnd_hover_payload::<PathBuf>().is_some() && group.is_some();
                    if on || hot || above {
                        ui.painter().rect_filled(r, t.small_radius(), if above || (on && !q.is_empty()) { t.picked() } else { t.hover() });
                    }
                    self.project_face(ui, t, r, p, 76.0, time);
                    // The buttons at the right.
                    let spot = |n: f32| Rect::from_center_size(pos2(r.max.x - 18.0 - n * 28.0, r.center().y), vec2(26.0, 26.0));
                    let button = |ui: &mut Ui, n: f32, i: Icon, tip: &str, color| {
                        let b = ui.interact(spot(n), resp.id.with(n as i32), Sense::click());
                        if b.hovered() {
                            ui.painter().rect_filled(spot(n), t.small_radius(), t.picked());
                        }
                        look::icon(ui.painter(), spot(n).center(), 14.0, color, i);
                        b.on_hover_text(tip)
                    };
                    let path = p.path.clone();
                    let more = hot.then(|| button(ui, 0.0, look::MORE, "More", t.muted()));
                    if (hot || p.pinned) && button(ui, 1.0, if p.pinned { look::PINNED } else { look::PIN }, if p.pinned { "Unpin" } else { "Pin to the top" }, if p.pinned { t.accent } else { t.muted() }).clicked() {
                        act = Some(Box::new(move |a| {
                            a.library(|l| {
                                let e = l.get(&path);
                                e.pinned = !e.pinned;
                            });
                        }));
                        continue;
                    }
                    let mut menu = |ui: &mut Ui| self.project_menu(ui, t, p, &mut act);
                    if let Some(m) = &more {
                        egui::Popup::menu(m).id(resp.id.with("more")).show(&mut menu);
                    } else if egui::Popup::is_id_open(ui.ctx(), resp.id.with("more")) {
                        egui::Popup::menu(&resp).id(resp.id.with("more")).show(&mut menu);
                    }
                    resp.context_menu(&mut menu);
                    resp.dnd_set_drag_payload(p.path.clone());
                    if resp.dragged()
                        && let Some(at) = ui.ctx().pointer_interact_pos()
                    {
                        let top = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, resp.id));
                        let g = top.layout_no_wrap(title(p), body.clone(), t.fg);
                        let b = Rect::from_min_size(at + vec2(12.0, 8.0), g.size() + vec2(16.0, 10.0));
                        top.rect(b, t.small_radius(), t.popup(), Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
                        top.galley(b.min + vec2(8.0, 5.0), g, t.fg);
                    }
                    drop_here(resp.dnd_release_payload(), &mut act);
                    if resp.clicked() {
                        let path = p.path.clone();
                        act = Some(Box::new(move |a| a.open_project(&path)));
                    }
                }
            }
            ui.add_space(12.0);
        });
        if let Some(f) = act {
            f(self);
        }
    }

    /// The picture, name and kind of a project. Buttons have `right` points.
    fn project_face(&self, ui: &Ui, t: &Theme, r: Rect, p: &Project, right: f32, time: u64) {
        let (kind, branch) = self.home.about.get(&p.path).cloned().unwrap_or_default();
        let gone = kind == "missing";
        look::tile(ui.painter(), Rect::from_center_size(r.left_center() + vec2(30.0, 0.0), vec2(32.0, 32.0)), &title(p), t);
        let clip = ui.painter_at(Rect::from_min_max(r.min, pos2(r.max.x - right - 124.0 - if p.opened == 0 { 0.0 } else { 130.0 }, r.max.y)));
        let body = egui::TextStyle::Body.resolve(ui.style());
        let small = FontId::monospace(self.cfg.interface_size - 2.0);
        let nr = clip.text(pos2(r.min.x + 58.0, r.center().y - 10.0), Align2::LEFT_CENTER, title(p), body, if gone { t.muted() } else { t.fg });
        if !branch.is_empty() {
            look::icon(&clip, nr.right_center() + vec2(18.0, 0.0), 11.0, t.muted(), Icon::Branch);
            clip.text(nr.right_center() + vec2(27.0, 0.0), Align2::LEFT_CENTER, branch, small.clone(), t.muted());
        }
        clip.text(pos2(r.min.x + 58.0, r.center().y + 10.0), Align2::LEFT_CENTER, p.path.display(), small.clone(), t.faint());
        let q = ui.painter();
        let high = if p.opened == 0 { 0.0 } else { 10.0 };
        q.text(pos2(r.max.x - right, r.center().y - high), Align2::RIGHT_CENTER, &kind, small.clone(), if gone { t.red() } else { t.fg });
        q.text(pos2(r.max.x - right, r.center().y + 10.0), Align2::RIGHT_CENTER, ago(p.opened, time), small, t.faint());
    }

    pub fn adding(&self) -> bool {
        self.home.adding.is_some()
    }

    /// Projects found on this computer, to put in the list. Stays open, as
    /// one often adds more than one.
    pub fn adding_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut a) = self.home.adding.take().filter(|_| self.at_home) else { return };
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            let mut k = |key| i.consume_key(Modifiers::NONE, key);
            (k(Key::ArrowUp), k(Key::ArrowDown), k(Key::Enter), k(Key::Escape))
        });
        let mut add: Vec<PathBuf> = vec![];
        let mut done = esc;
        let r = egui::Modal::new(egui::Id::unique("adding")).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 14)).show(ctx, |ui| {
            let room = ctx.content_rect().size();
            ui.set_width((room.x - 60.0).min(680.0));
            ui.label(RichText::new("Add projects found on this computer").color(t.accent));
            ui.add_space(4.0);
            let edit = ui.add(TextEdit::singleline(&mut a.query).hint_text("Search").desired_width(f32::INFINITY).margin(Margin::symmetric(10, 5)));
            edit.request_focus();
            if edit.changed() {
                a.selected = 0;
            }
            ui.add_space(4.0);
            let q = a.query.trim();
            let mut list: Vec<Project> = self.home.found.iter().filter(|p| fits(q, &folder(p), p)).map(|p| Project { path: p.clone(), ..Project::default() }).collect();
            if !q.is_empty() {
                // Enter takes the first, so that is the one most alike.
                list.sort_by_key(|p| std::cmp::Reverse(files::fuzzy(q, &title(p))));
            }
            a.selected = (a.selected + down as usize).saturating_sub(up as usize).min(list.len().saturating_sub(1));
            if enter {
                add.extend(list.get(a.selected).map(|p| p.path.clone()));
            }
            let high = (room.y - 220.0).clamp(100.0, 420.0);
            // As high as before, so that nothing jumps while typing.
            ScrollArea::vertical().max_height(high).min_scrolled_height(high).auto_shrink(false).show(ui, |ui| {
                if list.is_empty() {
                    ui.label(RichText::new(if self.home.found.is_empty() { "Nothing else was found. Open a folder to add it." } else { "Nothing matches." }).color(t.muted()));
                }
                ui.spacing_mut().item_spacing.y = 2.0;
                for (n, p) in list.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 46.0), Sense::click());
                    if n == a.selected && (up || down) {
                        resp.scroll_to_me(None);
                    }
                    if n == a.selected || resp.hovered() {
                        ui.painter().rect_filled(r, t.small_radius(), if n == a.selected { t.picked() } else { t.hover() });
                    }
                    self.project_face(ui, t, r, p, 44.0, 0);
                    look::icon(ui.painter(), pos2(r.max.x - 18.0, r.center().y), 14.0, if resp.hovered() { t.accent } else { t.muted() }, look::ADD);
                    if resp.on_hover_text("Add to the list").clicked() {
                        add.push(p.path.clone());
                    }
                }
            });
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                done |= ui.button("Done").clicked();
                if ui.add_enabled(!list.is_empty(), egui::Button::new(if q.is_empty() { "Add all".into() } else { format!("Add these {}", list.len()) })).clicked() {
                    add = list.iter().map(|p| p.path.clone()).collect();
                }
            });
        });
        if !add.is_empty() {
            self.library(|l| add.iter().for_each(|p| {
                l.get(p);
            }));
            self.home.found.retain(|p| !add.contains(p));
            self.home.asked = false;
        }
        if !done && !r.backdrop_response.clicked() {
            self.home.adding = Some(a);
        }
    }

    fn project_menu(&mut self, ui: &mut Ui, t: &Theme, p: &Project, act: &mut Option<Box<dyn FnOnce(&mut App)>>) {
        let path = p.path.clone();
        let mut put = |f: Box<dyn FnOnce(&mut App)>| *act = Some(f);
        if ui.button("Open").clicked() {
            put(Box::new(move |a| a.open_project(&path)));
            return ui.close();
        }
        if ui.button("Open in a new window").clicked() {
            put(Box::new(move |a| a.new_window(&path)));
            return ui.close();
        }
        if ui.button("Show in file manager").clicked() {
            put(Box::new(move |a| a.show_in_folder(&path)));
            return ui.close();
        }
        ui.separator();
        ui.menu_button("Move to group", |ui| {
            for g in std::iter::once(&String::new()).chain(&self.lib.groups) {
                if ui.selectable_label(p.group == *g, if g.is_empty() { "No group" } else { g }).clicked() {
                    let (path, g) = (p.path.clone(), g.clone());
                    *act = Some(Box::new(move |a| a.library(|l| l.get(&path).group = g)));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("New group…").clicked() {
                self.naming = Some((Naming::NewGroup(Some(p.path.clone())), String::new()));
                ui.close();
            }
        });
        if ui.button("Change its name here…").clicked() {
            self.naming = Some((Naming::Project(p.path.clone()), title(p)));
            ui.close();
        }
        if crate::app::choice_button(ui, t, "Take off the list", true) {
            let path = p.path.clone();
            *act = Some(Box::new(move |a| {
                a.library(|l| l.projects.retain(|o| o.path != path));
                a.say("Taken off the list. Its files are untouched");
                a.home.asked = false;
            }));
            ui.close();
        }
    }

    /// The window that asks for a name.
    pub fn naming_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((what, mut text)) = self.naming.take() else { return };
        let (enter, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
        let head = match &what {
            Naming::NewGroup(_) => "New group".into(),
            Naming::Group(g) => format!("Rename the group {g}"),
            Naming::Project(_) => "Name in this list".into(),
            Naming::Plugin => "Name of the new plugin's folder".into(),
            Naming::NewFile(d) => format!("New file in {}", folder(d)),
            Naming::NewFolder(d) => format!("New folder in {}", folder(d)),
            Naming::File(f) => format!("Rename {}", folder(f)),
        };
        let (mut ok, mut no) = (enter, esc);
        let r = egui::Modal::new(egui::Id::unique("naming")).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 14)).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(head).color(t.accent));
            ui.add(TextEdit::singleline(&mut text).desired_width(f32::INFINITY)).request_focus();
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ok |= ui.button("OK").clicked();
                no |= ui.button("Cancel").clicked();
            });
        });
        if no || r.backdrop_response.clicked() {
            return;
        }
        let name = text.trim().to_owned();
        if !ok || name.is_empty() {
            self.naming = Some((what, text));
            return;
        }
        match what {
            Naming::NewGroup(p) => self.library(|l| {
                if !l.groups.contains(&name) {
                    l.groups.push(name.clone());
                }
                if let Some(p) = p {
                    let e = l.get(&p);
                    (e.group, e.pinned) = (name, false);
                }
            }),
            Naming::Group(old) => {
                self.library(|l| l.rename_group(&old, &name));
                if self.home.filter == Filter::Group(old) {
                    self.home.filter = Filter::Group(name);
                }
            }
            Naming::Project(p) => self.library(|l| l.get(&p).name = if name == folder(&p) { String::new() } else { name }),
            Naming::Plugin => {
                let bad = name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.starts_with('.');
                match if bad { Err("A folder can't be called that".into()) } else { crate::plugins::make(&name, &crate::plugins::NEW.replace("My plugin", &name)) } {
                    Ok(p) => {
                        self.options = None;
                        self.at_home = false;
                        self.open(&p);
                        self.say("Change this file, save it, then switch the plugin on in Settings > Plugins");
                    }
                    Err(e) => self.error(e),
                }
            }
            Naming::NewFile(d) => self.make(&d.join(name), false),
            Naming::NewFolder(d) => self.make(&d.join(name), true),
            Naming::File(f) => self.rename_file(&f, &name),
        }
    }
}

/// The page's own background.
pub fn page() -> Frame {
    Frame::new().inner_margin(Margin { left: 16, right: 16, top: 0, bottom: 8 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_round_trips() {
        let p = Project { path: "C:\\a é".into(), name: "A".into(), group: "Games".into(), pinned: true, opened: 1_800_000_000, files: vec!["C:\\a é\\x.cs".into()], front: 0, places: vec![[7, 3, 2]], tree: Tree { open: Some(vec!["C:\\a é\\:Items".into()]), plain: true, top: 4 } };
        // Everything closed is not the same as nothing known.
        let closed = Project { path: "C:\\b".into(), tree: Tree { open: Some(vec![]), ..Tree::default() }, ..Project::default() };
        let both = Library { projects: vec![closed, Project { path: "C:\\c".into(), ..Project::default() }], groups: vec![] };
        assert_eq!(Library::read(&Json::parse(&both.json().pretty()).unwrap()), both);
        let mut l = Library { projects: vec![p], groups: vec!["Web".into(), "Games".into()] };
        assert_eq!(Library::read(&Json::parse(&l.json().pretty()).unwrap()), l);
        assert_eq!(Library::read(&Json::Null), Library::default());
        l.rename_group("Games", "Web");
        assert_eq!((l.projects[0].group.as_str(), l.groups.len()), ("Web", 1));
        l.rename_group("Web", "");
        assert!(l.projects[0].group.is_empty() && l.groups.is_empty());
        l.get(Path::new("C:\\new"));
        assert_eq!(l.projects.len(), 2);
    }

    #[test]
    fn riders_list_is_understood() {
        let x = r#"<application><component name="RiderRecentProjectsManager"><option name="additionalInfo"><map><entry key="$USER_HOME$/a/A.sln"><value/></entry><entry key="E:/G/J/J.uproject"/><entry key="E:/G/J/J.sln"/></map></option></component></application>"#;
        let home = if cfg!(windows) { "C:/Users/me" } else { "/home/me" };
        let v = known(x, home);
        assert_eq!(v[0], PathBuf::from(format!("{home}/a")));
        assert_eq!(v.len(), if cfg!(windows) { 2 } else { 1 });
        let x = x.replace(r#"<entry key="E:/G/J/J.uproject"/>"#, r#"<entry key="$USER_HOME$/b/b.sln"><value><option name="activationTimestamp" value="9"/></value></entry>"#);
        assert_eq!(known(&x, home)[0], PathBuf::from(format!("{home}/b")));
    }

    #[test]
    fn versions_are_of_one_kind() {
        assert_eq!(["Unreal 5.6", "Unreal 5.3", ".NET", "Rust", "Folder", "missing", ""].map(family), ["Unreal", "Unreal", ".NET", "Rust", "Folder", "", ""]);
    }

    #[test]
    fn times_read_well() {
        assert_eq!([0, 30, 60, 7200, 86400 * 3].map(|s| ago(1000, 1000 + s)), ["just now", "just now", "1 minute ago", "2 hours ago", "3 days ago"]);
        assert_eq!(ago(0, 5), "");
    }
}
