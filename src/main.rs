#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod project;
mod storage;
mod ui;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("StrumBox — Simple Guitar Studio")
            .with_inner_size([1160.0, 700.0])
            .with_min_inner_size([860.0, 540.0]),
        ..Default::default()
    };

    eframe::run_native(
        "StrumBox",
        options,
        Box::new(|cc| Ok(Box::new(ui::StrumBoxApp::new(cc)))),
    )
}
