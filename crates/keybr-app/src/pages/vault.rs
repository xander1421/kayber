//! Post-Quantum Mega Skin Vault, 4-Layer PBR 3D Skin Armory, Achievements, Chests,
//! and Cloud Account Sync (`alexpruteanu.cloud`).

use egui::{Color32, CornerRadius, Margin, RichText, Stroke};
use keybr_engine::settings::MEGA_SKINS;
#[cfg(not(target_arch = "wasm32"))]
use keybr_engine::settings::mega_skin_by_slug;

use crate::app::KeybrApp;
use crate::theme::{
    CyberPalette, SHELL_MAX_W, card_frame, centered_scroll_page, mono_font, mono_medium,
    ui_font, ui_semibold, with_alpha,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::theme::ui_medium;

#[cfg(not(target_arch = "wasm32"))]
use crate::cloud::CloudCmd;

fn rarity_color(rarity: &str, palette: CyberPalette) -> Color32 {
    match rarity {
        "Rare" => Color32::from_rgb(56, 189, 248),
        "Epic" => Color32::from_rgb(244, 63, 142),
        "Legendary" => Color32::from_rgb(251, 191, 36),
        "Mythic" => Color32::from_rgb(232, 121, 249),
        "Exclusive" => Color32::from_rgb(186, 230, 253),
        "One-of-One" => Color32::from_rgb(253, 224, 71),
        "Founder" => Color32::from_rgb(96, 165, 250),
        _ => palette.text_muted,
    }
}

fn pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(with_alpha(color, 26))
        .stroke(Stroke::new(1.0, with_alpha(color, 115)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).font(mono_medium(10.0)).color(color));
        });
}

