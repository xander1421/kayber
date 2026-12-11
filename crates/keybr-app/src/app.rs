//! Main `eframe::App` state, zero-latency input dispatch, 60-120fps shader/3D orchestration,
//! local persistence, and navigation across all 8 keybr.com pages.

use std::sync::{Arc, Mutex};

use egui::{Align2, FontId, Key, Margin, Pos2, RichText, Stroke, Vec2};
use keybr_engine::build_default_english_model;
use keybr_engine::corpus::typing_quotes;
use keybr_engine::keyboard::{Finger, KeyboardLayout, LayoutId};
use keybr_engine::lesson::{LessonKeys, compute_lesson_keys, generate_lesson_text, generate_typing_test_text};
use keybr_engine::phonetic::PhoneticModel;
use keybr_engine::race::{CyberRace, GhostReplay, RacePhase};
use keybr_engine::result::{KeyStatsMap, TextKind, TypingResult};
use keybr_engine::rng::Rng;
use keybr_engine::settings::ThemeId;
use keybr_engine::storage::ProfileState;
use keybr_engine::text_input::{Feedback, InputConfig, TextInput};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use crate::audio::CyberAudio;
use crate::cyber_shader::{CyberShaderRenderer, ShaderUniforms, paint_cyber_backdrop};
use crate::keyboard_3d::CyberKeyboard3D;
use crate::pages;
use crate::theme::{CyberPalette, with_alpha};

const STORAGE_KEY: &str = "keybr_rs_profile_v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Practice,
    Profile,
    TypingTest,
    Layouts,
    Multiplayer,
    HighScores,
    Help,
    Account,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Practice,
        Self::Profile,
        Self::TypingTest,
        Self::Layouts,
        Self::Multiplayer,
        Self::HighScores,
        Self::Help,
        Self::Account,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Practice => "Practice",
            Self::Profile => "Profile",
            Self::TypingTest => "Test",
            Self::Layouts => "Layouts",
            Self::Multiplayer => "Race",
            Self::HighScores => "Scores",
            Self::Help => "Help",
            Self::Account => "Account & Ads",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestMode {
    Timed(u32),
    Words(usize),
}

impl TestMode {
    pub fn label(self) -> String {
        match self {
            Self::Timed(s) => format!("{s}s"),
            Self::Words(w) => format!("{w}w"),
        }
    }
}

pub struct KeybrApp {
    pub page: Page,
    pub profile: ProfileState,
    pub model: PhoneticModel,
    pub layout: KeyboardLayout,
    pub key_stats: KeyStatsMap,
    pub lesson_keys: LessonKeys,

    // Practice state
    pub practice_input: TextInput,
    pub practice_ribbon_cache: pages::practice::RibbonRenderCache,
    pub show_lesson_settings: bool,
    pub show_deck_armory: bool,
    pub unlock_toast: Option<(String, f32)>,
    pub inspected_key_cp: Option<u32>,
    pub last_lesson_speed_cpm: f64,
    pub last_lesson_score: f64,

    // Typing Test state
    pub test_mode: TestMode,
    pub test_punctuation: bool,
    pub test_numbers: bool,
    pub test_input: TextInput,
    pub test_ribbon_cache: pages::practice::RibbonRenderCache,
    pub test_finished: bool,
    pub test_final_wpm: f64,
    pub test_final_acc: f64,
    pub test_consistency: f64,
    pub test_wpm_samples: Vec<(f32, f32)>,
    test_last_sample_sec: f32,

    // Cyber-Race state
    pub race: CyberRace,
    pub race_input: TextInput,
    pub race_ribbon_cache: pages::practice::RibbonRenderCache,
    race_recorded: bool,

    // Profile / Layouts / High Scores / Help / Account UI state
    pub profile_selected_cp: Option<u32>,
    pub layout_preview_id: LayoutId,
    pub layout_compare_text: String,
    pub hs_filter_layout: Option<LayoutId>,
    pub hs_filter_mode: Option<TextKind>,
    pub help_highlight_finger: Option<Finger>,
    pub io_buffer: String,
    pub io_status: String,

