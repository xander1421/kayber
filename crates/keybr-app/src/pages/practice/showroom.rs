use super::*;
use crate::cyber_mesh_3d::{DeckGeometry, KeyRole};
use keybr_engine::keyboard::KeyboardLayout;
use std::sync::Arc;

fn browse(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    app.detector
        .controls(ui, &mut app.profile.settings.cyber_fx);
    ui.add_space(8.0);
    let cols_per_row = (ui.available_width() as usize / 180).clamp(1, 3);
    let mut decks = DeckModelId::ALL;
    if cfg!(target_os = "macos") {
        if let Some(index) = decks.iter().position(|&d| d == DeckModelId::MacBookPro) {
            decks.swap(0, index);
        }
    }
    for row_chunk in decks.chunks(cols_per_row) {
        ui.columns(cols_per_row, |cols| {
            for (i, &deck) in row_chunk.iter().enumerate() {
                let is_equipped = app.profile.settings.cyber_fx.active_deck() == deck;
                let border = if is_equipped {
                    palette.accent_primary
                } else {
                    palette.border_default()
                };
                let card = egui::Frame::new()
                    .fill(if is_equipped {
                        with_alpha(palette.accent_primary, 24)
                    } else {
                        with_alpha(palette.panel_bg, 200)
                    })
                    .stroke(Stroke::new(if is_equipped { 1.3 } else { 1.0 }, border))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(&mut cols[i], |ui| {
                        ui.set_min_size(Vec2::new(ui.available_width(), 50.0));
                        ui.style_mut().interaction.selectable_labels = false;
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            preview(ui, &app.layout, deck).draw(ui, palette, 44.0, None);
                            ui.label(RichText::new(deck.label()).font(ui_semibold(12.5)).color(
                                if is_equipped {
                                    palette.accent_primary
                                } else {
                                    palette.text_primary
                                },
                            ));
                            ui.label(
                                RichText::new(deck.subtitle())
                                    .font(ui_font(11.0))
                                    .color(palette.text_muted),
                            );
                        });
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                card.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        card.enabled(),
                        is_equipped,
                        deck.label(),
                    )
                });
                if card.hovered() || card.has_focus() {
                    cols[i].painter().rect_stroke(
                        card.rect,
                        8.0,
                        Stroke::new(1.5, palette.accent_primary),
                        egui::StrokeKind::Inside,
                    );
                }
                if card.clicked() {
                    app.profile.settings.cyber_fx.select_deck(deck);
                }
            }
        });
        ui.add_space(6.0);
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum View {
    #[default]
    Browse,
    Compare,
    Customize,
}

pub(super) fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette, compact: bool) {
    let deck = app.profile.settings.cyber_fx.active_deck();
    let tab = egui::Id::unique("showroom_tab");
    let mut view = ui.data(|d| d.get_temp::<View>(tab)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(deck.label()).font(ui_semibold(15.0)));
        ui.label(RichText::new(deck.subtitle()).color(palette.text_secondary));
        if ghost_pill_button(ui, "Practice on this keyboard", true, palette, 1.0).clicked() {
            app.show_deck_armory = false;
        }
    });
    let height = (ui.ctx().content_rect().height() * 0.26).clamp(128.0, 222.0);
    let fx = &app.profile.settings.cyber_fx;
    app.keyboard_3d
        .show_preview(ui, height, &app.layout, palette, fx);
    if let Some(index) = app.keyboard_3d.last_clicked_key {
        app.keyboard_3d.trigger_neutral_key(&app.layout, index);
        if fx.sound_enabled {
            app.play_sound_preview();
        }
    }
    ui.weak("Drag to rotate · Double-click to reset · Click a key to try it");
    if matches!(
        deck,
        DeckModelId::KeychronK2
            | DeckModelId::KeychronK6
            | DeckModelId::KeychronK8
            | DeckModelId::KeychronK10
    ) {
        keychron_link(ui, palette);
    } else {
        ui.weak("Choosing a model changes the 3D view and switches off auto-detection.");
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for (id, title) in [
            (View::Browse, "Keyboards"),
            (View::Compare, "Compare"),
            (View::Customize, "Colors & sound"),
        ] {
            if segment_chip(ui, title, view == id, palette, 1.0).clicked() {
                view = id;
                ui.data_mut(|d| d.insert_temp(tab, view));
            }
        }
    });
    ui.separator();

    let mut contents = |ui: &mut egui::Ui| {
        match view {
            View::Browse => browse(app, ui, palette),
            View::Compare => {
                let fx = &mut app.profile.settings.cyber_fx;
                compare(ui, &app.layout, fx, palette);
            }
            View::Customize => {
                let fx = &mut app.profile.settings.cyber_fx;
                show_deck_color_studio(ui, fx, palette);
                ui.separator();
                ui.checkbox(&mut fx.sound_enabled, "Play key sounds while typing");
                if switch_sound(ui, fx, palette) {
                    app.play_sound_preview();
                }
                ui.weak("Samples are synthesized and may sound different from physical switches.");
            }
        }
        crate::theme::keyboard_scroll(ui);
    };

    if compact {
        contents(ui);
    } else {
        egui::ScrollArea::vertical()
            .id_salt(view as u8)
            .auto_shrink([false, false])
            .show(ui, contents);
    }
}

