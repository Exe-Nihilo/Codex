//! The window: what is open, commands, tabs, palette and keybinds.

use crate::{
    actions::Show,
    frame::HEADER,
    config::{self, Config},
    debug::Order,
    doc::Doc,
    editor,
    files::{self, Hit},
    frame::EditRuns,
    home::{self, Home, Library, Naming},
    intel::Intel,
    json::Json,
    lsp::{self, Want},
    db::{Connection, Table},
    look::{self, icon_button},
    panels::{Changes, Data, Term},
    keys,
    options::{Options, Page},
    plugins::{self, Plugin},
    project::{self, Task},
    run::Runs,
    runner::{self, Job},
    solution::Solution,
    vcs::{self, Change, Status},
    syntax::{self, Lang},
    theme::{self, Theme},
};
use eframe::egui::{self, Align, Align2, Color32, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers, Panel, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, vec2};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

/// Results from background work.
pub enum Msg {
    Index(PathBuf, Vec<PathBuf>),
    Search(u64, Vec<crate::search::Found>),
    /// From the server of the plugin with this id.
    Lsp(u64, String, Option<Json>),
    Status(u64, vcs::Vcs, Result<Status, String>),

    Vcs(u64, &'static str, Result<String, String>),
    Job(u64, runner::Event),
    Term(u64, Vec<u8>),
    Schema(u64, Result<Vec<Table>, String>),
    Results(u64, Result<Vec<Table>, String>),
    Survey(Vec<PathBuf>, HashMap<PathBuf, (String, String)>),
    Picked(Option<PathBuf>),
    PickedFile(String, Option<PathBuf>),
    Plugin(plugins::Answer),
    Debug(u64, crate::debug::News),
    /// For a file and a version of it.
    Folds(u64, i32, Vec<crate::fold::Fold>),
    Updates(crate::updates::News),
    Assets(u64, Arc<crate::blueprints::Assets>),
    /// Classes of an engine or of the project, and whether that is all.
    Classes(Option<PathBuf>, Vec<crate::templates::Class>, bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Files,
    Changes,
    Data,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Bottom {
    Terminal,
    Output,
    Results,
    Usages,
    Problems,
    Debug,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Save,
    SaveAll,
    CloseTab,
    OpenFolder,
    OpenFile,
    FindInFile,
    FindInFiles,
    /// Files, symbols and commands by their names.
    Everywhere,
    PickTheme,
    ToggleSidebar,
    ToggleBottom,
    Collapse,
    Expand,
    CollapseAll(crate::fold::Kind),
    ExpandAll,
    Settings,
    SettingsFile,
    /// A command of a plugin, by its folder and number.
    Plugin(String, usize),
    Definition,
    Usages,
    SwitchHeader,
    Rename,
    Complete,
    QuickActions,
    /// One of those the language server offered.
    Act(usize),
    RemoveUnused,
    Problems,
    RestartIntel,
    Updates,
    Update,
    Restart,
    Show(Side),
    PickTask,
    Build,
    /// The chosen run configuration. Restarts it if it runs.
    Run,
    Stop,
    /// The chosen configuration, under the debugger.
    Debug,
    /// Chooses a program that runs already.
    Attach,
    AttachTo(u32, String),
    Pause,
    StepOver,
    StepInto,
    StepOut,
    Breakpoint,
    ClearPoints,
    Refactor,
    Signature,
    Hint,
    Format,
    FormatSelection,
    Condition,
    DebugPanel,
    EditRuns,
    Output,
    Home,
    /// Picks a folder in Windows' own window.
    Browse,
    Back,
    Forward,
    Reveal,
    Commands,
    Task(Task),
    Terminal,
    NewTerminal,
    NewQuery,
    RunQuery,
    PickBranch,
    Branch(String),
    Theme(String),
    File(PathBuf),
    Folder(PathBuf),
}

type Entry = (&'static str, &'static str, Cmd);
pub const MENUS: &[(&str, &[Entry])] = &[
    (
        "File",
        &[
            ("All projects", "Ctrl+Shift+O", Cmd::Home),
            ("Open folder…", "", Cmd::Browse),
            ("Open a recent project…", "Ctrl+O", Cmd::OpenFolder),
            ("Save", "Ctrl+S", Cmd::Save),
            ("Save all", "Ctrl+Shift+S", Cmd::SaveAll),
            ("Close tab", "Ctrl+W", Cmd::CloseTab),
            ("Settings…", "Ctrl+Alt+S", Cmd::Settings),
        ],
    ),
    (
        "Edit",
        &[
            ("Find in file", "Ctrl+F", Cmd::FindInFile),
            ("Find in project", "Ctrl+Shift+F", Cmd::FindInFiles),
            ("Rename symbol", "F2", Cmd::Rename),
            ("Refactor this…", "Ctrl+Shift+R", Cmd::Refactor),
            ("Change signature…", "", Cmd::Signature),
            ("Complete", "Ctrl+Space", Cmd::Complete),
            ("Parameter hints", "Ctrl+Shift+Space", Cmd::Hint),
            ("Quick actions…", "Ctrl+.", Cmd::QuickActions),
            ("Format file", "Ctrl+K, Ctrl+D", Cmd::Format),
            ("Format selection", "Ctrl+K, Ctrl+F", Cmd::FormatSelection),
            ("Remove unused includes or usings", "", Cmd::RemoveUnused),
        ],
    ),
    (
        "View",
        &[
            ("Solution", "Alt+F", Cmd::Show(Side::Files)),
            ("Commit", "Alt+C", Cmd::Show(Side::Changes)),
            ("Databases", "Alt+D", Cmd::Show(Side::Data)),
            ("Left panel", "Alt+1", Cmd::ToggleSidebar),
            ("Bottom panel", "Alt+2", Cmd::ToggleBottom),
            ("Problems", "Alt+3", Cmd::Problems),
            ("Run output", "Alt+4", Cmd::Output),
            ("Debug panel", "Alt+5", Cmd::DebugPanel),
            ("Terminal", "Alt+T", Cmd::Terminal),
            ("New terminal", "", Cmd::NewTerminal),
            ("Collapse", "Ctrl+Minus", Cmd::Collapse),
            ("Expand", "Ctrl+Plus", Cmd::Expand),
            ("Collapse all methods", "Ctrl+Shift+Minus", Cmd::CollapseAll(crate::fold::Kind::Method)),
            ("Collapse all regions", "", Cmd::CollapseAll(crate::fold::Kind::Region)),
            ("Expand all", "Ctrl+Shift+Plus", Cmd::ExpandAll),
            ("Theme…", "Ctrl+Shift+T", Cmd::PickTheme),
        ],
    ),
    (
        "Navigate",
        &[
            ("Search everywhere…", keys::TWICE, Cmd::Everywhere),
            ("Go to file…", "Ctrl+P", Cmd::OpenFile),
            ("Back", "Alt+Left", Cmd::Back),
            ("Forward", "Alt+Right", Cmd::Forward),
            ("Definition", "F12", Cmd::Definition),
            ("Usages", "Shift+F12", Cmd::Usages),
            ("Header or source", "Alt+O", Cmd::SwitchHeader),
            ("Show this file in the solution", "Alt+L", Cmd::Reveal),
        ],
    ),
    (
        "Run",
        &[
            ("Build", "Ctrl+Shift+B", Cmd::Build),
            ("Run or restart", "F5", Cmd::Run),
            ("Debug", "Alt+F5", Cmd::Debug),
            ("Stop", "Shift+F5", Cmd::Stop),
            ("Debug a running program…", "Ctrl+Alt+P", Cmd::Attach),
            ("Breakpoint", "F9", Cmd::Breakpoint),
            ("Breakpoint condition…", "Shift+F9", Cmd::Condition),
            ("Remove all breakpoints", "Ctrl+Shift+F9", Cmd::ClearPoints),
            ("Step over", "F10", Cmd::StepOver),
            ("Step into", "F11", Cmd::StepInto),
            ("Step out", "Shift+F11", Cmd::StepOut),
            ("Pause", "Ctrl+Alt+F5", Cmd::Pause),
            ("Build and other tasks…", "Ctrl+F5", Cmd::PickTask),
            ("Edit configurations…", "", Cmd::EditRuns),
            ("New query", "", Cmd::NewQuery),
            ("Run query", "Ctrl+Enter", Cmd::RunQuery),
        ],
    ),
    ("Tools", &[("All commands…", "Ctrl+Shift+P", Cmd::Commands), ("Switch branch…", "", Cmd::PickBranch), ("Restart code intelligence", "", Cmd::RestartIntel), ("Check for updates", "", Cmd::Updates)]),
];

struct Palette {
    title: &'static str,
    query: String,
    items: Vec<(String, String, Cmd)>,
    /// Accepts a typed folder path as well as the listed items.
    path_entry: bool,
    selected: usize,
}

pub enum Ask {
    Discard(Change),
    Delete(PathBuf),
    /// Another project, while files have changes.
    Switch(PathBuf),
    /// Another project: in this window or a new one.
    Where(PathBuf),
    /// Closing while programs started here run.
    Running,
    /// Why it asks, the query, and where it runs.
    Query(String, String, Connection),
    CloseTab(u64),
    /// To the start page, after a click on the icon.
    Home,
    Quit,
    Overwrite(u64),
}

pub struct App {
    pub cfg: Config,
    pub live: theme::Live,
    pub theme_root: theme::Store,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,
    pub project: project::Kind,
    /// Goes up when a folder opens, so late answers for the old one are dropped.
    pub session: u64,
    pub intel: Intel,
    pub usages: Vec<Hit>,
    pub blueprints: crate::blueprints::Blueprints,
    pub last_edit: Instant,
    script_at: Instant,
    pub side: Side,
    pub changes: Changes,
    pub data: Data,
    pub jobs: Vec<Job>,
    pub job: u64,
    pub job_id: u64,
    pub term: Option<Term>,
    pub term_focused: bool,
    pub focus_term: bool,
    painted: Option<Theme>,
    /// Search matches, with the document state and text they belong to.
    marks: ((u64, i32, String), Vec<std::ops::Range<usize>>),
    pub root: Option<PathBuf>,
    pub at_home: bool,
    pub home: Home,
    pub lib: Library,
    pub naming: Option<(Naming, String)>,
    pub creating: Option<crate::templates::Create>,
    pub known: crate::templates::Known,
    pub solution: Solution,
    pub solution_at: Instant,
    /// The left panel shows folders as they are on disk.
    pub plain_files: bool,
    pub scroll_to: Option<PathBuf>,
    /// The first row of the solution that is seen, and one to begin with next.
    pub tree_top: usize,
    pub tree_to: Option<usize>,
    pub debug: crate::debugging::Debugging,
    pub runs: Runs,
    pub editing: Option<EditRuns>,
    /// Starts again as soon as it has stopped.
    pub again: Option<crate::run::Config>,
    pub nav: Vec<(PathBuf, usize)>,
    pub nav_at: usize,
    /// A menu that a script wants open.
    pub popup: String,
    pub options: Option<Options>,
    pub updates: crate::updates::Updates,
    /// Those that are on.
    pub plugins: Vec<Arc<Plugin>>,
    pub config_stamp: Option<std::time::SystemTime>,
    /// "Don't ask again", in a question that has it.
    remember: bool,
    /// Turns of the wheel that weren't enough for a step yet.
    zoom: f32,
    was_focused: bool,
    /// The icon in the top bar, and what it was drawn with.
    pub logo: Option<((crate::icon::Palette, usize), egui::TextureHandle)>,
    /// The colours of the window's icon, once it has one.
    window_icon: Option<crate::icon::Palette>,
    /// Mouse and keyboard input of a script, one step per picture.
    fake: VecDeque<egui::Event>,
    glide: crate::glide::Glide,
    pub index: Arc<Vec<PathBuf>>,
    pub open_dirs: HashSet<PathBuf>,
    pub listing: HashMap<PathBuf, (Instant, Vec<(PathBuf, bool)>)>,
    pub docs: Vec<Doc>,
    pub active: Option<u64>,
    pub next_id: u64,
    pub focus_editor: bool,
    /// Bring the tab in front into view.
    show_tab: bool,
    palette: Option<Palette>,
    find: Option<String>,
    focus_find: bool,
    pub sidebar: bool,
    pub bottom: Option<Bottom>,
    pub finder: crate::search::Finder,
    pub quick: Option<crate::search::Quick>,
    shift: keys::Twice,
    /// A function that gets other parameters.
    pub signature: Option<crate::refactor::Signature>,
    /// The first step of a keybind that has two.
    chord: Option<(Modifiers, Key)>,
    pub ask: Option<Ask>,
    quit: bool,
    pub status: (String, bool),
    disk_check: Instant,
    script: Vec<String>,
}

pub fn load_font(ctx: &egui::Context, cfg: &Config) {
    let mut fonts = egui::FontDefinitions::default();
    // Ours stays behind another one, for signs that one doesn't have.
    let ours = egui::FontData::from_static(include_bytes!("../fonts/JetBrainsMono-Regular.ttf"));
    let theirs = Some(&cfg.font).filter(|p| !p.is_empty()).and_then(|p| std::fs::read(p).ok()).map(egui::FontData::from_owned);
    for (name, data) in [("ours", Some(ours)), ("theirs", theirs)] {
        let Some(data) = data else { continue };
        fonts.font_data.insert(name.into(), Arc::new(data));
        for family in [FontFamily::Monospace, FontFamily::Proportional] {
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
    }
    // Last of all, Windows' signs: the dots that turn in a terminal, ticks, stars.
    if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/seguisym.ttf") {
        fonts.font_data.insert("signs".into(), Arc::new(egui::FontData::from_owned(bytes)));
        for family in [FontFamily::Monospace, FontFamily::Proportional] {
            fonts.families.entry(family).or_default().push("signs".into());
        }
    }
    // Windows' own icons. The family has to exist in any case.
    let mut icons = vec![];
    if let Some(bytes) = ["C:/Windows/Fonts/SegoeIcons.ttf", "C:/Windows/Fonts/segmdl2.ttf"].iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert(look::ICONS.into(), Arc::new(egui::FontData::from_owned(bytes)));
        icons.push(look::ICONS.to_owned());
    }
    icons.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name(look::ICONS.into()), icons);
    ctx.set_fonts(fonts);
}

impl App {
    pub fn new(ctx: &egui::Context, folder: Option<PathBuf>, script: Vec<String>, place: Option<crate::updates::Place>) -> Self {
        let (cfg, problem) = config::load();
        let theme_root = theme::Store::new();
        let seeded = theme_root.seed();
        let live = theme::Live::start(theme_root.clone(), theme::Own::of(&cfg));
        load_font(ctx, &cfg);
        // Ctrl with + and - collapses code. Sizes are in the settings.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        live.theme.apply(ctx, cfg.interface_size);
        let (tx, rx) = channel();
        let mut app = Self {
            cfg,
            live,
            theme_root,
            tx,
            rx,
            ctx: ctx.clone(),
            project: project::Kind::Folder,
            session: 0,
            intel: Intel::default(),
            usages: vec![],
            blueprints: Default::default(),
            last_edit: Instant::now(),
            script_at: Instant::now(),
            side: Side::Files,
            changes: Changes::default(),
            data: Data::default(),
            jobs: vec![],
            job: 0,
            job_id: 0,
            term: None,
            term_focused: false,
            focus_term: false,
            painted: None,
            marks: Default::default(),
            root: None,
            at_home: true,
            home: Home::default(),
            lib: Library::load(),
            naming: None,
            creating: None,
            known: Default::default(),
            solution: Solution::default(),
            solution_at: Instant::now(),
            plain_files: false,
            scroll_to: None,
            tree_top: 0,
            tree_to: None,
            debug: Default::default(),
            runs: Runs::default(),
            editing: None,
            again: None,
            nav: vec![],
            nav_at: 0,
            popup: String::new(),
            options: None,
            updates: Default::default(),
            plugins: vec![],
            config_stamp: config::stamp(),
            remember: false,
            zoom: 0.0,
            was_focused: true,
            logo: None,
            window_icon: None,
            fake: VecDeque::new(),
            glide: Default::default(),
            index: Arc::default(),
            open_dirs: HashSet::new(),
            listing: HashMap::new(),
            docs: vec![],
            active: None,
            next_id: 1,
            focus_editor: false,
            show_tab: false,
            palette: None,
            find: None,
            focus_find: false,
            sidebar: true,
            bottom: None,
            finder: Default::default(),
            quick: None,
            signature: None,
            chord: None,
            shift: Default::default(),
            ask: None,
            quit: false,
            status: Default::default(),
            disk_check: Instant::now(),
            script,
        };
        if let Err(e) = seeded {
            app.error(format!("Could not create the theme folder: {e}"));
        }
        if let Some(p) = problem {
            app.error(p);
        }
        app.load_plugins();
        // A folder that is gone doesn't count.
        let last = || app.lib.projects.iter().filter(|p| p.opened > 0 && p.path.is_dir()).max_by_key(|p| p.opened).map(|p| p.path.clone());
        let folder = folder.or_else(|| if app.cfg.start == "last project" { last() } else { None });
        match folder {
            Some(f) => app.open_folder(&f),
            None => app.go_home(),
        }
        app.start_updates();
        if let Some(p) = &place {
            crate::sys::put(p);
            if p.maximised {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        app.updates.place = place;
        app
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.status = (s.into(), false);
    }
    pub fn error(&mut self, s: impl Into<String>) {
        self.status = (s.into(), true);
    }

    /// Runs `f` on another thread and brings its result back to the window.
    pub fn background(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    pub fn open_folder(&mut self, dir: &Path) {
        if !dir.is_dir() {
            return self.error(format!("{} is not a folder", dir.display()));
        }
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.into());
        self.keep_tabs();
        self.docs.clear();
        self.active = None;
        (self.nav, self.nav_at) = (vec![], 0);
        self.at_home = false;
        self.root = Some(dir.clone());
        self.project = project::detect(&dir);
        self.session += 1;
        self.intel = Intel::default();
        self.usages.clear();
        self.blueprints = Default::default();
        self.open_dirs.clear();
        self.listing.clear();
        self.index = Arc::default();
        self.finder = Default::default();
        self.quick = None;
        self.solution = Solution::read(&self.project, &dir);
        self.find_runs();
        self.load_points();
        self.opened(&dir);
        // The solution as it was the last time.
        let tree = self.lib.get(&dir).tree.clone();
        self.open_dirs.extend(tree.open.unwrap_or_else(|| vec![dir.clone()]));
        (self.plain_files, self.tree_top, self.tree_to, self.scroll_to) = (tree.plain, tree.top, Some(tree.top), None);
        self.changes = Changes { vcs: vcs::Vcs::detect(&dir), ..Default::default() };
        self.term = None;
        self.load_connections();
        self.refresh_changes();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} - Codex", dir.file_name().unwrap_or_default().to_string_lossy())));
        self.reindex();
        // The files that were open the last time.
        let mut p = self.lib.get(&dir).clone();
        if !self.cfg.reopen_files {
            p.files.clear();
        }
        for (n, f) in p.files.iter().enumerate().filter(|(_, f)| f.is_file()) {
            let id = self.open(f);
            if let Some(place) = p.places.get(n)
                && let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == id)
            {
                d.put(*place);
            }
        }
        if let Some(f) = p.files.get(p.front).filter(|f| f.is_file()) {
            self.open(f);
        }
    }

