//! Shared library entrypoint for Native Desktop and WebAssembly (`wasm32-unknown-unknown`).

pub mod app;
pub mod audio;
pub mod charts;
pub mod cyber_mesh_3d;
pub mod cyber_shader;
mod detection;
pub mod keyboard_3d;
pub mod pages;
#[cfg(target_arch = "wasm32")]
mod rooms;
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
        pub fn destroy(&self) {
            self.runner.destroy();
        }
    }
}
