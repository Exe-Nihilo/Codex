#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod cargo;
mod config;
mod db;
mod debug;
mod debugging;
mod doc;
mod editor;
mod files;
mod frame;
mod gallery;
mod home;
mod intel;
mod keys;
use master::json;
mod language;
mod look;
mod options;
mod plugins;
mod lsp;
mod panels;
mod project;
mod settings;
mod run;
mod runner;
mod solution;
mod syntax;
mod sys;
mod theme;
mod unreal;
mod updates;
mod vcs;
mod vt;

use eframe::egui;

/// 64 by 64 points.
pub const LOGO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba"));

/// grimoire [folder] [--do "step; step"]
fn main() -> eframe::Result {
    let (mut folder, mut script) = (None, vec![]);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--do" {
            script = args.next().unwrap_or_default().split(';').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        } else {
            folder = Some(a.into());
        }
    }
    // Drawn by build.rs. Without one, egui shows its own logo.
    let icon = egui::IconData { rgba: LOGO.to_vec(), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Grimoire").with_icon(icon).with_inner_size([1400.0, 860.0]).with_transparent(true),
        ..Default::default()
    };
    eframe::run_native("grimoire", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, folder, script)))))
}
