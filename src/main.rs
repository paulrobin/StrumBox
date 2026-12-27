#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod project;
mod storage;
mod ui;
mod updater;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;

fn load_window_icon() -> Arc<egui::IconData> {
    let rgba = include_bytes!("../assets/icon_64.rgba").to_vec();
    Arc::new(egui::IconData {
        rgba,
        width: 64,
        height: 64,
    })
}

fn main() -> eframe::Result<()> {
    updater::cleanup_old_executable();

    // Support opening `.sb` song files directly by double-clicking them in Windows Explorer.
    let startup_file = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("StrumBox — Simple Guitar Studio")
            .with_decorations(false)
            .with_inner_size([1160.0, 700.0])
            .with_min_inner_size([860.0, 540.0])
            .with_icon(load_window_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "StrumBox",
        options,
        Box::new(move |cc| Ok(Box::new(ui::StrumBoxApp::new(cc, startup_file)))),
    )
}