pub fn show(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    centered_scroll_page(ui, app.page, SHELL_MAX_W, |ui| {
        #[cfg(not(target_arch = "wasm32"))]
        show_desktop_cloud_card(app, ui, palette);

        #[cfg(target_arch = "wasm32")]
        card_frame(ui, palette.hud_frame(), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Post-Quantum Mega Skin Vault")
                        .font(ui_semibold(15.0))
                        .color(palette.text_primary),
                );
                pill(ui, "FIPS 204 ML-DSA-65 + Ed25519", palette.accent_secondary);
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Open chests, track all 6 achievements, and mint post-quantum Mega Skin NFTs on the Vault page. Selecting a skin below previews its live 4-layer PBR shader on your 3D keyboard.",
                )
                .font(ui_font(12.2))
                .color(palette.text_secondary),
            );
            ui.add_space(6.0);
            ui.hyperlink_to("Open Full Web Vault ↗", "https://www.alexpruteanu.cloud/vault/");
        });

        ui.add_space(12.0);
        show_mega_skin_grid(app, ui, palette);

        #[cfg(not(target_arch = "wasm32"))]
        {
            ui.add_space(12.0);
            show_chests_and_achievements(app, ui, palette);
            if !app.cloud.vault.nfts.is_empty() {
                ui.add_space(12.0);
                show_minted_nfts(app, ui, palette);
            }
            ui.add_space(12.0);
            show_arcade_ecosystem_bar(ui, palette);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn show_desktop_cloud_card(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    card_frame(ui, palette.hud_frame_accent(), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Cloud Account & Post-Quantum Vault Sync")
                    .font(ui_semibold(15.0))
                    .color(palette.text_primary),
            );
            if app.cloud.signed_in {
                pill(ui, "SYNCED", palette.success);
            } else {
                pill(ui, "OFFLINE GUEST", palette.text_muted);
            }
            pill(ui, "ML-DSA-65 + Ed25519", palette.accent_secondary);
        });
        ui.add_space(6.0);

        if app.cloud.signed_in {
            if let Some(acc) = app.cloud.account.clone() {
                let short_uid: String = acc.uid.chars().take(8).collect();
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Account: {} · {short_uid}  |  Vault Balance: {} pts  |  Lifetime: {} pts  |  PQ NFTs: {}",
                            acc.provider,
                            app.cloud.vault.points,
                            app.cloud.vault.lifetime_points,
                            app.cloud.vault.nfts.len(),
                        ))
                        .font(mono_medium(12.0))
                        .color(palette.accent_primary),
                    );
                });
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let sync_btn = ui.add_enabled(
                    !app.cloud.busy,
                    egui::Button::new(
                        RichText::new("Sync Lessons & Vault Now")
                            .font(ui_semibold(12.0))
                            .color(if palette.is_light {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(14, 15, 19)
                            }),
                    )
                    .fill(palette.accent_primary)
                    .corner_radius(CornerRadius::same(6)),
                );
                if sync_btn.clicked() {
                    app.cloud.busy = true;
                    app.cloud.send(CloudCmd::SyncLessons(app.profile.results.clone()));
                    app.cloud.send(CloudCmd::RefreshVault);
                }
                if ui
                    .add_enabled(
                        !app.cloud.busy,
                        egui::Button::new(RichText::new("Sync Pro / Lifetime Perks").font(ui_medium(12.0))),
                    )
                    .on_hover_text(
                        "Check your Dodo Payments Pro or Lifetime license to claim Genesis Patron (1/1) or Eternal Founder.",
                    )
                    .clicked()
                {
                    app.cloud.busy = true;
                    app.cloud.send(CloudCmd::SyncPerks);
                }
                ui.hyperlink_to("Web Vault ↗", "https://www.alexpruteanu.cloud/vault/");
                ui.hyperlink_to("Kayber Pro ↗", "https://www.alexpruteanu.cloud/pro/");
                if ui
                    .button(RichText::new("Sign out").font(ui_medium(11.5)).color(palette.danger))
                    .clicked()
                {
                    app.cloud.send(CloudCmd::SignOut);
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Cloud leaderboard handle:")
                        .font(ui_font(11.8))
                        .color(palette.text_secondary),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.cloud.handle_input)
                        .desired_width(170.0)
                        .char_limit(32)
                        .hint_text("Display handle"),
                );
                if ui
                    .add_enabled(
                        !app.cloud.handle_input.trim().is_empty() && !app.cloud.busy,
                        egui::Button::new(RichText::new("Save handle").font(ui_medium(11.5))),
                    )
                    .clicked()
                {
                    let h = app.cloud.handle_input.trim().to_string();
                    app.profile.settings.player_name = h.clone();
                    app.cloud.send(CloudCmd::SetHandle(h));
                }
            });
        } else {
            ui.label(
                RichText::new(
                    "Link your alexpruteanu.cloud account to sync completed typing lessons, earn Vault points automatically on desktop, open Post-Quantum Mega Skin chests, and share your equipped 3D skin across Kayber, Tetris 100k, Racing, Snake, and Bowling.",
                )
                .font(ui_font(12.2))
                .color(palette.text_secondary),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let auth_btn = ui.add_enabled(
                    !app.cloud.busy,
                    egui::Button::new(
                        RichText::new("Sign in with Browser (GitHub / Google / Discord / Passkey)")
                            .font(ui_semibold(12.5))
                            .color(if palette.is_light {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(14, 15, 19)
                            }),
                    )
                    .fill(palette.accent_primary)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(0.0, 30.0)),
                );
                if auth_btn.clicked() {
                    app.cloud.busy = true;
                    app.cloud.send(CloudCmd::StartBrowserAuth);
                }
                ui.hyperlink_to("Open Web Vault ↗", "https://www.alexpruteanu.cloud/vault/");
            });
            ui.add_space(6.0);
            ui.collapsing(
                RichText::new("Or paste a Desktop Sync Token manually")
                    .font(ui_font(11.5))
                    .color(palette.text_muted),
                |ui| {
                    ui.label(
                        RichText::new(
                            "On alexpruteanu.cloud/kayber/#account -> click 'Link desktop app' to copy a 64-char token, then paste below:",
                        )
                        .font(ui_font(11.2))
                        .color(palette.text_secondary),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.cloud.token_input)
                                .password(true)
                                .desired_width(320.0)
                                .hint_text("64-character hex Desktop Sync Token"),
                        );
                        if ui
                            .add_enabled(
                                !app.cloud.token_input.trim().is_empty(),
                                egui::Button::new("Connect"),
                            )
                            .clicked()
                        {
                            let tok = std::mem::take(&mut app.cloud.token_input);
                            app.cloud.busy = true;
                            app.cloud.send(CloudCmd::SetToken(tok));
                        }
                    });
                },
            );
        }

        if !app.cloud.status.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(&app.cloud.status)
                    .font(mono_font(11.2))
                    .color(palette.accent_secondary),
            );
        }
        if !app.cloud.last_error.is_empty() {
            ui.add_space(3.0);
            ui.label(
                RichText::new(&app.cloud.last_error)
                    .font(mono_font(11.2))
                    .color(palette.danger),
            );
        }
    });
}

