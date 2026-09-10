#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod sheet;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // `--check` runs a headless self-test and prints the result, then exits.
    if std::env::args().any(|a| a == "--check") {
        match app::headless_check() {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(e) => {
                eprintln!("FAILED: {e}");
                std::process::exit(1);
            }
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 820.0])
            .with_min_inner_size([900.0, 640.0])
            .with_title("Serenade Tutor"),
        ..Default::default()
    };
    eframe::run_native(
        "Serenade Tutor",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