    // 3D Cyberdeck + GPU Shader + Audio + Low-Latency Clock
    pub keyboard_3d: CyberKeyboard3D,
    shader: Arc<Mutex<Option<CyberShaderRenderer>>>,
    audio: CyberAudio,
    rng: Rng,
    start_instant: Instant,
    last_frame: Instant,
    pub clock: f32,
    pub wpm_energy: f32,
    pub keystroke_pulse: f32,
    pub error_glitch: f32,
    pub last_frame_ms: f32,
    pub cpu_frame_us: f32,
    last_applied_theme: Option<ThemeId>,
}

impl KeybrApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let profile: ProfileState = cc
            .storage
            .and_then(|s| s.get_string(STORAGE_KEY))
            .and_then(|raw| ProfileState::from_json(&raw).ok())
            .unwrap_or_default();

        let shader_renderer = cc.gl.as_ref().and_then(|gl| match CyberShaderRenderer::new(gl) {
            Ok(r) => Some(r),
            Err(err) => {
                #[cfg(target_arch = "wasm32")]
                web_sys::console::error_1(&format!("CyberShaderRenderer init failed: {err}").into());
                #[cfg(not(target_arch = "wasm32"))]
                eprintln!("CyberShaderRenderer init failed: {err}");
                None
            }
        });
        let shader = Arc::new(Mutex::new(shader_renderer));

        let now_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x2077_C7B3);
        let mut rng = Rng::from_seed(now_seed);

        let model = build_default_english_model();
        let layout = KeyboardLayout::build(profile.settings.lesson.layout);
        let layout_results = profile.results_for_layout(profile.settings.lesson.layout);
        let key_stats = KeyStatsMap::build(&model.letters, &layout_results);
        let lesson_keys = compute_lesson_keys(&model, &layout, &key_stats, &profile.settings.lesson);

        let mut book_cursor = profile.book_word_cursor;
        let mut custom_cursor = profile.custom_word_cursor;
        let practice_text = generate_lesson_text(
            &model,
            &lesson_keys,
            &profile.settings.lesson,
            &mut book_cursor,
            &mut custom_cursor,
            &mut rng,
        );
        let practice_input = TextInput::new(&practice_text, profile.settings.input);

        let test_text = generate_typing_test_text(80, false, false, &mut rng);
        let test_input = TextInput::new(&test_text, InputConfig::default());

        let quotes = typing_quotes();
        let race_text = (*rng.choose(quotes).unwrap_or(&quotes[0])).to_string();
        let race_input = TextInput::new(&race_text, InputConfig::default());
        let race = CyberRace::new(
            race_text,
            &profile.settings.player_name,
            profile.settings.bot_race_wpm,
            profile.best_ghost.clone(),
            &mut rng,
        );

        let last_lesson_speed_cpm = layout_results.last().map(|r| r.speed_cpm).unwrap_or(0.0);
        let last_lesson_score = layout_results.last().map(|r| r.score).unwrap_or(0.0);

        let keyboard_3d = CyberKeyboard3D::new(
            cc.gl.as_deref(),
            &layout,
            profile.settings.cyber_fx.deck_model,
        );
        let mut app = Self {
            page: Page::Practice,
            layout_preview_id: profile.settings.lesson.layout,
            profile,
            model,
            layout,
            key_stats,
            lesson_keys,
            practice_input,
            practice_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            show_lesson_settings: false,
            show_deck_armory: false,
            unlock_toast: None,
            inspected_key_cp: None,
            last_lesson_speed_cpm,
            last_lesson_score,
            test_mode: TestMode::Timed(30),
            test_punctuation: false,
            test_numbers: false,
            test_input,
            test_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            test_finished: false,
            test_final_wpm: 0.0,
            test_final_acc: 1.0,
            test_consistency: 100.0,
            test_wpm_samples: Vec::new(),
            test_last_sample_sec: 0.0,
            race,
            race_input,
            race_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            race_recorded: false,
            profile_selected_cp: None,
            layout_compare_text: String::new(),
            hs_filter_layout: None,
            hs_filter_mode: None,
            help_highlight_finger: None,
            io_buffer: String::new(),
            io_status: String::new(),
            keyboard_3d,
            shader,
            audio: CyberAudio::new(),
            rng,
            start_instant: Instant::now(),
            last_frame: Instant::now(),
            clock: 0.0,
            wpm_energy: 0.0,
            keystroke_pulse: 0.0,
            error_glitch: 0.0,
            last_frame_ms: 8.0,
            cpu_frame_us: 250.0,
            last_applied_theme: None,
        };
        app.profile.book_word_cursor = book_cursor;
        app.profile.custom_word_cursor = custom_cursor;
        app.sync_web_ads_bridge();
        app
    }

    pub fn monotonic_ms(&self) -> f64 {
        self.start_instant.elapsed().as_secs_f64() * 1000.0
    }

    pub fn now_unix_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(1_700_000_000_000)
    }

    pub fn switch_layout(&mut self, id: LayoutId) {
        self.profile.settings.lesson.layout = id;
        self.layout = KeyboardLayout::build(id);
        self.layout_preview_id = id;
    }

    pub fn recompute_curriculum(&mut self) {
        let layout_results = self.profile.results_for_layout(self.profile.settings.lesson.layout);
        self.key_stats = KeyStatsMap::build(&self.model.letters, &layout_results);
        self.lesson_keys = compute_lesson_keys(
            &self.model,
            &self.layout,
            &self.key_stats,
            &self.profile.settings.lesson,
        );
    }

    pub fn regenerate_practice_lesson(&mut self) {
        let text = generate_lesson_text(
            &self.model,
            &self.lesson_keys,
            &self.profile.settings.lesson,
            &mut self.profile.book_word_cursor,
            &mut self.profile.custom_word_cursor,
            &mut self.rng,
        );
        self.practice_input = TextInput::new(&text, self.profile.settings.input);
    }

    pub fn reset_typing_test(&mut self) {
        let words = match self.test_mode {
            TestMode::Timed(s) => ((s as usize) * 3).max(70),
            TestMode::Words(w) => w,
        };
        let text = generate_typing_test_text(
            words,
            self.test_punctuation,
            self.test_numbers,
            &mut self.rng,
        );
        self.test_input = TextInput::new(&text, InputConfig::default());
        self.test_finished = false;
        self.test_wpm_samples.clear();
        self.test_last_sample_sec = 0.0;
    }

    pub fn start_new_race(&mut self) {
        let quotes = typing_quotes();
        let q1 = *self.rng.choose(quotes).unwrap_or(&quotes[0]);
        let q2 = *self.rng.choose(quotes).unwrap_or(&quotes[0]);
        let text = if q1 == q2 {
            q1.to_string()
        } else {
            format!("{q1} {q2}")
        };
        self.race_input = TextInput::new(&text, InputConfig::default());
        self.race = CyberRace::new(
            text,
            &self.profile.settings.player_name,
            self.profile.settings.bot_race_wpm,
            self.profile.best_ghost.clone(),
            &mut self.rng,
        );
        self.race_recorded = false;
    }

    /// Push Web Ad Slot settings into `web/ads.js` DOM controller on WebAssembly builds.
    pub fn sync_web_ads_bridge(&self) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            if let Ok(json) = serde_json::to_string(&self.profile.settings.ads) {
                if let Some(win) = web_sys::window() {
                    if let Ok(func_val) = js_sys::Reflect::get(&win, &"__keybrSetAdsConfig".into()) {
                        if let Ok(func) = func_val.dyn_into::<js_sys::Function>() {
                            let _ = func.call1(&win, &json.into());
                        }
                    }
                }
            }
        }
    }

    fn process_raw_typing_events(&mut self, ctx: &egui::Context, palette: CyberPalette) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if !matches!(self.page, Page::Practice | Page::TypingTest | Page::Multiplayer) {
            return;
        }

        if ctx.input(|i| i.events.is_empty()) {
            return;
        }
        let events: Vec<egui::Event> = ctx.input(|i| i.events.clone());
        let now_ms = self.monotonic_ms();

        for ev in events {
            match ev {
                egui::Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    ..
                } => match self.page {
                    Page::Practice => self.regenerate_practice_lesson(),
                    Page::TypingTest => self.reset_typing_test(),
                    Page::Multiplayer => self.start_new_race(),
                    _ => {}
                },
                egui::Event::Key {
                    key: Key::Backspace,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if let Some(bk_idx) = self.layout.keys.iter().position(|k| k.code == "Backspace") {
                        self.keyboard_3d.trigger_key(
                            &self.layout,
                            bk_idx,
                            false,
                            palette,
                            &self.profile.settings.cyber_fx,
                        );
                    }
                    let target_input = match self.page {
                        Page::Practice => Some(&mut self.practice_input),
                        Page::TypingTest if !self.test_finished => Some(&mut self.test_input),
                        Page::Multiplayer if self.race.phase == RacePhase::Racing => {
                            Some(&mut self.race_input)
                        }
                        _ => None,
                    };
                    if let Some(inp) = target_input {
                        if modifiers.ctrl || modifiers.alt {
                            inp.clear_word();
                        } else {
                            inp.clear_char();
                        }
                    }
                }
                egui::Event::Text(text) => {
                    for ch in text.chars() {
                        if ch.is_control() {
                            continue;
                        }
                        self.handle_typed_char(now_ms, ch, palette);
                    }
                }
                _ => {}
            }
        }
    }

    fn handle_typed_char(&mut self, now_ms: f64, ch: char, palette: CyberPalette) {
        let sound_on = self.profile.settings.cyber_fx.sound_enabled;
        let fx_cfg = self.profile.settings.cyber_fx.clone();

        let (feedback, streak, completed) = match self.page {
            Page::Practice => {
                let fb = self.practice_input.append_char(now_ms, ch);
                (fb, self.practice_input.current_streak, self.practice_input.completed())
            }
            Page::TypingTest => {
                if self.test_finished {
                    return;
                }
                let fb = self.test_input.append_char(now_ms, ch);
                (fb, self.test_input.current_streak, self.test_input.completed())
            }
            Page::Multiplayer => {
                if self.race.phase != RacePhase::Racing {
                    return;
                }
                let fb = self.race_input.append_char(now_ms, ch);
                (fb, self.race_input.current_streak, self.race_input.completed())
            }
            _ => return,
        };

        let is_err = feedback == Feedback::Failed;
        if let Some((k_idx, _)) = self.layout.find_char(ch) {
            self.keyboard_3d
                .trigger_key(&self.layout, k_idx, is_err, palette, &fx_cfg);
        }

        if is_err {
            self.error_glitch = (self.error_glitch + 0.85).min(1.0);
            self.audio.play_error(sound_on);
        } else {
            self.keystroke_pulse = 1.0;
            self.audio.play_hit(streak, sound_on);
        }

        if completed {
            match self.page {
                Page::Practice => self.finish_practice_lesson(),
                Page::TypingTest => self.finish_typing_test(),
                Page::Multiplayer => self.finish_race_if_needed(),
                _ => {}
            }
        }
    }

    fn finish_practice_lesson(&mut self) {
        let prev_unlocked = self.lesson_keys.unlocked_count();
        let kind = self.profile.settings.lesson.lesson_type.text_kind();
        if let Some(res) = TypingResult::from_steps(
            self.profile.settings.lesson.layout,
            kind,
            self.now_unix_ms(),
            self.practice_input.steps(),
            self.practice_input.confusions.clone(),
        ) {
            self.last_lesson_speed_cpm = res.speed_cpm;
            self.last_lesson_score = res.score;
            if res.is_valid() {
                self.profile.record_result(res);
                self.recompute_curriculum();
            }
        }
        if self.lesson_keys.unlocked_count() > prev_unlocked {
            self.audio
                .play_unlock(self.profile.settings.cyber_fx.sound_enabled);
        }
        self.check_hardware_unlocks();
        self.regenerate_practice_lesson();
    }

    pub fn check_hardware_unlocks(&mut self) {
        let unlocked_keys = self.lesson_keys.unlocked_count();
        let newly = self.profile.evaluate_deck_unlocks(unlocked_keys);
        if let Some(first) = newly.first() {
            self.unlock_toast = Some((
                format!(
                    "NEW 3D HARDWARE UNLOCKED: {} ({})",
                    first.label().to_uppercase(),
                    first.subtitle()
                ),
                7.0,
            ));
            self.audio
                .play_unlock(self.profile.settings.cyber_fx.sound_enabled);
        }
    }

    fn finish_typing_test(&mut self) {
        if self.test_finished {
            return;
        }
        self.test_finished = true;
        let now_ms = self.monotonic_ms();
        let wpm = self.test_input.live_wpm(now_ms);
        let acc = self.test_input.live_accuracy();
        self.test_final_wpm = wpm;
        self.test_final_acc = acc;

        // Consistency from WPM sample standard deviation
        if self.test_wpm_samples.len() >= 2 {
            let mean: f32 =
                self.test_wpm_samples.iter().map(|&(_, w)| w).sum::<f32>() / (self.test_wpm_samples.len() as f32);
            let var: f32 = self
                .test_wpm_samples
                .iter()
                .map(|&(_, w)| (w - mean).powi(2))
                .sum::<f32>()
                / (self.test_wpm_samples.len() as f32);
            let cv = if mean > 1.0 { var.sqrt() / mean } else { 0.0 };
            self.test_consistency = ((1.0 - cv).clamp(0.0, 1.0) * 100.0) as f64;
        } else {
            self.test_consistency = 100.0;
        }

        if let Some(res) = TypingResult::from_steps(
            self.profile.settings.lesson.layout,
            TextKind::TypingTest,
            self.now_unix_ms(),
            self.test_input.steps(),
            self.test_input.confusions.clone(),
        ) {
            if res.is_valid() {
                self.profile.record_result(res);
                self.check_hardware_unlocks();
            }
        }
        self.audio
            .play_unlock(self.profile.settings.cyber_fx.sound_enabled);
    }

    fn finish_race_if_needed(&mut self) {
        if self.race_recorded {
            return;
        }
        self.race_recorded = true;
        let now_ms = self.monotonic_ms();
        let wpm = self.race_input.live_wpm(now_ms);
        let acc = self.race_input.live_accuracy();

        // Update personal best Ghost Replay
        let is_pb = self
            .profile
            .best_ghost
            .as_ref()
            .map(|g| wpm > g.wpm)
            .unwrap_or(true);
        if is_pb && wpm > 5.0 {
            self.profile.best_ghost = Some(GhostReplay {
                label: self.profile.settings.player_name.clone(),
                wpm,
                accuracy: acc,
                frames: self.race.recorded_frames.clone(),
            });
        }

        if let Some(res) = TypingResult::from_steps(
            self.profile.settings.lesson.layout,
            TextKind::CyberRace,
            self.now_unix_ms(),
            self.race_input.steps(),
            self.race_input.confusions.clone(),
        ) {
            if res.is_valid() {
                self.profile.record_result(res);
                self.check_hardware_unlocks();
            }
        }
        self.audio
            .play_unlock(self.profile.settings.cyber_fx.sound_enabled);
    }

    fn tick_realtime(&mut self, dt: f32) {
        self.clock += dt;
        if let Some((_, ref mut ttl)) = self.unlock_toast {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.unlock_toast = None;
            }
        }
        self.keystroke_pulse = (self.keystroke_pulse - dt * 3.8).max(0.0);
        self.error_glitch = (self.error_glitch - dt * 4.2).max(0.0);

        let now_ms = self.monotonic_ms();
        let active_wpm = match self.page {
            Page::Practice => self.practice_input.live_wpm(now_ms),
            Page::TypingTest if !self.test_finished => self.test_input.live_wpm(now_ms),
            Page::Multiplayer => self.race_input.live_wpm(now_ms),
            _ => 0.0,
        };
        let target_energy = ((active_wpm as f32) / 110.0).clamp(0.0, 1.0);
        let smooth = 1.0 - (-4.0 * dt).exp();
        self.wpm_energy += (target_energy - self.wpm_energy) * smooth;

        self.keyboard_3d
            .step(dt, &self.layout, &self.profile.settings.cyber_fx);

        // Timed Typing Test countdown & live WPM sampler
        if self.page == Page::TypingTest && !self.test_finished && self.test_input.pos() > 0 {
            let elapsed_sec = (self.test_input.elapsed_ms(now_ms) / 1000.0) as f32;
            if elapsed_sec - self.test_last_sample_sec >= 0.5 {
                self.test_wpm_samples
                    .push((elapsed_sec, self.test_input.live_wpm(now_ms) as f32));
                self.test_last_sample_sec = elapsed_sec;
            }
            if let TestMode::Timed(limit) = self.test_mode {
                if elapsed_sec >= (limit as f32) {
                    self.finish_typing_test();
                }
            }
        }

        // Cyber-Race real-time vehicle simulation
        if self.page == Page::Multiplayer {
            let prog = self.race_input.progress_ratio();
            let wpm = self.race_input.live_wpm(now_ms);
            self.race.tick(dt, prog, wpm);
            if self.race.phase == RacePhase::Finished {
                self.finish_race_if_needed();
            }
        }
    }
}

