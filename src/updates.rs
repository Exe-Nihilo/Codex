//! Offers new versions of Grimoire itself, in a banner and in the settings.
//!
//! A downloaded Grimoire gets them from its releases; that is done by the
//! `update` library, which also explains how a release is made. One that Cargo
//! built in its own repository is behind when the code is newer than the
//! program, and then builds itself again.

use crate::{
    app::{App, Cmd, Msg},
    config,
    look::{self, icon_button},
    project::command,
    theme::{Theme, mix},
};
use eframe::egui::{self, Align, Frame, Layout, Margin, Panel, RichText, Ui};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use update::Release;

const SITE: &str = "https://github.com/Exe-Nihilo/Grimoire";
/// The public half of the key that signs releases, printed by `sign new`.
/// Only someone with the secret half can make an update that is accepted.
const KEY: &str = "cbbb9a12a8fb7535948c70bd012d61c5e516c5e086fec77a133b096f8d12b0615688ca20a6a281230ae30f105d425ee33c0d78ec54dc16d0919eb4f033e2d68b";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the code is compared with the program. It only looks at dates.
const OFTEN: Duration = Duration::from_secs(30);
/// Code that was just saved is probably still being worked on.
const SETTLED: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    Release(Release),
    /// The code beside this program is newer.
    Source,
}

#[derive(Debug, Default, PartialEq)]
enum State {
    #[default]
    None,
    Looking,
    /// Also why installing it didn't work, if it was tried.
    Found(Offer, Option<String>),
    Installing(Offer),
    /// The new version is there the next time Grimoire starts.
    Installed,
}

#[derive(Default)]
pub struct Updates {
    state: State,
    /// The banner was closed.
    hidden: bool,
    /// The answer to someone who asked.
    said: String,
    looked: Option<Instant>,
    /// The date of the program when it was started.
    started: Option<SystemTime>,
    /// Start again once this window is closed.
    pub restart: bool,
}

#[derive(Debug, PartialEq)]
pub enum Found {
    Nothing,
    New(Offer),
    /// Someone else already put a new version in place.
    Replaced,
}

pub enum News {
    /// Whether someone asked for it, and what was found.
    Looked(bool, Result<Found, String>),
    Installed(Offer, Result<(), String>),
}

fn this() -> update::App {
    let mut a = update::App { name: "grimoire".into(), version: env!("CARGO_PKG_VERSION").into(), site: SITE.into(), key: KEY.into() };
    // "address key", to try updates out. Never in a finished program.
    if cfg!(debug_assertions)
        && let Some((site, key)) = std::env::var("GRIMOIRE_UPDATES").ok().as_deref().and_then(|v| v.split_once(' '))
    {
        (a.site, a.key) = (site.into(), key.into());
    }
    a
}

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// The repository a program was built in, if it can build itself again:
/// `<repository>/target/release/grimoire.exe`.
fn repository(exe: &Path) -> Option<PathBuf> {
    let release = exe.parent().filter(|d| d.ends_with("target/release"))?;
    let root = release.parent()?.parent()?;
    let about = fs::read_to_string(root.join("Cargo.toml")).ok()?;
    about.lines().any(|l| l.trim() == "name = \"grimoire\"").then(|| root.to_owned())
}

/// Why this Grimoire can't be updated, if it can't.
fn blocked() -> Option<&'static str> {
    if !cfg!(windows) {
        Some("Only on Windows")
    } else if update::from_source(&exe()) {
        repository(&exe()).is_none().then_some("A trial build, so build it again for a new version")
    } else if this().key.is_empty() {
        Some("This build has no key for updates")
    } else {
        None
    }
}

