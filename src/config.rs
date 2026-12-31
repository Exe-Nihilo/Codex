//! Settings in `~/.config/codex/config.toml` and remembered state beside it.

use crate::{
    json::Json,
    settings::{parse, quote},
    theme::{CARETS, Caret, ICONS},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

pub fn dir() -> PathBuf {
    std::env::var_os("CODEX_CONFIG").map(PathBuf::from).unwrap_or_else(|| home().join(".config").join("codex"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Of code. The rest of the window has its own.
    pub font_size: f32,
    pub interface_size: f32,
    /// A .ttf file. Empty means JetBrains Mono, which is built in.
    pub font: String,
    /// The name of a theme for Codex alone. Empty: the one all apps share.
    pub theme: String,
    /// What is behind the code, if not as the theme says.
    pub background: String,
    pub opacity: Option<f32>,
    pub caret: Caret,
    /// The colours of Codex's icon, one of `ICONS`.
    pub icon: String,
    /// Whose colours code has, by the plugin of its language, if not the usual.
    pub code_colours: BTreeMap<String, String>,

    pub shell: String,

    /// name -> SQLite file path or ODBC connection string.
    pub databases: BTreeMap<String, String>,
    /// Where another project opens: "ask", "this window" or "new window".
    pub open_in: String,
    /// What Codex starts with: "projects" or "last project".
    pub start: String,
    pub reopen_files: bool,
    /// When tabs don't fit in a row: "list", "rows" or "scroll".
    pub tabs: String,
    /// The widest a tab may be. Longer names are cut off.
    pub tab_most: f32,
    /// Lines of code for a notch of the mouse wheel.
    pub scroll_lines: f32,
    /// Looks for new versions by itself.
    pub updates: bool,
    pub ask_running: bool,
    pub line_numbers: bool,
    pub current_line: bool,
    pub indent_guides: bool,
    /// How many Blueprints use something, above it in headers.
    pub blueprint_notes: bool,
    pub tab_width: usize,

    /// Saves when another window gets the focus.
    pub autosave: bool,
    pub trim_spaces: bool,
    pub final_newline: bool,
    pub auto_complete: bool,
    pub hover_info: bool,

    /// Keybinds that aren't the usual ones, by command. Empty = none.
    pub keys: BTreeMap<String, String>,
    /// Plugins that were switched on or off, by the name of their folder.
    pub plugins: BTreeMap<String, bool>,
    /// Plugins whose language server isn't wanted.
    pub no_help: BTreeSet<String>,
    /// Where a plugin's language server is, by its name, if not on the PATH.
    pub programs: BTreeMap<String, String>,
    /// Settings that plugins ask for, as "plugin.key", if not the usual value.
    pub plugin_settings: BTreeMap<String, String>,
}

pub const OPEN_IN: [(&str, &str); 3] = [("ask", "Ask every time"), ("this window", "In this window"), ("new window", "In a new window")];
pub const TABS: [(&str, &str); 3] = [("list", "Put the rest in a drop-down"), ("rows", "Use more rows"), ("scroll", "Scroll sideways")];
pub const START: [(&str, &str); 2] = [("projects", "The list of projects"), ("last project", "The last project")];

impl Default for Config {
    fn default() -> Self {
        let pick = |windows: &str, other: &str| if cfg!(windows) { windows.to_owned() } else { other.to_owned() };
        Self {
            font_size: 14.0,
            interface_size: 14.0,
            font: String::new(),
            theme: String::new(),
            background: String::new(),
            opacity: None,
            caret: Caret::default(),
            icon: ICONS[0].0.into(),
            code_colours: BTreeMap::new(),

            shell: pick("powershell.exe", "bash"),

            databases: BTreeMap::new(),
            open_in: OPEN_IN[0].0.into(),
            start: START[0].0.into(),
            reopen_files: true,
            tabs: TABS[0].0.into(),
            tab_most: 260.0,
            scroll_lines: 3.0,
            updates: true,
            ask_running: false,
            line_numbers: true,
            current_line: true,
            indent_guides: false,
            blueprint_notes: true,
            tab_width: 4,

            autosave: false,
            trim_spaces: false,
            final_newline: false,
            auto_complete: true,
            hover_info: true,


            keys: BTreeMap::new(),
            plugins: BTreeMap::new(),
            no_help: BTreeSet::new(),
            programs: BTreeMap::new(),
            plugin_settings: BTreeMap::new(),
        }
    }
}

/// Whether Ctrl+wheel changed the size of code, before it was a keybind.
const WHEEL: &str = "ctrl_wheel_changes_size";
/// What Unreal builds made, before it was a plugin.
const UNREAL: &str = "unreal_configuration";

/// What older versions wrote, before languages were plugins: whether there is
/// code help, where its program is, the plugin, and the program's name.
const OLD: [(&str, &str, &str, &str); 3] = [("cpp_intelligence", "clangd", "cpp", "clangd"), ("csharp_intelligence", "csharp_ls", "csharp", "csharp-ls"), ("rust_intelligence", "rust_analyzer", "rust", "rust-analyzer")];

impl Config {
    /// Whether a plugin is on. Those that come with Codex are at first.
    pub fn plugin_on(&self, id: &str, built_in: bool) -> bool {
        self.plugins.get(id).copied().unwrap_or(built_in)
    }

    pub fn switch_plugin(&mut self, id: &str, built_in: bool, on: bool) {
        if on == built_in { self.plugins.remove(id) } else { self.plugins.insert(id.to_owned(), on) };
    }

    fn from_text(text: &str) -> Result<Self, String> {
        let mut c = Self::default();
        let mut interface = None;
        for (section, key, value) in parse(text)? {
            match (section.as_str(), key.as_str()) {
                ("databases", _) => {
                    c.databases.insert(key, value);
                }
                ("keys", _) => {
                    c.keys.insert(key, value);
                }
                ("plugins", _) => {
                    c.plugins.insert(key, value == "true");
                }
                ("code_help", _) => {
                    if value == "true" { c.no_help.remove(&key) } else { c.no_help.insert(key) };
                }
                ("programs", _) => {
                    c.programs.insert(key, value);
                }
                ("plugin_settings", _) => {
                    c.plugin_settings.insert(key, value);
                }
                ("code_colours", _) => {
                    c.code_colours.insert(key, value);
                }
                ("", "caret_colour") => c.caret.colour = one_of(&CARETS, &value),
                ("", "icon") => c.icon = one_of(&ICONS, &value),
                ("", "caret_custom") => c.caret.custom = value,
                ("", "theme") => c.theme = value,
                ("", "background") => c.background = one_of(&crate::theme::BACKGROUNDS, &value),
                // Nothing, or out of range, is as the theme says.
                ("", "opacity") => c.opacity = value.parse::<f32>().ok().filter(|n| (20.0..=100.0).contains(n)).map(|n| n / 100.0),
                ("", "font_size" | "interface_size") => {
                    let n: f32 = value.parse().map_err(|_| format!("{key} is not a number"))?;
                    let n = if n.is_finite() { n.clamp(8.0, 40.0) } else { 14.0 };
                    if key == "font_size" { c.font_size = n } else { interface = Some(n) }
                }
                ("", "tab_width") => c.tab_width = value.parse::<usize>().unwrap_or(4).clamp(1, 16),
                ("", "open_projects_in") => c.open_in = one_of(&OPEN_IN, &value),
                ("", "tabs_that_dont_fit") => c.tabs = one_of(&TABS, &value),
                ("", "scroll_lines") => c.scroll_lines = value.parse::<f32>().ok().filter(|n| n.is_finite()).unwrap_or(3.0).clamp(1.0, 20.0),
                ("", "widest_tab") => c.tab_most = value.parse::<f32>().ok().filter(|n| n.is_finite()).unwrap_or(260.0).clamp(80.0, 600.0),
                ("", "start_with") => c.start = one_of(&START, &value),
                ("", "font") => c.font = value,


                ("", "shell") => c.shell = value,
                ("", WHEEL) => {
                    if value != "true" {
                        c.keys.insert(crate::keys::ZOOM.0.into(), String::new());
                    }
                }
                ("", UNREAL) => {
                    if value != "DebugGame" {
                        c.plugin_settings.insert("unreal.configuration".into(), value);
                    }
                }
                ("", _) => {
                    if let Some((help, _, plugin, program)) = OLD.into_iter().find(|o| o.0 == key || o.1 == key) {
                        // Without a program, there was no code help.
                        if (key == help && value != "true") || value.trim().is_empty() {
                            c.no_help.insert(plugin.into());
                        } else if key != help && value.trim_end_matches(".exe") != program {
                            c.programs.insert(program.into(), value);
                        }
                    } else if let Some(s) = c.switches().into_iter().find(|s| s.0 == key) {
                        *s.1 = value == "true";
                    }
                }
                _ => {}
            }
        }
        // Older files have one size for everything.
        c.interface_size = interface.unwrap_or(c.font_size);
        Ok(c)
    }

    fn switches(&mut self) -> [(&'static str, &mut bool); 13] {
        [
            ("reopen_files", &mut self.reopen_files),
            ("look_for_updates", &mut self.updates),
            ("ask_before_stopping_programs", &mut self.ask_running),
            ("line_numbers", &mut self.line_numbers),
            ("highlight_current_line", &mut self.current_line),
            ("indent_guides", &mut self.indent_guides),
            ("blueprint_notes", &mut self.blueprint_notes),
            ("caret_flashes", &mut self.caret.blink),

            ("save_when_leaving", &mut self.autosave),
            ("trim_spaces_on_save", &mut self.trim_spaces),
            ("end_files_with_new_line", &mut self.final_newline),
            ("suggest_while_typing", &mut self.auto_complete),
            ("info_under_mouse", &mut self.hover_info),


        ]
    }

    /// (section, key, value as written) of everything.
    fn entries(&self) -> Vec<(&'static str, String, String)> {
        let mut v = vec![("", "font_size".to_owned(), self.font_size.to_string()), ("", "interface_size".into(), self.interface_size.to_string())];
        for (k, s) in [("font", &self.font), ("open_projects_in", &self.open_in), ("start_with", &self.start), ("tabs_that_dont_fit", &self.tabs), ("shell", &self.shell), ("theme", &self.theme), ("background", &self.background), ("icon", &self.icon), ("caret_colour", &self.caret.colour), ("caret_custom", &self.caret.custom)] {
            v.push(("", k.into(), quote(s)));
        }
        v.push(("", "opacity".into(), self.opacity.map_or_else(|| quote(""), |o| (o * 100.0).round().to_string())));
        v.push(("", "tab_width".into(), self.tab_width.to_string()));
        v.push(("", "widest_tab".into(), self.tab_most.to_string()));
        v.push(("", "scroll_lines".into(), self.scroll_lines.to_string()));
        v.extend(self.clone().switches().into_iter().map(|(k, on)| ("", k.to_owned(), on.to_string())));
        v.extend(self.databases.iter().map(|(k, s)| ("databases", k.clone(), quote(s))));
        v.extend(self.keys.iter().map(|(k, s)| ("keys", k.clone(), quote(s))));
        v.extend(self.plugins.iter().map(|(k, on)| ("plugins", k.clone(), on.to_string())));
        v.extend(self.no_help.iter().map(|k| ("code_help", k.clone(), "false".into())));
        v.extend(self.programs.iter().map(|(k, s)| ("programs", k.clone(), quote(s))));
        v.extend(self.code_colours.iter().map(|(k, s)| ("code_colours", k.clone(), quote(s))));
        v.extend(self.plugin_settings.iter().map(|(k, s)| ("plugin_settings", k.clone(), quote(s))));
        v
    }

    /// These settings, written into a file that may hold comments and more.
    /// Lines that say the same already stay as they are.
    fn into_text(&self, old: &str) -> String {
        let mut left = self.entries();
        let (mut out, mut section) = (vec![], String::new());
        let write = |section: &str, k: &str, v: &str| if section.is_empty() { format!("{k} = {v}") } else { format!("{} = {v}", quote(k)) };
        // What is new in a section goes to its end, before the empty lines.
        let finish = |out: &mut Vec<String>, left: &mut Vec<(&'static str, String, String)>, section: &str| {
            let at = out.iter().rposition(|l: &String| !l.trim().is_empty()).map_or(0, |i| i + 1);
            let new: Vec<String> = left.iter().filter(|e| e.0 == section).map(|e| write(section, &e.1, &e.2)).collect();
            left.retain(|e| e.0 != section);
            out.splice(at..at, new);
        };
        for line in old.lines() {
            if line.trim_start().starts_with('[') {
                finish(&mut out, &mut left, &section);
                section = line.trim().trim_start_matches('[').split(']').next().unwrap_or("").trim().to_owned();
            } else if let Some((_, key, value)) = parse(line).ok().and_then(|mut v| v.pop()) {
                match left.iter().position(|e| e.0 == section && e.1 == key) {
                    Some(i) => {
                        let e = left.remove(i);
                        let same = parse(&format!("a = {}", e.2)).is_ok_and(|v| v[0].2 == value);
                        out.push(if same { line.to_owned() } else { write(&section, &key, &e.2) });
                        continue;
                    }
                    None if ["databases", "keys", "plugins", "code_help", "programs", "plugin_settings", "code_colours"].contains(&section.as_str()) => continue,
                    None if section.is_empty() && [UNREAL, WHEEL].contains(&key.as_str()) || OLD.iter().any(|o| o.0 == key || o.1 == key) => continue,
                    None => {}
                }
            }
            out.push(line.to_owned());
        }
        finish(&mut out, &mut left, &section);
        while let Some(s) = left.first().map(|e| e.0) {
            if s.is_empty() {
                // There was a section, but nothing before it.
                let new: Vec<String> = left.iter().filter(|e| e.0.is_empty()).map(|e| write("", &e.1, &e.2)).chain([String::new()]).collect();
                left.retain(|e| !e.0.is_empty());
                out.splice(0..0, new);
                continue;
            }
            out.extend([String::new(), format!("[{s}]")]);
            finish(&mut out, &mut left, s);
        }
        out.join("\n") + "\n"
    }

}

fn one_of(all: &[(&str, &str)], value: &str) -> String {
    all.iter().find(|a| a.0 == value).unwrap_or(&all[0]).0.to_owned()
}

/// Returns the settings, plus a message if the file exists but can't be read.
pub fn load() -> (Config, Option<String>) {
    let path = file();
    match fs::read_to_string(&path) {
        Ok(text) => match Config::from_text(&text) {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(format!("config.toml ignored: {e}"))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let c = Config::default();
            let _ = fs::create_dir_all(dir());
            let _ = fs::write(&path, c.into_text(""));
            (c, None)
        }
        Err(e) => (Config::default(), Some(format!("config.toml ignored: {e}"))),
    }
}

/// Writes the settings, unless the file has a mistake: then what is in it would
/// be lost.
pub fn save(c: &Config) -> Result<(), String> {
    let path = file();
    let old = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    Config::from_text(&old).map_err(|e| format!("config.toml has a mistake, correct that first: {e}"))?;
    let part = path.with_extension(format!("{}.part", std::process::id()));
    fs::create_dir_all(dir()).and_then(|_| fs::write(&part, c.into_text(&old))).and_then(|_| fs::rename(part, path)).map_err(|e| e.to_string())
}

pub fn file() -> PathBuf {
    dir().join("config.toml")
}

/// Changes when the file does.
pub fn stamp() -> Option<std::time::SystemTime> {
    fs::metadata(file()).and_then(|m| m.modified()).ok()
}

/// What a file beside the settings holds, or nothing.
pub fn read_json(path: &Path) -> Json {
    fs::read_to_string(path).ok().and_then(|t| Json::parse(&t)).unwrap_or(Json::Obj(vec![]))
}

/// Written next to it first, so a crash never leaves half a file.
pub fn write_json(path: &Path, j: &Json) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    let part = path.with_extension(format!("{}.part", std::process::id()));
    fs::write(&part, j.pretty())?;
    fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let mut c = Config::default();
        c.databases.insert("my db".into(), "Driver={X};Server=.\\SQL".into());
        c.keys.insert("Go to file".into(), "Ctrl+Shift+N".into());
        c.switch_plugin("my tools", false, true);
        c.switch_plugin("rust", true, false);
        c.no_help.insert("rust".into());
        c.plugin_settings.insert("rust.check".into(), "clippy".into());
        c.programs.insert("rust-analyzer".into(), r"C:\a\ra.exe".into());
        assert!(c.plugin_on("my tools", false) && !c.plugin_on("rust", true) && !c.plugin_on("new", false));
        (c.interface_size, c.font_size, c.trim_spaces, c.hover_info, c.tab_width, c.open_in) = (12.0, 15.5, true, false, 2, "new window".into());
        (c.tabs, c.tab_most, c.scroll_lines) = ("rows".into(), 180.0, 5.0);
        assert_eq!(Config::from_text(&c.into_text("")).unwrap(), c);
        let mut own = Config { theme: "nord".into(), background: "glass".into(), opacity: Some(0.85), ..Config::default() };
        own.code_colours.insert("cpp".into(), "theme".into());
        own.icon = "theme".into();
        own.caret = Caret { colour: "custom".into(), custom: "#ff8800".into(), blink: false };
        let text = own.into_text("");
        assert!(text.contains("opacity = 85") && Config::from_text(&text).unwrap() == own, "{text}");
        let odd = Config::from_text("background = \"x\"\nopacity = 3\ncaret_colour = \"x\"\n").unwrap();
        assert!(odd.caret == Caret::default() && odd.background.is_empty() && odd.opacity.is_none());
        let odd = Config::from_text("tabs_that_dont_fit = \"x\"\nwidest_tab = 5\nscroll_lines = 0\n").unwrap();
        assert_eq!((odd.tabs.as_str(), odd.tab_most, odd.scroll_lines), ("list", 80.0, 1.0));
        // Changes leave the rest of a file alone.
        let old = "# mine\nfont_size = 14 # big\nother = 1\n\n[databases]\n# work\n'gone' = 'x'\n\n[later]\na = 1\n";
        let mut d = Config::from_text(old).unwrap();
        assert_eq!((d.interface_size, d.databases.len()), (14.0, 1));
        d.databases = c.databases.clone();
        let new = d.into_text(old);
        assert_eq!(Config::from_text(&new).unwrap(), d);
        assert!(new.starts_with("# mine\nfont_size = 14 # big\nother = 1\n") && new.contains("# work\n\"my db\"") && new.contains("\n\n[later]\na = 1") && !new.contains("gone"));
        assert_eq!(d.into_text(&new), new);
        let only = d.into_text("[later]\na = 1\n");
        assert_eq!(Config::from_text(&only).unwrap(), d);
        assert!(Config::from_text("font_size = big").is_err());
    }

    #[test]
    fn older_settings_move_to_the_plugins() {
        let old = "rust_intelligence = false\nrust_analyzer = 'D:\\ra.exe'\n";
        let c = Config::from_text(old).unwrap();
        assert!(c.no_help.contains("rust") && c.programs["rust-analyzer"] == r"D:\ra.exe");
        let new = c.into_text(old);
        assert!(!new.contains("rust_") && Config::from_text(&new).unwrap() == c, "{new}");
        let usual = Config::from_text("cpp_intelligence = true\nclangd = \"clangd.exe\"\nrust_intelligence = true\nrust_analyzer = \"rust-analyzer.exe\"\n").unwrap();
        assert_eq!(usual, Config::default());
        assert_eq!(Config::from_text("unreal_configuration = \"DebugGame\"\n").unwrap(), Config::default());
        assert_eq!(Config::from_text("ctrl_wheel_changes_size = true\n").unwrap(), Config::default());
        assert_eq!(Config::from_text("ctrl_wheel_changes_size = false\n").unwrap().keys[crate::keys::ZOOM.0], "");
        let old = "unreal_configuration = \"Development\"\n";
        let c = Config::from_text(old).unwrap();
        assert_eq!(c.plugin_settings["unreal.configuration"], "Development");
        assert!(!c.into_text(old).contains("unreal_configuration") && Config::from_text(&c.into_text(old)).unwrap() == c);
        let c = Config::from_text("clangd = \"E:/x/clangd.exe\"\ncsharp_ls = \"\"\n").unwrap();
        assert!(c.programs["clangd"] == "E:/x/clangd.exe" && c.no_help.contains("csharp") && c.no_help.len() == 1);
    }
}