    /// What the look that all apps share is called.
    pub fn shared_name(&self) -> &'static str {
        if theme::has_shell(&self.theme_root) { "Follow Sanctum" } else { "The usual one" }
    }

    pub fn palette_open(&self) -> bool {
        self.palette.is_some() || self.quick.is_some() || self.finder.open
    }
    /// Only one of them is open at a time.
    pub fn palette_close(&mut self) {
        (self.palette, self.quick, self.finder.open) = (None, None, false);
    }

    fn unsaved(&self) -> bool {
        self.docs.iter().any(|d| d.dirty() && d.path.is_some())
    }

    /// Opens a project where the settings say.
    pub fn open_project(&mut self, dir: &Path) {
        let here = self.root.as_deref().is_none_or(|r| same(r, dir));
        match self.cfg.open_in.as_str() {
            _ if here => self.switch_to(dir),
            "this window" => self.switch_to(dir),
            "new window" => self.new_window(dir),
            _ => (self.ask, self.remember) = (Some(Ask::Where(dir.into())), false),
        }
    }

    /// Opens another project in this window.
    pub fn switch_to(&mut self, dir: &Path) {
        if self.root.as_deref().is_some_and(|r| same(r, dir)) {
            self.at_home = false;
        } else if self.unsaved() {
            self.ask = Some(Ask::Switch(dir.into()));
        } else {
            self.open_folder(dir);
        }
    }