fn changed(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The files in Cargo's list of what a program was made from. A space within
/// a name has a backslash before it.
fn made_from(list: &str) -> Vec<PathBuf> {
    let files = list.lines().next().and_then(|l| l.split_once(": ")).map_or("", |l| l.1);
    files.replace("\\ ", "\0").split(' ').filter(|f| !f.is_empty()).map(|f| f.replace('\0', " ").into()).collect()
}

/// Compares a program with its code. `quiet`: how long the code has to be
/// unchanged to count.
fn compare(root: &Path, exe: &Path, started: Option<SystemTime>, quiet: Duration) -> Result<Found, String> {
    let list = fs::read_to_string(exe.with_extension("d")).map_err(|e| format!("Can't tell what Grimoire was built from: {e}"))?;
    let built = changed(exe).ok_or("Can't find the program")?;
    let own = root.join("target");
    let files = made_from(&list).into_iter().filter(|f| !f.starts_with(&own)).chain([root.join("Cargo.toml"), root.join("Cargo.lock")]);
    let newest = files.filter_map(|f| changed(&f)).max();
    if newest.is_some_and(|n| n > built && n.elapsed().map_or(true, |e| e >= quiet)) {
        return Ok(Found::New(Offer::Source));
    }
    Ok(if started.is_some_and(|s| s != built) { Found::Replaced } else { Found::Nothing })
}

/// Builds the code in a folder of its own, as this program can't be written to
/// while it runs, and then takes its place.
fn build(root: &Path, exe: &Path) -> Result<(), String> {
    let begun = SystemTime::now();
    let own = root.join("target").join("update");
    let cargo = Some(config::home().join(".cargo/bin/cargo.exe")).filter(|c| c.exists()).unwrap_or_else(|| "cargo".into());
    let out = command(cargo).current_dir(root).args(["build", "--release", "--color", "never", "--target-dir"]).arg(&own).output().map_err(|e| format!("Can't start Cargo: {e}"))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        let why = text.lines().find(|l| l.starts_with("error")).unwrap_or("Cargo stopped");
        return Err(format!("The new version can't be built. {why}"));
    }
    let made = own.join("release").join("grimoire.exe");
    let data = fs::read(&made).map_err(|e| format!("Can't read the new version: {e}"))?;
    update::place(exe, &data)?;
    let _ = fs::copy(made.with_extension("d"), exe.with_extension("d"));
    // What is changed during the build isn't in it, so it counts as newer.
    let _ = fs::File::options().write(true).open(exe).and_then(|f| f.set_modified(begun));
    Ok(())
}

/// Written when there was nothing new. A version that waits to be installed is
/// looked up at every start, so that it is offered again.
fn stamp() -> PathBuf {
    config::dir().join("updates-checked")
}

fn looked_today() -> bool {
    changed(&stamp()).and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|a| a < DAY)
}

impl App {
    /// At the start.
    pub fn start_updates(&mut self) {
        self.updates.started = changed(&exe());
        if blocked().is_none() {
            update::clean(&exe());
            if self.cfg.updates && (repository(&exe()).is_some() || !looked_today()) {
                self.look(false);
            }
        }
    }

    /// Now and then: code can change at any time, releases are rare.
    pub fn follow_updates(&mut self) {
        let due = self.updates.looked.is_none_or(|l| l.elapsed() >= OFTEN);
        if due && self.cfg.updates && !matches!(self.updates.state, State::Looking | State::Installing(_)) {
            self.updates.looked = Some(Instant::now());
            if blocked().is_none() && repository(&exe()).is_some() {
                self.look(false);
            }
        }
    }

    /// Someone asked.
    pub fn look_for_updates(&mut self) {
        self.updates.hidden = false;
        if blocked().is_none() && matches!(self.updates.state, State::None) {
            self.updates.state = State::Looking;
            self.look(true);
        }
    }

    fn look(&mut self, asked: bool) {
        self.updates.looked = Some(Instant::now());
        let started = self.updates.started;
        self.background(move || {
            let found = match repository(&exe()) {
                Some(root) => compare(&root, &exe(), started, if asked { Duration::ZERO } else { SETTLED }),
                None => update::check(&this()).map(|r| r.map_or(Found::Nothing, |r| Found::New(Offer::Release(r)))),
            };
            if found == Ok(Found::Nothing) {
                let _ = fs::write(stamp(), "");
            }
            Msg::Updates(News::Looked(asked, found))
        });
    }

