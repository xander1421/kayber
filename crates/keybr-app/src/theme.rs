//! Visual design tokens & 6 selectable themes led by the default Cyberpunk 2077 Cyberdeck palette.

use egui::{Color32, CornerRadius, Margin, Stroke, Style, Visuals};
use keybr_engine::settings::ThemeId;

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
    pub accent_primary: Color32,   // Cyber Yellow / signature accent
    pub accent_secondary: Color32, // Electric Cyan
    pub accent_tertiary: Color32,  // Plasma Magenta
    pub success: Color32,          // Neon Bio-Mint
    pub danger: Color32,           // Glitch Crimson
    pub warning: Color32,          // Amber Voltage
    pub key_locked: Color32,
    pub key_body: Color32,
    pub key_top: Color32,
    pub chassis: Color32,
}

impl CyberPalette {
    pub fn for_theme(id: ThemeId) -> Self {
        match id {
            ThemeId::Cyberpunk2077 => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(6, 8, 18),
                panel_bg: Color32::from_rgba_unmultiplied(10, 14, 28, 224),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(15, 22, 42, 238),
                panel_border: Color32::from_rgba_unmultiplied(0, 240, 255, 78),
                panel_border_bright: Color32::from_rgb(252, 238, 10),
                text_primary: Color32::from_rgb(242, 247, 255),
                text_secondary: Color32::from_rgb(162, 186, 214),
                text_muted: Color32::from_rgb(98, 120, 152),
                accent_primary: Color32::from_rgb(252, 238, 10),   // CP2077 Yellow
                accent_secondary: Color32::from_rgb(0, 240, 255),  // Hyper Cyan
                accent_tertiary: Color32::from_rgb(255, 42, 109),  // Night City Magenta
                success: Color32::from_rgb(5, 255, 161),           // Cyber Mint
                danger: Color32::from_rgb(255, 42, 109),
                warning: Color32::from_rgb(255, 184, 0),
                key_locked: Color32::from_rgb(18, 22, 36),
                key_body: Color32::from_rgb(20, 28, 48),
                key_top: Color32::from_rgb(28, 38, 64),
                chassis: Color32::from_rgb(12, 16, 30),
            },
            ThemeId::ArasakaCrimson => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(10, 6, 9),
                panel_bg: Color32::from_rgba_unmultiplied(20, 10, 14, 228),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(30, 14, 20, 240),
                panel_border: Color32::from_rgba_unmultiplied(255, 34, 68, 92),
                panel_border_bright: Color32::from_rgb(255, 48, 80),
                text_primary: Color32::from_rgb(250, 242, 244),
                text_secondary: Color32::from_rgb(206, 162, 172),
                text_muted: Color32::from_rgb(138, 96, 108),
                accent_primary: Color32::from_rgb(255, 34, 68),
                accent_secondary: Color32::from_rgb(255, 196, 70),
                accent_tertiary: Color32::from_rgb(255, 92, 130),
                success: Color32::from_rgb(66, 245, 167),
                danger: Color32::from_rgb(255, 34, 68),
                warning: Color32::from_rgb(255, 176, 32),
                key_locked: Color32::from_rgb(26, 16, 20),
                key_body: Color32::from_rgb(36, 18, 24),
                key_top: Color32::from_rgb(48, 24, 32),
                chassis: Color32::from_rgb(16, 9, 12),
            },
            ThemeId::NetrunnerMatrix => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(3, 10, 7),
                panel_bg: Color32::from_rgba_unmultiplied(6, 20, 13, 228),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(10, 30, 20, 240),
                panel_border: Color32::from_rgba_unmultiplied(0, 255, 136, 84),
                panel_border_bright: Color32::from_rgb(0, 255, 136),
                text_primary: Color32::from_rgb(224, 255, 238),
                text_secondary: Color32::from_rgb(130, 210, 170),
                text_muted: Color32::from_rgb(76, 136, 104),
                accent_primary: Color32::from_rgb(0, 255, 136),
                accent_secondary: Color32::from_rgb(80, 240, 220),
                accent_tertiary: Color32::from_rgb(180, 255, 60),
                success: Color32::from_rgb(0, 255, 136),
                danger: Color32::from_rgb(255, 64, 96),
                warning: Color32::from_rgb(230, 210, 40),
                key_locked: Color32::from_rgb(10, 24, 17),
                key_body: Color32::from_rgb(14, 36, 24),
                key_top: Color32::from_rgb(18, 48, 32),
                chassis: Color32::from_rgb(6, 16, 11),
            },
            ThemeId::Synthwave84 => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(15, 8, 28),
                panel_bg: Color32::from_rgba_unmultiplied(24, 13, 46, 224),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(36, 19, 68, 238),
                panel_border: Color32::from_rgba_unmultiplied(255, 102, 217, 92),
                panel_border_bright: Color32::from_rgb(255, 136, 68),
                text_primary: Color32::from_rgb(248, 240, 255),
                text_secondary: Color32::from_rgb(196, 170, 224),
                text_muted: Color32::from_rgb(128, 104, 162),
                accent_primary: Color32::from_rgb(255, 110, 199),
                accent_secondary: Color32::from_rgb(54, 241, 255),
                accent_tertiary: Color32::from_rgb(255, 158, 68),
                success: Color32::from_rgb(56, 248, 186),
                danger: Color32::from_rgb(255, 64, 112),
                warning: Color32::from_rgb(255, 194, 68),
                key_locked: Color32::from_rgb(28, 16, 52),
                key_body: Color32::from_rgb(38, 22, 68),
                key_top: Color32::from_rgb(52, 30, 92),
                chassis: Color32::from_rgb(18, 10, 36),
            },
            ThemeId::KeybrDark => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(22, 25, 32),
                panel_bg: Color32::from_rgba_unmultiplied(30, 34, 44, 242),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(38, 43, 55, 248),
                panel_border: Color32::from_rgba_unmultiplied(110, 125, 150, 75),
                panel_border_bright: Color32::from_rgb(110, 180, 255),
                text_primary: Color32::from_rgb(236, 240, 246),
                text_secondary: Color32::from_rgb(168, 178, 196),
                text_muted: Color32::from_rgb(112, 122, 140),
                accent_primary: Color32::from_rgb(96, 178, 255),
                accent_secondary: Color32::from_rgb(76, 210, 172),
                accent_tertiary: Color32::from_rgb(240, 152, 86),
                success: Color32::from_rgb(76, 210, 140),
                danger: Color32::from_rgb(240, 92, 108),
                warning: Color32::from_rgb(240, 182, 76),
                key_locked: Color32::from_rgb(36, 40, 50),
                key_body: Color32::from_rgb(46, 52, 66),
                key_top: Color32::from_rgb(58, 65, 82),
                chassis: Color32::from_rgb(26, 30, 38),
            },
            ThemeId::KeybrLight => Self {
                id,
                is_light: true,
                bg_void: Color32::from_rgb(243, 245, 249),
                panel_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 242),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(248, 250, 253, 250),
                panel_border: Color32::from_rgba_unmultiplied(40, 54, 80, 45),
                panel_border_bright: Color32::from_rgb(26, 108, 214),
                text_primary: Color32::from_rgb(22, 28, 40),
                text_secondary: Color32::from_rgb(78, 90, 112),
                text_muted: Color32::from_rgb(130, 142, 162),
                accent_primary: Color32::from_rgb(26, 108, 214),
                accent_secondary: Color32::from_rgb(0, 142, 160),
                accent_tertiary: Color32::from_rgb(196, 42, 104),
                success: Color32::from_rgb(18, 156, 98),
                danger: Color32::from_rgb(214, 48, 68),
                warning: Color32::from_rgb(206, 134, 16),
                key_locked: Color32::from_rgb(222, 227, 236),
                key_body: Color32::from_rgb(208, 215, 228),
                key_top: Color32::from_rgb(246, 248, 252),
                chassis: Color32::from_rgb(218, 224, 235),
            },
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
        }
    }

    /// Confidence gradient matching keybr's intuition, tuned to the active theme:
    /// locked -> crimson weak -> amber learning -> cyan/emerald mastered.
    pub fn confidence_color(self, confidence: Option<f64>, is_included: bool) -> Color32 {
        if !is_included {
            return self.key_locked;
        }
        let Some(c) = confidence else {
            return self.warning;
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

    pub fn apply_to_ctx(self, ctx: &egui::Context) {
        let mut visuals = if self.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = self.panel_bg_elevated;
        visuals.window_stroke = Stroke::new(1.0, self.panel_border);
        visuals.window_corner_radius = CornerRadius::same(6);
        visuals.override_text_color = Some(self.text_primary);
        visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
            self.accent_secondary.r(),
            self.accent_secondary.g(),
            self.accent_secondary.b(),
            65,
        );
        visuals.selection.stroke = Stroke::new(1.0, self.accent_secondary);

        visuals.widgets.noninteractive.bg_fill = self.panel_bg;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.panel_border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);

        visuals.widgets.inactive.bg_fill = self.panel_bg_elevated;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, self.panel_border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

        visuals.widgets.hovered.bg_fill = blend(self.panel_bg_elevated, self.accent_secondary, 0.16);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.2, self.accent_secondary);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

        visuals.widgets.active.bg_fill = blend(self.panel_bg_elevated, self.accent_primary, 0.25);
        visuals.widgets.active.bg_stroke = Stroke::new(1.5, self.accent_primary);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.accent_primary);
        visuals.widgets.active.corner_radius = CornerRadius::same(4);

        let mut style = Style {
            visuals,
            ..Style::default()
        };
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.window_margin = Margin::same(12);
        let theme = if self.is_light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        };
        ctx.set_theme(theme);
        ctx.set_style_of(theme, style);
    }

    pub fn hud_frame(self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.panel_bg)
            .stroke(Stroke::new(1.0, self.panel_border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(14))
    }

    pub fn hud_frame_accent(self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.panel_bg_elevated)
            .stroke(Stroke::new(1.25, self.panel_border_bright))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(16))
    }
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