    pub fn reindex(&self) {
        if let Some(root) = self.root.clone() {
            self.background(move || Msg::Index(root.clone(), files::index(&root)));
        }
    }

    pub fn doc(&mut self) -> Option<&mut Doc> {
        self.docs.iter_mut().find(|d| Some(d.id) == self.active)
    }

    pub fn show_doc(&mut self, id: u64) {
        self.active = Some(id);
        self.show_tab = true;
        self.focus_editor = true;
    }

    pub fn open(&mut self, path: &Path) -> Option<u64> {
        if let Some(d) = self.docs.iter().find(|d| d.path.as_deref().is_some_and(|p| same(p, path))) {
            let id = d.id;
            self.show_doc(id);
            return Some(id);
        }
        match Doc::open(self.next_id, path) {
            Ok(d) => {
                if let Some(why) = d.readonly.clone() {
                    self.say(why);
                }
                Some(self.add(d))
            }
            Err(e) => {
                self.error(format!("Can't open {}: {e}", path.display()));
                None
            }
        }
    }

    pub fn add(&mut self, d: Doc) -> u64 {
        let id = d.id;
        self.next_id = id + 1;
        let after = self.docs.iter().position(|d| Some(d.id) == self.active).map_or(self.docs.len(), |i| i + 1);
        self.docs.insert(after, d);
        self.show_doc(id);
        id
    }

    /// Shows generated text, such as a diff, in a read-only tab.
    pub fn show_text(&mut self, title: &str, text: &str, lang: Lang) {
        self.docs.retain(|d| !(d.path.is_none() && d.title == title));
        let mut d = Doc::scratch(self.next_id, title, text, lang);
        d.readonly = Some("This tab is read-only".into());
        self.add(d);
    }

    pub fn goto(&mut self, path: &Path, line: usize, col: usize) {
        if self.open(path).is_some()
            && let Some(d) = self.doc()
        {
            let at = d.at(line, col);
            d.set_cursor(at, false);
        }
    }

    fn save(&mut self, id: u64, force: bool) -> bool {
        let Some(d) = self.docs.iter_mut().find(|d| d.id == id) else { return true };
        if d.path.is_none() || (!d.dirty() && !force) {
            return true;
        }
        let name = d.title.clone();
        if self.cfg.trim_spaces || self.cfg.final_newline {
            d.tidy(self.cfg.trim_spaces, self.cfg.final_newline);
        }
        let path = d.path.clone();
        match d.save(force) {
            Ok(()) => {
                self.say(format!("Saved {name}"));
                self.saved(id);
                self.after_saving(&path.unwrap_or_default());
                self.refresh_changes();
                true
            }
            Err(_) if d.disk_changed && !force => {
                self.ask = Some(Ask::Overwrite(id));
                false
            }
            Err(e) => {
                self.error(format!("Can't save {name}: {e}"));
                false
            }
        }
    }

    pub fn save_all(&mut self) -> bool {
        let ids: Vec<_> = self.docs.iter().filter(|d| d.dirty() && d.path.is_some()).map(|d| d.id).collect();
        ids.into_iter().all(|id| self.save(id, false))
    }

