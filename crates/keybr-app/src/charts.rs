//! Custom GPU-vector holographic charts for Profile, Typing Test, and Layouts pages.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use keybr_engine::lesson::{LearningRate, LessonKeys};
use keybr_engine::math::EmaFilter;
use keybr_engine::result::{DailyBucket, TypingResult};

use crate::theme::{CyberPalette, with_alpha};

/// Multi-lesson progress chart: WPM points + EMA trendline + accuracy overlay.
pub fn paint_progress_chart(
    ui: &mut egui::Ui,
    results: &[TypingResult],
    target_wpm: f64,
    palette: CyberPalette,
    height: f32,
) {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(260.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    if results.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Complete lessons in Practice or Typing Test to plot speed & accuracy telemetry.",
            FontId::monospace(12.0),
            palette.text_secondary,
        );
        return;
    }

    let pad_l = 40.0;
    let pad_r = 38.0;
    let pad_t = 22.0;
    let pad_b = 20.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_l, rect.top() + pad_t),
        Pos2::new(rect.right() - pad_r, rect.bottom() - pad_b),
    );

    let max_wpm = results
        .iter()
        .map(|r| r.wpm())
        .fold(target_wpm.max(40.0), f64::max)
        * 1.15;
    let n = results.len();

    // Horizontal grid lines (subtle semantic border + dual left WPM / right Accuracy % axis)
    for i in 0..=4 {
        let frac = (i as f32) / 4.0;
        let y = plot.bottom() - frac * plot.height();
        let val = max_wpm * (frac as f64);
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(0.8, palette.border_subtle()),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{val:.0}"),
            FontId::monospace(10.0),
            palette.text_muted,
        );
        painter.text(
            Pos2::new(plot.right() + 6.0, y),
            Align2::LEFT_CENTER,
            format!("{}%", (frac * 100.0).round() as i32),
            FontId::monospace(10.0),
            with_alpha(palette.success, 145),
        );
    }

    // Target speed horizontal laser line
    let target_y = plot.bottom() - ((target_wpm / max_wpm).clamp(0.0, 1.0) as f32) * plot.height();
    painter.line_segment(
        [Pos2::new(plot.left(), target_y), Pos2::new(plot.right(), target_y)],
        Stroke::new(1.2, with_alpha(palette.accent_primary, 165)),
    );
    painter.text(
        Pos2::new(plot.right() - 4.0, target_y - 4.0),
        Align2::RIGHT_BOTTOM,
        format!("Practice pace {target_wpm:.0} wpm"),
        FontId::monospace(9.5),
        palette.accent_primary,
    );

    // Compute coordinates for raw WPM, EMA smoothed WPM, and accuracy
    let mut ema = EmaFilter::new(0.18);
    let mut raw_pts = Vec::with_capacity(n);
    let mut ema_pts = Vec::with_capacity(n);
    let mut acc_pts = Vec::with_capacity(n);

    for (i, r) in results.iter().enumerate() {
        let x = if n == 1 {
            plot.center().x
        } else {
            plot.left() + ((i as f32) / ((n - 1) as f32)) * plot.width()
        };
        let wpm = r.wpm();
        let smooth = ema.push(wpm);
        let y_raw = plot.bottom() - ((wpm / max_wpm).clamp(0.0, 1.0) as f32) * plot.height();
        let y_ema = plot.bottom() - ((smooth / max_wpm).clamp(0.0, 1.0) as f32) * plot.height();
        let y_acc = plot.bottom() - (r.accuracy.clamp(0.0, 1.0) as f32) * plot.height();
        raw_pts.push(Pos2::new(x, y_raw));
        ema_pts.push(Pos2::new(x, y_ema));
        acc_pts.push(Pos2::new(x, y_acc));
    }

    // Accuracy line (subtle mint)
    if acc_pts.len() >= 2 {
        painter.add(Shape::line(
            acc_pts,
            Stroke::new(1.2, with_alpha(palette.success, 110)),
        ));
    }
    // Raw WPM line + points
    if raw_pts.len() >= 2 {
        painter.add(Shape::line(
            raw_pts.clone(),
            Stroke::new(1.2, with_alpha(palette.accent_secondary, 115)),
        ));
    }
    for &p in &raw_pts {
        painter.circle_filled(p, 2.5, with_alpha(palette.accent_secondary, 190));
    }
    // Smoothed EMA neon WPM curve
    if ema_pts.len() >= 2 {
        painter.add(Shape::line(
            ema_pts.clone(),
            Stroke::new(4.5, with_alpha(palette.accent_secondary, 50)),
        ));
        painter.add(Shape::line(ema_pts, Stroke::new(2.2, palette.accent_secondary)));
    }

    // Color-coded legend top-left
    painter.text(
        Pos2::new(plot.left(), rect.top() + 3.0),
        Align2::LEFT_TOP,
        "● WPM (EMA)",
        FontId::monospace(10.5),
        palette.accent_secondary,
    );
    painter.text(
        Pos2::new(plot.left() + 92.0, rect.top() + 3.0),
        Align2::LEFT_TOP,
        "● ACCURACY %",
        FontId::monospace(10.5),
        palette.success,
    );
    painter.text(
        Pos2::new(plot.left() + 194.0, rect.top() + 3.0),
        Align2::LEFT_TOP,
        "— Practice pace",
        FontId::monospace(10.5),
        palette.accent_primary,
    );

    // Interactive hover readout on nearest lesson point
    if let Some(hp) = response.hover_pos() {
        if plot.contains(hp) && n > 0 {
            let frac = ((hp.x - plot.left()) / plot.width().max(1.0)).clamp(0.0, 1.0);
            let idx = ((frac * ((n - 1) as f32)).round() as usize).min(n - 1);
            let r = &results[idx];
            let px = raw_pts[idx].x;
            painter.line_segment(
                [Pos2::new(px, plot.top()), Pos2::new(px, plot.bottom())],
                Stroke::new(1.0, with_alpha(palette.text_muted, 110)),
            );
            painter.text(
                Pos2::new(plot.right(), rect.top() + 3.0),
                Align2::RIGHT_TOP,
                format!(
                    "#{} · {:.1} WPM · {:.1}% ACC",
                    idx + 1,
                    r.wpm(),
                    r.accuracy * 100.0
                ),
                FontId::monospace(10.5),
                palette.text_primary,
            );
        }
    }
}

