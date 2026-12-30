//! Offers new versions of Grimoire itself. The work is done by the `update`
//! library, which also explains how a release is made.

use crate::{
    app::{App, Msg},
    config,
    theme::Theme,
};
use eframe::egui::{RichText, Ui};
use std::{
    path::PathBuf,
    time::{Duration, SystemTime},
};
use update::Release;

const SITE: &str = "https://github.com/Exe-Nihilo/Grimoire";
/// The public half of the key that signs releases, printed by `sign new`.
/// Only someone with the secret half can make an update that is accepted.
const KEY: &str = "cbbb9a12a8fb7535948c70bd012d61c5e516c5e086fec77a133b096f8d12b0615688ca20a6a281230ae30f105d425ee33c0d78ec54dc16d0919eb4f033e2d68b";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Default)]
pub enum Updates {
    #[default]
    None,
    Looking,
    Found(Release),
    Installing(Release),
    /// This version is there the next time Grimoire starts.
    Installed(String),
}

pub enum News {
    /// Whether someone asked for it, and what was found.
    Found(bool, Result<Option<Release>, String>),
    Installed(Release, Result<(), String>),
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

/// Why this Grimoire can't be updated, if it can't.
fn blocked() -> Option<&'static str> {
    if !cfg!(windows) {
        Some("Only on Windows")
    } else if update::from_source(&exe()) {
        Some("Built from source, so build it again for a new version")
    } else if this().key.is_empty() {
        Some("This build has no key for updates")
    } else {
        None
    }
}

/// Written when there was nothing new. A version that waits to be installed is
/// looked up at every start, so that it is offered again.
fn stamp() -> PathBuf {
    config::dir().join("updates-checked")
}

fn looked_today() -> bool {
    let age = std::fs::metadata(stamp()).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    age.is_some_and(|a| a < DAY)
}

impl App {
    /// At the start.
    pub fn start_updates(&mut self) {
        if blocked().is_none() {
            update::clean(&exe());
            if self.cfg.updates && !looked_today() {
                self.look_for_updates(false);
            }
        }
    }

    pub fn look_for_updates(&mut self, asked: bool) {
        if let Some(why) = blocked() {
            return self.say(format!("No updates: {why}"));
        }
        if !matches!(self.updates, Updates::None) {
            return;
        }
        self.updates = Updates::Looking;
        self.background(move || Msg::Updates(News::Found(asked, update::check(&this()))));
    }

    fn install_update(&mut self, r: Release) {
        self.updates = Updates::Installing(r.clone());
        self.background(move || {
            let done = update::install(&this(), &r, &exe());
            Msg::Updates(News::Installed(r, done))
        });
    }

    pub fn update_news(&mut self, n: News) {
        self.updates = match n {
            News::Found(_, Ok(Some(r))) => Updates::Found(r),
            News::Found(asked, r) => {
                match r {
                    Ok(_) => {
                        let _ = std::fs::write(stamp(), "");
                        if asked {
                            self.say("This is the newest version");
                        }
                    }
                    // Being offline is no news at every start.
                    Err(e) if asked => self.error(e),
                    Err(_) => {}
                }
                Updates::None
            }
            News::Installed(r, Ok(())) => {
                self.say(format!("Grimoire {} is installed and starts the next time", r.version));
                Updates::Installed(r.version)
            }
            News::Installed(r, Err(e)) => {
                self.error(e);
                Updates::Found(r)
            }
        };
    }

    /// In the top bar, only while there is something to say.
    pub fn update_button(&mut self, ui: &mut Ui, t: &Theme) {
        let small = |s: String, c| RichText::new(s).small().color(c);
        match &self.updates {
            Updates::None | Updates::Looking => {}
            Updates::Found(r) => {
                let r = r.clone();
                // The reason too: the start page has no status bar.
                let tip = if self.status.1 { self.status.0.clone() } else { "Download it now. It starts the next time you open Grimoire".into() };
                if ui.button(small(format!("Update to {}", r.version), t.accent)).on_hover_text(tip).clicked() {
                    self.status = Default::default();
                    self.install_update(r);
                }
            }
            Updates::Installing(_) => {
                ui.label(small("Updating…".into(), t.muted()));
            }
            Updates::Installed(v) => {
                ui.label(small(format!("{v} after a restart"), t.muted())).on_hover_text("Close Grimoire and open it again when it suits you");
            }
        }
    }

    /// (what to say about this version, whether looking makes sense now)
    pub fn version_note(&self) -> (String, bool) {
        let now = match &self.updates {
            _ if blocked().is_some() => return (blocked().unwrap_or_default().into(), false),
            Updates::None => return (self.status.0.clone(), true),
            Updates::Looking => "Looking…".into(),
            Updates::Found(r) => format!("{} is there. The button is in the top bar", r.version),
            Updates::Installing(r) => format!("{} is being installed", r.version),
            Updates::Installed(v) => format!("{v} starts the next time"),
        };
        (now, false)
    }
}
