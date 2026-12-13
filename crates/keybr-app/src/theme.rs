//! Precision Machined Hardware Instrument visual tokens, typography & 6 WCAG-calibrated themes.
//! Default world: Graphite — neutral-first anodized graphite surfaces, Geist Sans UI chrome,
//! JetBrains Mono NL typing/telemetry typography, single signal-orange accent.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, Style, Visuals};
use keybr_engine::settings::{CustomThemeColors, ThemeId};

/// Shared horizontal grid axes keeping nav, cockpit, ribbon, 3D deck, and all secondary pages aligned.
pub const SHELL_MAX_W: f32 = 1040.0;
pub const RIBBON_MAX_W: f32 = 860.0;

pub const FONT_UI_MEDIUM: &str = "ui_medium";
pub const FONT_UI_SEMIBOLD: &str = "ui_semibold";
pub const FONT_MONO_MEDIUM: &str = "mono_medium";
pub const FONT_MONO_SEMIBOLD: &str = "mono_semibold";

pub fn ui_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn ui_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_UI_MEDIUM.into()))
}

pub fn ui_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_UI_SEMIBOLD.into()))
}

pub fn mono_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn mono_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_MONO_MEDIUM.into()))
}

pub fn mono_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_MONO_SEMIBOLD.into()))
}