/// Per-key speed & confidence bar chart across the alphabet.
pub fn paint_key_speed_bars(
    ui: &mut egui::Ui,
    lesson_keys: &LessonKeys,
    target_wpm: f64,
    selected_cp: Option<u32>,
    palette: CyberPalette,
    height: f32,
) -> Option<u32> {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(260.0), height),
        Sense::click(),
    );
    let painter = ui.painter_at(rect);

    let keys = &lesson_keys.keys;
    if keys.is_empty() {
        return None;
    }

    let pad_l = 36.0;
    let pad_r = 12.0;
    let pad_t = 18.0;
    let pad_b = 26.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_l, rect.top() + pad_t),
        Pos2::new(rect.right() - pad_r, rect.bottom() - pad_b),
    );

    let max_wpm = keys
        .iter()
        .filter_map(|k| k.current_wpm())
        .fold(target_wpm.max(40.0), f64::max)
        * 1.18;

    let target_y = plot.bottom() - ((target_wpm / max_wpm).clamp(0.0, 1.0) as f32) * plot.height();
    painter.line_segment(
        [Pos2::new(plot.left(), target_y), Pos2::new(plot.right(), target_y)],
        Stroke::new(1.1, with_alpha(palette.accent_primary, 150)),
    );

    let slot_w = plot.width() / (keys.len() as f32);
    let bar_w = (slot_w * 0.68).max(4.0);
    let click_pos = if response.clicked() {
        response.interact_pointer_pos()
    } else {
        None
    };
    let current = keys.iter().position(|k| Some(k.letter.code_point) == selected_cp)
        .or_else(|| keys.iter().position(|k| k.is_focused)).unwrap_or(0);
    let mut clicked_cp = None;
    if response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, egui::EventFilter {
            horizontal_arrows: true, ..Default::default()
        }));
        let next = ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowLeft) {
                current.saturating_sub(1)
            } else if i.key_pressed(egui::Key::ArrowRight) {
                (current + 1).min(keys.len() - 1)
            } else {
                current
            }
        });
        if next != current || response.gained_focus() {
            clicked_cp = Some(keys[next].letter.code_point);
        }
    }
    response.widget_info(|| {
        let key = &keys[current];
        let speed = key.current_wpm().map_or_else(|| "unmeasured".into(), |w| format!("{w:.1} wpm"));
        egui::WidgetInfo::labeled(egui::Role::Group, response.enabled(),
            format!("Key speeds. {}, {speed}. Use left and right to inspect letters.", key.letter.ch))
    });

    for (i, lk) in keys.iter().enumerate() {
        let cx = plot.left() + (i as f32 + 0.5) * slot_w;
        let wpm = lk.current_wpm().unwrap_or(0.0);
        let h = ((wpm / max_wpm).clamp(0.0, 1.0) as f32) * plot.height();
        let bar_rect = Rect::from_min_max(
            Pos2::new(cx - bar_w * 0.5, plot.bottom() - h.max(3.0)),
            Pos2::new(cx + bar_w * 0.5, plot.bottom()),
        );
        let col = palette.confidence_color(lk.confidence, lk.is_included);
        let is_selected = selected_cp == Some(lk.letter.code_point);

        painter.rect_filled(bar_rect, 2.0, with_alpha(col, if lk.is_included { 215 } else { 85 }));
        if is_selected || lk.is_focused {
            painter.rect_stroke(
                bar_rect.expand(1.5),
                2.0,
                Stroke::new(1.5, palette.accent_primary),
                egui::StrokeKind::Outside,
            );
        }

        let hit_zone = Rect::from_min_max(
            Pos2::new(cx - slot_w * 0.5, plot.top()),
            Pos2::new(cx + slot_w * 0.5, rect.bottom()),
        );
        if let Some(cp) = click_pos {
            if hit_zone.contains(cp) {
                clicked_cp = Some(lk.letter.code_point);
            }
        }

        painter.text(
            Pos2::new(cx, plot.bottom() + 12.0),
            Align2::CENTER_CENTER,
            lk.letter.ch.to_ascii_uppercase().to_string(),
            FontId::monospace(11.0),
            if is_selected || lk.is_focused {
                palette.accent_primary
            } else if lk.is_included {
                palette.text_primary
            } else {
                palette.text_muted
            },
        );
    }

    painter.text(
        Pos2::new(plot.left() + 4.0, rect.top() + 4.0),
        Align2::LEFT_TOP,
        format!("Mastery {target_wpm:.0} wpm · Select a letter for its history"),
        FontId::proportional(12.0),
        palette.text_secondary,
    );

    clicked_cp
}