fn show_mega_skin_grid(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        let active_id = app.profile.settings.cyber_fx.mega_skin;
        let active_meta = keybr_engine::settings::mega_skin_by_id(active_id);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("3D PBR Mega Skin Armory (All 11 Redesigned Materials)")
                    .font(ui_semibold(14.5))
                    .color(palette.text_primary),
            );
            pill(
                ui,
                &format!("ACTIVE: {}", active_meta.name.to_uppercase()),
                Color32::from_rgb(
                    active_meta.accent_rgb[0],
                    active_meta.accent_rgb[1],
                    active_meta.accent_rgb[2],
                ),
            );
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "4-layer architectural PBR shaders (anodized aluminum, Damasteel billet, volcanic basalt, 24K bullion, optical crystal glass, Vantablack Event Horizon, imperial platinum, sapphire starlight). Applies live to your native OpenGL 3.3 3D keyboard & backdrop.",
            )
            .font(ui_font(11.8))
            .color(palette.text_secondary),
        );
        ui.add_space(10.0);

        let cols = if ui.available_width() >= 900.0 {
            3
        } else if ui.available_width() >= 560.0 {
            2
        } else {
            1
        };

        for chunk in MEGA_SKINS.chunks(cols) {
            ui.columns(cols, |columns| {
                for (i, skin) in chunk.iter().enumerate() {
                    let is_active = app.profile.settings.cyber_fx.mega_skin == skin.id;
                    #[cfg(not(target_arch = "wasm32"))]
                    let owned_in_cloud = skin.id == 0
                        || app
                            .cloud
                            .vault
                            .owned_skins
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(skin.slug));
                    #[cfg(target_arch = "wasm32")]
                    let owned_in_cloud = skin.id == 0;

                    let accent =
                        Color32::from_rgb(skin.accent_rgb[0], skin.accent_rgb[1], skin.accent_rgb[2]);
                    let secondary = Color32::from_rgb(
                        skin.secondary_rgb[0],
                        skin.secondary_rgb[1],
                        skin.secondary_rgb[2],
                    );
                    let r_col = rarity_color(skin.rarity, palette);

                    egui::Frame::new()
                        .fill(if is_active {
                            with_alpha(accent, 22)
                        } else {
                            with_alpha(palette.panel_bg, 220)
                        })
                        .stroke(Stroke::new(
                            if is_active { 1.6 } else { 1.0 },
                            if is_active {
                                accent
                            } else {
                                palette.border_subtle()
                            },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(&mut columns[i], |ui| {
                            ui.set_width(ui.available_width());
                            ui.set_min_height(126.0);

                            // Top dual-material swatch bar
                            let (bar_rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 5.0),
                                egui::Sense::hover(),
                            );
                            let mid = bar_rect.left() + bar_rect.width() * 0.62;
                            ui.painter().rect_filled(
                                egui::Rect::from_min_max(
                                    bar_rect.min,
                                    egui::pos2(mid, bar_rect.max.y),
                                ),
                                2.0,
                                accent,
                            );
                            ui.painter().rect_filled(
                                egui::Rect::from_min_max(
                                    egui::pos2(mid + 2.0, bar_rect.min.y),
                                    bar_rect.max,
                                ),
                                2.0,
                                secondary,
                            );
                            ui.add_space(6.0);

                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(skin.name)
                                        .font(ui_semibold(13.0))
                                        .color(palette.text_primary),
                                );
                                pill(ui, skin.rarity, r_col);
                                if skin.id > 0 && owned_in_cloud {
                                    pill(ui, "OWNED NFT", palette.success);
                                }
                            });
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(skin.tagline)
                                    .font(ui_font(11.3))
                                    .color(palette.text_secondary),
                            );
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let supply_txt = if skin.max_supply > 0 {
                                    format!("Cap: {}", skin.max_supply)
                                } else if skin.source == "achievements" {
                                    "3 Achievements".into()
                                } else if skin.source == "lifetime_license" {
                                    "Lifetime Perk".into()
                                } else if skin.id == 0 {
                                    "Built-in".into()
                                } else {
                                    "Open Edition".into()
                                };
                                ui.label(
                                    RichText::new(supply_txt)
                                        .font(mono_font(10.5))
                                        .color(palette.text_muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let label = if is_active {
                                            "Equipped"
                                        } else if owned_in_cloud {
                                            "Equip"
                                        } else {
                                            "Equip (Desktop)"
                                        };
                                        let btn = egui::Button::new(
                                            RichText::new(label)
                                                .font(ui_semibold(11.5))
                                                .color(if is_active {
                                                    Color32::from_rgb(14, 15, 19)
                                                } else {
                                                    palette.text_primary
                                                }),
                                        )
                                        .fill(if is_active {
                                            accent
                                        } else {
                                            with_alpha(accent, 34)
                                        })
                                        .stroke(Stroke::new(1.0, with_alpha(accent, 140)))
                                        .corner_radius(CornerRadius::same(6));
                                        if ui.add(btn).clicked() {
                                            app.set_mega_skin(skin.id, true);
                                        }
                                    },
                                );
                            });
                        });
                }
            });
            ui.add_space(8.0);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn show_chests_and_achievements(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    ui.columns(2, |cols| {
        // Left: Post-Quantum Chests
        card_frame(&mut cols[0], palette.hud_frame(), |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(260.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Post-Quantum Mega Skin Chests")
                        .font(ui_semibold(14.0))
                        .color(palette.text_primary),
                );
                pill(
                    ui,
                    &format!("{} PTS", app.cloud.vault.points),
                    palette.accent_primary,
                );
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Every completed Kayber desktop lesson (≥15 chars, ≥5 WPM) automatically awards Vault points when signed in. Opening a chest mints a canonical ERC-721 metadata certificate signed with NIST FIPS 204 ML-DSA-65 + Ed25519.",
                )
                .font(ui_font(11.8))
                .color(palette.text_secondary),
            );
            ui.add_space(10.0);

            for (tier, name, cost, desc, col) in [
                (
                    "bronze",
                    "Bronze Chest",
                    150u64,
                    "Rare · Epic · Legendary drop table",
                    Color32::from_rgb(205, 133, 63),
                ),
                (
                    "quantum",
                    "Quantum Chest",
                    500u64,
                    "Boosted Epic / Legendary + Mythic chance",
                    Color32::from_rgb(56, 189, 248),
                ),
                (
                    "singularity",
                    "Singularity Chest",
                    1500u64,
                    "High Legendary & capped Mythic (/100) odds",
                    Color32::from_rgb(232, 121, 249),
                ),
            ] {
                let can_open =
                    app.cloud.signed_in && !app.cloud.busy && app.cloud.vault.points >= cost;
                egui::Frame::new()
                    .fill(with_alpha(col, 16))
                    .stroke(Stroke::new(1.0, with_alpha(col, 85)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("{name} · {cost} pts"))
                                        .font(ui_semibold(12.5))
                                        .color(col),
                                );
                                ui.label(
                                    RichText::new(desc)
                                        .font(ui_font(11.2))
                                        .color(palette.text_secondary),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            can_open,
                                            egui::Button::new(
                                                RichText::new("Open").font(ui_semibold(11.5)),
                                            ),
                                        )
                                        .clicked()
                                    {
                                        app.cloud.busy = true;
                                        app.cloud.send(CloudCmd::OpenChest(tier.into()));
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }

            if !app.cloud.last_chest_notice.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(&app.cloud.last_chest_notice)
                        .font(mono_medium(11.5))
                        .color(palette.success),
                );
            }
        });

        // Right: 6 Achievements & Crystal Glass 3/6 Unlock
        card_frame(&mut cols[1], palette.hud_frame(), |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(260.0);
            let unlocked_n = app.cloud.vault.unlocked_achievement_count;
            let threshold = app.cloud.vault.glass_threshold.max(3);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Achievements & Crystal Glass Unlock")
                        .font(ui_semibold(14.0))
                        .color(palette.text_primary),
                );
                pill(
                    ui,
                    &format!("{unlocked_n}/{threshold} FOR GLASS"),
                    if unlocked_n >= threshold {
                        palette.success
                    } else {
                        Color32::from_rgb(186, 230, 253)
                    },
                );
            });
            ui.add_space(6.0);

            if app.cloud.vault.achievements.is_empty() {
                for (name, desc, pts) in [
                    ("First Blood", "Complete your first run across any of the 5 games.", 50),
                    ("10K High Roller", "Score 10,000+ in Tetris 3D, Racing 3D, or Snake 3D.", 100),
                    ("Alley Striker", "Score 150+ or bowl 3+ strikes in Bowling 3D.", 100),
                    ("Velocity Typist", "Finish a Kayber lesson at 60+ WPM with 92%+ accuracy.", 100),
                    ("Triple Threat", "Finish runs across 3 different games on the site.", 120),
                    ("Vault Breaker", "Open 3 Mega Skin chests in the Vault.", 150),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("○ {name} (+{pts} pts)"))
                                .font(ui_medium(12.0))
                                .color(palette.text_primary),
                        );
                        ui.label(
                            RichText::new(desc)
                                .font(ui_font(11.2))
                                .color(palette.text_muted),
                        );
                    });
                    ui.add_space(3.0);
                }
            } else {
                for ach in &app.cloud.vault.achievements {
                    let marker = if ach.unlocked { "●" } else { "○" };
                    let col = if ach.unlocked {
                        palette.success
                    } else {
                        palette.text_primary
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{marker} {} (+{} pts)",
                                ach.name, ach.reward_points
                            ))
                            .font(ui_medium(12.0))
                            .color(col),
                        );
                        ui.label(
                            RichText::new(&ach.description)
                                .font(ui_font(11.2))
                                .color(palette.text_muted),
                        );
                    });
                    ui.add_space(3.0);
                }
            }
        });
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn show_minted_nfts(app: &mut KeybrApp, ui: &mut egui::Ui, palette: CyberPalette) {
    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(format!(
                "Your Minted Post-Quantum NFT Certificates ({})",
                app.cloud.vault.nfts.len()
            ))
            .font(ui_semibold(14.0))
            .color(palette.text_primary),
        );
        ui.add_space(8.0);
        for nft in &app.cloud.vault.nfts.clone() {
            let meta = mega_skin_by_slug(&nft.skin_slug);
            let r_col = rarity_color(&nft.rarity, palette);
            let cap = if nft.max_supply > 0 {
                format!("#{} / {}", nft.edition, nft.max_supply)
            } else {
                format!("#{}", nft.edition)
            };
            egui::Frame::new()
                .fill(with_alpha(palette.panel_bg, 210))
                .stroke(Stroke::new(1.0, palette.border_subtle()))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(meta.name)
                                .font(ui_semibold(12.5))
                                .color(palette.text_primary),
                        );
                        pill(ui, &nft.rarity, r_col);
                        pill(ui, &cap, palette.accent_secondary);
                        if !nft.pq_sig_b64.is_empty() {
                            pill(ui, "ML-DSA-65 VERIFIED", palette.success);
                        }
                        ui.label(
                            RichText::new(&nft.token_id)
                                .font(mono_font(11.0))
                                .color(palette.text_muted),
                        );
                        if ui.small_button("Copy ID").clicked() {
                            ui.ctx().copy_text(nft.token_id.clone());
                        }
                        ui.hyperlink_to(
                            "Swiss Assay SVG ↗",
                            format!(
                                "https://www.alexpruteanu.cloud/kayber/api/nft/{}/image.svg",
                                nft.token_id
                            ),
                        );
                        if ui.small_button("Equip").clicked() {
                            app.set_mega_skin(meta.id, true);
                        }
                    });
                });
            ui.add_space(4.0);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn show_arcade_ecosystem_bar(ui: &mut egui::Ui, palette: CyberPalette) {
    card_frame(ui, palette.hud_frame(), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("alexpruteanu.cloud 3D Arcade & Benchmarks:")
                    .font(ui_semibold(12.5))
                    .color(palette.text_primary),
            );
            ui.hyperlink_to("Classic 9999 ↗", "https://www.alexpruteanu.cloud/classic/");
            ui.hyperlink_to("Tetris 100k ↗", "https://www.alexpruteanu.cloud/tetris/");
            ui.hyperlink_to("Racing 3D ↗", "https://www.alexpruteanu.cloud/racing/");
            ui.hyperlink_to("Snake 3D ↗", "https://www.alexpruteanu.cloud/snake/");
            ui.hyperlink_to("Bowling 3D ↗", "https://www.alexpruteanu.cloud/bowling/");
            ui.hyperlink_to("AI Agent Bench ↗", "https://www.alexpruteanu.cloud/benchmarks/");
            ui.hyperlink_to("Kayber Pro ↗", "https://www.alexpruteanu.cloud/pro/");
        });
    });
}
