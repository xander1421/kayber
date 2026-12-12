//! Precision futuristic hardware visual tokens & 6 themes.
//! Default world: Obsidian MK-IV — machined dark titanium, laser-etched hairlines,
//! calibrated avionics amber-orange + surgical ice-cyan telemetry (zero arcade clutter).

use egui::{Color32, CornerRadius, Margin, Shadow, Stroke, Style, Visuals};
use keybr_engine::settings::{CustomThemeColors, ThemeId};

/// Shared horizontal grid axes keeping nav, cockpit, ribbon, 3D deck, and all secondary pages aligned.
pub const SHELL_MAX_W: f32 = 1040.0;
pub const RIBBON_MAX_W: f32 = 880.0;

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
                // OBSIDIAN // MK-IV — serious futuristic CNC hardware & avionics palette
                id,
                is_light: false,
                bg_void: Color32::from_rgb(5, 6, 9),
                panel_bg: Color32::from_rgba_unmultiplied(10, 12, 17, 232),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(15, 18, 25, 245),
                panel_border: Color32::from_rgba_unmultiplied(210, 224, 245, 28),
                panel_border_bright: Color32::from_rgba_unmultiplied(255, 107, 26, 150),
                text_primary: Color32::from_rgb(242, 246, 252),
                text_secondary: Color32::from_rgb(148, 160, 178),
                text_muted: Color32::from_rgb(84, 94, 110),
                accent_primary: Color32::from_rgb(255, 107, 26),   // Precision Avionics Amber-Orange
                accent_secondary: Color32::from_rgb(56, 232, 255), // Surgical Ice Cyan
                accent_tertiary: Color32::from_rgb(255, 41, 75),   // Laser Signal Red
                success: Color32::from_rgb(16, 232, 138),          // Calibrated Emerald
                danger: Color32::from_rgb(255, 41, 75),
                warning: Color32::from_rgb(245, 178, 36),
                key_locked: Color32::from_rgb(15, 18, 24),
                key_body: Color32::from_rgb(20, 24, 32),
                key_top: Color32::from_rgb(24, 29, 39),
                chassis: Color32::from_rgb(16, 19, 26),
            },
            ThemeId::ArasakaCrimson => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(7, 5, 7),
                panel_bg: Color32::from_rgba_unmultiplied(14, 10, 12, 236),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(21, 14, 18, 246),
                panel_border: Color32::from_rgba_unmultiplied(255, 44, 72, 44),
                panel_border_bright: Color32::from_rgb(255, 36, 68),
                text_primary: Color32::from_rgb(248, 242, 244),
                text_secondary: Color32::from_rgb(176, 146, 154),
                text_muted: Color32::from_rgb(106, 80, 90),
                accent_primary: Color32::from_rgb(255, 36, 68),
                accent_secondary: Color32::from_rgb(245, 196, 92),
                accent_tertiary: Color32::from_rgb(255, 92, 122),
                success: Color32::from_rgb(54, 232, 154),
                danger: Color32::from_rgb(255, 36, 68),
                warning: Color32::from_rgb(245, 172, 42),
                key_locked: Color32::from_rgb(18, 13, 16),
                key_body: Color32::from_rgb(26, 18, 22),
                key_top: Color32::from_rgb(32, 22, 27),
                chassis: Color32::from_rgb(16, 11, 14),
            },
            ThemeId::NetrunnerMatrix => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(4, 8, 6),
                panel_bg: Color32::from_rgba_unmultiplied(8, 15, 11, 236),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(11, 22, 16, 246),
                panel_border: Color32::from_rgba_unmultiplied(16, 238, 132, 42),
                panel_border_bright: Color32::from_rgb(16, 238, 132),
                text_primary: Color32::from_rgb(230, 250, 238),
                text_secondary: Color32::from_rgb(126, 182, 150),
                text_muted: Color32::from_rgb(68, 112, 88),
                accent_primary: Color32::from_rgb(16, 238, 132),
                accent_secondary: Color32::from_rgb(70, 226, 212),
                accent_tertiary: Color32::from_rgb(182, 245, 66),
                success: Color32::from_rgb(16, 238, 132),
                danger: Color32::from_rgb(255, 58, 90),
                warning: Color32::from_rgb(228, 206, 48),
                key_locked: Color32::from_rgb(10, 18, 14),
                key_body: Color32::from_rgb(14, 26, 19),
                key_top: Color32::from_rgb(18, 33, 24),
                chassis: Color32::from_rgb(9, 16, 12),
            },
            ThemeId::Synthwave84 => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(9, 7, 16),
                panel_bg: Color32::from_rgba_unmultiplied(16, 12, 28, 236),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(23, 17, 40, 246),
                panel_border: Color32::from_rgba_unmultiplied(178, 128, 255, 44),
                panel_border_bright: Color32::from_rgb(255, 96, 188),
                text_primary: Color32::from_rgb(245, 240, 255),
                text_secondary: Color32::from_rgb(166, 152, 196),
                text_muted: Color32::from_rgb(102, 90, 132),
                accent_primary: Color32::from_rgb(255, 96, 188),
                accent_secondary: Color32::from_rgb(54, 232, 255),
                accent_tertiary: Color32::from_rgb(255, 152, 68),
                success: Color32::from_rgb(52, 238, 182),
                danger: Color32::from_rgb(255, 56, 108),
                warning: Color32::from_rgb(255, 192, 68),
                key_locked: Color32::from_rgb(18, 14, 30),
                key_body: Color32::from_rgb(25, 19, 42),
                key_top: Color32::from_rgb(31, 24, 52),
                chassis: Color32::from_rgb(15, 11, 25),
            },
            ThemeId::KeybrDark => Self {
                id,
                is_light: false,
                bg_void: Color32::from_rgb(14, 16, 20),
                panel_bg: Color32::from_rgba_unmultiplied(20, 23, 29, 244),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(26, 30, 38, 250),
                panel_border: Color32::from_rgba_unmultiplied(180, 194, 218, 28),
                panel_border_bright: Color32::from_rgb(96, 178, 255),
                text_primary: Color32::from_rgb(236, 240, 246),
                text_secondary: Color32::from_rgb(154, 164, 182),
                text_muted: Color32::from_rgb(96, 106, 122),
                accent_primary: Color32::from_rgb(96, 178, 255),
                accent_secondary: Color32::from_rgb(76, 210, 172),
                accent_tertiary: Color32::from_rgb(240, 152, 86),
                success: Color32::from_rgb(76, 210, 140),
                danger: Color32::from_rgb(240, 86, 102),
                warning: Color32::from_rgb(240, 182, 76),
                key_locked: Color32::from_rgb(22, 26, 33),
                key_body: Color32::from_rgb(30, 35, 44),
                key_top: Color32::from_rgb(36, 42, 52),
                chassis: Color32::from_rgb(20, 23, 30),
            },
            ThemeId::KeybrLight => Self {
                id,
                is_light: true,
                bg_void: Color32::from_rgb(236, 239, 244),
                panel_bg: Color32::from_rgba_unmultiplied(248, 250, 252, 246),
                panel_bg_elevated: Color32::from_rgba_unmultiplied(255, 255, 255, 252),
                panel_border: Color32::from_rgba_unmultiplied(24, 34, 52, 34),
                panel_border_bright: Color32::from_rgb(232, 92, 18),
                text_primary: Color32::from_rgb(18, 22, 30),
                text_secondary: Color32::from_rgb(76, 86, 104),
                text_muted: Color32::from_rgb(126, 136, 154),
                accent_primary: Color32::from_rgb(232, 92, 18),
                accent_secondary: Color32::from_rgb(0, 138, 168),
                accent_tertiary: Color32::from_rgb(196, 36, 86),
                success: Color32::from_rgb(14, 154, 96),
                danger: Color32::from_rgb(212, 42, 64),
                warning: Color32::from_rgb(198, 128, 12),
                key_locked: Color32::from_rgb(216, 221, 229),
                key_body: Color32::from_rgb(204, 210, 220),
                key_top: Color32::from_rgb(242, 245, 249),
                chassis: Color32::from_rgb(196, 203, 214),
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
        visuals.window_corner_radius = CornerRadius::same(4);
        visuals.override_text_color = Some(self.text_primary);
        visuals.selection.bg_fill = with_alpha(self.accent_primary, 48);
        visuals.selection.stroke = Stroke::new(1.0, self.accent_primary);

        // Uniform 4px machined hardware radius across all controls and cards
        visuals.widgets.noninteractive.bg_fill = self.panel_bg;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border_default());
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);

        visuals.widgets.inactive.bg_fill = with_alpha(self.panel_bg_elevated, 215);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border_default());
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text_secondary);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

        visuals.widgets.hovered.bg_fill = blend(self.panel_bg_elevated, self.accent_secondary, 0.10);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, with_alpha(self.accent_secondary, 150));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

        visuals.widgets.active.bg_fill = blend(self.panel_bg_elevated, self.accent_primary, 0.18);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, self.accent_primary);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.active.corner_radius = CornerRadius::same(4);

        let mut style = Style {
            visuals,
            ..Style::default()
        };
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.window_margin = Margin::same(12);

        let theme = if self.is_light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        };
        ctx.set_theme(theme);
        ctx.set_style_of(theme, style);
    }

    /// Tier 1 — Quiet Instrument Card surface.
    pub fn hud_frame(self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.panel_bg)
            .stroke(Stroke::new(1.0, self.border_default()))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(16, 12))
    }

    /// Tier 2 — Elevated Focal Hero Surface (Typing Viewport / Primary Focus).
    pub fn hud_frame_accent(self) -> egui::Frame {
        let hero_fill = if self.is_light {
            self.panel_bg_elevated
        } else {
            blend(self.panel_bg_elevated, self.text_primary, 0.025)
        };
        egui::Frame::new()
            .fill(hero_fill)
            .stroke(Stroke::new(1.0, self.border_default()))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(22, 16))
            .shadow(Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(if self.is_light { 22 } else { 96 }),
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
    max_width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            centered_column(ui, max_width, |ui| {
                add_contents(ui);
                ui.add_space(16.0);
            });
        });
}

/// Paint machined precision corner calibration ticks (`┌ ┐ └ ┘`) on any instrument viewport.
pub fn paint_instrument_brackets(painter: &egui::Painter, rect: egui::Rect, color: Color32, len: f32) {
    let s = Stroke::new(1.2, color);
    let l = rect.left();
    let r = rect.right();
    let t = rect.top();
    let b = rect.bottom();
    painter.line_segment([egui::pos2(l, t + len), egui::pos2(l, t)], s);
    painter.line_segment([egui::pos2(l, t), egui::pos2(l + len, t)], s);
    painter.line_segment([egui::pos2(r - len, t), egui::pos2(r, t)], s);
    painter.line_segment([egui::pos2(r, t), egui::pos2(r, t + len)], s);
    painter.line_segment([egui::pos2(l, b - len), egui::pos2(l, b)], s);
    painter.line_segment([egui::pos2(l, b), egui::pos2(l + len, b)], s);
    painter.line_segment([egui::pos2(r - len, b), egui::pos2(r, b)], s);
    painter.line_segment([egui::pos2(r, b), egui::pos2(r, b - len)], s);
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
    let src = if seed.trim().is_empty() { "KEYBR" } else { seed.trim() };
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
}
