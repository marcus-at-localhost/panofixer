// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod auto;
mod clip;
mod demo;
mod exif;
mod gpano;
mod grade;
mod lut;
mod jpeg;
mod quality;
mod render;
mod streetview;
mod svmark;
mod theme;

use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;

/// Window/taskbar icon: the header's globe glyph, rendered by `examples/make_icon.rs`.
fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default()
}

fn main() -> eframe::Result {
    // Windows passes the selected files as arguments.
    // `--screenshot <file.png>` and `--self-test <file.json>` are for automated checks.
    let mut files: Vec<PathBuf> = Vec::new();
    let mut auto: Option<auto::Kind> = None;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--screenshot") => auto = it.next().map(|p| auto::Kind::Screenshot(PathBuf::from(p))),
            Some("--self-test") => auto = it.next().map(|p| auto::Kind::SelfTest(PathBuf::from(p))),
            _ => files.push(PathBuf::from(a)),
        }
    }
    if auto.is_some() && files.is_empty() {
        match demo::write(&std::env::temp_dir().join("pano360-auto")) {
            Ok(p) => files.push(p),
            Err(e) => eprintln!("could not write the demo panorama: {e}"),
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Pano360")
        .with_app_id("pano360")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([960.0, 600.0])
        .with_drag_and_drop(true)
        .with_icon(Arc::new(icon()));
    if auto.is_some() {
        // Never steal focus from the person; on Windows also stay behind other windows.
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions { viewport, persist_window: auto.is_none(), ..Default::default() };
    eframe::run_native("Pano360", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, files, auto)))))
}
