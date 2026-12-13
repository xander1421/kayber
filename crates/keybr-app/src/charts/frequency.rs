use super::*;
use keybr_engine::{keyboard::KeyboardLayout, result::CharSample};

fn counts<'a>(
    layout: &KeyboardLayout,
    samples: impl Iterator<Item = &'a CharSample>,
) -> Vec<[u64; 2]> {
    let mut totals = vec![[0, 0]; layout.keys.len()];
    for s in samples {
        if let Some((i, _)) = char::from_u32(s.code_point).and_then(|c| layout.find_char(c)) {
            totals[i][0] += u64::from(s.hit_count);
            totals[i][1] += u64::from(s.miss_count);
        }
    }
    totals
}

pub fn key_frequency(
    ui: &mut egui::Ui,
    layout: &KeyboardLayout,
    results: &[TypingResult],
    palette: CyberPalette,
) {
    let totals = counts(layout, results.iter().flat_map(|r| &r.histogram.samples));
    let peaks = [0, 1].map(|i| totals.iter().map(|n| n[i]).max().unwrap_or(0));
    let colors = [Color32::from_rgb(70, 146, 245), palette.danger];
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new("Key frequency")
                .font(crate::theme::ui_semibold(14.0))
                .color(palette.text_primary),
        );
        for (i, name) in ["Attempts", "Misses"].iter().enumerate() {
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4., colors[i]);
            ui.label(*name);
        }
    });
    if peaks[0] == 0 {
        ui.label("Finish a lesson to see which keys you use and miss most.");
        return;
    }
    ui.label(
        egui::RichText::new(
            "Each half scales to its own highest count. Misses are included in attempts.",
        )
        .size(12.)
        .color(palette.text_secondary),
    );
    ui.add_space(6.);
    let u = ui.available_width() / 15.;
    let (board, _) = ui.allocate_exact_size(Vec2::new(15. * u, 5. * u), Sense::hover());
    let mut rows = vec![];
    for (key, [hits, misses]) in layout.keys.iter().zip(totals) {
        let rect = Rect::from_min_size(
            board.min + Vec2::new(key.x, key.y) * u,
            Vec2::new(key.width, key.height) * u,
        )
        .shrink(u * 0.035);
        let label = key.label.to_uppercase();
        let response = ui.interact(
            rect,
            ui.scope_id().with(("frequency", key.index)),
            Sense::hover(),
        );
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            4.,
            if response.hovered() {
                palette.panel_border_bright
            } else {
                palette.panel_bg_elevated
            },
        );
        let center = rect.center();
        for (i, count) in [hits, misses].into_iter().enumerate() {
            if count == 0 {
                continue;
            }
            // Semicircle area represents frequency. Keep small samples visible.
            let radius = (u * 0.44 * (count as f32 / peaks[i] as f32).sqrt()).max(2.);
            let points = (0..=20)
                .map(|j| {
                    let angle = std::f32::consts::PI * (0.75 + i as f32 + j as f32 / 20.);
                    center + Vec2::angled(angle) * radius
                })
                .collect();
            painter.add(Shape::convex_polygon(
                points,
                with_alpha(colors[i], 155),
                Stroke::NONE,
            ));
        }
        let size = (u * 0.34).min(rect.width() * 1.35 / label.chars().count().max(1) as f32);
        if size >= 7. {
            painter.text(
                center,
                Align2::CENTER_CENTER,
                &label,
                FontId::monospace(size),
                if hits > 0 {
                    palette.text_primary
                } else {
                    palette.text_secondary
                },
            );
        }
        if hits > 0 {
            let accuracy = 100. * hits.saturating_sub(misses) as f64 / hits as f64;
            let details =
                format!("{label}   {hits} attempts · {misses} misses · {accuracy:.1}% accuracy");
            response.on_hover_text(&details);
            rows.push((misses, hits, details));
        }
    }
    ui.collapsing("Key counts and accuracy", |ui| {
        rows.sort_unstable_by(|a, b| b.cmp(a));
        for (_, _, details) in rows {
            ui.label(details);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use keybr_engine::keyboard::LayoutId;

    #[test]
    fn keyboard_counts_combine_shifted_symbols_and_keep_misses_separate() {
        let samples = [
            ('a', 4, 1),
            ('A', 2, 0),
            ('1', 3, 0),
            ('!', 1, 1),
            (' ', 5, 0),
            ('💡', 1, 0),
        ]
        .map(|(c, hit_count, miss_count)| CharSample {
            code_point: c as u32,
            hit_count,
            miss_count,
            time_to_type_ms: 0.,
        });
        for id in LayoutId::ALL {
            let layout = KeyboardLayout::build(id);
            let result = counts(&layout, samples.iter());
            assert_eq!(result[layout.find_char('a').unwrap().0], [6, 1]);
            assert_eq!(result[layout.find_char(' ').unwrap().0], [5, 0]);
            if id == LayoutId::QwertyUs {
                assert_eq!(result[layout.find_char('1').unwrap().0], [4, 1]);
                assert_eq!(result.iter().map(|v| v[0]).sum::<u64>(), 15);
            }
        }
    }
}