/// Install the authored two-font system (`Geist Sans` + `JetBrains Mono NL`) with real weight variants.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "geist_regular".into(),
        FontData::from_static(include_bytes!("../assets/fonts/Geist-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "geist_medium".into(),
        FontData::from_static(include_bytes!("../assets/fonts/Geist-Medium.ttf")).into(),
    );
    fonts.font_data.insert(
        "geist_semibold".into(),
        FontData::from_static(include_bytes!("../assets/fonts/Geist-SemiBold.ttf")).into(),
    );
    fonts.font_data.insert(
        "jb_mono_regular".into(),
        FontData::from_static(include_bytes!("../assets/fonts/JetBrainsMonoNL-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "jb_mono_medium".into(),
        FontData::from_static(include_bytes!("../assets/fonts/JetBrainsMonoNL-Medium.ttf")).into(),
    );
    fonts.font_data.insert(
        "jb_mono_semibold".into(),
        FontData::from_static(include_bytes!("../assets/fonts/JetBrainsMonoNL-SemiBold.ttf")).into(),
    );

    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let default_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let mut prop_chain = vec!["geist_regular".into(), "jb_mono_regular".into()];
    prop_chain.extend(default_prop.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, prop_chain);

    let mut mono_chain = vec!["jb_mono_regular".into()];
    mono_chain.extend(default_mono.iter().cloned());
    fonts.families.insert(FontFamily::Monospace, mono_chain);

    let mut ui_med = vec!["geist_medium".into(), "geist_regular".into(), "jb_mono_medium".into()];
    ui_med.extend(default_prop.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name(FONT_UI_MEDIUM.into()), ui_med);

    let mut ui_semi = vec![
        "geist_semibold".into(),
        "geist_medium".into(),
        "geist_regular".into(),
        "jb_mono_semibold".into(),
    ];
    ui_semi.extend(default_prop);
    fonts
        .families
        .insert(FontFamily::Name(FONT_UI_SEMIBOLD.into()), ui_semi);

    let mut mono_med = vec!["jb_mono_medium".into(), "jb_mono_regular".into()];
    mono_med.extend(default_mono.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name(FONT_MONO_MEDIUM.into()), mono_med);

    let mut mono_semi = vec![
        "jb_mono_semibold".into(),
        "jb_mono_medium".into(),
        "jb_mono_regular".into(),
    ];
    mono_semi.extend(default_mono);
    fonts
        .families
        .insert(FontFamily::Name(FONT_MONO_SEMIBOLD.into()), mono_semi);
    ctx.set_fonts(fonts);
}

#[derive(Debug, Clone, Copy)]
pub struct CyberPalette {
    pub id: ThemeId,
    pub is_light: bool,
    pub bg_void: Color32,
    pub panel_bg: Color32,
    pub panel_bg_elevated: Color32,
    pub panel_border: Color32,
    pub panel_border_bright: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent_primary: Color32,
    pub accent_secondary: Color32,
    pub accent_tertiary: Color32,
    pub success: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub key_locked: Color32,
    pub key_body: Color32,
    pub key_top: Color32,
    pub chassis: Color32,
}

impl CyberPalette {
    pub fn for_settings(id: ThemeId, custom: &CustomThemeColors) -> Self {
        if id == ThemeId::Custom {
            let bg_void = Color32::from_rgb(custom.bg_void_rgb[0], custom.bg_void_rgb[1], custom.bg_void_rgb[2]);
            let luma = (0.299 * (bg_void.r() as f32)
                + 0.587 * (bg_void.g() as f32)
                + 0.114 * (bg_void.b() as f32))
                / 255.0;
            let is_light = luma > 0.55;
            let panel = Color32::from_rgba_unmultiplied(
                custom.panel_bg_rgb[0],
                custom.panel_bg_rgb[1],
                custom.panel_bg_rgb[2],
                238,
            );
            let panel_elev = Color32::from_rgba_unmultiplied(
                custom.panel_bg_rgb[0].saturating_add(if is_light { 6 } else { 8 }),
                custom.panel_bg_rgb[1].saturating_add(if is_light { 6 } else { 8 }),
                custom.panel_bg_rgb[2].saturating_add(if is_light { 6 } else { 10 }),
                248,
            );
            let accent_primary = Color32::from_rgb(
                custom.accent_primary_rgb[0],
                custom.accent_primary_rgb[1],
                custom.accent_primary_rgb[2],
            );
            let accent_secondary = Color32::from_rgb(
                custom.accent_secondary_rgb[0],
                custom.accent_secondary_rgb[1],
                custom.accent_secondary_rgb[2],
            );
            let text_primary = Color32::from_rgb(
                custom.text_primary_rgb[0],
                custom.text_primary_rgb[1],
                custom.text_primary_rgb[2],
            );
            return Self {
                id,
                is_light,
                bg_void,
                panel_bg: panel,
                panel_bg_elevated: panel_elev,
                panel_border: if is_light {
                    Color32::from_rgba_unmultiplied(24, 34, 52, 34)
                } else {
                    Color32::from_rgba_unmultiplied(210, 224, 245, 32)
                },
                panel_border_bright: accent_primary,
                text_primary,
                text_secondary: lerp_color(text_primary, bg_void, 0.36),
                text_muted: lerp_color(text_primary, bg_void, 0.58),
                accent_primary,
                accent_secondary,
                accent_tertiary: Color32::from_rgb(255, 68, 108),
                success: if is_light {
                    Color32::from_rgb(14, 154, 96)
                } else {
                    Color32::from_rgb(16, 232, 138)
                },
                danger: Color32::from_rgb(245, 58, 86),
                warning: Color32::from_rgb(245, 178, 36),
                key_locked: blend(bg_void, panel, 0.6),
                key_body: panel,
                key_top: panel_elev,
                chassis: bg_void,
            };
        }
        Self::for_theme(id)
    }

    pub fn for_theme(id: ThemeId) -> Self {
        match id {
            ThemeId::Cyberpunk2077 => Self {
                // GRAPHITE — Teenage Engineering / Linear / Keychron neutral-first dark graphite
                id,
                is_light: false,
                bg_void: Color32::from_rgb(12, 13, 16),
                panel_bg: Color32::from_rgba_unmultiplied(18, 20, 24, 240),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(24, 27, 32, 248),
                panel_border: Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                panel_border_bright: Color32::from_rgba_unmultiplied(249, 115, 22, 165),
                text_primary: Color32::from_rgb(242, 244, 247),
                text_secondary: Color32::from_rgb(168, 175, 187),
                text_muted: Color32::from_rgb(130, 138, 152),
                accent_primary: Color32::from_rgb(249, 115, 22),   // Signal International Orange
                accent_secondary: Color32::from_rgb(56, 189, 248), // Calibrated Technical Sky
                accent_tertiary: Color32::from_rgb(167, 139, 250), // Instrument Violet (distinct from danger!)
                success: Color32::from_rgb(52, 211, 153),          // Calibrated Emerald
                danger: Color32::from_rgb(248, 113, 113),          // Crisp Signal Coral-Red
                warning: Color32::from_rgb(251, 191, 36),
                key_locked: Color32::from_rgb(24, 26, 31),
                key_body: Color32::from_rgb(35, 38, 45),
                key_top: Color32::from_rgb(46, 50, 59),
                chassis: Color32::from_rgb(27, 29, 34),
            },
            ThemeId::ArasakaCrimson => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(12, 10, 12),
                panel_bg: Color32::from_rgba_unmultiplied(20, 16, 19, 240),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(28, 22, 26, 248),
                panel_border: Color32::from_rgba_unmultiplied(255, 220, 228, 26),
                panel_border_bright: Color32::from_rgb(244, 92, 116),
                text_primary: Color32::from_rgb(247, 241, 243),
                text_secondary: Color32::from_rgb(184, 158, 166),
                text_muted: Color32::from_rgb(142, 122, 130),
                accent_primary: Color32::from_rgb(244, 92, 116),   // Machined Crimson Rose
                accent_secondary: Color32::from_rgb(245, 196, 92), // Brushed Gold
                accent_tertiary: Color32::from_rgb(168, 146, 255), // Distinct Violet
                success: Color32::from_rgb(54, 220, 154),
                danger: Color32::from_rgb(255, 76, 86),
                warning: Color32::from_rgb(245, 178, 56),
                key_locked: Color32::from_rgb(24, 19, 22),
                key_body: Color32::from_rgb(36, 28, 33),
                key_top: Color32::from_rgb(46, 36, 42),
                chassis: Color32::from_rgb(24, 18, 21),
            },
            ThemeId::NetrunnerMatrix => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(9, 13, 11),
                panel_bg: Color32::from_rgba_unmultiplied(14, 21, 17, 240),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(20, 29, 24, 248),
                panel_border: Color32::from_rgba_unmultiplied(180, 255, 210, 24),
                panel_border_bright: Color32::from_rgb(52, 232, 148),
                text_primary: Color32::from_rgb(234, 248, 240),
                text_secondary: Color32::from_rgb(154, 194, 170),
                text_muted: Color32::from_rgb(116, 152, 132),
                accent_primary: Color32::from_rgb(52, 232, 148),
                accent_secondary: Color32::from_rgb(76, 214, 228),
                accent_tertiary: Color32::from_rgb(190, 236, 92),
                success: Color32::from_rgb(94, 238, 172),
                danger: Color32::from_rgb(252, 108, 120),
                warning: Color32::from_rgb(236, 206, 72),
                key_locked: Color32::from_rgb(16, 24, 20),
                key_body: Color32::from_rgb(24, 36, 29),
                key_top: Color32::from_rgb(32, 48, 39),
                chassis: Color32::from_rgb(16, 24, 19),
            },
            ThemeId::Synthwave84 => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(13, 11, 22),
                panel_bg: Color32::from_rgba_unmultiplied(21, 17, 34, 240),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(29, 24, 46, 248),
                panel_border: Color32::from_rgba_unmultiplied(210, 186, 255, 28),
                panel_border_bright: Color32::from_rgb(255, 110, 194),
                text_primary: Color32::from_rgb(245, 242, 255),
                text_secondary: Color32::from_rgb(178, 168, 208),
                text_muted: Color32::from_rgb(142, 132, 172),
                accent_primary: Color32::from_rgb(255, 110, 194),
                accent_secondary: Color32::from_rgb(72, 226, 250),
                accent_tertiary: Color32::from_rgb(255, 162, 86),
                success: Color32::from_rgb(64, 232, 184),
                danger: Color32::from_rgb(255, 98, 128),
                warning: Color32::from_rgb(255, 198, 84),
                key_locked: Color32::from_rgb(24, 20, 38),
                key_body: Color32::from_rgb(35, 29, 54),
                key_top: Color32::from_rgb(46, 38, 70),
                chassis: Color32::from_rgb(22, 18, 35),
            },
            ThemeId::KeybrDark => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(15, 17, 21),
                panel_bg: Color32::from_rgba_unmultiplied(22, 25, 31, 244),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(29, 33, 41, 250),
                panel_border: Color32::from_rgba_unmultiplied(220, 232, 250, 24),
                panel_border_bright: Color32::from_rgb(96, 178, 255),
                text_primary: Color32::from_rgb(238, 241, 246),
                text_secondary: Color32::from_rgb(168, 178, 194),
                text_muted: Color32::from_rgb(132, 142, 158),
                accent_primary: Color32::from_rgb(96, 178, 255),
                accent_secondary: Color32::from_rgb(76, 210, 172),
                accent_tertiary: Color32::from_rgb(240, 152, 86),
                success: Color32::from_rgb(76, 210, 140),
                danger: Color32::from_rgb(248, 112, 124),
                warning: Color32::from_rgb(244, 188, 76),
                key_locked: Color32::from_rgb(26, 30, 38),
                key_body: Color32::from_rgb(36, 41, 51),
                key_top: Color32::from_rgb(46, 53, 66),
                chassis: Color32::from_rgb(24, 28, 36),
            },
            ThemeId::KeybrLight => Self {
                // ALABASTER — Braun / Dieter Rams warm studio light (all tokens WCAG AA >= 4.6:1!)
                id,
                is_light: true,
                bg_void: Color32::from_rgb(241, 242, 245),
                panel_bg: Color32::from_rgba_unmultiplied(249, 250, 251, 248),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(255, 255, 255, 254),
                panel_border: Color32::from_rgba_unmultiplied(15, 23, 42, 30),
                panel_border_bright: Color32::from_rgb(194, 65, 12),
                text_primary: Color32::from_rgb(17, 20, 26),
                text_secondary: Color32::from_rgb(64, 72, 86),
                text_muted: Color32::from_rgb(92, 100, 114),
                accent_primary: Color32::from_rgb(194, 65, 12),    // Deep TE Signal Orange (5.18:1 on white)
                accent_secondary: Color32::from_rgb(3, 105, 161),  // Deep Blueprint Blue (5.9:1)
                accent_tertiary: Color32::from_rgb(109, 40, 217),  // Deep Indigo (6.8:1)
                success: Color32::from_rgb(4, 120, 87),            // Deep Emerald (5.48:1)
                danger: Color32::from_rgb(185, 28, 28),            // Deep Crimson (6.47:1)
                warning: Color32::from_rgb(146, 64, 14),           // Deep Ochre (6.78:1)
                key_locked: Color32::from_rgb(218, 222, 228),
                key_body: Color32::from_rgb(228, 231, 236),
                key_top: Color32::from_rgb(246, 247, 249),
                chassis: Color32::from_rgb(208, 212, 219),
            },
            ThemeId::Custom => Self::for_settings(ThemeId::Custom, &CustomThemeColors::default()),
        }
    }

    pub fn shader_mode_index(self) -> f32 {
        match self.id {
            ThemeId::Cyberpunk2077 => 0.0,
            ThemeId::ArasakaCrimson => 1.0,
            ThemeId::NetrunnerMatrix => 2.0,
            ThemeId::Synthwave84 => 3.0,
            ThemeId::KeybrDark => 4.0,
            ThemeId::KeybrLight => 5.0,
            ThemeId::Custom => if self.is_light { 5.0 } else { 4.0 },
        }
    }

    pub fn confidence_color(self, confidence: Option<f64>, is_included: bool) -> Color32 {
        if !is_included {
            return self.key_locked;
        }
        let Some(c) = confidence else {
            return self.accent_primary;
        };
        if c >= 1.0 {
            self.success
        } else if c >= 0.72 {
            lerp_color(self.accent_secondary, self.success, ((c - 0.72) / 0.28) as f32)
        } else if c >= 0.4 {
            lerp_color(self.warning, self.accent_secondary, ((c - 0.4) / 0.32) as f32)
        } else {
            lerp_color(self.danger, self.warning, (c / 0.4).clamp(0.0, 1.0) as f32)
        }
    }

    pub fn border_subtle(self) -> Color32 {
        scale_alpha(self.panel_border, 0.55)
    }

    pub fn border_default(self) -> Color32 {
        self.panel_border
    }

    pub fn border_focus(self) -> Color32 {
        with_alpha(self.accent_primary, 130)
    }

    pub fn apply_to_ctx(self, ctx: &egui::Context) {
        let mut visuals = if self.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = self.panel_bg_elevated;
        visuals.window_stroke = Stroke::new(1.0, self.border_default());
        // Refined hardware radii: 8px windows/cards, 6px interactive controls
        visuals.window_corner_radius = CornerRadius::same(10);
        visuals.override_text_color = Some(self.text_primary);
        visuals.selection.bg_fill = with_alpha(self.accent_primary, 48);
        visuals.selection.stroke = Stroke::new(1.0, self.accent_primary);

        visuals.widgets.noninteractive.bg_fill = self.panel_bg;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border_default());
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

        // Quieter button fill at rest so chrome recedes behind typography and 3D hardware
        visuals.widgets.inactive.bg_fill = if self.is_light {
            with_alpha(self.panel_bg_elevated, 220)
        } else {
            with_alpha(self.panel_bg_elevated, 165)
        };
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border_default());
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text_secondary);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

        visuals.widgets.hovered.bg_fill = blend(self.panel_bg_elevated, self.text_primary, 0.06);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, with_alpha(self.text_secondary, 110));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

        visuals.widgets.active.bg_fill = blend(self.panel_bg_elevated, self.accent_primary, 0.16);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, self.accent_primary);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.active.corner_radius = CornerRadius::same(6);

        let mut style = Style {
            visuals,
            ..Style::default()
        };
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.window_margin = Margin::same(14);

        let theme = if self.is_light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        };
        ctx.set_theme(theme);
        ctx.set_style_of(theme, style);
    }

    /// Tier 1 — Quiet Instrument Card surface (12px radius, single crisp hairline, no double elevation).
    pub fn hud_frame(self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.panel_bg)
            .stroke(Stroke::new(1.0, self.border_default()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(16, 12))
    }

    /// Tier 2 — Elevated Focal Sheet / Drawer Surface (soft offset depth, no competing heavy border).
    pub fn hud_frame_accent(self) -> egui::Frame {
        let hero_fill = if self.is_light {
            self.panel_bg_elevated
        } else {
            blend(self.panel_bg_elevated, self.text_primary, 0.02)
        };
        egui::Frame::new()
            .fill(hero_fill.to_opaque())
            .stroke(Stroke::new(1.0, self.border_subtle()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(20, 16))
            .shadow(Shadow {
                offset: [0, 10],
                blur: 28,
                spread: 0,
                color: Color32::from_black_alpha(if self.is_light { 18 } else { 88 }),
            })
    }
}