/// Plot a single key's polynomial regression learning rate & forecast toward target speed.
pub fn paint_learning_rate_chart(
    ui: &mut egui::Ui,
    ch: char,
    lr: Option<&LearningRate>,
    target_wpm: f64,
    palette: CyberPalette,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(240.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    let Some(lr) = lr else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!(
                "Key '{}' needs at least 3 lesson samples to fit polynomial learning curve.",
                ch.to_ascii_uppercase()
            ),
            FontId::monospace(12.0),
            palette.text_secondary,
        );
        return;
    };

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 42.0, rect.top() + 26.0),
        Pos2::new(rect.right() - 16.0, rect.bottom() - 22.0),
    );

    let x_min = *lr.xs.first().unwrap_or(&1.0);
    let forecast_span = lr.remaining_lessons.unwrap_or(5).min(20) as f64;
    let x_max = (*lr.xs.last().unwrap_or(&x_min) + forecast_span).max(x_min + 1.0);
    let max_wpm = lr
        .ys_cpm
        .iter()
        .map(|c| c / 5.0)
        .fold(target_wpm * 1.15, f64::max)
        * 1.1;

    // Target line
    let ty = plot.bottom() - ((target_wpm / max_wpm).clamp(0.0, 1.0) as f32) * plot.height();
    painter.line_segment(
        [Pos2::new(plot.left(), ty), Pos2::new(plot.right(), ty)],
        Stroke::new(1.1, with_alpha(palette.accent_primary, 165)),
    );

    // Polynomial curve across observed + forecast range
    let samples = 48;
    let mut curve = Vec::with_capacity(samples + 1);
    for i in 0..=samples {
        let frac = (i as f64) / (samples as f64);
        let x = x_min + frac * (x_max - x_min);
        let y_wpm = (lr.model.eval(x) / 5.0).clamp(0.0, max_wpm);
        let px = plot.left() + (frac as f32) * plot.width();
        let py = plot.bottom() - ((y_wpm / max_wpm) as f32) * plot.height();
        curve.push(Pos2::new(px, py));
    }
    painter.add(Shape::line(curve, Stroke::new(2.0, palette.accent_tertiary)));

    // Observed points
    for (&x, &cpm) in lr.xs.iter().zip(lr.ys_cpm.iter()) {
        let fx = ((x - x_min) / (x_max - x_min)).clamp(0.0, 1.0) as f32;
        let fy = ((cpm / 5.0) / max_wpm).clamp(0.0, 1.0) as f32;
        painter.circle_filled(
            Pos2::new(plot.left() + fx * plot.width(), plot.bottom() - fy * plot.height()),
            3.2,
            palette.accent_secondary,
        );
    }

    let summary = match (lr.certainty_r2, lr.rate_cpm_per_lesson, lr.remaining_lessons) {
        (Some(r2), Some(rate), Some(rem)) => format!(
            "Key '{}'  ·  R²={r2:.2}  ·  {:+.2} wpm per lesson  ·  ~{} lessons to mastery speed",
            ch.to_ascii_uppercase(),
            rate / 5.0,
            rem
        ),
        (Some(r2), Some(rate), None) => format!(
            "Key '{}'  ·  R²={r2:.2}  ·  {:+.2} wpm per lesson",
            ch.to_ascii_uppercase(),
            rate / 5.0
        ),
        _ => format!(
            "Key '{}'  ·  More practice needed for an estimate",
            ch.to_ascii_uppercase()
        ),
    };
    painter.text(
        Pos2::new(plot.left(), rect.top() + 6.0),
        Align2::LEFT_TOP,
        summary,
        FontId::monospace(10.5),
        palette.accent_primary,
    );
}

