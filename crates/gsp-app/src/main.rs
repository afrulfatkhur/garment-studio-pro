// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas;
mod inspect;
mod panels;
mod prefs;
mod render;
mod theme;
mod view3d;

use eframe::egui;

fn main() {
    let open = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 880.0]).with_min_inner_size([960.0, 600.0]).with_app_id("garment-studio-pro"),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let run = eframe::run_native("Garment Studio Pro", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, open)?))));
    if let Err(e) = run {
        if retry() {
            return;
        }
        // Without a window, a message box is the only way to be seen.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Garment Studio Pro could not start")
            .set_description(format!("{e}\n\nUpdate your graphics driver and try again."))
            .show();
        std::process::exit(1);
    }
}

/// Some drivers accept a graphics API and then fail in it. A window system can only be started once per
/// process, so start again with the next API. Returns false when there is none left, or the user chose one.
fn retry() -> bool {
    const STEP: &str = "GSP_GRAPHICS_ATTEMPT";
    let step = std::env::var(STEP).ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    if step == 0 && std::env::var_os("WGPU_BACKEND").is_some() {
        return false;
    }
    let (Some(api), Ok(exe)) = (["vulkan", "gl"].get(step), std::env::current_exe()) else { return false };
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).env("WGPU_BACKEND", api).env(STEP, (step + 1).to_string()).spawn().is_ok()
}
