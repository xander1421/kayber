use crate::app::KeybrApp;
use crate::theme::CyberPalette;
use keybr_engine::settings::{DeckColors, SoundProfile};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = kayberSupport)]
    fn support(open: bool) -> bool;
}

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    #[cfg(target_arch = "wasm32")]
    let unlocked = support(false);
    #[cfg(not(target_arch = "wasm32"))]
    let unlocked = true;

    ui.add_space(8.0);
    ui.label(egui::RichText::new("Switch and color sets").strong());
    let fx = &mut app.profile.settings.cyber_fx;
    let mut play = false;
    ui.horizontal_wrapped(|ui| {
        for (i, (name, case, alpha, modifier, accent, sound)) in [
            (
                "Porcelain",
                [90, 96, 104],
                [242, 235, 221],
                [38, 61, 79],
                [245, 150, 83],
                SoundProfile::PbtThock,
            ),
            (
                "Tidepool",
                [17, 36, 46],
                [145, 216, 201],
                [30, 68, 87],
                [255, 173, 117],
                SoundProfile::SilentLinear,
            ),
            (
                "Cinder",
                [35, 28, 30],
                [231, 178, 148],
                [95, 46, 43],
                [255, 204, 96],
                SoundProfile::ClickyBlue,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let colors =
                [alpha, modifier, accent].map(|[r, g, b]| egui::Color32::from_rgb(r, g, b));
            let active = fx.deck_colors.use_custom_colors && fx.deck_colors.preset_name == name;
            ui.add_enabled_ui(i == 0 || unlocked, |ui| {
                if crate::theme::swatch_button(ui, 144.0, name, &colors, active, palette).clicked()
                {
                    fx.deck_colors = DeckColors {
                        preset_name: name.into(),
                        use_custom_colors: true,
                        case_rgb: case,
                        alpha_rgb: alpha,
                        modifier_rgb: modifier,
                        accent_key_rgb: accent,
                        alpha_legend_rgb: [21, 29, 38],
                        mod_legend_rgb: [248, 246, 232],
                        led_rgb: accent,
                    };
                    fx.sound_profile = sound;
                    play = true;
                }
            });
        }
    });
    if play {
        app.play_sound_preview();
    }
    #[cfg(target_arch = "wasm32")]
    if ui.link("Support Kayber").clicked() {
        support(true);
    }
    #[cfg(not(target_arch = "wasm32"))]
    ui.hyperlink_to(
        "Support Kayber",
        "https://www.alexpruteanu.cloud/kayber/#support",
    );
}