    pub fn close(&mut self, id: u64, force: bool) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else { return };
        if self.docs[i].dirty() && self.docs[i].path.is_some() && !force {
            self.ask = Some(Ask::CloseTab(id));
            return;
        }
        let gone = self.docs.remove(i);
        self.forget_mistakes(&gone);
        for s in self.intel.servers.values_mut() {
            s.closed(id);
        }
        if self.active == Some(id) {
            self.active = self.docs.get(i.min(self.docs.len().saturating_sub(1))).map(|d| d.id);
            self.focus_editor = true;
        }
    }

    pub fn open_palette(&mut self, title: &'static str, items: Vec<(String, String, Cmd)>) {
        self.palette_close();
        self.palette = Some(Palette { title, query: String::new(), items, path_entry: false, selected: 0 });
    }

    pub fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Save => {
                if let Some(id) = self.active {
                    self.save(id, false);
                }
            }
            Cmd::SaveAll => {
                self.save_all();
            }
            Cmd::CloseTab => {
                if let Some(id) = self.active {
                    self.close(id, false);
                }
            }
            Cmd::OpenFile => {
                let items = self.index.iter().map(|p| (self.rel(p), String::new(), Cmd::File(p.clone()))).collect();
                self.open_palette("Go to file", items);
            }
            Cmd::OpenFolder => {
                let items = {
                    let mut v = self.lib.projects.clone();
                    v.sort_by_key(|p| std::cmp::Reverse(p.opened));
                    v.into_iter().map(|p| (format!("{}  {}", home::title(&p), p.path.display()), p.group, Cmd::Folder(p.path))).collect()
                };
                self.open_palette("Open folder: pick one or type a path", items);
                self.palette.as_mut().unwrap().path_entry = true;
            }
            Cmd::PickTheme => {
                let shared = (self.shared_name().to_owned(), String::new(), Cmd::Theme(String::new()));
                let items = [shared].into_iter().chain(self.theme_root.list().into_iter().map(|t| (t.clone(), String::new(), Cmd::Theme(t)))).collect();
                self.open_palette("Theme of Codex", items);
            }
            Cmd::Theme(t) => match self.set_config(Config { theme: t, ..self.cfg.clone() }) {
                Ok(()) => self.say(format!("Theme: {}", self.live.theme.name)),
                Err(e) => self.error(format!("Can't change theme: {e}")),
            },
            Cmd::FindInFile => {
                let sel = self.doc().map(|d| d.selected_text()).filter(|s| !s.is_empty() && !s.contains('\n'));
                self.find = Some(sel.or(self.find.take()).unwrap_or_default());
                self.focus_find = true;
            }
            Cmd::FindInFiles => {
                // What was typed in the other window, or what is selected.
                let typed = self.quick.as_ref().map(|q| q.query.trim().to_owned()).filter(|q| !q.is_empty());
                let query = typed.or_else(|| self.doc().map(|d| d.selected_text()).filter(|s| !s.is_empty() && !s.contains('\n')));
                self.open_finder(query);
            }
            Cmd::Everywhere => self.open_quick(""),
            Cmd::Collapse | Cmd::Expand | Cmd::CollapseAll(_) | Cmd::ExpandAll => {
                if let Some(d) = self.doc() {
                    match cmd {
                        Cmd::Collapse => d.collapse(),
                        Cmd::Expand => d.expand(),
                        Cmd::CollapseAll(kind) => d.collapse_all(kind),
                        _ => d.fold(false, |_| true),
                    }
                }
            }
            Cmd::ToggleSidebar => self.sidebar = !self.sidebar,
            Cmd::ToggleBottom => self.bottom = if self.bottom.is_some() { None } else { Some(Bottom::Output) },
            Cmd::Settings => self.open_options(Page::Projects),
            Cmd::SettingsFile => {
                self.at_home = false;
                self.open(&config::file());
            }
            Cmd::Plugin(id, n) => self.run_plugin(&id, n),
            Cmd::Definition => self.ask_here(Want::Definition),
            Cmd::Usages => self.ask_here(Want::References),
            Cmd::SwitchHeader => self.ask_here(Want::SwitchHeader),
            Cmd::Complete => self.complete(),
            Cmd::QuickActions => self.ask_actions(Show::All),
            Cmd::Refactor => self.ask_actions(Show::Refactor),
            Cmd::Signature => self.change_signature(),
            Cmd::Hint => self.ask_hint(),
            Cmd::Format => self.format(false),
            Cmd::FormatSelection => self.format(true),
            Cmd::Act(n) => self.act(n),
            Cmd::RemoveUnused => self.remove_unused(),
            Cmd::Rename => {
                if let Some(w) = self.doc().map(|d| d.rope.slice(d.word_at(d.cursor)).to_string()).filter(|w| !w.is_empty()) {
                    self.intel.renaming = self.assets_of(&w);
                    self.intel.rename = Some(w);
                }
            }
            Cmd::Problems => self.bottom = Some(Bottom::Problems),
            Cmd::Show(s) => (self.side, self.sidebar) = (s, true),
            Cmd::Build => match self.tasks().into_iter().next() {
                Some(t) => self.start(t),
                None => self.say("Nothing to build here"),
            },
            Cmd::PickTask => {
                let items = self.tasks().into_iter().map(|t| (t.name.clone(), String::new(), Cmd::Task(t))).collect();
                self.open_palette("Run a project task", items);
            }
            Cmd::Task(t) => self.start(t),
            // Goes on, if the debugger holds a program.
            Cmd::Run if self.debug.session.as_ref().is_some_and(|s| s.paused()) => self.step(Order::Go),
            Cmd::Run if self.runs.debug => self.debug_picked(),
            Cmd::Run => self.run_picked(),
            Cmd::Debug => self.debug_picked(),
            Cmd::Attach => self.pick_program(),
            Cmd::AttachTo(pid, name) => self.attach(pid, &name),
            Cmd::Pause => self.step(Order::Pause),
            Cmd::StepOver => self.step(Order::Over),
            Cmd::StepInto => self.step(Order::Into),
            Cmd::StepOut => self.step(Order::Out),
            Cmd::Breakpoint | Cmd::Condition => {
                if let Some(l) = self.doc().map(|d| d.line_of(d.cursor)) {
                    if cmd == Cmd::Condition { self.ask_condition(l) } else { self.toggle_point(l) }
                }
            }
            Cmd::Updates => {
                // The answer is shown there.
                if self.options.is_none() {
                    self.open_options(Page::Updates);
                }
                self.look_for_updates();
            }
            Cmd::Update => self.install_update(),
            Cmd::Restart => self.restart(),
            Cmd::ClearPoints => self.clear_points(),
            Cmd::DebugPanel => self.bottom = Some(Bottom::Debug),
            Cmd::Stop => self.stop_job(),
            Cmd::EditRuns => self.edit_runs(),
            Cmd::Output => self.bottom = Some(Bottom::Output),
            Cmd::Home => self.go_home(),
            Cmd::Browse => self.background(|| Msg::Picked(crate::sys::pick_folder())),
            Cmd::Back => self.travel(true),
            Cmd::Forward => self.travel(false),
            Cmd::Reveal => self.reveal(),
            Cmd::Commands => {
                let mut v: Vec<_> = MENUS.iter().flat_map(|m| m.1).map(|(n, k, c)| ((*n).to_owned(), self.keys_of(n, k), c.clone())).collect();
                v.extend(self.plugin_commands().into_iter().map(|(name, k, id, n)| (name.clone(), self.keys_of(&name, &k), Cmd::Plugin(id, n))));
                self.open_palette("Commands", v);
            }
            Cmd::Terminal => (self.bottom, self.focus_term) = (Some(Bottom::Terminal), true),
            Cmd::NewTerminal => {
                self.new_terminal();
                self.bottom = Some(Bottom::Terminal);
            }
            Cmd::NewQuery => {
                self.at_home = false;
                self.new_query();
            }
            Cmd::RunQuery => self.run_query(),
            Cmd::PickBranch => self.pick_branch(),
            Cmd::Branch(b) => self.switch_branch(b),
            Cmd::RestartIntel => {
                self.restart_intel();
                self.say("Restarting code intelligence");
            }
            Cmd::File(p) => {
                self.open(&p);
            }
            Cmd::Folder(p) => self.open_project(&p),
        }
    }

    /// Gives the window something as if it was pressed, in the next picture.
    pub fn later(&mut self, e: egui::Event) {
        self.fake.push_back(e);
        self.ctx.request_repaint();
    }

    fn ask_here(&mut self, want: Want) {
        let at = self.doc().map_or(0, |d| d.cursor);
        self.ask(want, at, "");
    }

    fn saved(&mut self, id: u64) {
        if let Some(d) = self.docs.iter().find(|d| d.id == id)
            && let Some(s) = lsp::helper(d).and_then(|k| self.intel.servers.get_mut(&k))
        {
            s.saved(d);
        }
    }

    pub fn rel(&self, p: &Path) -> String {
        self.root.as_ref().and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p).display().to_string()
    }

    fn keybinds(&mut self, ctx: &egui::Context) {
        const CS: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        // The second step of a keybind, or something else: either way it ends.
        if let Some(first) = self.chord {
            if ctx.input(|i| i.pointer.any_pressed()) {
                self.chord = None;
                self.say("");
            } else if let Some((m, k)) = ctx.input_mut(keys::take_any) {
                self.chord = None;
                self.say("");
                let own = self.plugin_commands().into_iter().map(|(name, k, id, n)| (self.keys_of(&name, &k), Cmd::Plugin(id, n)));
                let mut all = MENUS.iter().flat_map(|m| m.1).map(|(name, k, c)| (self.keys_of(name, k), c.clone())).chain(own);
                // Ctrl may be let go in between.
                let held = |x: Modifiers| keys::held(x) == keys::held(m) && x.shift == m.shift && x.alt == m.alt;
                let found = all.find(|a| keys::chord(&a.0).is_some_and(|c| c[0] == first && c[1].1 == k && (m.is_none() || held(c[1].0))));
                match found {
                    Some((_, c)) => self.run(c),
                    None if k == Key::Escape => {}
                    None => self.say(format!("Nothing has the keybind {}, {}", keys::name(first.0, first.1), keys::name(m, k))),
                }
            }
            return;
        }
        let mut all: Vec<(Modifiers, Key, Cmd)> = MENUS.iter().flat_map(|m| m.1).filter_map(|(name, k, c)| keys::parse(&self.keys_of(name, k)).map(|(m, k)| (m, k, c.clone()))).collect();
        all.extend(self.plugin_commands().into_iter().filter_map(|(name, k, id, n)| keys::parse(&self.keys_of(&name, &k)).map(|(m, k)| (m, k, Cmd::Plugin(id, n)))));
        all.sort_by_key(|k| std::cmp::Reverse(keys::held(k.0)));
        for (b, c) in [(egui::PointerButton::Extra1, Cmd::Back), (egui::PointerButton::Extra2, Cmd::Forward)] {
            if ctx.input(|i| i.pointer.button_pressed(b)) {
                self.run(c);
            }
        }
        let sql = self.doc().is_some_and(|d| d.lang == Lang::Sql);
        for (m, k, c) in all {
            // In the terminal, everything except Alt keybinds belongs to the shell.
            if (self.term_focused && !m.alt) || (c == Cmd::RunQuery && !sql) {
                continue;
            }
            if ctx.input_mut(|i| keys::take(i, m, k)) {
                self.run(c);
            }
        }
        if self.term_focused {
            return;
        }
        let firsts = MENUS.iter().flat_map(|m| m.1).map(|(name, k, _)| self.keys_of(name, k)).chain(self.plugin_commands().into_iter().map(|(name, k, ..)| self.keys_of(&name, &k)));
        let mut firsts: Vec<_> = firsts.filter_map(|k| keys::chord(&k)).map(|c| c[0]).collect();
        firsts.dedup();
        if let Some((m, k)) = firsts.into_iter().find(|(m, k)| ctx.input_mut(|i| keys::take(i, *m, *k))) {
            self.chord = Some((m, k));
            self.say(format!("{}, and then…", keys::name(m, k)));
        }
        for (m, step) in [(CS, self.docs.len().saturating_sub(1)), (Modifiers::COMMAND, 1)] {
            if ctx.input_mut(|i| i.consume_key(m, Key::Tab))
                && let Some(i) = self.docs.iter().position(|d| Some(d.id) == self.active)
            {
                let id = self.docs[(i + step) % self.docs.len()].id;
                self.show_doc(id);
            }
        }
        if !self.palette_open() && self.find.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.find = None;
            self.focus_editor = true;
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.live.poll() {
            self.live.theme.apply(ctx, self.cfg.interface_size);
        }
        ctx.request_repaint_after(theme::Live::EVERY);
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Index(root, files) if Some(&root) == self.root.as_ref() => {
                    self.index = Arc::new(files);
                    self.files_changed();
                    self.read_assets();
                }
                Msg::Assets(s, a) if s == self.session => self.got_assets(a),
                Msg::Search(id, found) => self.search_done(id, found),
                Msg::Lsp(s, kind, m) if s == self.session => self.intel_message(kind, m),
                Msg::Status(s, v, r) if s == self.session && Some(v) == self.changes.vcs => match r {
                    Ok(st) => self.changes.status = st,
                    Err(e) => self.error(format!("Source control: {}", e.lines().next().unwrap_or(""))),
                },
                Msg::Vcs(s, what, r) if s == self.session => self.vcs_done(what, r),
                Msg::Job(id, e) => self.job_event(id, e),
                Msg::Term(id, b) => self.term_output(id, &b),
                Msg::Schema(run, r) if run == self.data.schema_run => self.schema_done(r),
                Msg::Results(run, r) if run == self.data.run => (self.data.busy, self.data.results) = (false, r),
                Msg::Survey(found, about) => self.surveyed(found, about),
                Msg::Picked(Some(p)) => self.open_project(&p),
                Msg::PickedFile(what, Some(p)) => self.picked_file(&what, p),
                Msg::Plugin(a) => self.plugin_done(a),
                Msg::Updates(n) => self.update_news(n),
                Msg::Classes(engine, v, done) => self.got_classes(engine, v, done),
                Msg::Debug(id, n) => self.debug_news(id, n),
                Msg::Folds(id, version, found) => {
                    if let Some(d) = self.docs.iter_mut().find(|d| d.id == id && d.version == version) {
                        d.set_folds(found);
                    }
                }
                _ => {}
            }
        }
        self.follow_solution();
        self.follow_place();
        if self.disk_check.elapsed() > Duration::from_secs(1) {
            self.disk_check = Instant::now();
            self.follow_updates();
            for d in &mut self.docs {
                d.check_disk();
            }
            // Another window or a person changed the settings.
            if self.options.is_none() && config::stamp() != self.config_stamp {
                self.reload_config();
            }
        }
        if self.updates.restart && ctx.input(|i| i.viewport().close_requested()) {
            self.updates.place = crate::sys::place();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit && self.unsaved() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ask = Some(Ask::Quit);
        } else if ctx.input(|i| i.viewport().close_requested()) && !self.quit && self.cfg.ask_running && self.jobs.iter().any(|j| j.pid.is_some() && !j.keep) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ask = Some(Ask::Running);
        }
    }

    /// Saves when another program comes to the front or this window is put away.
    fn save_when_leaving(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true) && !i.viewport().minimized.unwrap_or(false));
        let was = std::mem::replace(&mut self.was_focused, focused);
        // Perhaps from Unreal, where something was saved.
        if !was && focused {
            self.read_assets();
        }
        if was && !focused && self.cfg.autosave && self.ask.is_none() {
            // A file that changed elsewhere needs a decision, not a question
            // in a window nobody looks at.
            let ids: Vec<u64> = self.docs.iter().filter(|d| d.dirty() && d.path.is_some() && !d.disk_changed).map(|d| d.id).collect();
            for id in ids {
                self.save(id, false);
            }
        }
    }

    /// Commands given with `--do`, used for checks and scripting.
    fn run_script(&mut self) {
        // Wait for the file list so searches have something to look through.
        if self.script.is_empty() || (self.root.is_some() && self.index.is_empty()) {
            return;
        }
        while !self.script.is_empty() && Instant::now() >= self.script_at {
            let step = self.script.remove(0);
            let (name, arg) = step.split_once(' ').unwrap_or((&step, ""));
            match name {
                "open" => {
                    let p = self.root.clone().unwrap_or_default().join(arg);
                    self.open(&p);
                }
                "line" => {
                    let n = arg.parse::<usize>().unwrap_or(1).max(1) - 1;
                    if let Some(d) = self.doc() {
                        let at = d.at(n, 0);
                        d.set_cursor(at, false);
                    }
                }
                "type" => {
                    if let Some(d) = self.doc() {
                        d.insert(arg);
                    }
                }
                "search" => self.open_finder(Some(arg.into())),
                "everywhere" => self.open_quick(arg),
                "wait" => self.script_at = Instant::now() + Duration::from_secs(arg.parse().unwrap_or(1)),
                "on" => {
                    if let Some(d) = self.doc()
                        && let Some(r) = d.find(arg, 0, true)
                    {
                        d.set_cursor(r.start, false);
                    }
                }
                "end" => {
                    if let Some(d) = self.doc() {
                        let at = d.line_end(d.line_of(d.cursor));
                        d.set_cursor(at, false);
                    }
                }
                "definition" => self.run(Cmd::Definition),
                "usages" => self.run(Cmd::Usages),
                "switch" => self.run(Cmd::SwitchHeader),
                "complete" => self.run(Cmd::Complete),
                "problems" => self.run(Cmd::Problems),
                // Places in the window: "click 40 60", "drag 40 60 40 200".
                "click" | "menu" | "middle" | "drag" | "hover" => {
                    let v: Vec<f32> = arg.split(' ').filter_map(|n| n.parse().ok()).collect();
                    let spots: Vec<egui::Pos2> = v.chunks_exact(2).map(|p| egui::pos2(p[0], p[1])).collect();
                    if let (Some(from), Some(to)) = (spots.first().copied(), spots.last().copied()) {
                        let button = match name {
                            "menu" => egui::PointerButton::Secondary,
                            "middle" => egui::PointerButton::Middle,
                            _ => egui::PointerButton::Primary,
                        };
                        let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
                        self.fake.push_back(egui::Event::PointerMoved(from));
                        if name != "hover" {
                            self.fake.push_back(press(from, true));
                            if from != to {
                                self.fake.extend((1..=4).map(|n| egui::Event::PointerMoved(from.lerp(to, n as f32 / 4.0))));
                            }
                            self.fake.push_back(press(to, false));
                        }
                    }
                }
                "key" => {
                    if let Some(key) = Key::from_name(arg) {
                        self.fake.extend([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
                    }
                }
                "text" => self.fake.push_back(egui::Event::Text(arg.into())),
                "wheel" | "scroll" => self.fake.push_back(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, arg.parse().unwrap_or(1.0)), phase: egui::TouchPhase::Move, modifiers: if name == "wheel" { Modifiers::COMMAND } else { Modifiers::NONE }, source: egui::MouseWheelSource::Wheel }),
                "notice" => self.updates.pretend(arg),
                "minimize" => self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                "home" => self.run(Cmd::Home),
                "settings" => {
                    self.open_options(Page::ALL.iter().find(|p| p.1.to_lowercase().starts_with(arg)).map_or(Page::Projects, |p| p.0));
                }
                "setting" => {
                    if let Some(o) = &mut self.options {
                        o.query = arg.into();
                    }
                }
                "project" => self.open_project(Path::new(arg)),
                "keys" => {
                    if let Some((m, key)) = keys::parse(arg) {
                        self.fake.extend([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }));
                    }
                }
                "popup" => self.popup = arg.into(),
                "pick" => self.pick_run(arg),
                "run" => self.run(Cmd::Run),
                "stop" => self.run(Cmd::Stop),
                "configs" => self.run(Cmd::EditRuns),
                "reveal" => self.run(Cmd::Reveal),
                "back" => self.run(Cmd::Back),
                "forward" => self.run(Cmd::Forward),
                "plain" => self.plain_files = true,
                "query" => self.home.query = arg.into(),
                "switch-to" => self.switch_to(Path::new(arg)),
                "size" => {
                    let v: Vec<f32> = arg.split(' ').filter_map(|n| n.parse().ok()).collect();
                    if let [w, h] = v[..] {
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w, h)));
                    }
                }
                "maximize" => self.ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)),
                "restart" => self.run(Cmd::Restart),
                "quit" => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                "changes" => self.run(Cmd::Show(Side::Changes)),
                "diff" => {
                    let c = self.changes.status.changes.iter().find(|c| c.path.ends_with(arg)).cloned();
                    if let (Some(c), Some(v), Some(r)) = (c, self.changes.vcs, self.root.clone()) {
                        self.vcs_done("diff", v.diff(&r, &c));
                    }
                }
                "data" => {
                    self.run(Cmd::Show(Side::Data));
                    self.load_schema();
                }
                "sql" => {
                    let c = self.data.connections.get(self.data.active).cloned();
                    self.query_tab(arg, c);
                    self.run_query();
                }
                "terminal" => self.run(Cmd::Terminal),
                "send" => self.term_type(&format!("{arg}\r")),
                "task" => match self.tasks().into_iter().find(|t| t.name.contains(arg)) {
                    Some(t) => self.start(t),
                    None => self.error(format!("No task called {arg}")),
                },
                "rename" => self.ask_rename(arg),
                "class" | "template" => {
                    let dir = self.root.clone().unwrap_or_default().join(arg);
                    if name == "class" { self.create_class(&dir) } else { self.create_from_template(&dir) }
                }
                "find" => self.find = Some(arg.into()),
                "files" => {
                    self.run(Cmd::OpenFile);
                    self.palette.as_mut().unwrap().query = arg.into();
                }
                "theme" => self.run(Cmd::Theme(arg.into())),
                "expand" => {
                    let p = self.root.clone().unwrap_or_default().join(arg);
                    self.open_dirs.insert(p);
                }
                _ => self.error(format!("Unknown --do step: {step}")),
            }
        }
    }

    fn ask_rename(&mut self, name: &str) {
        let at = self.doc().map_or(0, |d| d.cursor);
        self.ask(Want::Rename, at, name);
    }

    // ---- drawing ----

    fn tabs(&mut self, ui: &mut Ui, t: &Theme) {
        let (mut show, mut close, mut others) = (None, None, None);
        if self.docs.is_empty() {
            return;
        }
        let room = ui.available_width();
        let icons: Vec<_> = self.docs.iter().map(|d| move |p: &egui::Painter, at| look::file_icon(p, at, d.path.as_deref().unwrap_or(Path::new(&d.title)), t, false)).collect();
        let tabs: Vec<look::Tab> = (self.docs.iter().zip(&icons))
            .map(|(d, i)| look::Tab { id: egui::Id::unique(("file", d.id)), text: &d.title, on: Some(d.id) == self.active, end: if d.dirty() && d.path.is_some() { look::End::Changed } else { look::End::Close }, lead: Some(i) })
            .collect();
        let most = self.cfg.tab_most.min(room - 20.0).max(60.0);
        let widths: Vec<f32> = tabs.iter().map(|tab| tab.width(ui, most)).collect();
        let front = tabs.iter().position(|tab| tab.on);
        let fits = look::tabs_width(&widths) <= room;
        let list = !fits && self.cfg.tabs == "list";
        const LIST: f32 = 48.0;
        let rows = match self.cfg.tabs.as_str() {
            "rows" => look::tab_rows(&widths, room),
            "list" if list => vec![look::tabs_that_fit(&widths, room - LIST, front)],
            _ => vec![(0..tabs.len()).collect()],
        };
        let bring = std::mem::take(&mut self.show_tab);
        let mut draw = |ui: &mut Ui, at: egui::Pos2, row: &[usize]| {
            let places = look::tab_places(at, row.iter().map(|n| widths[*n]));
            let mut open = None;
            // The one in front last: its feet lie on its neighbours.
            for (n, r) in row.iter().zip(&places).filter(|p| Some(*p.0) != front).chain(row.iter().zip(&places).filter(|p| Some(*p.0) == front)) {
                let (d, tab) = (&self.docs[*n], &tabs[*n]);
                let (resp, shut) = tab.show(ui, t, *r);
                if shut {
                    close = Some(d.id);
                } else if resp.clicked() {
                    show = Some(d.id);
                }
                if tab.on {
                    open = Some(*r);
                    if bring {
                        resp.scroll_to_me(None);
                    }
                }
                let resp = resp.on_hover_text(d.path.as_ref().map_or(d.title.clone(), |p| p.display().to_string()));
                resp.context_menu(|ui| {
                    for (text, what) in [("Close", 0), ("Close others", 1), ("Close all", 2)] {
                        if ui.button(text).clicked() {
                            match what {
                                0 => close = Some(d.id),
                                n => others = Some((d.id, n == 2)),
                            }
                            ui.close();
                        }
                    }
                });
            }
            open
        };
        let (_, area) = ui.allocate_space(vec2(room, look::TAB_HEIGHT * rows.len() as f32));
        for (n, row) in rows.iter().enumerate() {
            let at = area.min + vec2(0.0, n as f32 * look::TAB_HEIGHT);
            let open = if fits || self.cfg.tabs != "scroll" {
                draw(ui, at, row)
            } else {
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(at, vec2(room, look::TAB_HEIGHT))));
                // The wheel moves them sideways. A bar would lie on top of them.
                ui.style_mut().always_scroll_the_only_direction = true;
                ScrollArea::horizontal()
                    .id_salt("tabs")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(&mut ui, |ui| {
                        let (_, r) = ui.allocate_space(vec2(look::tabs_width(&widths), look::TAB_HEIGHT));
                        draw(ui, r.min, row)
                    })
                    .inner
            };
            t.tab_line(ui.painter(), area.x_range(), at.y + look::TAB_HEIGHT, open);
        }
        if list {
            let r = egui::Rect::from_min_size(area.min + vec2(room - LIST + 4.0, 1.0), vec2(LIST - 4.0, 26.0));
            let resp = ui.interact(r, ui.scope_id().with("all tabs"), Sense::click());
            if resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
                ui.painter().rect_filled(r, t.small_radius(), t.hover());
            }
            let hidden = tabs.len() - rows[0].len();
            ui.painter().text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, format!("+{hidden}"), egui::TextStyle::Small.resolve(ui.style()), t.muted());
            look::icon(ui.painter(), r.right_center() - vec2(11.0, 0.0), 9.0, t.muted(), look::DOWN);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "All open files"));
            egui::Popup::menu(&resp).width(340.0).show(|ui| {
                ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for ((d, tab), icon) in self.docs.iter().zip(&tabs).zip(&icons) {
                        let line = look::line(ui, t, None, "", if tab.end == look::End::Changed { "not saved" } else { "" }, tab.on);
                        let p = ui.painter_at(line.rect.with_max_x(line.rect.max.x - if tab.end == look::End::Changed { 84.0 } else { 8.0 }));
                        icon(&p, line.rect.left_center() + vec2(14.0, 0.0));
                        p.text(line.rect.left_center() + vec2(30.0, 0.0), Align2::LEFT_CENTER, &d.title, egui::TextStyle::Body.resolve(ui.style()), t.fg);
                        let line = line.on_hover_text(d.path.as_ref().map_or(d.title.clone(), |p| p.display().to_string()));
                        crate::glide::take_middle(&line);
                        if line.middle_clicked() {
                            close = Some(d.id);
                        } else if line.clicked() {
                            show = Some(d.id);
                            ui.close();
                        }
                    }
                });
            });
            resp.on_hover_text("All open files");
        }
        if let Some(id) = show {
            self.show_doc(id);
        }
        if let Some(id) = close {
            self.close(id, false);
        }
        if let Some((keep, all)) = others {
            // One with changes asks, and stays until that is answered.
            let ids: Vec<u64> = self.docs.iter().map(|d| d.id).filter(|id| all || *id != keep).collect();
            for id in ids {
                self.close(id, false);
            }
        }
    }

    /// How many errors and warnings the file has, on top of the code. `corner` is
    /// the right top one.
    fn problem_count(&mut self, ui: &mut Ui, t: &Theme, corner: egui::Pos2) {
        let mut count = |s: u8| self.doc().map_or(0, |d| d.diags.iter().filter(|d| d.severity == s).count());
        let (errors, warnings) = (count(1), count(2));
        if errors + warnings == 0 {
            return;
        }
        let place = egui::Rect::from_min_max(corner - vec2(160.0, 0.0), corner + vec2(0.0, 26.0));
        let mut go = None;
        // It takes drags as well, or the code below would move its cursor here.
        let whole = egui::UiBuilder::new().max_rect(place).layout(Layout::right_to_left(Align::Center)).sense(Sense::click_and_drag());
        ui.scope_builder(whole, |ui| {
            // Its background is known once the numbers are there.
            let back = ui.painter().add(egui::Shape::Noop);
            ui.add_space(8.0);
            for (n, c, i, severity, tip) in [(warnings, t.yellow(), look::PROBLEMS, 2, "Next warning"), (errors, t.red(), look::Icon::Glyph('\u{EA39}'), 1, "Next error")] {
                if n > 0 && ui.add(egui::Label::new(RichText::new(n.to_string()).color(c)).sense(Sense::click())).on_hover_text(tip).clicked() | icon_button(ui, t, i, tip, false, Some(c)).clicked() {
                    go = Some(severity);
                }
            }
            ui.painter().set(back, egui::Shape::rect_filled(ui.min_rect(), t.small_radius(), t.popup()));
        });
        if let Some(s) = go {
            self.next_problem(s);
        }
    }

    /// Goes to the next error or warning after the cursor, or to the first one
    /// when there are no more.
    fn next_problem(&mut self, severity: u8) {
        let Some(d) = self.doc() else { return };
        let places: Vec<usize> = d.diags.iter().filter(|x| x.severity == severity).map(|x| d.from_lsp(x.start)).collect();
        if let Some(at) = places.iter().filter(|p| **p > d.cursor).min().or(places.iter().min()) {
            d.set_cursor(*at, false);
            self.focus_editor = true;
        }
    }

    fn find_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(mut q) = self.find.take() else { return };
        let marked = self.marks.1.len();
        ui.horizontal(|ui| {
            ui.label(RichText::new("find").color(t.accent));
            let r = ui.add(TextEdit::singleline(&mut q).desired_width(320.0));
            if std::mem::take(&mut self.focus_find) {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let back = ui.input(|i| i.modifiers.shift);
            let typed = r.changed();
            if enter {
                r.request_focus();
            }
            if let Some(d) = self.doc() {
                let n = marked;
                ui.label(RichText::new(format!("{n} matches, Enter / Shift+Enter")).color(t.muted()));
                if enter || typed {
                    let s = d.selection();
                    let from = if typed || back { s.start } else { s.end };
                    if let Some(hit) = d.find(&q, from, !back || typed) {
                        d.select(hit);
                    }
                }
            }
        });
        self.find = Some(q);
    }

    /// Whose colours the open file has.
    pub fn doc_palette(&self) -> syntax::Palette {
        let path = self.docs.iter().find(|d| Some(d.id) == self.active).and_then(|d| d.path.as_deref());
        path.map_or(syntax::Palette::Theme, |p| self.palette_of(p))
    }
    pub fn palette_of(&self, path: &Path) -> syntax::Palette {
        let plugin = crate::language::of_file(path).map(|l| l.0);
        plugin.map_or(syntax::Palette::Theme, |p| self.cfg.code_colours.get(&p.id).and_then(|n| syntax::Palette::by_name(n)).unwrap_or(p.palette))
    }

    /// Looks for what can be collapsed in the open file, after a pause in typing.
    fn find_folds(&mut self) {
        const PAUSE: Duration = Duration::from_millis(250);
        let wait = PAUSE.saturating_sub(self.last_edit.elapsed());
        let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == self.active) else { return };
        let marks = d.path.as_deref().and_then(crate::language::of_file).and_then(|l| l.1.regions);
        d.foldable = marks.is_some() || crate::fold::has_blocks(d.lang);
        if d.folds_asked == d.version {
            return;
        }
        if d.folds_asked != 0 && !wait.is_zero() {
            return self.ctx.request_repaint_after(wait);
        }
        d.folds_asked = d.version;
        if !d.foldable {
            return d.folds.clear();
        }
        let (id, version, rope, lang) = (d.id, d.version, d.rope.clone(), d.lang);
        self.background(move || Msg::Folds(id, version, crate::fold::find(&rope, lang, marks.as_ref())));
    }

    fn editor(&mut self, ui: &mut Ui, t: &Theme) {
        self.tabs(ui, t);
        self.find_bar(ui, t);
        self.query_bar(ui, t);
        let font = FontId::new(self.cfg.font_size, FontFamily::Monospace);
        self.wheel_zoom(ui);
        let c = &self.cfg;
        let palette = self.doc_palette();
        let view = editor::View { tab: c.tab_width, numbers: c.line_numbers, current_line: c.current_line, guides: c.indent_guides, palette };
        // A click beside the code takes the keyboard away from it in the same
        // picture, so what was opened with one gets it in the next.
        let clicked = ui.input(|i| i.pointer.any_click());
        if clicked && self.focus_editor {
            ui.ctx().request_repaint();
        }
        let focus = !clicked && std::mem::take(&mut self.focus_editor) && !self.palette_open() && self.ask.is_none() && self.options.is_none();
        let find = self.find.clone().unwrap_or_default();
        let mut reload = false;
        let help = [("Search everywhere…", keys::TWICE, "search everywhere"), ("Go to file…", "Ctrl+P", "go to file"), ("All commands…", "Ctrl+Shift+P", "commands"), ("Settings…", "Ctrl+Alt+S", "settings")].map(|h| format!("{}  {}", self.keys_of(h.0, h.1), h.2)).join("\n\n");
        let Some(d) = self.doc() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(help).color(t.muted()));
            });
            return;
        };
        if d.disk_changed {
            ui.horizontal(|ui| {
                ui.label(RichText::new("This file changed on disk while you have unsaved edits.").color(t.yellow()));
                reload = choice_button(ui, t, "Load the disk version", true);
            });
        }
        if reload {
            d.reload();
        }
        let key = (d.id, d.version, find);
        if self.marks.0 != key {
            let hits = self.doc().map_or(vec![], |d| d.find_all(&key.2));
            self.marks = (key, hits);
        }
        let marks = std::mem::take(&mut self.marks.1);
        self.follow_edits();
        self.find_folds();
        self.follow_assets();
        let gutter = self.gutter();
        let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == self.active) else { return };
        d.gutter = gutter;
        let before = d.version;
        // The code goes to the edges of the tile. On glass the current line is
        // a rounded patch, which needs the space around it.
        let room = ui.available_rect_before_wrap();
        // The scroll bars keep off the edges, and as far from the bottom as before.
        const BARS: f32 = 5.0;
        let (side, bars) = if t.glass() { (0.0, 0.0) } else { (tile_margin(t) as f32, BARS) };
        let wide = room.expand2(vec2(side, 0.0)).with_max_y(room.max.y + bars);
        let mut code = ui.new_child(egui::UiBuilder::new().max_rect(wide));
        let s = &mut code.spacing_mut().scroll;
        s.bar_outer_margin = bars;
        s.floating_allocated_width += bars;
        let mut out = editor::show(&mut code, d, t, &font, &marks, focus, view);
        ui.advance_cursor_after_rect(room);
        self.marks.1 = marks;
        if d.version != before {
            self.last_edit = Instant::now();
        }
        if let Some(l) = out.point {
            self.toggle_point(l);
        }
        if let Some(l) = out.condition {
            self.ask_condition(l);
        }
        if let Some(at) = out.note {
            self.show_note(at);
        }
        if let Some(c) = out.typed {
            self.typed(c);
        }
        if let Some(at) = out.follow {
            self.ask(Want::Definition, at, "");
        }
        if out.menu {
            self.ask_actions(Show::No);
        }
        if let Some(r) = out.response.take() {
            // Beside the code, that click is about a breakpoint.
            if out.condition.is_none() {
                r.context_menu(|ui| self.code_menu(ui));
            }
            if r.context_menu_opened() || self.glide.on() {
                out.hover = None;
            }
        }
        // Left of the scroll bar.
        self.problem_count(ui, t, egui::pos2(wide.max.x - 18.0, wide.min.y + 6.0));
        self.intel_ui(&ui.ctx().clone(), t, &out);
    }

    /// A notch of the wheel is some lines of code. To zoom, it stays 0.2.
    fn scroll_speed(&self, ctx: &egui::Context) {
        let notch = self.cfg.scroll_lines * editor::row_height(ctx, &FontId::monospace(self.cfg.font_size));
        ctx.options_mut(|o| (o.input_options.line_scroll_speed, o.input_options.scroll_zoom_speed) = (notch, 0.2 / notch));
    }

    /// Ctrl+wheel over the code, or what was chosen. The new size is kept.
    fn wheel_zoom(&mut self, ui: &Ui) {
        let Some(held) = keys::wheel(&self.keys_of(keys::ZOOM.0, keys::ZOOM.1)) else { return };
        if self.options.is_some() || !ui.rect_contains_pointer(ui.max_rect()) {
            return;
        }
        let notch = ui.ctx().options(|o| o.input_options.line_scroll_speed);
        self.zoom += ui.input_mut(|i| {
            if held == Modifiers::COMMAND || (held.command && i.modifiers.matches_exact(held)) {
                // A notch of the wheel is 0.2. So do two fingers on a touchpad.
                i.zoom_delta().ln() / 0.2
            } else if i.modifiers.matches_exact(held) {
                // Otherwise the code would scroll as well. Shift makes it sideways.
                let d = std::mem::take(&mut i.smooth_scroll_delta);
                (d.x + d.y) / notch
            } else {
                0.0
            }
        });
        let step = (self.zoom + 0.05 * self.zoom.signum()).trunc();
        if step == 0.0 {
            return;
        }
        self.zoom -= step;
        let mut c = self.cfg.clone();
        c.font_size = (c.font_size + step).clamp(8.0, 40.0);
        match self.set_config(c) {
            Ok(()) => self.say(format!("Size of code: {}", self.cfg.font_size)),
            Err(e) => self.error(e),
        }
    }

    fn bottom(&mut self, ui: &mut Ui, t: &Theme, which: Bottom) {
        let wide = ui.max_rect().x_range();
        ui.horizontal(|ui| {
            let name = match which {
                Bottom::Terminal => "Terminal",
                Bottom::Output => "Run",
                Bottom::Results if !self.data.from.is_empty() => &format!("Query results: {}", self.data.from),
                Bottom::Results => "Query results",
                Bottom::Usages => "Usages",
                Bottom::Problems => "Problems",
                Bottom::Debug => "Debug",
            };
            ui.label(RichText::new(name).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, t, look::HIDE, "Hide", false, None).clicked() {
                    self.bottom = None;
                }
                if which == Bottom::Output {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.job_tabs(ui, t, wide));
                }
            });
        });
        match which {
            Bottom::Terminal => self.terminal_panel(ui, t),
            Bottom::Output => self.output_panel(ui, t),
            Bottom::Results => self.results_panel(ui, t),
            Bottom::Usages => {
                let hits = std::mem::take(&mut self.usages);
                let both = self.blueprints.shown.is_some();
                ui.columns(1 + both as usize, |c| {
                    c[0].label(RichText::new(format!("{} usages in code", hits.len())).color(t.accent3));
                    self.hit_list(&mut c[0], t, &hits);
                    if both {
                        self.mention_list(&mut c[1], t);
                    }
                });
                self.usages = hits;
            }
            Bottom::Problems => self.problems(ui, t),
            Bottom::Debug => self.debug_panel(ui, t),
        }
    }

    fn problems(&mut self, ui: &mut Ui, t: &Theme) {
        let mut hits: Vec<_> = self.intel.diags.iter().flat_map(|(p, v)| v.iter().filter(|d| d.severity <= 2).map(move |d| (d.severity, Hit { path: p.clone(), line: d.start.0, col: d.start.1, text: d.message.replace('\n', " ") }))).collect();
        hits.sort_by(|a, b| (a.0, &a.1.path, a.1.line).cmp(&(b.0, &b.1.path, b.1.line)));
        let errors = hits.iter().filter(|h| h.0 == 1).count();
        ui.label(RichText::new(format!("{errors} errors, {} warnings", hits.len() - errors)).color(if errors > 0 { t.red() } else { t.accent }));
        let hits: Vec<_> = hits.into_iter().map(|h| h.1).collect();
        self.hit_list(ui, t, &hits);
    }

    fn hit_list(&mut self, ui: &mut Ui, t: &Theme, hits: &[Hit]) {
        let mut go = None;
        let h = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, h, hits.len(), |ui, range| {
            for hit in &hits[range] {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                if r.hovered() {
                    ui.painter().rect_filled(rect, t.row_radius(), t.hover());
                }
                let font = egui::TextStyle::Body.resolve(ui.style());
                let p = ui.painter_at(rect);
                let name = format!("{}:{}  ", hit.path.file_name().unwrap_or_default().to_string_lossy(), hit.line + 1);
                let a = p.text(rect.left_center(), Align2::LEFT_CENTER, name, font.clone(), t.accent);
                p.text(a.right_center(), Align2::LEFT_CENTER, &hit.text, font, t.fg);
                if r.on_hover_text(hit.path.display().to_string()).clicked() {
                    go = Some(hit.clone());
                }
            }
        });
        if let Some(h) = go {
            self.goto(&h.path, h.line, h.col);
        }
    }

    fn palette_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut p) = self.palette.take() else { return };
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            let mut k = |key| i.consume_key(Modifiers::NONE, key);
            (k(Key::ArrowUp), k(Key::ArrowDown), k(Key::Enter), k(Key::Escape))
        });
        let files = p.title == "Go to file";
        let mut found: Vec<(i32, usize)> = p
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| Some((if files { files::fuzzy_path(&p.query, &it.0) } else { files::fuzzy(&p.query, &it.0) }?, i)))
            .collect();
        if !p.query.is_empty() {
            found.sort_by_key(|(s, i)| (-s, *i));
        }
        found.truncate(200);
        if down {
            p.selected += 1;
        }
        if up {
            p.selected = p.selected.saturating_sub(1);
        }
        p.selected = p.selected.min(found.len().saturating_sub(1));
        let mut chosen = enter.then(|| found.get(p.selected).map(|f| f.1)).flatten();
        let modal = egui::Modal::new(egui::Id::unique("palette")).frame(t.popup_frame(Stroke::new(t.shared.border, t.accent), t.radius(), 12));
        let r = modal.show(ctx, |ui| {
            ui.set_width(640.0);
            ui.label(RichText::new(p.title).color(t.accent));
            let edit = ui.add(TextEdit::singleline(&mut p.query).desired_width(f32::INFINITY));
            edit.request_focus();
            if edit.changed() {
                p.selected = 0;
            }
            ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (row, (_, i)) in found.iter().enumerate() {
                    let (name, hint, _) = &p.items[*i];
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    let on = row == p.selected;
                    if on || r.hovered() {
                        ui.painter().rect_filled(rect, t.row_radius(), if on { t.picked() } else { t.hover() });
                    }
                    if on && (up || down) {
                        r.scroll_to_me(None);
                    }
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let q = ui.painter_at(rect);
                    q.text(rect.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, name, font.clone(), t.fg);
                    q.text(rect.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, hint, font, t.muted());
                    if r.clicked() {
                        chosen = Some(*i);
                    }
                }
            });
        });
        let typed = PathBuf::from(p.query.trim().trim_matches('"'));
        if enter && p.path_entry && typed.is_absolute() {
            self.run(Cmd::Folder(typed));
        } else if let Some(i) = chosen {
            let cmd = p.items.swap_remove(i).2;
            self.focus_editor = true;
            self.run(cmd);
        } else if esc || r.backdrop_response.clicked() {
            self.focus_editor = true;
        } else {
            self.palette = Some(p);
        }
    }

    fn ask_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(ask) = self.ask.take() else { return };
        let title = |app: &Self, id: u64| app.docs.iter().find(|d| d.id == id).map_or(String::new(), |d| d.title.clone());
        let (text, yes, no) = match &ask {
            Ask::Discard(c) => (format!("Discard your changes to {}? This cannot be undone.", c.path), "Discard changes", "Keep them"),
            Ask::Delete(p) => (format!("Move {} to the recycle bin?", self.rel(p)), "Delete", ""),
            Ask::Switch(_) => ("Some files have unsaved changes.".into(), "Save all and switch", "Discard changes and switch"),
            Ask::Where(p) => (format!("Where should {} open?", p.file_name().unwrap_or_default().to_string_lossy()), "This window", "New window"),
            Ask::Running => ("Programs you started here are still running.".into(), "Stop them and quit", ""),
            Ask::Query(why, ..) => (why.clone(), "Run it", "Don't run"),
            Ask::CloseTab(id) => (format!("{} has unsaved changes.", title(self, *id)), "Save", "Discard changes"),
            Ask::Home if self.unsaved() => ("Go back to the start page? Some files have unsaved changes. Either way they stay open.".into(), "Save all and go", "Go without saving"),
            Ask::Home => ("Go back to the start page? Everything is saved, and your files stay open.".into(), "Go to the start page", ""),
            Ask::Quit => ("Some files have unsaved changes.".into(), "Save all and quit", "Discard changes and quit"),
            Ask::Overwrite(id) => (format!("{} was changed by another program.", title(self, *id)), "Keep my version", "Load the disk version"),
        };
        let modal = egui::Modal::new(egui::Id::unique("ask")).frame(t.popup_frame(Stroke::new(t.shared.border, t.yellow()), t.radius(), 16));
        // Which answers throw something away.
        let risky = match &ask {
            Ask::Discard(_) | Ask::Delete(_) | Ask::Query(..) => (true, false),
            // Nothing is lost: the files stay open.
            Ask::Where(_) | Ask::Home => (false, false),
            Ask::Running => (true, false),
            _ => (false, true),
        };
        let where_ = matches!(ask, Ask::Where(_));
        let mut remember = self.remember;
        let choice = modal
            .show(ctx, |ui| {
                ui.label(text);
                ui.add_space(8.0);
                if where_ {
                    ui.horizontal(|ui| {
                        crate::options::switch(ui, t, "Always do this", &mut remember);
                        ui.label("Always do this");
                    });
                    ui.add_space(8.0);
                }
                ui.horizontal(|ui| {
                    if choice_button(ui, t, yes, risky.0) {
                        Some(1)
                    } else if !no.is_empty() && choice_button(ui, t, no, risky.1) {
                        Some(2)
                    } else if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        Some(0)
                    } else {
                        None
                    }
                })
                .inner
            })
            .inner;
        self.remember = remember;
        match (choice, ask) {
            (None, ask) => self.ask = Some(ask),
            (Some(1), Ask::Discard(c)) => self.discard(c),
            (Some(1), Ask::Delete(p)) => self.delete(&p),
            (Some(c @ (1 | 2)), Ask::Switch(p)) => {
                if c == 2 || self.save_all() {
                    self.open_folder(&p);
                }
            }
            (Some(c @ (1 | 2)), Ask::Where(p)) => {
                if remember {
                    let open_in = config::OPEN_IN[c].0.into();
                    if let Err(e) = self.set_config(Config { open_in, ..self.cfg.clone() }) {
                        self.error(e);
                    }
                }
                if c == 1 { self.switch_to(&p) } else { self.new_window(&p) }
            }
            (Some(1), Ask::Running) => {
                self.quit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            (Some(1), Ask::Query(_, sql, c)) => self.send_query(sql, c),
            (Some(1), Ask::CloseTab(id)) => {
                if self.save(id, false) {
                    self.close(id, false);
                }
            }
            (Some(2), Ask::CloseTab(id)) => self.close(id, true),
            (Some(c @ (1 | 2)), Ask::Home) => {
                if c == 2 || self.save_all() {
                    self.go_home();
                }
            }
            (Some(c @ (1 | 2)), Ask::Quit) => {
                if c == 2 || self.save_all() {
                    self.quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.updates.restart = false;
                }
            }
            (Some(0), Ask::Quit | Ask::Running) => self.updates.restart = false,
            (Some(1), Ask::Overwrite(id)) => {
                self.save(id, true);
            }
            (Some(2), Ask::Overwrite(id)) => {
                if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
                    d.reload();
                }
            }
            _ => {}
        }
    }
}