struct Preview {
    bounds: Rect,
    caps: Vec<([Pos2; 4], KeyRole)>,
    features: Vec<&'static str>,
}

impl Preview {
    fn new(deck: DeckModelId, layout: &KeyboardLayout) -> Self {
        let geometry = DeckGeometry::build(deck, layout);
        let layout = geometry.extended_layout.as_ref().unwrap_or(layout);
        let mut bounds = Rect::NOTHING;
        let caps = geometry
            .keys
            .iter()
            .flatten()
            .map(|key| {
                let points = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, z]| {
                    let [x, _, z] =
                        key.transform_point([x * key.width * 0.45, 0., z * key.depth * 0.45]);
                    let point = Pos2::new(x, z);
                    bounds.extend_with(point);
                    point
                });
                (points, key.role)
            })
            .collect();
        let features = [
            ("F1", "Function row"),
            ("ArrowLeft", "Arrow keys"),
            ("Numpad0", "Number pad"),
        ]
        .into_iter()
        .filter_map(|(code, name)| {
            geometry
                .keys
                .iter()
                .flatten()
                .any(|key| layout.keys[key.key_index].code == code)
                .then_some(name)
        })
        .collect();
        Self {
            bounds,
            caps,
            features,
        }
    }

    fn draw(&self, ui: &mut egui::Ui, palette: CyberPalette, height: f32, extent: Option<Vec2>) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let size = extent.unwrap_or(self.bounds.size());
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        for (points, role) in &self.caps {
            let color = match role {
                KeyRole::Alpha => palette.text_secondary,
                KeyRole::Modifier => palette.accent_secondary,
                KeyRole::Accent => palette.accent_primary,
            };
            let corners = points.map(|p| rect.center() + (p - self.bounds.center()) * scale);
            ui.painter().add(egui::Shape::convex_polygon(
                corners.to_vec(),
                color,
                Stroke::NONE,
            ));
        }
    }
}

fn preview(ui: &egui::Ui, layout: &KeyboardLayout, deck: DeckModelId) -> Arc<Preview> {
    let id = egui::Id::unique(("showroom_preview", deck, layout.id));
    ui.data_mut(|data| {
        data.get_temp_mut_or_insert_with(id, || Arc::new(Preview::new(deck, layout)))
            .clone()
    })
}

fn compare(
    ui: &mut egui::Ui,
    layout: &KeyboardLayout,
    fx: &mut CyberFxSettings,
    palette: CyberPalette,
) {
    let current = fx.active_deck();
    let id = egui::Id::unique("showroom_compare_keyboard");
    let mut other = ui
        .data(|d| d.get_temp::<DeckModelId>(id))
        .filter(|d| *d != current)
        .unwrap_or(if current == DeckModelId::KeychronK2 {
            DeckModelId::KeychronK8
        } else {
            DeckModelId::KeychronK2
        });
    ui.horizontal_wrapped(|ui| {
        ui.label("Compare with");
        egui::ComboBox::from_id_salt("compare_model")
            .selected_text(other.label())
            .show_ui(ui, |ui| {
                for d in DeckModelId::ALL {
                    if d != current {
                        ui.selectable_value(&mut other, d, d.label());
                    }
                }
            });
        if ui.button(format!("Use {}", other.label())).clicked() {
            fx.select_deck(other);
            other = current;
        }
    });
    let current = fx.active_deck();
    let left = preview(ui, layout, current);
    let right = preview(ui, layout, other);
    let extent = left.bounds.size().max(right.bounds.size());
    ui.columns(2, |cols| {
        for (col, (deck, model)) in cols.iter_mut().zip([(current, left), (other, right)]) {
            model.draw(
                col,
                palette,
                (col.available_width() * 0.36).clamp(48.0, 95.0),
                Some(extent),
            );
            col.label(RichText::new(deck.label()).font(ui_semibold(13.0)));
            col.label(deck.subtitle());
            if !model.features.is_empty() {
                col.weak(model.features.join(" · "));
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, other));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn showroom_matches_rendered_layouts() {
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        for deck in DeckModelId::ALL {
            let p = Preview::new(deck, &layout);
            assert!(p.bounds.is_finite() && p.bounds.is_positive());
            assert_eq!(
                p.features.contains(&"Number pad"),
                deck == DeckModelId::KeychronK10
            );
            if deck == DeckModelId::KeychronK2 {
                assert_eq!(p.caps.len(), 84);
                assert_eq!(p.features, ["Function row", "Arrow keys"]);
            }
        }
    }
}