/// Keystroke inter-key latency histogram (ms buckets from 40ms to 600ms+).
pub fn paint_latency_histogram(
    ui: &mut egui::Ui,
    results: &[TypingResult],
    palette: CyberPalette,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(240.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    const BUCKETS: usize = 16; // 40ms..520ms (30ms each)
    let mut counts = [0u32; BUCKETS];
    for r in results {
        for s in &r.histogram.samples {
            if s.time_to_type_ms > 0.0 {
                let b = (((s.time_to_type_ms - 40.0) / 30.0).floor() as isize)
                    .clamp(0, (BUCKETS - 1) as isize) as usize;
                counts[b] += s.hit_count;
            }
        }
    }
    let max_c = counts.iter().copied().max().unwrap_or(0);
    if max_c == 0 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No latency distribution recorded yet.",
            FontId::monospace(12.0),
            palette.text_secondary,
        );
        return;
    }

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.top() + 24.0),
        Pos2::new(rect.right() - 14.0, rect.bottom() - 22.0),
    );
    let bw = plot.width() / (BUCKETS as f32);
    for (i, &c) in counts.iter().enumerate() {
        let h = ((c as f32) / (max_c as f32)) * plot.height();
        let x0 = plot.left() + (i as f32) * bw + 2.0;
        let x1 = x0 + bw - 4.0;
        let bar = Rect::from_min_max(
            Pos2::new(x0, plot.bottom() - h.max(2.0)),
            Pos2::new(x1, plot.bottom()),
        );
        let col = if i < 4 {
            palette.success
        } else if i < 9 {
            palette.accent_secondary
        } else {
            palette.accent_tertiary
        };
        painter.rect_filled(bar, 2.0, with_alpha(col, 210));
        if i % 3 == 0 {
            painter.text(
                Pos2::new((x0 + x1) * 0.5, plot.bottom() + 10.0),
                Align2::CENTER_CENTER,
                format!("{}ms", 40 + i * 30),
                FontId::monospace(9.0),
                palette.text_muted,
            );
        }
    }
    painter.text(
        Pos2::new(plot.left(), rect.top() + 5.0),
        Align2::LEFT_TOP,
        "Keystroke time · lower is faster",
        FontId::monospace(10.0),
        palette.text_secondary,
    );
}