/// Center any page or component cleanly along the shared vertical axis with a max width cap.
pub fn centered_column<R>(
    ui: &mut egui::Ui,
    max_width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let avail = ui.available_rect_before_wrap();
    let width = avail.width().min(max_width).max(320.0);
    let left = (avail.center().x - width * 0.5).max(avail.left());
    let rect = egui::Rect::from_x_y_ranges(left..=(left + width), avail.y_range());
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.set_width(width);
            add_contents(ui)
        },
    )
}

/// Full-width card inside any centered column or `ui.columns()` slot (prevents shrink-to-content islands).
pub fn card_frame<R>(
    ui: &mut egui::Ui,
    frame: egui::Frame,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add_contents(ui)
    })
}

/// Scrollable centered shell (`ScrollArea` stays on viewport outer edge while content centers on `SHELL_MAX_W`).
pub fn centered_scroll_page<R>(
    ui: &mut egui::Ui,
    page: crate::app::Page,
    max_width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) {
    egui::ScrollArea::vertical()
        .id_salt(page)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            centered_column(ui, max_width, |ui| {
                add_contents(ui);
                ui.add_space(16.0);
            });
            keyboard_scroll(ui);
        });
}

/// Call inside the scroll area, after its controls have registered for focus.
pub fn keyboard_scroll(ui: &egui::Ui) {
    use egui::{Key, Modifiers, Vec2, style::ScrollAnimation};
    let ctx = ui.ctx();
    if egui::Popup::is_any_open(ctx) || !ui.memory(|m| m.allows_interaction(ui.layer_id())) {
        return;
    }
    let focused = ui
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id));
    if let Some(r) = &focused {
        if r.layer_id == ui.layer_id() && r.gained_focus() {
            r.scroll_to_me_animation(None, ScrollAnimation::none());
        }
        if ctx.text_edit_focused() {
            return;
        }
    }
    let height = ui.clip_rect().height();
    let content = ui.min_rect().height();
    if content <= height {
        return;
    }
    let line = ui.text_style_height(&egui::TextStyle::Body) * 3.0;
    let page = (height - line).max(line);
    let delta = ui.input_mut(|i| {
        for (key, delta) in [
            (Key::Home, content),
            (Key::End, -content),
            (Key::PageUp, page),
            (Key::PageDown, -page),
            (Key::ArrowUp, line),
            (Key::ArrowDown, -line),
        ] {
            // Focused controls use arrows for spatial navigation or editing.
            if focused.is_some() && matches!(key, Key::ArrowUp | Key::ArrowDown) {
                continue;
            }
            if i.consume_key(Modifiers::NONE, key) {
                return delta;
            }
        }
        0.0
    });
    if delta != 0.0 {
        // Explicit page navigation should not leave Enter on a hidden control.
        if let Some(r) = focused.filter(|r| r.layer_id == ui.layer_id()) {
            r.surrender_focus();
        }
        ui.scroll_with_delta_animation(Vec2::new(0.0, delta), ScrollAnimation::none());
    }
}