impl eframe::App for KeybrApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let frame_start = Instant::now();
        let dt = frame_start
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0002, 0.05);
        self.last_frame = frame_start;
        self.last_frame_ms = self.last_frame_ms * 0.90 + (dt * 1000.0) * 0.10;

        let palette = CyberPalette::for_theme(self.profile.settings.theme);
        if self.last_applied_theme != Some(self.profile.settings.theme) {
            palette.apply_to_ctx(ui.ctx());
            self.last_applied_theme = Some(self.profile.settings.theme);
        }

        // 1. Capture raw keystrokes FIRST for minimum keystroke-to-pixel latency!
        self.process_raw_typing_events(ui.ctx(), palette);

        // 2. Step 3D physics, particles, shockwaves, race cars, and timers
        self.tick_realtime(dt);

        // 3. Paint Full-Viewport Real GPU GLSL Cyberpunk Backdrop behind all panels
        let full_rect = ui.max_rect();
        let bg_painter = ui.painter_at(full_rect);
        if self.profile.settings.cyber_fx.gpu_shader_bg {
            paint_cyber_backdrop(
                &bg_painter,
                full_rect,
                &self.shader,
                ShaderUniforms {
                    time: self.clock,
                    wpm_energy: self.wpm_energy,
                    keystroke_pulse: self.keystroke_pulse,
                    error_glitch: self.error_glitch,
                    intensity: self.profile.settings.cyber_fx.fx_intensity,
                    theme_mode: palette.shader_mode_index(),
                },
            );
        } else {
            bg_painter.rect_filled(full_rect, 0.0, palette.bg_void);
        }

        // 4. Desktop-only optional local preview of keybr.com's configurable ad slots
        // (On WASM, real HTML DOM slots wrap the canvas in web/index.html + web/ads.js!)
        #[cfg(not(target_arch = "wasm32"))]
        let show_desktop_top_ad = self.profile.settings.ads.enabled
            && self.profile.settings.ads.top_banner_970x90
            && self.profile.settings.ads.show_desktop_preview;
        #[cfg(target_arch = "wasm32")]
        let show_desktop_top_ad = false;

        #[cfg(not(target_arch = "wasm32"))]
        let show_desktop_left_ad = self.profile.settings.ads.enabled
            && self.profile.settings.ads.left_sidebar_160x600
            && self.profile.settings.ads.show_desktop_preview;
        #[cfg(target_arch = "wasm32")]
        let show_desktop_left_ad = false;

        if show_desktop_top_ad {
            egui::Panel::top("desktop_ad_top_970x90")
                .exact_size(52.0)
                .frame(egui::Frame::new().fill(with_alpha(palette.bg_void, 210)).inner_margin(Margin::symmetric(12, 4)))
                .show(ui, |ui| {
                    paint_local_ad_slot(
                        ui,
                        &self.profile.settings.ads.top_slot_id,
                        "970×90 TOP AD SLOT (LOCAL PREVIEW · CONFIGURE IN ACCOUNT & ADS)",
                        palette,
                    );
                });
        }

        // 5. Precision Hardware Instrument Top Bar (hairline typographic tabs, zero bubbly buttons)
        egui::Panel::top("top_nav_bar")
            .exact_size(42.0)
            .frame(
                egui::Frame::new()
                    .fill(with_alpha(palette.panel_bg_elevated, 244))
                    .stroke(Stroke::new(1.0, palette.panel_border))
                    .inner_margin(Margin::symmetric(16, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    // Hardware status LED + precision wordmark
                    let (led_r, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(led_r.center(), 3.2, palette.accent_primary);
                    ui.label(
                        RichText::new("KEYBR // MK-IV")
                            .monospace()
                            .strong()
                            .size(13.5)
                            .color(palette.text_primary),
                    );
                    ui.add_space(10.0);

                    for p in Page::ALL {
                        let active = self.page == p;
                        let txt = RichText::new(p.label().to_uppercase())
                            .monospace()
                            .size(11.0)
                            .color(if active {
                                palette.text_primary
                            } else {
                                palette.text_muted
                            });
                        let resp = ui.add(egui::Label::new(txt).sense(egui::Sense::click()));
                        if resp.hovered() && !active {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(resp.rect.left(), resp.rect.bottom() + 4.0),
                                    Pos2::new(resp.rect.right(), resp.rect.bottom() + 4.0),
                                ],
                                Stroke::new(1.0, with_alpha(palette.text_secondary, 120)),
                            );
                        }
                        if active {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(resp.rect.left(), resp.rect.bottom() + 4.0),
                                    Pos2::new(resp.rect.right(), resp.rect.bottom() + 4.0),
                                ],
                                Stroke::new(2.0, palette.accent_primary),
                            );
                        }
                        if resp.clicked() {
                            self.page = p;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let fps = (1000.0 / self.last_frame_ms.max(0.1)).round();
                        ui.label(
                            RichText::new(format!(
                                "CPU {:.0}us · {fps:.0} FPS",
                                self.cpu_frame_us
                            ))
                            .monospace()
                            .size(10.0)
                            .color(palette.success),
                        );
                        if ui
                            .button(
                                RichText::new(self.profile.settings.theme.label().to_uppercase())
                                    .monospace()
                                    .size(10.0),
                            )
                            .clicked()
                        {
                            let all = ThemeId::ALL;
                            let idx = all
                                .iter()
                                .position(|&t| t == self.profile.settings.theme)
                                .unwrap_or(0);
                            self.profile.settings.theme = all[(idx + 1) % all.len()];
                        }
                    });
                });
            });

        if show_desktop_left_ad {
            egui::Panel::left("desktop_ad_left_160x600")
                .exact_size(164.0)
                .frame(egui::Frame::new().fill(with_alpha(palette.bg_void, 200)).inner_margin(Margin::same(6)))
                .show(ui, |ui| {
                    paint_local_ad_slot(
                        ui,
                        &self.profile.settings.ads.left_slot_id,
                        "160×600\nSIDEBAR\nAD SLOT\n\nLOCAL PREVIEW\n(TOGGLE IN\nACCOUNT)",
                        palette,
                    );
                });
        }

        // 6. Central Page Content Area (transparent so GPU 3D Cyberpunk shader shines through!)
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(Margin::same(14)))
            .show(ui, |ui| match self.page {
                Page::Practice => pages::practice::show(self, ui, palette),
                Page::Profile => pages::profile::show(self, ui, palette),
                Page::TypingTest => pages::typing_test::show(self, ui, palette),
                Page::Layouts => pages::layouts::show(self, ui, palette),
                Page::Multiplayer => pages::multiplayer::show(self, ui, palette),
                Page::HighScores => pages::high_scores::show(self, ui, palette),
                Page::Help => pages::help::show(self, ui, palette),
                Page::Account => pages::account::show(self, ui, palette),
            });

        // Measure true CPU ui+layout+physics frame time in microseconds!
        let cpu_us = frame_start.elapsed().as_secs_f32() * 1_000_000.0;
        self.cpu_frame_us = self.cpu_frame_us * 0.90 + cpu_us * 0.10;

        // Continuous low-latency animation loop for GPU shader & 3D cyberdeck springs
        ui.ctx().request_repaint();
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Ok(json) = self.profile.to_json_pretty() {
            storage.set_string(STORAGE_KEY, json);
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            self.keyboard_3d.destroy(gl);
            if let Ok(mut guard) = self.shader.lock() {
                if let Some(renderer) = guard.take() {
                    renderer.destroy(gl);
                }
            }
        }
    }
}

fn paint_local_ad_slot(ui: &mut egui::Ui, slot_id: &str, label: &str, palette: CyberPalette) {
    let rect = ui.available_rect_before_wrap();
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, with_alpha(palette.panel_bg, 195));
    p.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, with_alpha(palette.accent_primary, 90)),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.center() - Vec2::new(0.0, 6.0),
        Align2::CENTER_CENTER,
        label,
        FontId::monospace(10.0),
        palette.text_muted,
    );
    p.text(
        Pos2::new(rect.center().x, rect.bottom() - 10.0),
        Align2::CENTER_BOTTOM,
        slot_id,
        FontId::monospace(9.0),
        with_alpha(palette.accent_secondary, 140),
    );
}
