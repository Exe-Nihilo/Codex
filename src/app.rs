//! The window: what is open, commands, tabs, palette and shortcuts.

use crate::{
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
    syntax::Lang,
    theme::{self, Theme},
};
use eframe::egui::{self, Align, Align2, Color32, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers, Panel, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, vec2};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

/// Results from background work.
pub enum Msg {
    Index(PathBuf, Vec<PathBuf>),
    Search(u64, Vec<Hit>),
    /// From the server of the plugin with this id.
    Lsp(u64, String, Option<Json>),
    Status(u64, Result<Status, String>),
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
    Updates(crate::updates::News),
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
    Search,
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
    PickTheme,
    ToggleSidebar,
    ToggleBottom,
    Settings,
    SettingsFile,
    /// A command of a plugin, by its folder and number.
    Plugin(String, usize),
    Definition,
    Usages,
    SwitchHeader,
    Rename,
    Complete,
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
            ("Complete", "Ctrl+Space", Cmd::Complete),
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
            ("Master theme…", "Ctrl+Shift+T", Cmd::PickTheme),
        ],
    ),
    (
        "Navigate",
        &[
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
    pub solution: Solution,
    pub solution_at: Instant,
    /// The left panel shows folders as they are on disk.
    pub plain_files: bool,
    pub scroll_to: Option<PathBuf>,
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
    pub logo: Option<egui::TextureHandle>,
    /// Mouse and keyboard input of a script, one step per picture.
    fake: VecDeque<egui::Event>,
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
    query: String,
    pub focus_query: bool,
    hits: Vec<Hit>,
    searching: bool,
    search_gen: Arc<AtomicU64>,
    pub ask: Option<Ask>,
    quit: bool,
    pub status: (String, bool),
    disk_check: Instant,
    script: Vec<String>,
}

pub fn load_font(ctx: &egui::Context, cfg: &Config) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [cfg.font.as_str(), "C:/Windows/Fonts/CascadiaCode.ttf", "C:/Windows/Fonts/consola.ttf"];
    if let Some(bytes) = candidates.iter().filter(|p| !p.is_empty()).find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("main".into(), Arc::new(egui::FontData::from_owned(bytes)));
        for family in [FontFamily::Monospace, FontFamily::Proportional] {
            fonts.families.entry(family).or_default().insert(0, "main".into());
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
    pub fn new(ctx: &egui::Context, folder: Option<PathBuf>, script: Vec<String>) -> Self {
        let (cfg, problem) = config::load();
        let theme_root = theme::Store::new();
        let seeded = theme_root.seed();
        let live = theme::Live::start(theme_root.clone());
        load_font(ctx, &cfg);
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
            solution: Solution::default(),
            solution_at: Instant::now(),
            plain_files: false,
            scroll_to: None,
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
            fake: VecDeque::new(),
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
            query: String::new(),
            focus_query: false,
            hits: vec![],
            searching: false,
            search_gen: Arc::default(),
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
        self.open_dirs.clear();
        self.listing.clear();
        self.index = Arc::default();
        self.hits.clear();
        self.solution = Solution::read(&self.project, &dir);
        self.open_dirs.insert(dir.clone());
        self.find_runs();
        self.load_points();
        self.opened(&dir);
        self.changes = Changes { vcs: vcs::Vcs::detect(&dir), ..Default::default() };
        self.term = None;
        self.load_connections();
        self.refresh_changes();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} - Grimoire", dir.file_name().unwrap_or_default().to_string_lossy())));
        self.reindex();
        // The files that were open the last time.
        let mut p = self.lib.get(&dir).clone();
        if !self.cfg.reopen_files {
            p.files.clear();
        }
        for f in p.files.iter().filter(|f| f.is_file()) {
            self.open(f);
        }
        if let Some(f) = p.files.get(p.front).filter(|f| f.is_file()) {
            self.open(f);
        }
    }

    pub fn palette_open(&self) -> bool {
        self.palette.is_some()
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
        self.docs.remove(i);
        for s in self.intel.servers.values_mut() {
            s.closed(id);
        }
        if self.active == Some(id) {
            self.active = self.docs.get(i.min(self.docs.len().saturating_sub(1))).map(|d| d.id);
            self.focus_editor = true;
        }
    }

    fn search(&mut self) {
        let mine = self.search_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let (index, query, cur) = (self.index.clone(), self.query.clone(), self.search_gen.clone());
        self.searching = true;
        self.background(move || Msg::Search(mine, files::search(&index, &query, 1000, &cur, mine)));
    }

    pub fn open_palette(&mut self, title: &'static str, items: Vec<(String, String, Cmd)>) {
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
                let items = self.theme_root.list().into_iter().map(|t| (t.clone(), String::new(), Cmd::Theme(t))).collect();
                self.open_palette("Master theme", items);
            }
            Cmd::Theme(t) => match self.theme_root.set(&t) {
                Ok(()) => self.say(format!("Master theme: {t}")),
                Err(e) => self.error(format!("Can't change theme: {e}")),
            },
            Cmd::FindInFile => {
                let sel = self.doc().map(|d| d.selected_text()).filter(|s| !s.is_empty() && !s.contains('\n'));
                self.find = Some(sel.or(self.find.take()).unwrap_or_default());
                self.focus_find = true;
            }
            Cmd::FindInFiles => {
                if let Some(s) = self.doc().map(|d| d.selected_text()).filter(|s| !s.is_empty() && !s.contains('\n')) {
                    self.query = s;
                    self.search();
                }
                self.bottom = Some(Bottom::Search);
                self.focus_query = true;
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
            Cmd::Rename => {
                if let Some(w) = self.doc().map(|d| d.rope.slice(d.word_at(d.cursor)).to_string()).filter(|w| !w.is_empty()) {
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
            Cmd::Run => self.run_picked(),
            Cmd::Debug => self.debug_picked(),
            Cmd::Attach => self.pick_program(),
            Cmd::AttachTo(pid, name) => self.attach(pid, &name),
            Cmd::Pause => self.step(Order::Pause),
            Cmd::StepOver => self.step(Order::Over),
            Cmd::StepInto => self.step(Order::Into),
            Cmd::StepOut => self.step(Order::Out),
            Cmd::Breakpoint => {
                if let Some(l) = self.doc().map(|d| d.line_of(d.cursor)) {
                    self.toggle_point(l);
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

    fn shortcuts(&mut self, ctx: &egui::Context) {
        const CS: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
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
            // In the terminal, everything except Alt shortcuts belongs to the shell.
            if (self.term_focused && !m.alt) || (c == Cmd::RunQuery && !sql) {
                continue;
            }
            if ctx.input_mut(|i| i.consume_key(m, k)) {
                self.run(c);
            }
        }
        if self.term_focused {
            return;
        }
        for (m, step) in [(CS, self.docs.len().saturating_sub(1)), (Modifiers::COMMAND, 1)] {
            if ctx.input_mut(|i| i.consume_key(m, Key::Tab))
                && let Some(i) = self.docs.iter().position(|d| Some(d.id) == self.active)
            {
                let id = self.docs[(i + step) % self.docs.len()].id;
                self.show_doc(id);
            }
        }
        if self.palette.is_none() && self.find.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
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
                Msg::Index(root, files) if Some(&root) == self.root.as_ref() => self.index = Arc::new(files),
                Msg::Search(id, hits) if id == self.search_gen.load(Ordering::Relaxed) => {
                    self.hits = hits;
                    self.searching = false;
                }
                Msg::Lsp(s, kind, m) if s == self.session => self.intel_message(kind, m),
                Msg::Status(s, r) if s == self.session => match r {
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
                Msg::Debug(id, n) => self.debug_news(id, n),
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
        if std::mem::replace(&mut self.was_focused, focused) && !focused && self.cfg.autosave && self.ask.is_none() {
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
                "search" => {
                    self.query = arg.into();
                    self.bottom = Some(Bottom::Search);
                    self.search();
                }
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
                "click" | "menu" | "drag" | "hover" => {
                    let v: Vec<f32> = arg.split(' ').filter_map(|n| n.parse().ok()).collect();
                    let spots: Vec<egui::Pos2> = v.chunks_exact(2).map(|p| egui::pos2(p[0], p[1])).collect();
                    if let (Some(from), Some(to)) = (spots.first().copied(), spots.last().copied()) {
                        let button = if name == "menu" { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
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
                "wheel" => self.fake.push_back(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, arg.parse().unwrap_or(1.0)), phase: egui::TouchPhase::Move, modifiers: Modifiers::COMMAND, source: egui::MouseWheelSource::Wheel }),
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
        let (errors, warnings) = self.doc().map_or((0, 0), |d| (d.diags.iter().filter(|d| d.severity == 1).count(), d.diags.iter().filter(|d| d.severity == 2).count()));
        ui.horizontal(|ui| {
            let room = ui.available_width() - if errors + warnings > 0 { 110.0 } else { 0.0 };
            ScrollArea::horizontal().id_salt("tabs").max_width(room).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for d in &self.docs {
                        let on = Some(d.id) == self.active;
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let g = ui.painter().layout_no_wrap(d.title.clone(), font, if on { t.fg } else { t.muted() });
                        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 56.0, 27.0), Sense::click());
                        let over = ui.rect_contains_pointer(r);
                        if on || over {
                            ui.painter().rect_filled(r, t.small_radius(), if on { t.picked() } else { t.hover() });
                        }
                        if on && !t.glass() {
                            ui.painter().hline(r.x_range(), r.max.y, Stroke::new(2.0, t.accent2));
                        }
                        look::file_icon(ui.painter(), r.left_center() + vec2(16.0, 0.0), d.path.as_deref().unwrap_or(Path::new(&d.title)), t, false);
                        ui.painter().galley(egui::pos2(r.min.x + 30.0, r.center().y - g.size().y / 2.0), g, t.fg);
                        // A dot for changes, a cross under the mouse.
                        let x = egui::Rect::from_center_size(r.right_center() - vec2(13.0, 0.0), vec2(18.0, 18.0));
                        let cross = ui.interact(x, resp.id.with("x"), Sense::click());
                        if over {
                            if cross.hovered() {
                                ui.painter().rect_filled(x, 4.0, t.picked());
                            }
                            look::icon(ui.painter(), x.center(), 8.0, t.fg, look::CLOSE);
                        } else if d.dirty() && d.path.is_some() {
                            ui.painter().circle_filled(x.center(), 3.5, t.accent3);
                        }
                        if cross.clicked() || resp.middle_clicked() {
                            close = Some(d.id);
                        } else if resp.clicked() {
                            show = Some(d.id);
                        }
                        if std::mem::take(&mut self.show_tab) && on {
                            resp.scroll_to_me(None);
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
                });
            });
            if errors + warnings > 0 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (n, c, i) in [(warnings, t.yellow(), look::PROBLEMS), (errors, t.red(), look::Icon::Glyph('\u{EA39}'))] {
                        if n > 0 && ui.add(egui::Label::new(RichText::new(n.to_string()).color(c)).sense(Sense::click())).clicked() | icon_button(ui, t, i, "Problems", false, Some(c)).clicked() {
                            self.bottom = Some(Bottom::Problems);
                        }
                    }
                });
            }
        });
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

    fn editor(&mut self, ui: &mut Ui, t: &Theme) {
        self.tabs(ui, t);
        self.find_bar(ui, t);
        self.query_bar(ui, t);
        let font = FontId::new(self.cfg.font_size, FontFamily::Monospace);
        self.wheel_zoom(ui);
        let c = &self.cfg;
        let view = editor::View { tab: c.tab_width, numbers: c.line_numbers, current_line: c.current_line, guides: c.indent_guides };
        // A click beside the code takes the keyboard away from it in the same
        // picture, so what was opened with one gets it in the next.
        let clicked = ui.input(|i| i.pointer.any_click());
        if clicked && self.focus_editor {
            ui.ctx().request_repaint();
        }
        let focus = !clicked && std::mem::take(&mut self.focus_editor) && self.palette.is_none() && self.ask.is_none() && self.options.is_none();
        let find = self.find.clone().unwrap_or_default();
        let mut reload = false;
        let help = [("Go to file…", "Ctrl+P", "go to file"), ("All commands…", "Ctrl+Shift+P", "commands"), ("Settings…", "Ctrl+Alt+S", "settings")].map(|h| format!("{}  {}", self.keys_of(h.0, h.1), h.2)).join("\n\n");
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
        let out = editor::show(&mut code, d, t, &font, &marks, focus, view);
        ui.advance_cursor_after_rect(room);
        self.marks.1 = marks;
        if d.version != before {
            self.last_edit = Instant::now();
        }
        if let Some(l) = out.point {
            self.toggle_point(l);
        }
        if let Some(c) = out.typed {
            self.typed(c);
        }
        if let Some(at) = out.follow {
            self.ask(Want::Definition, at, "");
        }
        self.intel_ui(&ui.ctx().clone(), t, &out);
    }

    /// Ctrl+wheel over the code. The new size is kept.
    fn wheel_zoom(&mut self, ui: &Ui) {
        if !self.cfg.wheel_zoom || self.options.is_some() || !ui.rect_contains_pointer(ui.max_rect()) {
            return;
        }
        // A notch of the wheel is 0.2.
        self.zoom += ui.input(|i| i.zoom_delta()).ln() / 0.2;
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
        ui.horizontal(|ui| {
            let name = match which {
                Bottom::Terminal => "Terminal",
                Bottom::Output => "Run",
                Bottom::Results if !self.data.from.is_empty() => &format!("Query results: {}", self.data.from),
                Bottom::Results => "Query results",
                Bottom::Search => "Find in project",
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
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.job_tabs(ui, t));
                }
            });
        });
        match which {
            Bottom::Terminal => self.terminal_panel(ui, t),
            Bottom::Output => self.output_panel(ui, t),
            Bottom::Results => self.results_panel(ui, t),
            Bottom::Search => self.search_panel(ui, t),
            Bottom::Usages => {
                ui.label(RichText::new(format!("{} usages", self.usages.len())).color(t.accent3));
                let hits = std::mem::take(&mut self.usages);
                self.hit_list(ui, t, &hits);
                self.usages = hits;
            }
            Bottom::Problems => self.problems(ui, t),
            Bottom::Debug => self.debug_panel(ui, t),
        }
    }

    fn search_panel(&mut self, ui: &mut Ui, t: &Theme) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("find in project").color(t.accent));
            let r = ui.add(TextEdit::singleline(&mut self.query).desired_width(360.0));
            if std::mem::take(&mut self.focus_query) {
                r.request_focus();
            }
            if r.changed() {
                self.search();
            }
            let n = self.hits.len();
            let note = if self.searching { "searching...".into() } else if n == 1000 { "first 1000 matching lines".into() } else { format!("{n} matching lines") };
            ui.label(RichText::new(note).color(t.muted()));
        });
        let hits = std::mem::take(&mut self.hits);
        self.hit_list(ui, t, &hits);
        self.hits = hits;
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
            Ask::Quit => ("Some files have unsaved changes.".into(), "Save all and quit", "Discard changes and quit"),
            Ask::Overwrite(id) => (format!("{} was changed by another program.", title(self, *id)), "Keep my version", "Load the disk version"),
        };
        let modal = egui::Modal::new(egui::Id::unique("ask")).frame(t.popup_frame(Stroke::new(t.shared.border, t.yellow()), t.radius(), 16));
        // Which answers throw something away.
        let risky = match &ask {
            Ask::Discard(_) | Ask::Delete(_) | Ask::Query(..) => (true, false),
            Ask::Where(_) => (false, false),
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

/// A tile with a gap around it. The one in use shows it on its edge.
fn tile(ui: &mut Ui, t: &Theme, active: bool, add: impl FnOnce(&mut Ui)) {
    tile_of(ui, t, t.see_through(t.bg), active, add);
}

/// A tile with its own colour. Glass keeps the one all its tiles have.
fn tile_of(ui: &mut Ui, t: &Theme, fill: Color32, active: bool, add: impl FnOnce(&mut Ui)) {
    let gap = (t.shared.gap * 0.5) as i8;
    let (fill, line) = if t.glass() { (t.bg.gamma_multiply(t.shared.pane()), Stroke::NONE) } else { (fill, Stroke::new(t.shared.border, if active { t.accent } else { t.border() })) };
    let r = Frame::new().fill(fill).corner_radius(t.radius()).stroke(line).inner_margin(Margin::same(tile_margin(t))).outer_margin(Margin::same(gap)).show(ui, add);
    if t.glass() {
        t.light(ui.painter(), r.response.rect.shrink(gap as f32), active);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(e) = self.fake.pop_front() {
            input.events.retain(|e| !matches!(e, egui::Event::PointerGone));
            input.events.push(e);
            ctx.request_repaint();
        }
    }

    /// Also runs while the window is minimised, when nothing is drawn.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.save_when_leaving(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.run_script();
        if self.ask.is_none() && self.naming.is_none() && self.editing.is_none() && self.options.is_none() {
            self.shortcuts(&ctx);
        }
        let t = self.live.theme.clone();
        if self.palette.is_none() && self.ask.is_none() {
            self.popup_keys(&ctx);
            // Only for the code: elsewhere Tab goes to the next field.
            let writing = self.options.is_none() && self.naming.is_none() && self.editing.is_none() && self.find.is_none() && !self.at_home && !self.term_focused && self.bottom != Some(Bottom::Search);
            if writing && !self.plugins.is_empty() && ctx.input(|i| i.key_pressed(Key::Tab) && i.modifiers.is_none()) && self.snippet() {
                ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
            }
        }
        self.palette_ui(&ctx, &t);
        self.rename_ui(&ctx, &t);
        self.intel_sync();
        self.ask_ui(&ctx, &t);
        self.naming_ui(&ctx, &t);
        self.runs_ui(&ctx, &t);
        self.options_ui(&ctx, &t);

        if self.painted.as_ref() != Some(&t) {
            let c = |c: Color32| [c.r(), c.g(), c.b()];
            let blur = if !t.shared.see_through() { master::Blur::None } else { t.shared.blur };
            crate::sys::title_bar(c(t.bg), c(t.fg), c(t.border()), t.shared.see_through());
            crate::sys::blur(blur);
            crate::sys::own_header();
            self.painted = Some(t.clone());
        }
        let t = Theme { shared: t.shared.seen(ctx.input(|i| i.focused)), ..t };
        ui.painter().rect_filled(ui.max_rect(), 0.0, t.window());
        let clear = Frame::new();
        Panel::top("bar").exact_size(HEADER).frame(clear.inner_margin(Margin { left: 8, ..Margin::ZERO })).show_separator_line(false).show(ui, |ui| self.header(ui, &t));
        self.update_banner(ui, &t);
        if self.at_home {
            self.term_focused = false;
            egui::CentralPanel::default().frame(home::page()).show(ui, |ui| {
                tile(ui, &t, false, |ui| {
                    ui.set_min_size(ui.available_size());
                    self.home_ui(ui, &t);
                });
            });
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
                tile(ui, &t, false, |ui| {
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
            tile_of(ui, &t, t.bg, !self.term_focused, |ui| self.editor(ui, &t));
        });
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}