pub fn paint_keyboard_focus(ctx: &egui::Context, palette: CyberPalette) {
    let Some(r) = ctx
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
    else {
        return;
    };
    if !r.has_focus() || !r.interact_rect.is_positive() {
        return;
    }
    // The lesson target and active tab already use the accent. Keep focus distinct.
    let painter = ctx.layer_painter(r.layer_id);
    painter.rect_stroke(
        r.interact_rect.expand(3.0),
        6.0,
        Stroke::new(4.0, palette.panel_bg),
        egui::StrokeKind::Inside,
    );
    painter.rect_stroke(
        r.interact_rect.expand(2.0),
        5.0,
        Stroke::new(2.0, palette.text_primary),
        egui::StrokeKind::Inside,
    );
}

/// Use one hit target and focus outline for the full row, including empty space.
pub fn selection_row(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    selected: bool,
    palette: CyberPalette,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, response.enabled(), selected, label));
    if selected || response.hovered() {
        let tint = if selected { palette.accent_primary } else { palette.text_primary };
        ui.painter().rect_filled(rect, 6.0, with_alpha(tint, if selected { 30 } else { 14 }));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn swatch_button(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    colors: &[Color32],
    selected: bool,
    palette: CyberPalette,
) -> egui::Response {
    let response = selection_row(ui, width, label, selected, palette);
    let p = ui.painter();
    let rect = response.rect;
    let mut pos = rect.left_center() + egui::vec2(12.0, 0.0);
    for &color in colors {
        p.circle_filled(pos, 4.0, color);
        pos.x += 10.0;
    }
    pos.x += 4.0;
    p.text(pos, egui::Align2::LEFT_CENTER, label, ui_font(12.0), palette.text_primary);
    response
}

/// Unified quiet ghost/pill button for top nav, Practice HUD, and 3D stage controls
/// (eliminates mixing raw gray `ui.button` boxes beside naked `selectable_label`s).
pub fn ghost_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    palette: CyberPalette,
    alpha: f32,
) -> egui::Response {
    let fill = if active {
        scale_alpha(with_alpha(palette.accent_primary, 32), alpha)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0, scale_alpha(with_alpha(palette.accent_primary, 150), alpha))
    } else {
        Stroke::new(1.0, scale_alpha(palette.border_default(), alpha * 0.75))
    };
    let fg = if active {
        scale_alpha(palette.accent_primary, alpha)
    } else {
        scale_alpha(palette.text_secondary, alpha)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).font(ui_medium(12.0)).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6)),
    )
}