impl Drop for App {
    /// Builds and servers started here stop with the window.
    fn drop(&mut self) {
        if !self.at_home {
            self.keep_tabs();
        }
        for pid in self.jobs.iter().filter(|j| !j.keep && !self.debugged(j.id)).filter_map(|j| j.pid) {
            runner::stop(pid);
        }
        self.leave_debugged();
        if self.updates.restart {
            self.start_again();
        }
    }
}

/// Same file, ignoring case and slash direction on Windows.
pub fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    if cfg!(windows) { norm(a) == norm(b) } else { a == b }
}

pub fn flat(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Button::new(text).frame_when_inactive(false).stroke(Stroke::NONE))
}

/// True when clicked. What throws something away turns red, but only under
/// the mouse or with the keyboard on it.
pub fn choice_button(ui: &mut Ui, t: &Theme, text: &str, risky: bool) -> bool {
    ui.scope(|ui| {
        if risky {
            let w = &mut ui.visuals_mut().widgets;
            for s in [&mut w.hovered, &mut w.active] {
                s.fg_stroke.color = t.red();
            }
        }
        ui.button(text).clicked()
    })
    .inner
}

/// Between the edge of a tile and what is in it. Rounder tiles need more.
fn tile_margin(t: &Theme) -> i8 {
    6 + (t.shared.radius * 0.3) as i8
}

