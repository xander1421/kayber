//! Native Desktop entrypoint (Linux Wayland/X11, macOS, Windows) with hardware OpenGL 3.3.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Kayber — Precision Typing & ZMK Hardware Studio")
            .with_inner_size([1380.0, 880.0])
            .with_min_inner_size([720.0, 560.0]),
        depth_buffer: 24,
        multisampling: 4,
        // Fonts are bundled in-binary; disable system fontconfig fallback scans on hot path.
        system_font_fallback: false,
        ..Default::default()
    };

    eframe::run_native(
        "keybr-rs",
        options,
        Box::new(|cc| Ok(Box::new(keybr_app::KeybrApp::new(cc)))),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {}