/// Compact segmented toggle chip (for layer bars & camera selectors).
pub fn segment_chip(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    palette: CyberPalette,
    alpha: f32,
) -> egui::Response {
    let fill = if active {
        scale_alpha(with_alpha(palette.accent_primary, 36), alpha)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0, scale_alpha(with_alpha(palette.accent_primary, 160), alpha))
    } else {
        Stroke::NONE
    };
    let fg = if active {
        scale_alpha(palette.accent_primary, alpha)
    } else {
        scale_alpha(palette.text_muted, alpha)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).font(mono_medium(11.0)).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(5)),
    )
}

/// Compute WCAG 2.1 contrast ratio between foreground and opaque background color.
pub fn contrast_ratio(fg: Color32, bg: Color32) -> f32 {
    let lum = |c: Color32| -> f32 {
        let ch = |v: u8| -> f32 {
            let s = (v as f32) / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    };
    let l1 = lum(fg);
    let l2 = lum(bg);
    let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let r = (a.r() as f32) + ((b.r() as f32) - (a.r() as f32)) * t;
    let g = (a.g() as f32) + ((b.g() as f32) - (a.g() as f32)) * t;
    let bl = (a.b() as f32) + ((b.b() as f32) - (a.b() as f32)) * t;
    let al = (a.a() as f32) + ((b.a() as f32) - (a.a() as f32)) * t;
    Color32::from_rgba_unmultiplied(r as u8, g as u8, bl as u8, al as u8)
}

pub fn blend(base: Color32, overlay: Color32, alpha: f32) -> Color32 {
    lerp_color(base, overlay, alpha)
}

pub fn with_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

/// Scale a color's existing alpha without overriding translucent strokes to brighter values.
pub fn scale_alpha(c: Color32, factor: f32) -> Color32 {
    let a = ((c.a() as f32) * factor.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Deterministic 5×5 mirrored geometric hardware Identicon generated from player handle
/// (matching `keybr-identicon` with crisp CNC bevel framing).
pub fn paint_identicon(ui: &mut egui::Ui, seed: &str, size: f32, palette: CyberPalette, alpha: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let p = ui.painter_at(rect);

    // 64-bit FNV-1a hash of trimmed player handle
    let mut h: u64 = 0xcbf29ce484222325;
    let src = if seed.trim().is_empty() { "Kayber" } else { seed.trim() };
    for &b in src.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }

    let bg = scale_alpha(with_alpha(palette.bg_void, 230), alpha);
    let border = scale_alpha(palette.border_default(), alpha);
    p.rect_filled(rect, 3.0, bg);
    p.rect_stroke(rect, 3.0, Stroke::new(1.0, border), egui::StrokeKind::Inside);

    let accent_a = scale_alpha(
        match (h >> 48) % 3 {
            0 => palette.accent_primary,
            1 => palette.accent_secondary,
            _ => palette.success,
        },
        alpha,
    );
    let accent_b = scale_alpha(palette.accent_secondary, alpha * 0.72);

    let pad = (size * 0.14).max(2.0);
    let inner = rect.shrink(pad);
    let cell = inner.width() / 5.0;
    for row in 0..5usize {
        for col in 0..3usize {
            let bit = row * 3 + col;
            let on = ((h >> bit) & 1) == 1 || (row == 2 && col == 2);
            if !on {
                continue;
            }
            let use_b = ((h >> (bit + 20)) & 1) == 1;
            let c = if use_b { accent_b } else { accent_a };
            for mirror_col in [col, 4 - col] {
                let r = egui::Rect::from_min_size(
                    egui::pos2(inner.left() + (mirror_col as f32) * cell, inner.top() + (row as f32) * cell),
                    egui::vec2(cell - 0.5, cell - 0.5),
                );
                p.rect_filled(r, 1.0, c);
            }
        }
    }
}

/// Responsive split bar: places `left` and `right` on one horizontal row (right-aligned) when
/// `ui.available_width() >= min_single_row_w`, or cleanly stacks them onto two wrapped rows
/// with zero widget overlap on narrow / tiled windows.
pub fn responsive_bar(
    ui: &mut egui::Ui,
    min_single_row_w: f32,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui, bool),
) {
    let mut unit = ();
    responsive_bar_with(
        ui,
        &mut unit,
        min_single_row_w,
        |_, ui| left(ui),
        |_, ui, is_rtl| right(ui, is_rtl),
    );
}

/// State-threading variant of `responsive_bar` so both `left` and `right` closures can borrow
/// `&mut T` (e.g. `&mut KeybrApp`) without borrow-checker conflicts.
pub fn responsive_bar_with<T>(
    ui: &mut egui::Ui,
    state: &mut T,
    min_single_row_w: f32,
    left: impl FnOnce(&mut T, &mut egui::Ui),
    right: impl FnOnce(&mut T, &mut egui::Ui, bool),
) {
    if ui.available_width() >= min_single_row_w {
        ui.horizontal(|ui| {
            left(state, ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                right(state, ui, true);
            });
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            left(state, ui);
        });
        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            right(state, ui, false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_scroll_moves_by_line_page_and_boundary_and_preserves_editing() {
        use egui::{Event, Key, Modifiers, RawInput};
        let ctx = egui::Context::default();
        let mut text = String::from("editable");
        let mut frame = |key: Option<Key>, edit: bool| {
            let events = key
                .into_iter()
                .flat_map(|key| {
                    [true, false].map(|pressed| Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    })
                })
                .collect();
            let mut offset = 0.0;
            for events in [events, Vec::new(), Vec::new()] {
                ctx.run_ui(
                    RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400.0, 220.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let out = egui::ScrollArea::vertical().show(ui, |ui| {
                            let field = ui.text_edit_singleline(&mut text);
                            if edit {
                                field.request_focus();
                            }
                            ui.add_space(1000.0);
                            let _ = ui.button("Last control");
                            keyboard_scroll(ui);
                        });
                        offset = out.state.clamped_offset().y;
                    },
                )
                .drop_without_applying_deltas();
            }
            offset
        };
        frame(None, false);
        let line = frame(Some(Key::ArrowDown), false);
        assert!(line > 0.0 && line < 100.0, "line {line}");
        assert_eq!(frame(Some(Key::ArrowUp), false), 0.0);
        let page = frame(Some(Key::PageDown), false);
        assert!(page > line && page < 220.0, "page {page}");
        assert_eq!(frame(Some(Key::PageUp), false), 0.0);
        let end = frame(Some(Key::End), false);
        assert!(end > 750.0);
        assert_eq!(frame(Some(Key::Home), false), 0.0);
        frame(None, true);
        assert_eq!(frame(Some(Key::End), true), 0.0);
        assert_eq!(frame(Some(Key::PageDown), true), 0.0);
        frame(Some(Key::Tab), false);
        assert!(
            frame(None, false) > 750.0,
            "Tab must reveal the last control"
        );
        assert!(
            ctx.egui_wants_keyboard_input(),
            "offscreen focus must survive scrolling"
        );
    }

    #[test]
    fn responsive_bar_stacks_without_overlap_when_narrow_and_stays_single_row_when_wide() {
        let run_case = |viewport_w: f32| -> (egui::Rect, egui::Rect, bool) {
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(viewport_w, 400.0),
                )),
                ..Default::default()
            };
            let mut left_rect = egui::Rect::NOTHING;
            let mut right_rect = egui::Rect::NOTHING;
            let mut saw_rtl = false;
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut state = 0usize;
                    responsive_bar_with(
                        ui,
                        &mut state,
                        940.0,
                        |s, ui| {
                            *s += 1;
                            left_rect = ui.allocate_space(egui::vec2(480.0, 24.0)).1;
                        },
                        |s, ui, is_rtl| {
                            *s += 1;
                            saw_rtl = is_rtl;
                            right_rect = ui.allocate_space(egui::vec2(380.0, 24.0)).1;
                        },
                    );
                    assert_eq!(state, 2);
                });
            });
            out.textures_delta.clear();
            (left_rect, right_rect, saw_rtl)
        };

        // Wide window (1040px): single row, RTL right section, zero overlap
        let (wl, wr, wide_rtl) = run_case(1040.0);
        assert!(wide_rtl);
        assert!(!wl.intersects(wr), "wide left {wl:?} overlapped right {wr:?}");
        assert!((wl.center().y - wr.center().y).abs() < 4.0);

        // Narrow/tiled window (720px): stacked onto 2 rows, zero overlap
        let (nl, nr, narrow_rtl) = run_case(720.0);
        assert!(!narrow_rtl);
        assert!(!nl.intersects(nr), "narrow left {nl:?} overlapped right {nr:?}");
        assert!(nr.top() >= nl.bottom(), "expected stacked rows: {nl:?} vs {nr:?}");
    }

    #[test]
    fn all_six_themes_meet_wcag_aa_contrast_and_separate_semantic_tokens() {
        for id in [
            ThemeId::Cyberpunk2077,
            ThemeId::ArasakaCrimson,
            ThemeId::NetrunnerMatrix,
            ThemeId::Synthwave84,
            ThemeId::KeybrDark,
            ThemeId::KeybrLight,
        ] {
            let p = CyberPalette::for_theme(id);
            let bg = Color32::from_rgb(p.panel_bg_elevated.r(), p.panel_bg_elevated.g(), p.panel_bg_elevated.b());
            assert!(contrast_ratio(p.text_primary, bg) >= 12.0, "{id:?} text_primary");
            assert!(contrast_ratio(p.text_secondary, bg) >= 6.5, "{id:?} text_secondary");
            assert!(
                contrast_ratio(p.text_muted, bg) >= 4.5,
                "{id:?} text_muted = {:.2}",
                contrast_ratio(p.text_muted, bg)
            );
            assert!(
                contrast_ratio(p.accent_primary, bg) >= 4.5,
                "{id:?} accent_primary = {:.2}",
                contrast_ratio(p.accent_primary, bg)
            );
            assert!(
                contrast_ratio(p.accent_secondary, bg) >= 4.5,
                "{id:?} accent_secondary = {:.2}",
                contrast_ratio(p.accent_secondary, bg)
            );
            assert!(
                contrast_ratio(p.success, bg) >= 4.5,
                "{id:?} success = {:.2}",
                contrast_ratio(p.success, bg)
            );
            assert!(
                contrast_ratio(p.danger, bg) >= 4.5,
                "{id:?} danger = {:.2}",
                contrast_ratio(p.danger, bg)
            );
            assert_ne!(p.accent_tertiary, p.danger, "{id:?} accent_tertiary must not alias danger");
            assert_ne!(p.accent_primary, p.danger, "{id:?} accent_primary must not alias danger");
        }
    }
}