    pub fn install_update(&mut self) {
        let State::Found(offer, _) = &self.updates.state else { return };
        let offer = offer.clone();
        (self.updates.state, self.updates.hidden) = (State::Installing(offer.clone()), false);
        self.background(move || {
            let done = match (&offer, repository(&exe())) {
                (Offer::Release(r), _) => update::install(&this(), r, &exe()),
                (Offer::Source, Some(root)) => build(&root, &exe()),
                (Offer::Source, None) => Err("The code of Grimoire is gone".into()),
            };
            Msg::Updates(News::Installed(offer, done))
        });
    }

    pub fn update_news(&mut self, n: News) {
        self.updates.news(n);
    }

    /// Closes this window, which may ask about unsaved files, and opens it again.
    pub fn restart(&mut self) {
        self.updates.restart = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// When everything is saved and closed.
    pub fn start_again(&self) {
        let _ = command(exe()).args(self.root.iter().filter(|_| !self.at_home)).spawn();
    }

    /// Below the top bar, only while there is something to say.
    pub fn update_banner(&mut self, ui: &mut Ui, t: &Theme) {
        let Some((text, button)) = self.updates.banner() else { return };
        let mut act = None;
        let frame = Frame::new().fill(mix(t.bg, t.accent, 0.22)).corner_radius(t.radius()).inner_margin(Margin::symmetric(12, 0)).outer_margin(Margin::symmetric(8, 3));
        Panel::top("update banner").exact_size(40.0).frame(frame).show_separator_line(false).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, t, look::CLOSE, "Not now. Settings > Updates has it too", false, None).clicked() {
                    self.updates.hidden = true;
                }
                match button {
                    Some((name, does)) => {
                        let b = egui::Button::new(RichText::new(name).strong().color(t.bg)).fill(t.accent);
                        act = ui.add(b).clicked().then_some(does);
                    }
                    None => {
                        ui.spinner();
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(&text).truncate()).on_hover_text(&text));
            });
        });
        if let Some(does) = act {
            self.run(does);
        }
    }

    /// What to say about this version, and a button with what it does now.
    pub fn version_note(&self) -> (String, Option<(&'static str, Option<Cmd>)>) {
        match blocked() {
            Some(why) => (why.into(), None),
            None => self.updates.note(),
        }
    }
}

impl Updates {
    fn news(&mut self, n: News) {
        match n {
            // An answer from before the click on "Update now".
            News::Looked(..) if matches!(self.state, State::Installing(_)) => {}
            News::Looked(asked, r) => {
                if asked {
                    self.said.clear();
                }
                match r {
                    Ok(Found::New(o)) => {
                        // Looking again doesn't make a failure go away.
                        if !matches!(&self.state, State::Found(old, _) if *old == o) {
                            self.state = State::Found(o, None);
                        }
                    }
                    Ok(Found::Replaced) => self.state = State::Installed,
                    Ok(Found::Nothing) => {
                        self.state = State::None;
                        if asked {
                            self.said = "This is the newest version".into();
                        }
                    }
                    // Being offline is no news at every start.
                    Err(e) => {
                        if asked {
                            self.said = e;
                        }
                        if self.state == State::Looking {
                            self.state = State::None;
                        }
                    }
                }
            }
            News::Installed(_, Ok(())) => (self.state, self.hidden) = (State::Installed, false),
            News::Installed(o, Err(e)) => (self.state, self.hidden) = (State::Found(o, Some(e)), false),
        }
    }