/// A tile with a gap around it. `active` puts the accent colour on its edge.
fn tile(ui: &mut Ui, t: &Theme, active: bool, add: impl FnOnce(&mut Ui)) {
    tile_of(ui, t, t.see_through(t.bg), 1.0, active, add);
}

/// How much of the coding pane's background the panel at the side has. The rest
/// is what the window has behind everything.
const SIDE: f32 = 0.3;

/// A tile with its own colour. Glass keeps the one all its tiles have. `cover`:
/// how much of it there is, from 0 to 1.
fn tile_of(ui: &mut Ui, t: &Theme, fill: Color32, cover: f32, active: bool, add: impl FnOnce(&mut Ui)) {
    let gap = (t.shared.gap * 0.5) as i8;
    let (fill, line) = if t.glass() { (t.bg.gamma_multiply(t.shared.pane()), Stroke::NONE) } else { (fill, Stroke::new(t.shared.border, if active { t.accent } else { t.border() })) };
    let r = Frame::new().fill(fill.gamma_multiply(cover)).corner_radius(t.radius()).stroke(line).inner_margin(Margin::same(tile_margin(t))).outer_margin(Margin::same(gap)).show(ui, add);
    if t.glass() {
        t.light(ui.painter(), r.response.rect.shrink(gap as f32), active);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(e) = self.fake.pop_front() {
            input.events.retain(|e| !matches!(e, egui::Event::PointerGone));
            // Windows sends the letter as well, unless Ctrl is held.
            let letter = if let egui::Event::Key { key, pressed: true, modifiers: m, .. } = &e { Some(key.name().to_lowercase()).filter(|n| n.len() == 1 && !m.command) } else { None };
            input.events.push(e);
            input.events.extend(letter.map(egui::Event::Text));
            ctx.request_repaint();
        }
        self.glide.input(ctx, input);
    }

    /// Also runs while the window is minimised, when nothing is drawn.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.save_when_leaving(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.scroll_speed(&ctx);
        self.glide.scroll(&ctx);
        self.run_script();
        // Always looked at, so that it knows what was pressed in between.
        let twice = ctx.input(|i| self.shift.pressed(&i.events, i.time));
        if self.ask.is_none() && self.debug.asking.is_none() && self.signature.is_none() && self.naming.is_none() && !self.adding() && self.creating.is_none() && self.editing.is_none() && self.options.is_none() && !self.finder.open {
            self.keybinds(&ctx);
            if twice && self.quick.is_none() && self.keys_of("Search everywhere", keys::TWICE) == keys::TWICE {
                self.run(Cmd::Everywhere);
            }
        }
        let t = self.live.theme.clone();
        if !self.palette_open() && self.ask.is_none() {
            self.popup_keys(&ctx);
            // Only for the code: elsewhere Tab goes to the next field.
            let writing = self.options.is_none() && self.naming.is_none() && self.creating.is_none() && self.editing.is_none() && self.find.is_none() && !self.at_home && !self.term_focused;
            if writing && !self.plugins.is_empty() && ctx.input(|i| i.key_pressed(Key::Tab) && i.modifiers.is_none()) && self.snippet() {
                ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
            }
        }
        self.palette_ui(&ctx, &t);
        self.quick_ui(&ctx, &t);
        self.finder_ui(&ctx, &t);
        self.rename_ui(&ctx, &t);
        self.condition_ui(&ctx, &t);
        self.signature_ui(&ctx, &t);
        self.intel_sync();
        self.find_mistakes();
        self.ask_ui(&ctx, &t);
        self.naming_ui(&ctx, &t);
        self.adding_ui(&ctx, &t);
        self.create_ui(&ctx, &t);
        self.runs_ui(&ctx, &t);
        self.options_ui(&ctx, &t);

        let icon = t.icon(&self.cfg.icon);
        if self.window_icon != Some(icon) && crate::sys::icon(&icon) {
            self.window_icon = Some(icon);
        }
        if self.painted.as_ref() != Some(&t) {
            let c = |c: Color32| [c.r(), c.g(), c.b()];
            let blur = if !t.shared.see_through() { master::Blur::None } else { t.shared.blur };
            crate::sys::title_bar(c(t.bg), c(t.fg), c(t.border()), t.shared.see_through());
            crate::sys::blur(blur);
            crate::sys::own_header();
            // Once more: on a screen with another scale the size was changed.
            if let Some(p) = self.updates.place.take() {
                crate::sys::put(&p);
            }
            self.painted = Some(t.clone());
        }
        let t = Theme { shared: t.shared.seen(ctx.input(|i| i.focused)), ..t };
        ui.painter().rect_filled(ui.max_rect(), 0.0, t.window());
        let clear = Frame::new();
        Panel::top("bar").exact_size(HEADER).frame(clear.inner_margin(Margin { left: 8, ..Margin::ZERO })).show_separator_line(false).show(ui, |ui| self.header(ui, &t));
        self.update_notice(&ctx, &t);
        if self.at_home {
            self.term_focused = false;
            // The start page has no status bar of its own.
            if let Some(what) = self.updates.busy() {
                Panel::bottom("status").exact_size(22.0).frame(clear.inner_margin(Margin::symmetric(16, 0))).show_separator_line(false).show(ui, |ui| {
                    ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| crate::frame::busy_ui(ui, &t, &[(what.to_owned(), None)]));
                });
            }
            egui::CentralPanel::default().frame(home::page()).show(ui, |ui| {
                tile(ui, &t, false, |ui| {
                    ui.set_min_size(ui.available_size());
                    self.home_ui(ui, &t);
                });
            });
            self.glide.show(&ctx, &t);
            return;
        }
        Panel::bottom("status").exact_size(22.0).frame(clear.inner_margin(Margin::symmetric(12, 0))).show_separator_line(false).show(ui, |ui| self.status_bar(ui, &t));
        let strip = clear.inner_margin(Margin::symmetric(5, 0));
        Panel::left("left strip").exact_size(38.0).frame(strip).resizable(false).show_separator_line(false).show(ui, |ui| self.left_strip(ui, &t));
        if self.bottom != Some(Bottom::Terminal) {
            self.term_focused = false;
        }
        if let Some(b) = self.bottom {
            Panel::bottom("bottom").default_size(240.0).size_range(100.0..=700.0).resizable(true).frame(clear).show_separator_line(false).show(ui, |ui| {
                tile(ui, &t, self.term_focused, |ui| {
                    ui.set_min_size(ui.available_size());
                    self.bottom(ui, &t, b);
                });
            });
        }
        if self.sidebar {
            Panel::left("side").default_size(320.0).size_range(160.0..=700.0).frame(clear).show_separator_line(false).show(ui, |ui| {
                tile_of(ui, &t, t.bg, SIDE, false, |ui| {
                    ui.set_min_size(ui.available_size());
                    match self.side {
                        Side::Changes => {
                            self.panel_head(ui, &t, "Commit");
                            self.changes_panel(ui, &t);
                        }
                        Side::Data => {
                            self.panel_head(ui, &t, "Databases");
                            self.data_panel(ui, &t);
                        }
                        Side::Files => self.solution_panel(ui, &t),
                    }
                });
            });
        }
        egui::CentralPanel::default().frame(clear).show(ui, |ui| {
            // Solid, so that code stands out from the panels around it.
            tile_of(ui, &t, t.bg, 1.0, false, |ui| self.editor(ui, &t));
        });
        self.glide.show(&ctx, &t);
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn signs_of_terminals_can_be_seen() {
        let ctx = egui::Context::default();
        load_font(&ctx, &Config::default());
        let mut missing = String::new();
        let mut o = ctx.run_ui(Default::default(), |ui| {
            let id = egui::FontId::monospace(14.0);
            missing = "→─█⠋✔✗★📋".chars().filter(|c| !ui.fonts_mut(|f| f.has_glyph(&id, *c))).collect();
        });
        o.textures_delta.clear();
        assert_eq!(missing, "");
    }
}
