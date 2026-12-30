#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod converter;
mod db;
mod decoder;
mod filters;
mod grid_view;
mod models;
mod photo_editor;
mod scanner;
mod shell_ext;
mod theme;
mod thumbs;
mod video_editor;
mod video_player;
mod viewer;

#[cfg(test)]
mod tests;

use app::LipiGalleryApp;
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    // Support opening a photo/video directly via CLI arg or Windows "Open With" / drag onto exe.
    let cli_open_path: Option<PathBuf> = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.exists() && p.is_file());

    let icon = theme::build_app_icon();
    let viewport = egui::ViewportBuilder::default()
        .with_title("Lipi Gallery")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([780.0, 520.0])
        .with_drag_and_drop(true)
        .with_icon(icon);

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Lipi Gallery",
        options,
        Box::new(move |cc| Ok(Box::new(LipiGalleryApp::new(cc, cli_open_path)))),
    )
}
