//! Native Desktop entrypoint (Linux Wayland/X11, macOS, Windows) with hardware OpenGL 3.3.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("KEYBR // 2077 — Cyberpunk 3D Touch Typing Engine")
            .with_inner_size([1420.0, 900.0])
            .with_min_inner_size([960.0, 640.0]),
        depth_buffer: 24,
        multisampling: 0,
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