/// Lesson speed distribution histogram (`SpeedHistogram` parity from keybr-chart).
pub fn paint_speed_histogram(
    ui: &mut egui::Ui,
    results: &[TypingResult],
    palette: CyberPalette,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(240.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    if results.len() < 2 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Complete 2+ bursts to plot lesson WPM distribution.",
            FontId::monospace(11.5),
            palette.text_secondary,
        );
        return;
    }

    let mut wpms: Vec<f64> = results.iter().map(|r| r.wpm()).collect();
    wpms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let min_w = (wpms[0] / 5.0).floor() * 5.0;
    let max_w = (((*wpms.last().unwrap_or(&60.0)) / 5.0).ceil() * 5.0).max(min_w + 20.0);
    let median = wpms[wpms.len() / 2];

    const BINS: usize = 12;
    let mut counts = [0u32; BINS];
    let span = (max_w - min_w).max(1.0);
    for &w in &wpms {
        let idx = ((((w - min_w) / span) * (BINS as f64)).floor() as usize).min(BINS - 1);
        counts[idx] += 1;
    }
    let max_c = counts.iter().copied().max().unwrap_or(1).max(1);

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.top() + 24.0),
        Pos2::new(rect.right() - 14.0, rect.bottom() - 22.0),
    );
    let bw = plot.width() / (BINS as f32);
    for (i, &c) in counts.iter().enumerate() {
        let h = ((c as f32) / (max_c as f32)) * plot.height();
        let x0 = plot.left() + (i as f32) * bw + 2.0;
        let x1 = x0 + bw - 4.0;
        let bar = Rect::from_min_max(
            Pos2::new(x0, plot.bottom() - h.max(if c > 0 { 2.0 } else { 0.0 })),
            Pos2::new(x1, plot.bottom()),
        );
        painter.rect_filled(bar, 2.0, with_alpha(palette.accent_secondary, 205));
        if i % 3 == 0 || i == BINS - 1 {
            let bin_w = min_w + (span * (i as f64) / (BINS as f64));
            painter.text(
                Pos2::new((x0 + x1) * 0.5, plot.bottom() + 10.0),
                Align2::CENTER_CENTER,
                format!("{bin_w:.0}"),
                FontId::monospace(9.0),
                palette.text_muted,
            );
        }
    }

    let med_x = plot.left() + (((median - min_w) / span).clamp(0.0, 1.0) as f32) * plot.width();
    painter.line_segment(
        [Pos2::new(med_x, plot.top()), Pos2::new(med_x, plot.bottom())],
        Stroke::new(1.3, palette.accent_primary),
    );
    painter.text(
        Pos2::new(plot.left(), rect.top() + 5.0),
        Align2::LEFT_TOP,
        format!("Speed · median {median:.1} WPM"),
        FontId::monospace(10.0),
        palette.text_secondary,
    );
}

