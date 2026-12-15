//! Shared library entrypoint for Native Desktop and WebAssembly (`wasm32-unknown-unknown`).

pub mod app;
pub mod audio;
pub mod charts;
#[cfg(not(target_arch = "wasm32"))]
pub mod cloud;
pub mod cyber_mesh_3d;
pub mod cyber_shader;
mod detection;
pub mod keyboard_3d;
pub mod pages;
mod rooms;
#[cfg(not(target_arch = "wasm32"))]
mod rooms_native;
pub mod theme;
pub mod zmk_transport;

pub use app::KeybrApp;

#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::prelude::*;

    use crate::KeybrApp;

    /// JavaScript-facing WebAssembly runner handle mounted onto `<canvas id="keybr_canvas">`.
    #[derive(Clone)]
    #[wasm_bindgen]
    pub struct WebHandle {
        runner: eframe::WebRunner,
    }

    #[wasm_bindgen]
    impl WebHandle {
        #[wasm_bindgen(constructor)]
        pub fn new() -> Self {
            Self {
                runner: eframe::WebRunner::new(),
            }
        }

        #[wasm_bindgen]
        pub async fn start(
            &self,
            canvas: web_sys::HtmlCanvasElement,
        ) -> Result<(), wasm_bindgen::JsValue> {
            let web_options = eframe::WebOptions::default();
            self.runner
                .start(
                    canvas,
                    web_options,
                    Box::new(|cc| Ok(Box::new(KeybrApp::new(cc)))),
                )
                .await
        }

        // egui merges numpad keys with the number row. Preserve their DOM
        // location for one frame without changing the text sent to the lesson.
        #[wasm_bindgen]
        pub fn numpad(&self, code: &str, key: &str) {
            if let Some(mut app) = self.runner.app_mut::<KeybrApp>() {
                app.note_numpad(code, key);
            }
        }

        #[wasm_bindgen]
        // Only results travel between devices. Keep local files, settings and provider URLs local.
        pub fn progress(&self) -> Result<String, JsValue> {
            let app = self.runner.app_mut::<KeybrApp>().ok_or("App busy")?;
            serde_json::to_string(&app.profile.results).map_err(|_| "Cannot read progress".into())
        }

        pub fn merge_progress(&self, json: &str) -> Result<usize, JsValue> {
            use keybr_engine::result::TypingResult;
            if json.len() > 16_000_000 {
                return Err("Backup too large".into());
            }
            let incoming: Vec<TypingResult> =
                serde_json::from_str(json).map_err(|_| "Invalid backup")?;
            if incoming.iter().any(|r| {
                !(0.0..=1.0).contains(&r.accuracy)
                    || r.speed_cpm < 0.0
                    || !(0..=253_402_300_799_999).contains(&r.timestamp_ms)
                    || r.histogram.samples.iter().any(|s| {
                        char::from_u32(s.code_point).is_none()
                            || s.hit_count > 1_000_000
                            || s.miss_count > 1_000_000
                    })
            }) {
                return Err("Invalid lesson data".into());
            }
            let mut app = self.runner.app_mut::<KeybrApp>().ok_or("App busy")?;
            let results = &mut app.profile.results;
            let before = results.len();
            let mut seen: std::collections::HashSet<_> =
                results.iter().map(|r| r.timestamp_ms).collect();
            results.extend(incoming.into_iter().filter(|r| seen.insert(r.timestamp_ms)));
            results.sort_by_key(|r| r.timestamp_ms);
            let added = results.len() - before;
            if added > 0 {
                app.persist_web();
                app.recompute_curriculum();
                if app.practice_input.pos() == 0 {
                    app.regenerate_practice_lesson();
                }
            }
            Ok(added)
        }

        pub fn set_mega_skin(&self, skin_id: u32) {
            crate::cyber_mesh_3d::set_active_mega_skin(skin_id);
            if let Some(mut app) = self.runner.app_mut::<KeybrApp>() {
                app.profile.settings.cyber_fx.mega_skin = skin_id.min(11);
            }
        }

        pub fn destroy(&self) {
            self.runner.destroy();
        }
    }
}
