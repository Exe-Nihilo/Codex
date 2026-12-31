#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod about;
mod actions;
mod app;
mod cargo;
mod blueprints;
mod config;
mod db;
mod debug;
mod debugging;
mod doc;
mod dotnet;
mod editor;
mod files;
mod fold;
mod format;
mod frame;
mod gallery;
mod glide;
mod hints;
mod home;
mod icon;
mod intel;
mod keys;
use master::json;
mod language;
mod look;
mod mistakes;
mod options;
mod plugins;
mod lsp;
mod panels;
mod pattern;
mod project;
mod settings;
mod refactor;
mod run;
mod runner;
mod search;
mod solution;
mod syntax;
mod sys;
mod templates;
mod theme;
mod unreal;
mod updates;
mod vcs;
mod vt;

use eframe::egui;

/// codex [folder] [--do "step; step"] [--at "left top right bottom maximised"]
fn main() -> eframe::Result {
    let (mut folder, mut script, mut place) = (None, vec![], None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--do" {
            script = args.next().unwrap_or_default().split(';').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        } else if a == "--at" {
            place = updates::Place::read(&args.next().unwrap_or_default());
        } else {
            folder = Some(a.into());
        }
    }
    // On Windows `sys::icon` sets it, in every size. An empty one keeps egui
    // from showing its own logo.
    let icon = if cfg!(windows) { egui::IconData::default() } else { egui::IconData { rgba: icon::draw(&icon::LEATHER, 128).concat(), width: 128, height: 128 } };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Codex").with_icon(icon).with_inner_size([1400.0, 860.0]).with_transparent(true),
        ..Default::default()
    };
    eframe::run_native("codex", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, folder, script, place)))))
}