/// Lesson accuracy distribution histogram (`AccuracyHistogram` parity from keybr-chart).
pub fn paint_accuracy_histogram(
    ui: &mut egui::Ui,
    results: &[TypingResult],
    palette: CyberPalette,
    height: f32,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(240.0), height),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);

    if results.len() < 2 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Complete 2+ bursts to plot accuracy distribution.",
            FontId::monospace(11.5),
            palette.text_secondary,
        );
        return;
    }

    // 10 bins spanning 80%..100% (2% each); <80% grouped into bin 0
    const BINS: usize = 10;
    let mut counts = [0u32; BINS];
    for r in results {
        let pct = (r.accuracy * 100.0).clamp(0.0, 100.0);
        let idx = (((pct - 80.0) / 2.0).floor() as isize).clamp(0, (BINS - 1) as isize) as usize;
        counts[idx] += 1;
    }
    let max_c = counts.iter().copied().max().unwrap_or(1).max(1);
    let clean_pct = (results.iter().filter(|r| r.accuracy >= 0.94).count() as f64)
        / (results.len() as f64)
        * 100.0;

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.top() + 24.0),
        Pos2::new(rect.right() - 14.0, rect.bottom() - 22.0),
    );
    let bw = plot.width() / (BINS as f32);
    for (i, &c) in counts.iter().enumerate() {
        let h = ((c as f32) / (max_c as f32)) * plot.height();
        let x0 = plot.left() + (i as f32) * bw + 2.0;
        let x1 = x0 + bw - 4.0;
        let bar = Rect::from_min_max(
            Pos2::new(x0, plot.bottom() - h.max(if c > 0 { 2.0 } else { 0.0 })),
            Pos2::new(x1, plot.bottom()),
        );
        let col = if i >= 7 {
            palette.success // 94%..100% optimal learning zone
        } else if i >= 5 {
            palette.warning // 90%..94%
        } else {
            palette.danger // <90%
        };
        painter.rect_filled(bar, 2.0, with_alpha(col, 205));
        if i % 2 == 0 || i == BINS - 1 {
            let lbl = if i == 0 {
                "<=82%".to_string()
            } else {
                format!("{}%", 80 + i * 2)
            };
            painter.text(
                Pos2::new((x0 + x1) * 0.5, plot.bottom() + 10.0),
                Align2::CENTER_CENTER,
                lbl,
                FontId::monospace(9.0),
                palette.text_muted,
            );
        }
    }
    painter.text(
        Pos2::new(plot.left(), rect.top() + 5.0),
        Align2::LEFT_TOP,
        format!("Accuracy · {clean_pct:.0}% of lessons at 94% or higher"),
        FontId::monospace(10.0),
        palette.text_secondary,
    );
}