    fn banner(&self) -> Option<(String, Option<(&'static str, Cmd)>)> {
        if self.hidden { None } else { self.words() }
    }

    fn words(&self) -> Option<(String, Option<(&'static str, Cmd)>)> {
        Some(match &self.state {
            State::None | State::Looking => return None,
            State::Found(_, Some(why)) => (why.clone(), Some(("Try again", Cmd::Update))),
            State::Found(Offer::Release(r), None) => (format!("Grimoire {} is available", r.version), Some(("Update now", Cmd::Update))),
            State::Found(Offer::Source, None) => ("A new version of Grimoire is available".into(), Some(("Update now", Cmd::Update))),
            State::Installing(_) => ("Updating Grimoire. You can go on working".into(), None),
            State::Installed => ("The new version of Grimoire is ready".into(), Some(("Restart", Cmd::Restart))),
        })
    }

    fn note(&self) -> (String, Option<(&'static str, Option<Cmd>)>) {
        match self.words() {
            Some((text, Some((name, does)))) => (text, Some((name, Some(does)))),
            Some((text, None)) => (text, Some(("Update now", None))),
            None if self.state == State::Looking => ("Checking…".into(), Some(("Check for updates", None))),
            None => (self.said.clone(), Some(("Check for updates", Some(Cmd::Updates)))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_cargo_lists() {
        let list = "C:\\a b\\x.exe: C:\\a\\ b\\main.rs C:\\c\\lib.rs\n\nC:\\c\\lib.rs:\n";
        assert_eq!(made_from(&list.replace("a b\\x", "a\\ b\\x")), [PathBuf::from("C:\\a b\\main.rs"), "C:\\c\\lib.rs".into()]);
        assert!(made_from("").is_empty());
    }

    #[test]
    fn newer_code_is_a_new_version() {
        let root = std::env::temp_dir().join(format!("grimoire updates {}", std::process::id()));
        let release = root.join("target").join("release");
        fs::create_dir_all(&release).unwrap();
        let (exe, code, made) = (release.join("grimoire.exe"), root.join("main.rs"), release.join("icon"));
        let ago = |p: &Path, seconds| {
            let t = SystemTime::now() - Duration::from_secs(seconds);
            fs::File::options().create(true).append(true).open(p).unwrap().set_modified(t).unwrap();
        };
        let name = |p: &Path| p.to_string_lossy().replace(' ', "\\ ");
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"grimoire\"\n").unwrap();
        fs::write(exe.with_extension("d"), format!("{}: {} {}\n", name(&exe), name(&code), name(&made))).unwrap();
        ago(&root.join("Cargo.toml"), 900);
        ago(&code, 900);
        ago(&exe, 500);
        // What the build itself made doesn't count.
        ago(&made, 400);
        let started = changed(&exe);
        assert_eq!(repository(&exe), Some(root.clone()));
        assert_eq!(repository(&root.join("target").join("debug").join("grimoire.exe")), None);
        assert_eq!(compare(&root, &exe, started, SETTLED), Ok(Found::Nothing));
        // Just saved: only for someone who asks.
        ago(&code, 5);
        assert_eq!(compare(&root, &exe, started, SETTLED), Ok(Found::Nothing));
        assert_eq!(compare(&root, &exe, started, Duration::ZERO), Ok(Found::New(Offer::Source)));
        ago(&code, 100);
        assert_eq!(compare(&root, &exe, started, SETTLED), Ok(Found::New(Offer::Source)));
        ago(&exe, 50);
        assert_eq!(compare(&root, &exe, started, SETTLED), Ok(Found::Replaced));
        fs::remove_file(exe.with_extension("d")).unwrap();
        assert!(compare(&root, &exe, started, SETTLED).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_banner_follows_an_update() {
        let mut u = Updates::default();
        let button = |u: &Updates| u.banner().map(|b| b.1.map(|b| b.0));
        u.news(News::Looked(false, Err("offline".into())));
        assert_eq!((button(&u), u.note().0.as_str()), (None, ""));
        u.news(News::Looked(true, Err("offline".into())));
        assert_eq!((button(&u), u.note().0.as_str()), (None, "offline"));
        u.news(News::Looked(false, Ok(Found::New(Offer::Source))));
        assert_eq!(button(&u), Some(Some("Update now")));
        // Closed, it stays away; the settings still have it.
        u.hidden = true;
        u.news(News::Looked(false, Ok(Found::New(Offer::Source))));
        assert_eq!((button(&u), u.note().1.unwrap().0), (None, "Update now"));
        u.state = State::Installing(Offer::Source);
        u.news(News::Looked(false, Ok(Found::Nothing)));
        assert_eq!(u.state, State::Installing(Offer::Source));
        u.news(News::Installed(Offer::Source, Err("no".into())));
        u.news(News::Looked(false, Ok(Found::New(Offer::Source))));
        assert_eq!((button(&u), u.banner().unwrap().0.as_str()), (Some(Some("Try again")), "no"));
        u.news(News::Installed(Offer::Source, Ok(())));
        assert_eq!(button(&u), Some(Some("Restart")));
    }
}