/// Goal-aware 14-week daily practice activity calendar filling its column cleanly with hover readout.
pub fn paint_daily_calendar(
    ui: &mut egui::Ui,
    buckets: &[DailyBucket],
    daily_goal_minutes: u32,
    now_unix_ms: i64,
    tz_offset_ms: i64,
    palette: CyberPalette,
    height: f32,
) {
    let weeks = 14usize;
    let avail_w = ui.available_width().max(240.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(avail_w, height), Sense::hover());
    let painter = ui.painter_at(rect);

    let gap = 3.0;
    let max_cell_w = ((avail_w - 8.0) / (weeks as f32) - gap).floor();
    let max_cell_h = (((height - 28.0) / 7.0) - gap).floor();
    let cell = max_cell_w.min(max_cell_h).clamp(11.0, 20.0);
    let grid_w = (weeks as f32) * (cell + gap) - gap;
    let grid_h = 7.0 * (cell + gap) - gap;
    let origin_x = rect.center().x - grid_w * 0.5;
    let origin_y = rect.top() + 22.0 + ((height - 24.0 - grid_h) * 0.5).max(0.0);

    let today = (now_unix_ms + tz_offset_ms).div_euclid(86_400_000);
    let start_day = today - ((weeks * 7 - 1) as i64);
    let goal_ms = (daily_goal_minutes.max(1) as u64) * 60_000;
    let hover = response.hover_pos();
    let mut hover_note: Option<String> = None;

    for w in 0..weeks {
        for d in 0..7 {
            let day = start_day + ((w * 7 + d) as i64);
            let bucket = buckets.iter().find(|b| b.day_index == day);
            let time_ms = bucket.map(|b| b.total_time_ms).unwrap_or(0);
            let ratio = (time_ms as f64) / (goal_ms as f64);
            let col = if time_ms == 0 {
                with_alpha(palette.key_locked, 185)
            } else if ratio < 0.5 {
                with_alpha(palette.accent_secondary, 110)
            } else if ratio < 1.0 {
                with_alpha(palette.accent_secondary, 195)
            } else {
                palette.success
            };
            let pos = Pos2::new(
                origin_x + (w as f32) * (cell + gap),
                origin_y + (d as f32) * (cell + gap),
            );
            let r = Rect::from_min_size(pos, Vec2::splat(cell));
            painter.rect_filled(r, 3.0, col);
            if day == today {
                painter.rect_stroke(
                    r,
                    3.0,
                    Stroke::new(1.2, palette.accent_primary),
                    egui::StrokeKind::Outside,
                );
            }
            if let Some(hp) = hover {
                if r.contains(hp) {
                    let days_ago = today - day;
                    let when = if days_ago == 0 {
                        "TODAY".to_string()
                    } else {
                        format!("-{days_ago}d")
                    };
                    if let Some(b) = bucket {
                        hover_note = Some(format!(
                            "{when}: {}m ({} lessons · {:.0} WPM)",
                            (b.total_time_ms / 60_000).max(1),
                            b.lessons,
                            b.avg_wpm
                        ));
                    } else {
                        hover_note = Some(format!("{when}: rest day"));
                    }
                }
            }
        }
    }

    painter.text(
        Pos2::new(origin_x, rect.top() + 2.0),
        Align2::LEFT_TOP,
        "Daily goal · last 98 days",
        FontId::monospace(10.5),
        palette.text_secondary,
    );
    if let Some(note) = hover_note {
        painter.text(
            Pos2::new(origin_x + grid_w, rect.top() + 2.0),
            Align2::RIGHT_TOP,
            note,
            FontId::monospace(10.5),
            palette.accent_primary,
        );
    }
}

/// Horizontal glowing gauge bar used for Layout Comparisons & Daily Goal.
pub fn paint_neon_bar(
    ui: &mut egui::Ui,
    label: &str,
    value_text: &str,
    fraction: f32,
    color: Color32,
    palette: CyberPalette,
) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(130.0, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(label)
                        .monospace()
                        .size(11.5)
                        .color(palette.text_secondary),
                );
            },
        );
        let bar_w = (ui.available_width() - 78.0).max(60.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 12.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, with_alpha(palette.key_locked, 200));
        let fill_rect = Rect::from_min_size(
            rect.min,
            Vec2::new(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
        );
        p.rect_filled(fill_rect, 4.0, color);
        p.rect_stroke(rect, 4.0, Stroke::new(0.8, palette.border_subtle()), egui::StrokeKind::Inside);

        ui.label(
            egui::RichText::new(value_text)
                .monospace()
                .size(11.5)
                .color(palette.text_primary),
        );
    });
}

mod frequency;
pub use frequency::key_frequency;
