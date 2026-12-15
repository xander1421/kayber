//! Main `eframe::App` state, zero-latency input dispatch, 60-120fps shader/3D orchestration,
//! local persistence, and navigation across all 8 keybr.com pages.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Key, Margin, Pos2, RichText, Stroke};
use keybr_engine::build_model_for_language;
use keybr_engine::corpus::{LanguageId, typing_quotes};
use keybr_engine::keyboard::{Finger, KeyboardLayout, LayoutId};
use keybr_engine::keymap::CustomKeymap;
use keybr_engine::lesson::{
    LessonKeys, LessonType, TypingTestSource, WordHistory, compute_lesson_keys, effective_target_wpm,
    generate_lesson_text_for_keymap, generate_typing_test_text_from_source,
};
use keybr_engine::phonetic::PhoneticModel;
use keybr_engine::race::{CyberRace, GhostReplay, RacePhase};
use keybr_engine::result::{BigramStatsMap, HabitSummary, KeyStatsMap, TextKind, TypingResult};
use keybr_engine::rng::Rng;
use keybr_engine::settings::{CustomThemeColors, DeckModelId, ThemeId};
use keybr_engine::storage::ProfileState;
use keybr_engine::text_input::{Feedback, InputConfig, KeystrokeReplay, TextInput};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use crate::audio::CyberAudio;
use crate::cyber_shader::{CyberShaderRenderer, ShaderUniforms, paint_cyber_backdrop};
use crate::keyboard_3d::CyberKeyboard3D;
use crate::pages;
use crate::theme::{
    CyberPalette, SHELL_MAX_W, centered_column, ghost_pill_button, mono_medium, paint_identicon,
    scale_alpha, ui_medium, ui_semibold, with_alpha,
};

const STORAGE_KEY: &str = "keybr_rs_profile_v1";

#[cfg(target_arch = "wasm32")]
fn profile_key() -> String {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = kayberProfileKey)]
        fn profile_key_js(base: &str) -> String;
    }
    profile_key_js(STORAGE_KEY)
}

#[cfg(not(target_arch = "wasm32"))]
fn profile_key() -> &'static str {
    STORAGE_KEY
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Practice,
    Profile,
    TypingTest,
    Layouts,
    Studio,
    Multiplayer,
    Vault,
    HighScores,
    Help,
    Account,
}

impl Page {
    pub const PRIMARY: [Self; 5] = [
        Self::Practice,
        Self::TypingTest,
        Self::Studio,
        Self::Profile,
        Self::Layouts,
    ];

    pub const SECONDARY: [Self; 5] = [
        Self::Multiplayer,
        Self::Vault,
        Self::HighScores,
        Self::Help,
        Self::Account,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Practice => "Practice",
            Self::Profile => "Analytics",
            Self::TypingTest => "Test",
            Self::Layouts => "Layouts",
            Self::Studio => "Studio",
            Self::Multiplayer => "Race",
            Self::Vault => "Vault",
            Self::HighScores => "Scores",
            Self::Help => "Help",
            Self::Account => "Settings",
        }
    }
}

// Fit complete tabs before reserving an overflow button, which can be wider than the last tab.
fn nav_fit<const N: usize>(
    available: f32,
    primary: f32,
    primary_gaps: f32,
    secondary: [f32; N],
    more: f32,
) -> (usize, f32) {
    let full = primary + secondary.iter().sum::<f32>();
    for gap in [18.0, 12.0] {
        if full + gap * (primary_gaps + secondary.len() as f32) <= available {
            return (secondary.len(), gap);
        }
    }
    let gap = 12.0;
    let mut used = primary + gap * (primary_gaps + 1.0) + more;
    let visible = secondary.into_iter().take_while(|width| {
        used += gap + width;
        used <= available
    }).count();
    (visible, gap)
}

/// Non-blocking post-lesson feedback summary surfaced immediately after completing a burst.
#[derive(Debug, Clone)]
pub struct LessonSummary {
    pub wpm: f64,
    pub delta_wpm: f64,
    pub accuracy: f64,
    pub streak: usize,
    pub focus_char: Option<char>,
    pub focus_wpm_before: Option<f64>,
    pub focus_wpm_after: Option<f64>,
    pub focus_conf_before: Option<f64>,
    pub focus_conf_after: Option<f64>,
    pub unlocked_key: Option<char>,
    pub slowest_bigram: Option<(char, char, f64)>,
    pub daily_goal_just_hit: bool,
}

#[derive(Debug, Clone)]
pub struct UnlockBanner {
    pub decks: Vec<DeckModelId>,
    pub message: String,
    pub ttl: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestMode {
    Timed(u32),
    Words(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct TestMetrics {
    pub elapsed_sec: f64,
    pub wpm: f64,
    pub raw_wpm: f64,
    pub accuracy: f64,
}

impl TestMetrics {
    pub fn at(input: &TextInput, now_ms: f64) -> Self {
        let elapsed_sec = input.elapsed_ms(now_ms) / 1000.0;
        Self {
            elapsed_sec,
            wpm: input.live_wpm(now_ms),
            raw_wpm: if elapsed_sec > 0.25 {
                input.total_keystrokes as f64 * 12.0 / elapsed_sec
            } else {
                0.0
            },
            accuracy: input.live_accuracy(),
        }
    }
}

impl TestMode {
    fn deadline_ms(self, input: &TextInput) -> Option<f64> {
        match self {
            Self::Timed(seconds) => Some(input.steps().first()?.timestamp_ms + seconds as f64 * 1000.0),
            Self::Words(_) => None,
        }
    }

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
    pub bigram_stats: BigramStatsMap,
    pub lesson_keys: LessonKeys,

    // Practice & Motor-Learning state
    pub practice_input: TextInput,
    pub practice_ribbon_cache: pages::practice::RibbonRenderCache,
    pub show_lesson_settings: bool,
    pub show_deck_armory: bool,
    pub config_tab: u8,
    pub pending_reset_confirm: bool,
    pub last_deleted_result: Option<(usize, TypingResult, f32)>,
    pub unlock_banner: Option<UnlockBanner>,
    pub inspected_key_cp: Option<u32>,
    pub last_lesson_speed_cpm: f64,
    pub last_lesson_score: f64,
    pub last_lesson_summary: Option<LessonSummary>,
    pub remediation_words: Vec<String>,
    pub active_drill_chars: Vec<char>,
    pub session_streak: usize,
    pub session_best_streak: usize,
    pub clean_words_count: usize,
    word_had_error: bool,
    /// Optional Bönstrup ~10s wakeful micro-rest consolidation timer (instant Space/Enter skip after 1.5s bleed guard).
    pub rest_remaining_sec: f32,
    pub rest_guard_sec: f32,
    /// Active-typing "Flight Focus" attenuation `[0.0 = idle/debrief, 1.0 = actively typing]`.
    pub last_input_clock: f32,
    pub focus_dim: f32,
    last_pointer_pos: Option<Pos2>,
    last_pointer_activity_clock: f32,
    pub tz_offset_ms: i64,

    // Typing Test & 3D Keystroke Replay state
    pub test_mode: TestMode,
    pub test_source: TypingTestSource,
    pub test_punctuation: bool,
    pub test_numbers: bool,
    pub test_input: TextInput,
    pub test_ribbon_cache: pages::practice::RibbonRenderCache,
    pub test_result: Option<TestMetrics>,
    pub test_consistency: f64,
    pub test_wpm_samples: Vec<(f32, f32)>,
    test_last_sample_sec: f32,
    pub test_replay: Option<KeystrokeReplay>,
    pub replay_active: bool,
    pub replay_playing: bool,
    pub replay_playhead_ms: f64,
    pub replay_speed: f32,
    pub replay_last_step_idx: usize,
    pub replay_ribbon_cache: pages::practice::RibbonRenderCache,

    // Cyber-Race state
    pub race: CyberRace,
    pub room: Option<crate::rooms::Room>,
    pub race_input: TextInput,
    pub race_ribbon_cache: pages::practice::RibbonRenderCache,
    pub(crate) race_recorded: bool,
    pub race_was_pb: bool,

    // Native Desktop Cloud Account Sync & Post-Quantum Mega Skin Vault
    #[cfg(not(target_arch = "wasm32"))]
    pub cloud: crate::cloud::CloudState,
    #[cfg(not(target_arch = "wasm32"))]
    cloud_max_seen_ts: i64,
    #[cfg(not(target_arch = "wasm32"))]
    cloud_initial_sync_done: bool,

    // Profile / Layouts / High Scores / Help / Account UI state
    pub profile_selected_cp: Option<u32>,
    pub layout_preview_id: LayoutId,
    pub layout_compare_text: String,
    pub keymap_layer_override: Option<usize>,
    pub keymap_paste_buffer: String,
    pub show_keymap_paste: bool,
    pub keymap_status: String,
    pub(crate) detector: crate::detection::Detector,
    pub studio: pages::studio::StudioState,
    pub hs_filter_layout: Option<LayoutId>,
    pub hs_filter_mode: Option<TextKind>,
    pub hs_sort_by_wpm: bool,
    pub help_highlight_finger: Option<Finger>,
    pub io_buffer: String,
    pub io_status: String,

    // 3D Cyberdeck + GPU Shader + Audio + Low-Latency Clock
    pub keyboard_3d: CyberKeyboard3D,
    shader: Arc<Mutex<Option<CyberShaderRenderer>>>,
    audio: CyberAudio,
    pub(crate) word_history: WordHistory,
    rng: Rng,
    start_instant: Instant,
    last_frame: Instant,
    pub clock: f32,
    pub wpm_energy: f32,
    pub keystroke_pulse: f32,
    pub error_glitch: f32,
    pub last_frame_ms: f32,
    pub cpu_frame_us: f32,
    pub display_cpu_us: f32,
    pub display_fps: f32,
    pub display_kb_gpu_us: f32,
    pub display_gl_draw_us: f32,
    pub display_key_to_kb_us: Option<f32>,
    pub display_key_to_present_ms: Option<f32>,
    key_event_this_frame: bool,
    #[cfg(target_arch = "wasm32")]
    keypad: Vec<(String, String)>,
    pending_key_present_start: Option<Instant>,
    ema_key_to_present_ms: f32,
    was_continuous_repaint: bool,
    cached_habit: HabitSummary,
    cached_habit_key: (usize, u32, i64, i64),
    perf_display_timer: f32,
    last_applied_theme: Option<ThemeId>,
    last_applied_custom_theme: CustomThemeColors,
}

impl KeybrApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::install_fonts(&cc.egui_ctx);
        #[allow(unused_mut)]
        let mut profile: ProfileState = cc
            .storage
            .and_then(|s| s.get_string(&profile_key()))
            .and_then(|raw| ProfileState::from_json(&raw).ok())
            .unwrap_or_default();

        let mut keymap_status = String::new();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if profile.keymap_path.is_empty() {
                if let Some(default_path) = default_totem_keymap_path() {
                    profile.keymap_path = default_path;
                }
            }
            if !profile.keymap_path.is_empty() {
                let expanded = expand_tilde(&profile.keymap_path);
                if let Ok(raw) = std::fs::read_to_string(&expanded) {
                    let hint = std::path::Path::new(&expanded)
                        .file_stem()
                        .and_then(|s| s.to_str());
                    match CustomKeymap::parse(&raw, hint) {
                        Ok(km) => {
                            keymap_status = format!(
                                "Loaded {} ({} layers · {} keys) from {}",
                                km.name,
                                km.layers.len(),
                                km.key_count(),
                                profile.keymap_path
                            );
                            profile.custom_keymap = Some(km);
                        }
                        Err(e) => {
                            keymap_status = format!("Keymap parse warning: {e}");
                        }
                    }
                }
            }
        }
        if keymap_status.is_empty() {
            if let Some(ref km) = profile.custom_keymap {
                keymap_status = format!(
                    "Loaded {} ({} layers · {} keys)",
                    km.name,
                    km.layers.len(),
                    km.key_count()
                );
            }
        }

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

        let layout = KeyboardLayout::build(profile.settings.lesson.layout);
        let model = build_model_for_language(profile.settings.lesson.language, Some(&layout));
        let guided_results = profile.guided_results_for_layout(profile.settings.lesson.layout);
        let all_layout_results = profile.results_for_layout(profile.settings.lesson.layout);
        let key_stats = KeyStatsMap::build(&model.letters, &guided_results);
        let bigram_stats = BigramStatsMap::build(&all_layout_results);
        let lesson_keys = compute_lesson_keys(&model, &layout, &key_stats, &profile.settings.lesson);

        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(1_700_000_000_000);
        let recent_cpm = guided_results
            .last()
            .map(|r| r.speed_cpm)
            .unwrap_or(profile.settings.lesson.target_wpm * 5.0);
        let mut book_cursor = profile.book_word_cursor;
        let mut custom_cursor = profile.custom_word_cursor;
        let mut word_history = WordHistory::default();
        let practice_text = generate_lesson_text_for_keymap(
            &model,
            &lesson_keys,
            Some(&bigram_stats),
            &[],
            &[],
            profile.active_keymap(),
            recent_cpm,
            now_unix,
            &profile.settings.lesson,
            &mut book_cursor,
            &mut custom_cursor,
            &mut word_history,
            &mut rng,
        );
        let practice_input = TextInput::new(&practice_text, profile.settings.input);

        let test_text = generate_typing_test_text_from_source(
            TypingTestSource::CommonWords,
            profile.settings.lesson.language,
            Some(&model),
            80,
            false,
            false,
            &mut rng,
        );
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

        let last_lesson_speed_cpm = all_layout_results.last().map(|r| r.speed_cpm).unwrap_or(0.0);
        let last_lesson_score = all_layout_results.last().map(|r| r.score).unwrap_or(0.0);

        #[cfg(target_arch = "wasm32")]
        let tz_offset_ms = -(js_sys::Date::new_0().get_timezone_offset() as i64) * 60_000;
        #[cfg(not(target_arch = "wasm32"))]
        let tz_offset_ms = 0i64;

        let keyboard_3d = CyberKeyboard3D::new(
            cc.gl.as_deref(),
            &layout,
            profile.settings.cyber_fx.deck_model,
        );
        let mut audio = CyberAudio::new();
        audio.prewarm(profile.settings.cyber_fx.sound_enabled);
        let now_unix_init = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(1_700_000_000_000);
        let init_habit = profile.habit_summary(now_unix_init, tz_offset_ms);
        let init_habit_key = (
            profile.results.len(),
            profile.settings.lesson.daily_goal_minutes,
            (now_unix_init + tz_offset_ms).div_euclid(86_400_000),
            profile.results.last().map_or(0, |r| r.timestamp_ms),
        );

        #[cfg(not(target_arch = "wasm32"))]
        let init_cloud_max_ts = profile
            .results
            .iter()
            .map(|r| r.timestamp_ms)
            .max()
            .unwrap_or(0);

        let mut app = Self {
            page: Page::Practice,
            layout_preview_id: profile.settings.lesson.layout,
            profile,
            model,
            layout,
            key_stats,
            bigram_stats,
            lesson_keys,
            practice_input,
            practice_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            show_lesson_settings: false,
            show_deck_armory: false,
            config_tab: 0,
            pending_reset_confirm: false,
            last_deleted_result: None,
            unlock_banner: None,
            inspected_key_cp: None,
            last_lesson_speed_cpm,
            last_lesson_score,
            last_lesson_summary: None,
            remediation_words: Vec::new(),
            active_drill_chars: Vec::new(),
            session_streak: 0,
            session_best_streak: 0,
            clean_words_count: 0,
            word_had_error: false,
            rest_remaining_sec: 0.0,
            rest_guard_sec: 0.0,
            last_input_clock: -10.0,
            focus_dim: 0.0,
            last_pointer_pos: None,
            last_pointer_activity_clock: 0.0,
            tz_offset_ms,
            test_mode: TestMode::Timed(30),
            test_source: TypingTestSource::CommonWords,
            test_punctuation: false,
            test_numbers: false,
            test_input,
            test_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            test_result: None,
            test_consistency: 100.0,
            test_wpm_samples: Vec::new(),
            test_last_sample_sec: 0.0,
            test_replay: None,
            replay_active: false,
            replay_playing: false,
            replay_playhead_ms: 0.0,
            replay_speed: 1.0,
            replay_last_step_idx: 0,
            replay_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            race,
            room: None,
            race_input,
            race_ribbon_cache: pages::practice::RibbonRenderCache::default(),
            race_recorded: false,
            race_was_pb: false,
            #[cfg(not(target_arch = "wasm32"))]
            cloud: crate::cloud::CloudState::start(),
            #[cfg(not(target_arch = "wasm32"))]
            cloud_max_seen_ts: init_cloud_max_ts,
            #[cfg(not(target_arch = "wasm32"))]
            cloud_initial_sync_done: false,
            profile_selected_cp: None,
            layout_compare_text: String::new(),
            keymap_layer_override: None,
            keymap_paste_buffer: String::new(),
            show_keymap_paste: false,
            keymap_status,
            detector: Default::default(),
            studio: pages::studio::StudioState::new(),
            hs_filter_layout: None,
            hs_filter_mode: None,
            hs_sort_by_wpm: false,
            help_highlight_finger: None,
            io_buffer: String::new(),
            io_status: String::new(),
            keyboard_3d,
            shader,
            audio,
            word_history,
            rng,
            start_instant: Instant::now(),
            last_frame: Instant::now(),
            clock: 0.0,
            wpm_energy: 0.0,
            keystroke_pulse: 0.0,
            error_glitch: 0.0,
            last_frame_ms: 8.0,
            cpu_frame_us: 150.0,
            display_cpu_us: 150.0,
            display_fps: 60.0,
            display_kb_gpu_us: 0.0,
            display_gl_draw_us: 0.0,
            display_key_to_kb_us: None,
            display_key_to_present_ms: None,
            key_event_this_frame: false,
            #[cfg(target_arch = "wasm32")]
            keypad: Vec::new(),
            pending_key_present_start: None,
            ema_key_to_present_ms: 0.0,
            was_continuous_repaint: true,
            cached_habit: init_habit,
            cached_habit_key: init_habit_key,
            perf_display_timer: 0.0,
            last_applied_theme: None,
            last_applied_custom_theme: CustomThemeColors::default(),
        };
        app.profile.book_word_cursor = book_cursor;
        app.profile.custom_word_cursor = custom_cursor;
        crate::cyber_mesh_3d::set_active_mega_skin(app.profile.settings.cyber_fx.mega_skin);
        #[cfg(target_arch = "wasm32")]
        app.sync_web_ads_bridge();
        app
    }

    pub fn set_mega_skin(&mut self, skin_id: u32, sync_cloud: bool) {
        let clamped = skin_id.min(11);
        self.profile.settings.cyber_fx.mega_skin = clamped;
        crate::cyber_mesh_3d::set_active_mega_skin(clamped);
        #[cfg(not(target_arch = "wasm32"))]
        if sync_cloud && self.cloud.signed_in {
            let slug = keybr_engine::settings::mega_skin_by_id(clamped).slug.to_string();
            self.cloud.send(crate::cloud::CloudCmd::EquipSkin(slug));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = sync_cloud;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_cloud_events(&mut self, ctx: &egui::Context) {
        use crate::cloud::{CloudCmd, CloudEvent};
        let events = self.cloud.drain();
        if let Some(url) = self.cloud.pending_open_url.take() {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        if !events.is_empty() {
            ctx.request_repaint();
        }
        for ev in events {
            match ev {
                CloudEvent::VaultUpdated(snap) => {
                    if snap.account.is_some() && !self.cloud_initial_sync_done {
                        self.cloud_initial_sync_done = true;
                        self.cloud
                            .send(CloudCmd::SyncLessons(self.profile.results.clone()));
                    }
                    if !snap.equipped_skin.is_empty()
                        && snap.equipped_skin != "default"
                        && self.profile.settings.cyber_fx.mega_skin == 0
                    {
                        let id = keybr_engine::settings::mega_skin_by_slug(&snap.equipped_skin).id;
                        if id > 0 {
                            self.set_mega_skin(id, false);
                        }
                    }
                }
                CloudEvent::MergedResults { results, .. } => {
                    if !results.is_empty() {
                        let added = merge_synced_results(&mut self.profile.results, results);
                        if added > 0 {
                            self.cloud_max_seen_ts = self
                                .profile
                                .results
                                .iter()
                                .map(|r| r.timestamp_ms)
                                .max()
                                .unwrap_or(self.cloud_max_seen_ts);
                            self.recompute_curriculum();
                            if self.practice_input.pos() == 0 {
                                self.regenerate_practice_lesson();
                            }
                        }
                    }
                }
                CloudEvent::ChestOpened { skin_slug, .. } => {
                    let id = keybr_engine::settings::mega_skin_by_slug(&skin_slug).id;
                    if id > 0 {
                        self.set_mega_skin(id, false);
                    }
                }
                CloudEvent::SignedOut => {
                    self.cloud_initial_sync_done = false;
                }
                _ => {}
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn on_desktop_results_added(&mut self) {
        use crate::cloud::CloudCmd;
        let fresh: Vec<(i64, u32, u32)> = self
            .profile
            .results
            .iter()
            .filter(|r| r.timestamp_ms > self.cloud_max_seen_ts && r.length >= 15)
            .map(|r| {
                let wpm = (r.speed_cpm / 5.0).round().max(0.0) as u32;
                let acc = (r.accuracy * 100.0).round().clamp(0.0, 100.0) as u32;
                (r.timestamp_ms, wpm, acc)
            })
            .collect();
        if let Some(max_ts) = self.profile.results.iter().map(|r| r.timestamp_ms).max() {
            if max_ts > self.cloud_max_seen_ts {
                self.cloud_max_seen_ts = max_ts;
            }
        }
        if !self.cloud.signed_in {
            return;
        }
        for (ts, wpm, acc) in fresh {
            if wpm >= 5 {
                self.cloud.send(CloudCmd::AwardLesson {
                    run_id: format!("lesson-{ts}"),
                    wpm,
                    accuracy_pct: acc,
                });
            }
        }
        self.cloud
            .send(CloudCmd::SyncLessons(self.profile.results.clone()));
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

    /// O(1) cached `HabitSummary` — avoids scanning all recorded results & allocating a `BTreeMap` every frame.
    pub fn cached_habit(&mut self, now_unix_ms: i64) -> HabitSummary {
        let key = (
            self.profile.results.len(),
            self.profile.settings.lesson.daily_goal_minutes,
            (now_unix_ms + self.tz_offset_ms).div_euclid(86_400_000),
            self.profile.results.last().map_or(0, |r| r.timestamp_ms),
        );
        if self.cached_habit_key != key {
            self.cached_habit = self.profile.habit_summary(now_unix_ms, self.tz_offset_ms);
            self.cached_habit_key = key;
        }
        self.cached_habit.clone()
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn persist_web(&self) {
        use wasm_bindgen::prelude::*;
        #[wasm_bindgen]
        extern "C" {
            #[wasm_bindgen(js_name = kayberSaveProfile)]
            fn save_profile(key: &str, data: &str);
        }
        if let Ok(json) = self.profile.to_json_compact() {
            save_profile(&profile_key(), &json);
        }
    }

    pub fn switch_layout(&mut self, id: LayoutId) {
        self.profile.settings.lesson.layout = id;
        self.layout = KeyboardLayout::build(id);
        self.layout_preview_id = id;
        self.model = build_model_for_language(self.profile.settings.lesson.language, Some(&self.layout));
    }

    pub fn switch_language(&mut self, lang: LanguageId) {
        self.profile.settings.lesson.language = lang;
        self.model = build_model_for_language(lang, Some(&self.layout));
        self.recompute_curriculum();
        self.regenerate_practice_lesson();
        self.reset_typing_test();
    }

    pub fn play_sound_preview(&mut self) {
        let profile = self.profile.settings.cyber_fx.sound_profile;
        self.audio.play_hit(4, profile, true);
    }

    pub fn effective_target_wpm(&self) -> f64 {
        effective_target_wpm(&self.key_stats, &self.profile.settings.lesson)
    }

    pub fn recompute_curriculum(&mut self) {
        let guided_results = self.profile.guided_results_for_layout(self.profile.settings.lesson.layout);
        let all_results = self.profile.results_for_layout(self.profile.settings.lesson.layout);
        self.key_stats = KeyStatsMap::build(&self.model.letters, &guided_results);
        self.bigram_stats = BigramStatsMap::build(&all_results);
        self.lesson_keys = compute_lesson_keys(
            &self.model,
            &self.layout,
            &self.key_stats,
            &self.profile.settings.lesson,
        );
    }

    pub fn launch_targeted_drill(&mut self, chars: Vec<char>) {
        self.active_drill_chars = chars;
        self.profile.settings.lesson.lesson_type = keybr_engine::lesson::LessonType::Guided;
        self.rest_remaining_sec = 0.0;
        self.rest_guard_sec = 0.0;
        self.page = Page::Practice;
        self.regenerate_practice_lesson();
    }

    pub fn regenerate_practice_lesson(&mut self) {
        let recent_cpm = if self.last_lesson_speed_cpm > 60.0 {
            self.last_lesson_speed_cpm
        } else {
            self.effective_target_wpm() * 5.0
        };
        let now_unix = self.now_unix_ms();
        let active_km = self
            .profile
            .keymap_enabled
            .then_some(self.profile.custom_keymap.as_ref())
            .flatten();
        let text = generate_lesson_text_for_keymap(
            &self.model,
            &self.lesson_keys,
            Some(&self.bigram_stats),
            &self.remediation_words,
            &self.active_drill_chars,
            active_km,
            recent_cpm,
            now_unix,
            &self.profile.settings.lesson,
            &mut self.profile.book_word_cursor,
            &mut self.profile.custom_word_cursor,
            &mut self.word_history,
            &mut self.rng,
        );
        self.remediation_words.clear();
        self.word_had_error = false;
        self.practice_input = TextInput::new(&text, self.profile.settings.input);
        self.practice_ribbon_cache = Default::default();
    }

    /// Load and parse a `keymap-drawer` YAML or ZMK `.keymap` file from disk (native builds).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_keymap_from_path(&mut self, path: &str) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            self.keymap_status = "Enter a path to keymap.yaml or .keymap first.".to_string();
            return;
        }
        let expanded = expand_tilde(trimmed);
        match std::fs::read_to_string(&expanded) {
            Ok(raw) => {
                let hint = std::path::Path::new(&expanded)
                    .file_stem()
                    .and_then(|s| s.to_str());
                self.profile.keymap_path = trimmed.to_string();
                self.load_keymap_from_text(&raw, hint);
            }
            Err(err) => {
                self.keymap_status = format!("Failed to read {trimmed}: {err}");
            }
        }
    }

    /// Parse and activate a `keymap-drawer` YAML or ZMK `.keymap` string (native + WASM).
    pub fn load_keymap_from_text(&mut self, raw: &str, name_hint: Option<&str>) {
        match CustomKeymap::parse(raw, name_hint) {
            Ok(km) => {
                let count = km.key_count();
                let layers = km.layers.len();
                let name = km.name.clone();
                // Auto-match compact deck geometry if user loaded a 38/34/42-key map
                if count == 38 && self.keyboard_3d.geometry_slot_count() != 38 {
                    self.profile.settings.cyber_fx.deck_model = DeckModelId::TotemSplit38;
                } else if count == 42 && self.keyboard_3d.geometry_slot_count() != 42 {
                    self.profile.settings.cyber_fx.deck_model = DeckModelId::Corne42;
                } else if count == 34 && self.keyboard_3d.geometry_slot_count() != 34 {
                    self.profile.settings.cyber_fx.deck_model = DeckModelId::Sweep34;
                }
                self.profile.custom_keymap = Some(km);
                self.profile.keymap_enabled = true;
                self.keymap_layer_override = None;
                self.keymap_status = format!("Loaded {name} ({layers} layers · {count} keys)");
                if self.profile.settings.lesson.lesson_type == LessonType::Symbols {
                    self.regenerate_practice_lesson();
                }
            }
            Err(err) => {
                self.keymap_status = format!("Parse error: {err}");
            }
        }
    }

    pub fn load_builtin_totem_keymap(&mut self) {
        let km = CustomKeymap::builtin_totem_38();
        self.profile.settings.cyber_fx.deck_model = DeckModelId::TotemSplit38;
        self.keymap_status = format!(
            "Loaded built-in {} ({} layers · {} keys)",
            km.name,
            km.layers.len(),
            km.key_count()
        );
        self.profile.custom_keymap = Some(km);
        self.profile.keymap_enabled = true;
        self.keymap_layer_override = None;
        if self.profile.settings.lesson.lesson_type == LessonType::Symbols {
            self.regenerate_practice_lesson();
        }
    }

    pub fn clear_custom_keymap(&mut self) {
        self.profile.custom_keymap = None;
        self.keymap_layer_override = None;
        self.keymap_status = "Cleared custom keymap (using standard layout).".to_string();
    }

    pub fn reset_typing_test(&mut self) {
        let words = match self.test_mode {
            TestMode::Timed(s) => ((s as usize) * 3).max(70),
            TestMode::Words(w) => w,
        };
        let text = generate_typing_test_text_from_source(
            self.test_source,
            self.profile.settings.lesson.language,
            Some(&self.model),
            words,
            self.test_punctuation,
            self.test_numbers,
            &mut self.rng,
        );
        self.test_input = TextInput::new(&text, InputConfig::default());
        self.test_result = None;
        self.test_wpm_samples.clear();
        self.test_last_sample_sec = 0.0;
        self.test_replay = None;
        self.replay_active = false;
        self.replay_playing = false;
        self.replay_playhead_ms = 0.0;
        self.replay_last_step_idx = 0;
    }

    pub fn online(&self) -> bool {
        self.room.is_some()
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
        self.race_was_pb = false;
    }

    #[cfg(target_arch = "wasm32")]
    pub fn sync_web_ads_bridge(&self) {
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

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn note_numpad(&mut self, code: &str, key: &str) {
        if self.profile.settings.cyber_fx.active_deck() == DeckModelId::KeychronK10 {
            self.keypad.push((code.to_owned(), key.to_owned()));
        }
    }

    fn process_raw_typing_events(&mut self, ctx: &egui::Context, palette: CyberPalette) {
        #[cfg(target_arch = "wasm32")]
        let keypad = std::mem::take(&mut self.keypad);
        // Global Escape closes open overlays/drawers/confirmations on any page (never traps user!)
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.show_lesson_settings
                || self.show_deck_armory
                || self.show_keymap_paste
                || self.inspected_key_cp.is_some()
                || self.pending_reset_confirm
                || self.studio.pending_remove_layer.is_some()
                || self.studio.pending_discard_confirm
            {
                self.show_lesson_settings = false;
                self.show_deck_armory = false;
                self.show_keymap_paste = false;
                self.inspected_key_cp = None;
                self.pending_reset_confirm = false;
                self.studio.pending_remove_layer = None;
                self.studio.pending_discard_confirm = false;
                return;
            }
            if self.rest_remaining_sec > 0.0 {
                self.rest_remaining_sec = 0.0;
                self.rest_guard_sec = 0.0;
                return;
            }
        }

        // Studio Ctrl+Z undo shortcut
        if self.page == Page::Studio
            && !ctx.egui_wants_keyboard_input()
            && ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Z))
        {
            pages::studio::trigger_studio_undo(self);
            return;
        }

        if ctx.egui_wants_keyboard_input()
            || (self.page == Page::Practice && (self.show_lesson_settings || self.show_deck_armory))
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        if !matches!(self.page, Page::Practice | Page::TypingTest | Page::Multiplayer) {
            return;
        }

        let has_key_or_text = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::Text(_)))
        });
        #[cfg(target_arch = "wasm32")]
        let has_key_or_text = has_key_or_text || !keypad.is_empty();
        if !has_key_or_text {
            return;
        }
        let fx = &mut self.profile.settings.cyber_fx;
        #[cfg(target_os = "linux")]
        if ctx.input(|i| i.focused) {
            self.detector.on_keypress(fx);
        }
        self.keyboard_3d.ensure_geometry(fx.active_deck(), &self.layout);
        let events: Vec<egui::Event> = ctx.input(|i| i.events.clone());
        let now_ms = self.monotonic_ms();

        #[cfg(target_arch = "wasm32")]
        let mut pad_keys: Vec<_> = keypad.into_iter().filter_map(|(code, key)| {
            let index = self.keyboard_3d.trigger_physical_key(&self.layout, &code)?;
            Some((Key::from_name(&key), key, index))
        }).collect();

        for ev in events {
            if let egui::Event::Key { key, pressed: true, .. } = &ev {
                #[cfg(target_arch = "wasm32")]
                let from_pad = pad_keys.iter_mut()
                    .find(|(logical, _, _)| *logical == Some(*key))
                    .and_then(|(logical, _, _)| logical.take())
                    .is_some();
                #[cfg(not(target_arch = "wasm32"))]
                let from_pad = false;
                if !from_pad {
                    self.keyboard_3d.trigger_extra_key(&self.layout, *key);
                }
            }
            match ev {
                egui::Event::Key {
                    key: Key::R,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command => match self.page {
                    Page::Practice => {
                        self.rest_remaining_sec = 0.0;
                        self.rest_guard_sec = 0.0;
                        self.regenerate_practice_lesson();
                    }
                    Page::TypingTest => self.reset_typing_test(),
                    Page::Multiplayer if !self.online() => self.start_new_race(),
                    _ => {}
                },
                egui::Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    ..
                } if self.page == Page::Practice && self.rest_remaining_sec > 0.0 => {
                    if self.rest_guard_sec <= 0.0 {
                        self.rest_remaining_sec = 0.0;
                    }
                }
                egui::Event::Key {
                    key: Key::Backspace,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if self.page == Page::Practice && self.rest_remaining_sec > 0.0 {
                        continue;
                    }
                    self.key_event_this_frame = true;
                    self.last_input_clock = self.clock;
                    self.audio.play_backspace(self.profile.settings.cyber_fx.sound_enabled);
                    if let Some(bk_idx) = self
                        .keyboard_3d
                        .resolve_backspace_key(&self.layout, self.profile.active_keymap())
                    {
                        self.keyboard_3d.trigger_neutral_key(&self.layout, bk_idx);
                    }
                    let target_input = match self.page {
                        Page::Practice => Some(&mut self.practice_input),
                        Page::TypingTest if self.test_result.is_none() => Some(&mut self.test_input),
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
                        // During optional Bönstrup wakeful micro-rest, protect 1.5s against trailing
                        // keystroke bleed; Space immediately starts the next burst after the guard.
                        if self.page == Page::Practice && self.rest_remaining_sec > 0.0 {
                            if self.rest_guard_sec <= 0.0 && ch == ' ' {
                                self.rest_remaining_sec = 0.0;
                            }
                            continue;
                        }
                        self.key_event_this_frame = true;
                        #[cfg(target_arch = "wasm32")]
                        let physical = pad_keys.iter().position(|k| k.1.chars().eq([ch]))
                            .map(|i| pad_keys.remove(i).2);
                        #[cfg(not(target_arch = "wasm32"))]
                        let physical = None;
                        self.handle_typed_char(now_ms, ch, palette, physical);
                    }
                }
                _ => {}
            }
        }
    }

    fn handle_typed_char(&mut self, now_ms: f64, ch: char, palette: CyberPalette, physical: Option<usize>) {
        let sound_on = self.profile.settings.cyber_fx.sound_enabled;
        let sound_profile = self.profile.settings.cyber_fx.sound_profile;
        let err_glitch_on = self.profile.settings.cyber_fx.error_glitch;

        let (feedback, completed) = match self.page {
            Page::Practice => {
                let fb = self.practice_input.append_char(now_ms, ch);
                (fb, self.practice_input.completed())
            }
            Page::TypingTest => {
                if self.test_result.is_some() {
                    return;
                }
                let fb = self.test_input.append_char(now_ms, ch);
                (fb, self.test_input.completed())
            }
            Page::Multiplayer => {
                if self.race.phase != RacePhase::Racing || self.race_input.completed() {
                    return;
                }
                let fb = self.race_input.append_char(now_ms, ch);
                (fb, self.race_input.completed())
            }
            _ => return,
        };

        self.last_input_clock = self.clock;
        let (key_idx_opt, hold_idxs) = match physical {
            Some(index) => (Some(index), Vec::new()),
            None => self.keyboard_3d.resolve_key_for_char(&self.layout, self.profile.active_keymap(), ch),
        };
        for h_idx in hold_idxs {
            self.keyboard_3d.trigger_neutral_key(&self.layout, h_idx);
        }

        match feedback {
            Feedback::Failed => {
                self.word_had_error = true;
                self.session_streak = 0;
                if let Some(k_idx) = key_idx_opt {
                    self.keyboard_3d.trigger_key(
                        &self.layout,
                        k_idx,
                        true,
                        palette,
                        &self.profile.settings.cyber_fx,
                    );
                }
                if err_glitch_on {
                    self.error_glitch = (self.error_glitch + 0.55).min(1.0);
                }
                self.audio.play_error(sound_on);
            }
            Feedback::Buffering => {
                // Silent forgiving lookahead char: animate physical cap press with zero alarm!
                if let Some(k_idx) = key_idx_opt {
                    self.keyboard_3d.trigger_neutral_key(&self.layout, k_idx);
                }
            }
            Feedback::Recovered => {
                self.word_had_error = true;
                self.session_streak = 0;
                if let Some(k_idx) = key_idx_opt {
                    self.keyboard_3d.trigger_key(
                        &self.layout,
                        k_idx,
                        false,
                        palette,
                        &self.profile.settings.cyber_fx,
                    );
                }
                self.keystroke_pulse = 0.75;
                self.audio.play_hit(
                    key_idx_opt.unwrap_or(0),
                    sound_profile,
                    sound_on,
                );
                if ch == ' ' {
                    self.word_had_error = false;
                }
            }
            Feedback::Succeeded => {
                self.session_streak += 1;
                if self.session_streak > self.session_best_streak {
                    self.session_best_streak = self.session_streak;
                }
                if let Some(k_idx) = key_idx_opt {
                    self.keyboard_3d.trigger_key(
                        &self.layout,
                        k_idx,
                        false,
                        palette,
                        &self.profile.settings.cyber_fx,
                    );
                }
                self.keystroke_pulse = 1.0;
                self.audio.play_hit(
                    key_idx_opt.unwrap_or(0),
                    sound_profile,
                    sound_on,
                );
                if ch == ' ' {
                    if !self.word_had_error {
                        self.clean_words_count += 1;
                        self.audio.play_word_complete(self.clean_words_count, sound_on);
                    }
                    self.word_had_error = false;
                }
            }
        }

        if completed {
            match self.page {
                Page::Practice => self.finish_practice_lesson(),
                Page::TypingTest => self.finish_typing_test(now_ms),
                Page::Multiplayer => self.finish_race_if_needed(),
                _ => {}
            }
        }
    }

    fn finish_practice_lesson(&mut self) {
        let now_unix = self.now_unix_ms();
        let prev_unlocked = self.lesson_keys.unlocked_count();
        let prev_daily_ratio = self
            .profile
            .daily_goal_progress_local(now_unix, self.tz_offset_ms)
            .0;
        let prev_focus = self.lesson_keys.focused().map(|k| {
            (
                k.letter.ch,
                k.letter.code_point,
                k.current_wpm(),
                k.confidence,
            )
        });
        let prev_avg_wpm = {
            let rs = self
                .profile
                .guided_results_for_layout(self.profile.settings.lesson.layout);
            let tail = &rs[rs.len().saturating_sub(10)..];
            if tail.is_empty() {
                0.0
            } else {
                tail.iter().map(|r| r.wpm()).sum::<f64>() / (tail.len() as f64)
            }
        };

        let local_code = self.profile.settings.lesson.lesson_type == LessonType::Code
            && self.word_history.code.is_local();
        self.remediation_words = if local_code {
            Vec::new()
        } else {
            self.practice_input.missed_words()
        };
        let kind = self.profile.settings.lesson.lesson_type.text_kind();
        let mut played_unlock = false;

        if let Some(res) = TypingResult::from_steps(
            self.profile.settings.lesson.layout,
            kind,
            now_unix,
            self.practice_input.steps(),
            self.practice_input.confusions.clone(),
        ) {
            let lesson_wpm = res.wpm();
            let lesson_acc = res.accuracy;
            let slowest_bigram = res
                .bigrams
                .iter()
                .filter(|b| b.time_to_type_ms > 0.0)
                .max_by(|a, b| {
                    a.time_to_type_ms
                        .partial_cmp(&b.time_to_type_ms)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .and_then(|b| {
                    Some((
                        char::from_u32(b.prev_cp)?,
                        char::from_u32(b.next_cp)?,
                        b.time_to_type_ms,
                    ))
                });

            self.last_lesson_speed_cpm = res.speed_cpm;
            self.last_lesson_score = res.score;
            let was_valid = res.is_valid() && !local_code;
            if was_valid {
                self.profile.record_result(res);
                self.recompute_curriculum();
            }

            let new_daily_ratio = self
                .profile
                .daily_goal_progress_local(now_unix, self.tz_offset_ms)
                .0;
            let daily_goal_just_hit = prev_daily_ratio < 1.0 && new_daily_ratio >= 1.0;

            let unlocked_key = if self.lesson_keys.unlocked_count() > prev_unlocked {
                self.lesson_keys
                    .keys
                    .iter()
                    .filter(|k| k.is_included)
                    .nth(prev_unlocked)
                    .map(|k| k.letter.ch)
            } else {
                None
            };

            let (focus_char, focus_wpm_before, focus_wpm_after, focus_conf_before, focus_conf_after) =
                match prev_focus {
                    Some((ch, cp, wb, cb)) => {
                        let after = self.lesson_keys.find(cp);
                        (
                            Some(ch),
                            wb,
                            after.and_then(|k| k.current_wpm()),
                            cb,
                            after.and_then(|k| k.confidence),
                        )
                    }
                    None => (None, None, None, None, None),
                };

            self.last_lesson_summary = Some(LessonSummary {
                wpm: lesson_wpm,
                delta_wpm: if prev_avg_wpm > 0.0 {
                    lesson_wpm - prev_avg_wpm
                } else {
                    0.0
                },
                accuracy: lesson_acc,
                streak: self.session_streak,
                focus_char,
                focus_wpm_before,
                focus_wpm_after,
                focus_conf_before,
                focus_conf_after,
                unlocked_key,
                slowest_bigram,
                daily_goal_just_hit,
            });

            let sound_on = self.profile.settings.cyber_fx.sound_enabled;
            if let Some(uk) = unlocked_key {
                self.unlock_banner = Some(UnlockBanner {
                    decks: Vec::new(),
                    message: format!(
                        "NEW KEY UNLOCKED: [{}] · MOTOR MAP EXPANDED ({}/26)",
                        uk.to_ascii_uppercase(),
                        self.lesson_keys.unlocked_count()
                    ),
                    ttl: 8.0,
                });
                self.audio.play_unlock(sound_on);
                played_unlock = true;
            }
            if self.check_hardware_unlocks(!played_unlock) {
                played_unlock = true;
            }
            if !played_unlock {
                self.audio.play_lesson_complete(lesson_acc >= 0.96, sound_on);
            }

            // Optional Bönstrup ~10s wakeful consolidation micro-rest between valid bursts (0.4s bleed guard)
            if was_valid && self.profile.settings.cyber_fx.post_lesson_rest {
                self.rest_remaining_sec = 10.0;
                self.rest_guard_sec = 0.4;
            }
        }
        self.regenerate_practice_lesson();
    }

    pub fn check_hardware_unlocks(&mut self, play_sound: bool) -> bool {
        let unlocked_keys = self.lesson_keys.unlocked_count();
        let newly = self.profile.evaluate_deck_unlocks(unlocked_keys);
        if !newly.is_empty() {
            let names: Vec<&str> = newly.iter().map(|d| d.label()).collect();
            self.unlock_banner = Some(UnlockBanner {
                decks: newly,
                message: format!("3D HARDWARE UNLOCKED: {}", names.join(" + ").to_uppercase()),
                ttl: 9.0,
            });
            if play_sound {
                self.audio
                    .play_unlock(self.profile.settings.cyber_fx.sound_enabled);
            }
            return true;
        }
        false
    }

    fn finish_typing_test(&mut self, end_ms: f64) {
        if self.test_result.is_some() {
            return;
        }
        let result = TestMetrics::at(&self.test_input, end_ms);
        self.test_result = Some(result);
        self.test_replay = KeystrokeReplay::from_input(&self.test_input, result.wpm, result.accuracy);
        self.replay_active = false;
        self.replay_playing = false;
        self.replay_playhead_ms = 0.0;
        self.replay_last_step_idx = 0;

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
                self.profile
                    .record_result_with_consistency(res, Some(self.test_consistency));
                self.check_hardware_unlocks(false);
            }
        }
        self.audio
            .play_lesson_complete(result.accuracy >= 0.96, self.profile.settings.cyber_fx.sound_enabled);
    }

    fn finish_race_if_needed(&mut self) {
        if self.race_recorded {
            return;
        }
        self.race_recorded = true;
        let now_ms = self.monotonic_ms();
        let wpm = self.race_input.live_wpm(now_ms);
        let acc = self.race_input.live_accuracy();

        // Update personal best Ghost Replay (accuracy-gated >= 92% + exact chars_typed scaling)
        let is_pb = !self.online() && acc >= 0.92
            && wpm > 5.0
            && self
                .profile
                .best_ghost
                .as_ref()
                .map(|g| wpm > g.wpm)
                .unwrap_or(true);
        self.race_was_pb = is_pb;
        if is_pb {
            self.profile.best_ghost = Some(GhostReplay {
                label: self.profile.settings.player_name.clone(),
                wpm,
                accuracy: acc,
                frames: self.race.recorded_frames.clone(),
                total_chars: self.race.text.chars().count(),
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
                self.check_hardware_unlocks(false);
            }
        }
        self.audio
            .play_lesson_complete(acc >= 0.95, self.profile.settings.cyber_fx.sound_enabled);
    }

    fn tick_realtime(&mut self, dt: f32, palette: CyberPalette) {
        self.clock += dt;
        if self.rest_guard_sec > 0.0 {
            self.rest_guard_sec = (self.rest_guard_sec - dt).max(0.0);
        }
        if self.rest_remaining_sec > 0.0 {
            self.rest_remaining_sec = (self.rest_remaining_sec - dt).max(0.0);
        }
        if let Some(ref mut banner) = self.unlock_banner {
            banner.ttl -= dt;
            if banner.ttl <= 0.0 {
                self.unlock_banner = None;
            }
        }
        if let Some((_, _, ref mut ttl)) = self.last_deleted_result {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.last_deleted_result = None;
            }
        }
        self.keystroke_pulse = (self.keystroke_pulse - dt * 3.8).max(0.0);
        self.error_glitch = (self.error_glitch - dt * 4.2).max(0.0);

        // Smooth active-typing "Flight Focus" dimming (0.0 = idle/debrief, 1.0 = in the zone)
        let actively_typing = self.profile.settings.cyber_fx.flight_focus
            && self.rest_remaining_sec <= 0.0
            && (self.clock - self.last_input_clock) < 2.2
            && match self.page {
                Page::Practice => self.practice_input.pos() > 0 && !self.practice_input.completed(),
                Page::TypingTest => self.test_result.is_none() && self.test_input.pos() > 0,
                Page::Multiplayer => self.race.phase == RacePhase::Racing && self.race_input.pos() > 0,
                _ => false,
            };
        let target_focus = if actively_typing { 1.0f32 } else { 0.0 };
        let focus_rate = if actively_typing { 4.5 } else { 2.8 };
        self.focus_dim += (target_focus - self.focus_dim) * (1.0 - (-focus_rate * dt).exp());

        let now_ms = self.monotonic_ms();
        let (active_wpm, cadence) = match self.page {
            Page::Practice => (
                self.practice_input.live_wpm(now_ms),
                self.practice_input.cadence_steadiness(),
            ),
            Page::TypingTest if self.test_result.is_none() => (
                self.test_input.live_wpm(now_ms),
                self.test_input.cadence_steadiness(),
            ),
            Page::Multiplayer => (
                self.race_input.live_wpm(now_ms),
                self.race_input.cadence_steadiness(),
            ),
            _ => (0.0, 0.0),
        };
        let target_energy = (((active_wpm as f32) / 110.0) * 0.7 + cadence * 0.3).clamp(0.0, 1.0);
        let smooth = 1.0 - (-4.0 * dt).exp();
        self.wpm_energy += (target_energy - self.wpm_energy) * smooth;

        self.keyboard_3d
            .step(dt, &self.layout, &self.profile.settings.cyber_fx, self.focus_dim);

        // Timed Typing Test countdown & live WPM sampler
        if self.page == Page::TypingTest && self.test_result.is_none() && self.test_input.pos() > 0 {
            let elapsed_sec = (self.test_input.elapsed_ms(now_ms) / 1000.0) as f32;
            if elapsed_sec - self.test_last_sample_sec >= 0.5 {
                self.test_wpm_samples
                    .push((elapsed_sec, self.test_input.live_wpm(now_ms) as f32));
                self.test_last_sample_sec = elapsed_sec;
            }
        }

        // Real-time 3D Keystroke Replay playback engine (drives physical 3D keycaps + audio)
        if self.page == Page::TypingTest && self.test_result.is_some() && self.replay_active {
            if let Some(ref replay) = self.test_replay {
                if self.replay_playing {
                    let step_ms = (dt as f64) * 1000.0 * (self.replay_speed as f64);
                    self.replay_playhead_ms = (self.replay_playhead_ms + step_ms).min(replay.duration_ms);
                    let now_done = replay.completed_at(self.replay_playhead_ms);
                    if now_done > self.replay_last_step_idx {
                        let fx_cfg = self.profile.settings.cyber_fx.clone();
                        for ev in &replay.events[self.replay_last_step_idx..now_done] {
                            let (k_idx_opt, hold_idxs) = self.keyboard_3d.resolve_key_for_char(
                                &self.layout,
                                self.profile.active_keymap(),
                                ev.ch,
                            );
                            for h_idx in hold_idxs {
                                self.keyboard_3d.trigger_neutral_key(&self.layout, h_idx);
                            }
                            if let Some(k_idx) = k_idx_opt {
                                self.keyboard_3d.trigger_key(
                                    &self.layout,
                                    k_idx,
                                    ev.typo,
                                    palette,
                                    &fx_cfg,
                                );
                            }
                            if ev.typo {
                                self.audio.play_error(fx_cfg.sound_enabled);
                            } else {
                                self.audio.play_hit(
                                    k_idx_opt.unwrap_or(0),
                                    fx_cfg.sound_profile,
                                    fx_cfg.sound_enabled,
                                );
                            }
                        }
                        self.replay_last_step_idx = now_done;
                    }
                    if self.replay_playhead_ms >= replay.duration_ms {
                        self.replay_playing = false;
                    }
                } else {
                    self.replay_last_step_idx = replay.completed_at(self.replay_playhead_ms);
                }
            }
        }

        // Cyber-Race real-time vehicle simulation
        if self.page == Page::Multiplayer && !self.online() {
            let prog = self.race_input.progress_ratio();
            let wpm = self.race_input.live_wpm(now_ms);
            self.race.tick(dt, prog, wpm);
            if self.race.phase == RacePhase::Finished {
                self.finish_race_if_needed();
            }
        }
    }

    /// True while any 3D spring, particle, glow, transition, timer, or active typing session needs
    /// full monitor refresh rate. When settled idle, sleeping lets Wayland clear its frame callback
    /// so the next keypress wakes & renders immediately (`<1ms` instead of waiting for an idle vblank).
    fn needs_continuous_repaint(&self) -> bool {
        let recently_typed = (self.clock - self.last_input_clock) < 2.6;
        let fx_active = self.keystroke_pulse > 0.005
            || self.error_glitch > 0.005
            || (self.focus_dim > 0.005 && self.focus_dim < 0.995)
            || self.wpm_energy > 0.01
            || self.rest_remaining_sec > 0.0
            || self.unlock_banner.is_some()
            || self.last_deleted_result.is_some()
            || self.replay_playing
            || (self.page == Page::Multiplayer && self.race.phase == RacePhase::Racing)
            || (self.page == Page::TypingTest
                && self.test_result.is_none()
                && self.test_input.pos() > 0);
        recently_typed || fx_active || self.keyboard_3d.has_active_animation()
    }
}

impl eframe::App for KeybrApp {
    #[cfg(target_arch = "wasm32")]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let previous_count = self.profile.results.len();
        let frame_start = Instant::now();
        // Finalize real Key -> Display-Present turnaround measured across `SwapBuffers`!
        if let Some(k_start) = self.pending_key_present_start.take() {
            let present_ms = frame_start.duration_since(k_start).as_secs_f32() * 1000.0;
            if present_ms < 250.0 {
                self.ema_key_to_present_ms = if self.ema_key_to_present_ms <= 0.01 {
                    present_ms
                } else {
                    self.ema_key_to_present_ms * 0.72 + present_ms * 0.28
                };
                self.display_key_to_present_ms = Some(self.ema_key_to_present_ms);
            }
        }

        let raw_dt = frame_start.duration_since(self.last_frame).as_secs_f32();
        let dt = raw_dt.clamp(0.0002, 0.05);
        self.last_frame = frame_start;
        if self.was_continuous_repaint && raw_dt < 0.05 {
            self.last_frame_ms = self.last_frame_ms * 0.90 + (raw_dt * 1000.0) * 0.10;
        }

        let palette = CyberPalette::for_settings(
            self.profile.settings.theme,
            &self.profile.settings.custom_theme,
        );
        let custom_dirty = self.profile.settings.theme == ThemeId::Custom
            && self.last_applied_custom_theme != self.profile.settings.custom_theme;
        if self.last_applied_theme != Some(self.profile.settings.theme) || custom_dirty {
            palette.apply_to_ctx(ui.ctx());
            self.last_applied_theme = Some(self.profile.settings.theme);
            self.last_applied_custom_theme = self.profile.settings.custom_theme.clone();
        }

        // Resolve the deadline before accepting input, even after a delayed frame.
        if self.test_result.is_none() {
            if let Some(end) = self.test_mode.deadline_ms(&self.test_input) {
                if self.monotonic_ms() >= end {
                    self.finish_typing_test(end);
                }
            }
        }

        crate::rooms::poll(self, ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_cloud_events(ui.ctx());
        self.key_event_this_frame = false;
        self.detector.update(&mut self.profile.settings.cyber_fx);
        self.process_raw_typing_events(ui.ctx(), palette);
        crate::rooms::submit_progress(self);
        if self.key_event_this_frame {
            self.pending_key_present_start = Some(frame_start);
        }
        self.keyboard_3d
            .begin_frame(frame_start, self.key_event_this_frame);

        // 1b. Non-blocking poll of live ZMK Studio BLE/USB events (<0.2µs when idle)
        pages::studio::poll_studio_events(self);

        // 2. Step 3D physics, particles, shockwaves, race cars, replay, and timers
        self.tick_realtime(dt, palette);
        // Keyboard navigation must remain legible even right after typing.
        if ui.ctx().egui_wants_keyboard_input() || ui.input(|i| i.key_pressed(Key::Tab)) {
            self.focus_dim = 0.0;
        }

        // 3. Paint Full-Viewport Real GPU GLSL Studio Backdrop (dimmed calmly during Flight Focus)
        let full_rect = ui.max_rect();
        let bg_painter = ui.painter_at(full_rect);
        if self.profile.settings.cyber_fx.gpu_shader_bg {
            let eff_intensity =
                self.profile.settings.cyber_fx.fx_intensity * (1.0 - 0.55 * self.focus_dim);
            paint_cyber_backdrop(
                &bg_painter,
                full_rect,
                &self.shader,
                ShaderUniforms {
                    time: self.clock,
                    wpm_energy: self.wpm_energy,
                    keystroke_pulse: self.keystroke_pulse,
                    error_glitch: self.error_glitch,
                    intensity: eff_intensity,
                    theme_mode: palette.shader_mode_index(),
                },
            );
        } else {
            bg_painter.rect_filled(full_rect, 0.0, palette.bg_void);
        }

        // 4. Web-only ad slots stay strictly outside native desktop builds.
        // 5. Responsive navigation and appearance controls.
        let nav_alpha_scale = 1.0 - 0.80 * self.focus_dim;
        let painter = ui.painter().clone();
        let text_width = |label: &str, size| {
            painter.layout_no_wrap(label.to_owned(), ui_medium(size), egui::Color32::WHITE).size().x.ceil()
        };
        let padding = ui.spacing().button_padding.x * 2.0;
        let theme_label = format!("{} ▾", self.profile.settings.theme.label());
        let controls = text_width(&theme_label, 11.5)
            + text_width("Sound", 12.0).max(text_width("Muted", 12.0))
            + 2.0 * padding + 8.0;
        let studio_unsaved = self.studio.unsaved_changes;
        let primary = Page::PRIMARY.into_iter().filter(|&p| {
            p != Page::Studio || crate::zmk_transport::ZmkStudioClient::is_supported()
        });
        let tab_label = |p: Page| {
            if p == Page::Studio && studio_unsaved { "Studio •" } else { p.label() }
        };
        let primary_width = primary.clone().map(|p| text_width(tab_label(p), 12.5)).sum::<f32>();
        let gaps = primary.clone().count() as f32 - 1.0;
        let secondary = Page::SECONDARY.map(|p| text_width(p.label(), 12.5));
        let tabs_width = primary_width + secondary.iter().sum::<f32>()
            + (gaps + secondary.len() as f32) * 12.0;
        // Drop the decorative wordmark before moving the tabs to their own row.
        let width = (ui.available_width() - 36.0).min(SHELL_MAX_W);
        let brand = 18.0 + 10.0 + painter.layout_no_wrap(
            "Kayber".into(), ui_semibold(14.0), egui::Color32::WHITE,
        ).size().x.ceil() + 10.0;
        let spare = width - brand - tabs_width - controls - 18.0;
        let compact_nav = spare < 6.0;
        let show_studio = spare >= 30.0 + painter.layout_no_wrap(
            "STUDIO".into(), mono_medium(10.0), egui::Color32::WHITE,
        ).size().x.ceil();
        let nav_bg = scale_alpha(
            with_alpha(palette.panel_bg_elevated, if palette.is_light { 242 } else { 228 }),
            nav_alpha_scale,
        );
        let nav_resp = egui::Panel::top("top_nav_bar")
            .frame(
                egui::Frame::new()
                    .fill(nav_bg)
                    .inner_margin(Margin::symmetric(18, if compact_nav { 7 } else { 10 })),
            )
            .show(ui, |ui| {
                let draw_nav_tabs = |ui: &mut egui::Ui, page: &mut Page, line_y: f32| {
                    let available = ui.available_width() - if compact_nav { 0.0 } else { controls + 18.0 };
                    let (visible, gap) = nav_fit(
                        available, primary_width, gaps, secondary, text_width("More ▾", 12.5) + padding,
                    );
                    ui.spacing_mut().item_spacing.x = gap;
                    for p in primary.clone().chain(Page::SECONDARY.into_iter().take(visible)) {
                        let active = *page == p;
                        let base_col = if active {
                            palette.text_primary
                        } else {
                            palette.text_muted
                        };
                        let txt = RichText::new(tab_label(p))
                            .font(ui_medium(12.5))
                            .color(scale_alpha(
                                if p == Page::Studio && studio_unsaved && !active {
                                    palette.warning
                                } else {
                                    base_col
                                },
                                nav_alpha_scale,
                            ));
                        let resp = ui.add(
                            egui::Button::new(txt)
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .frame(false),
                        );
                        let ul_y = line_y.max(resp.rect.bottom() + 4.0);
                        if resp.hovered() && !active {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(resp.rect.left(), ul_y),
                                    Pos2::new(resp.rect.right(), ul_y),
                                ],
                                Stroke::new(1.0, scale_alpha(palette.text_secondary, 0.55 * nav_alpha_scale)),
                            );
                        }
                        if active {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(resp.rect.left(), ul_y),
                                    Pos2::new(resp.rect.right(), ul_y),
                                ],
                                Stroke::new(
                                    2.0,
                                    scale_alpha(palette.accent_primary, nav_alpha_scale),
                                ),
                            );
                        }
                        if resp.clicked() {
                            *page = p;
                            if matches!(p, Page::Practice | Page::TypingTest | Page::Multiplayer) {
                                resp.surrender_focus();
                            }
                        }
                    }

                    let overflow = &Page::SECONDARY[visible..];
                    if overflow.is_empty() {
                        return;
                    }
                    let sec_active = overflow.contains(page);
                    let more_col = if sec_active {
                        palette.accent_primary
                    } else {
                        palette.text_muted
                    };
                    ui.menu_button(
                        RichText::new("More ▾")
                            .font(ui_medium(12.5))
                            .color(scale_alpha(more_col, nav_alpha_scale)),
                        |ui| {
                            ui.set_min_width(136.0);
                            for &sp in overflow {
                                let is_cur = *page == sp;
                                if ui
                                    .selectable_label(
                                        is_cur,
                                        RichText::new(sp.label())
                                            .font(ui_medium(12.5))
                                            .color(if is_cur {
                                                palette.accent_primary
                                            } else {
                                                palette.text_primary
                                            }),
                                    )
                                    .clicked()
                                {
                                    *page = sp;
                                    ui.close();
                                }
                            }
                        },
                    );
                };

                let draw_right_controls = |ui: &mut egui::Ui,
                                           theme: &mut ThemeId,
                                           sound_enabled: &mut bool| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // Theme selector popover with live color swatch dots (zero blind clicking!)
                    ui.menu_button(
                        RichText::new(&theme_label)
                            .font(ui_medium(11.5))
                            .color(scale_alpha(palette.text_secondary, nav_alpha_scale)),
                        |ui| {
                            ui.set_min_width(152.0);
                            for t in ThemeId::ALL {
                                let accent = CyberPalette::for_theme(t).accent_primary;
                                if crate::theme::swatch_button(ui, 152.0, t.label(), &[accent], *theme == t, palette).clicked() {
                                    *theme = t;
                                    ui.close();
                                }
                            }
                        },
                    );

                    let snd_on = *sound_enabled;
                    if ghost_pill_button(
                        ui,
                        if snd_on { "Sound" } else { "Muted" },
                        snd_on,
                        palette,
                        nav_alpha_scale,
                    )
                    .clicked()
                    {
                        *sound_enabled = !snd_on;
                    }
                };

                centered_column(ui, SHELL_MAX_W, |ui| {
                    let draw_brand = |ui: &mut egui::Ui, page: &mut Page, font_size: f32, with_studio: bool| {
                        let resp = ui
                            .scope_builder(
                                egui::UiBuilder::new().sense(egui::Sense::click()),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = if with_studio { 10.0 } else { 8.0 };
                                        paint_identicon(
                                            ui,
                                            &self.profile.settings.player_name,
                                            18.0,
                                            palette,
                                            nav_alpha_scale,
                                        );
                                        ui.label(
                                            RichText::new("Kayber")
                                                .font(ui_semibold(font_size))
                                                .color(scale_alpha(palette.text_primary, nav_alpha_scale)),
                                        );
                                        if with_studio {
                                            ui.label(
                                                RichText::new("STUDIO")
                                                    .font(mono_medium(10.0))
                                                    .color(scale_alpha(palette.text_muted, nav_alpha_scale)),
                                            );
                                        }
                                    });
                                },
                            )
                            .response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Go to Practice");
                        if resp.clicked() {
                            *page = Page::Practice;
                        }
                    };
                    if !compact_nav {
                        let panel_bottom = ui.max_rect().bottom();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            draw_brand(ui, &mut self.page, 14.0, show_studio);
                            if show_studio {
                                ui.add_space(20.0);
                            } else {
                                ui.add_space(6.0);
                            }
                            draw_nav_tabs(ui, &mut self.page, panel_bottom - 2.0);

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                draw_right_controls(
                                    ui,
                                    &mut self.profile.settings.theme,
                                    &mut self.profile.settings.cyber_fx.sound_enabled,
                                );
                            });
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            draw_brand(ui, &mut self.page, 13.5, false);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                draw_right_controls(
                                    ui,
                                    &mut self.profile.settings.theme,
                                    &mut self.profile.settings.cyber_fx.sound_enabled,
                                );
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            draw_nav_tabs(ui, &mut self.page, 0.0);
                        });
                    }
                });
            });
        if self.page != Page::Practice {
            self.show_lesson_settings = false;
            self.show_deck_armory = false;
            self.inspected_key_cp = None;
        }
        // Subtle hairline bottom border that fades cleanly away during Flight Focus
        let nr = nav_resp.response.rect;
        ui.painter().line_segment(
            [Pos2::new(nr.left(), nr.bottom()), Pos2::new(nr.right(), nr.bottom())],
            Stroke::new(1.0, scale_alpha(palette.border_default(), nav_alpha_scale)),
        );

        // 6. Central Page Content Area (transparent so GPU 3D studio backdrop shines through!)
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(Margin::symmetric(16, 12)))
            .show(ui, |ui| {
                // Global centered unlock banner (visible across Practice, Test, Race; hidden while actively typing!)
                if self.focus_dim < 0.35 {
                    if let Some(banner) = self.unlock_banner.clone() {
                        centered_column(ui, SHELL_MAX_W, |ui| {
                            egui::Frame::new()
                                .fill(with_alpha(palette.accent_primary, 24))
                                .stroke(Stroke::new(1.0, palette.border_focus()))
                                .corner_radius(4.0)
                                .inner_margin(Margin::symmetric(14, 7))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    crate::theme::responsive_bar_with(
                                        ui,
                                        self,
                                        640.0,
                                        |_, ui| {
                                            ui.label(
                                                RichText::new(&banner.message)
                                                    .monospace()
                                                    .strong()
                                                    .size(11.5)
                                                    .color(palette.accent_primary),
                                            );
                                        },
                                        |app, ui, _| {
                                            if ui
                                                .button(RichText::new("DISMISS").monospace().size(10.0))
                                                .clicked()
                                            {
                                                app.unlock_banner = None;
                                            }
                                            for deck in &banner.decks {
                                                if ui
                                                    .button(
                                                        RichText::new(format!(
                                                            "EQUIP {}",
                                                            deck.label().to_uppercase()
                                                        ))
                                                        .monospace()
                                                        .size(10.0)
                                                        .color(palette.accent_primary),
                                                    )
                                                    .clicked()
                                                {
                                                    app.profile.settings.cyber_fx.select_deck(*deck);
                                                    app.unlock_banner = None;
                                                }
                                            }
                                        },
                                    );
                                });
                        });
                        ui.add_space(6.0);
                    }
                }

                match self.page {
                    Page::Practice | Page::TypingTest | Page::Multiplayer => {
                        egui::ScrollArea::vertical()
                            .id_salt(self.page)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                match self.page {
                                    Page::Practice => pages::practice::show(self, ui, palette),
                                    Page::TypingTest => pages::typing_test::show(self, ui, palette),
                                    _ => pages::multiplayer::show(self, ui, palette),
                                }
                                if !self.show_deck_armory && !self.show_lesson_settings {
                                    crate::theme::keyboard_scroll(ui);
                                }
                            });
                    }
                    Page::Profile => pages::profile::show(self, ui, palette),
                    Page::Layouts => pages::layouts::show(self, ui, palette),
                    Page::Studio => pages::studio::show(self, ui, palette),
                    Page::Vault => pages::vault::show(self, ui, palette),
                    Page::HighScores => pages::high_scores::show(self, ui, palette),
                    Page::Help => pages::help::show(self, ui, palette),
                    Page::Account => pages::account::show(self, ui, palette),
                }
            });

        crate::theme::paint_keyboard_focus(ui.ctx(), palette);

        // Auto-hide mouse cursor during play after 1.5s stillness or immediately on typing,
        // applied AFTER all widgets render so hovered buttons/3D deck can't override CursorIcon::None.
        let (pointer_pos, pointer_moved, pointer_down, pointer_interacted, window_focused) =
            ui.ctx().input(|i| {
                let pos = i.pointer.latest_pos();
                let moved = i.pointer.delta().length_sq() > 0.25
                    || match (pos, self.last_pointer_pos) {
                        (Some(a), Some(b)) => a.distance_sq(b) > 0.25,
                        (Some(_), None) => true,
                        _ => false,
                    };
                let down = i.pointer.any_down();
                let interacted = down
                    || i.pointer.any_pressed()
                    || i.pointer.any_released()
                    || i.smooth_scroll_delta.length_sq() > 0.01;
                let focused = i.viewport().focused.unwrap_or(true);
                (pos, moved, down, interacted, focused)
            });
        if pointer_moved || pointer_interacted {
            self.last_pointer_activity_clock = self.clock;
        }
        if pointer_moved || pointer_pos.is_none() {
            self.last_pointer_pos = pointer_pos;
        }
        let in_play = match self.page {
            Page::Practice => !self.show_lesson_settings && !self.show_deck_armory,
            Page::TypingTest => self.test_result.is_none(),
            Page::Multiplayer => self.race.phase != RacePhase::Finished,
            _ => false,
        };
        let any_popup = egui::Popup::is_any_open(ui.ctx());
        if should_auto_hide_cursor(
            in_play,
            window_focused,
            any_popup,
            pointer_down,
            self.clock,
            self.last_pointer_activity_clock,
            self.last_input_clock,
        ) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }

        // Measure true CPU ui+layout+physics frame time & read lock-free 3D KB GL render timings
        let cpu_us = frame_start.elapsed().as_secs_f32() * 1_000_000.0;
        self.cpu_frame_us = self.cpu_frame_us * 0.90 + cpu_us * 0.10;
        let rt = self.keyboard_3d.render_timing();
        let kb_gpu_us = rt.last_frame_to_kb_us.load(Ordering::Relaxed) as f32;
        let gl_draw_us = rt.last_gl_draw_us.load(Ordering::Relaxed) as f32;
        let key_to_kb_raw = rt.last_key_to_kb_us.load(Ordering::Relaxed);
        if key_to_kb_raw > 0 {
            let k_us = key_to_kb_raw as f32;
            self.display_key_to_kb_us = Some(match self.display_key_to_kb_us {
                Some(prev) => prev * 0.72 + k_us * 0.28,
                None => k_us,
            });
        }
        self.perf_display_timer += dt;
        if self.perf_display_timer >= 0.45 {
            self.perf_display_timer = 0.0;
            self.display_cpu_us = self.cpu_frame_us;
            self.display_fps = (1000.0 / self.last_frame_ms.max(0.1)).round();
            if kb_gpu_us > 0.0 {
                self.display_kb_gpu_us = kb_gpu_us;
            }
            if gl_draw_us > 0.0 {
                self.display_gl_draw_us = gl_draw_us;
            }
        }

        #[cfg(target_arch = "wasm32")]
        if self.profile.results.len() != previous_count {
            self.persist_web();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.profile.results.len() > previous_count {
            self.on_desktop_results_added();
        }

        // Smart idle-wake pacing: full refresh while animating/typing, clean idle sleep when settled
        // so Wayland compositor frame callback is clear for instant `<1ms` first-keypress wakeup!
        let continuous = self.needs_continuous_repaint();
        self.was_continuous_repaint = continuous;
        if continuous {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
    }

    fn auto_save_interval(&self) -> Duration {
        // Avoid periodic 30s UI-thread JSON serialization micro-stutters; still persists on exit.
        Duration::from_secs(120)
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = storage;
            self.persist_web();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(json) = self.profile.to_json_compact() {
            storage.set_string(STORAGE_KEY, json);
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        if self.room.is_some() {
            crate::rooms::leave(self);
        }
        self.studio
            .client
            .send(crate::zmk_transport::StudioCommand::Disconnect);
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

#[cfg(not(target_arch = "wasm32"))]
fn default_totem_keymap_path() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    for rel in [
        ".config/totem-overlay/keymap.yaml",
        ".config/keybr-rs/keymap.yaml",
    ] {
        let full = std::path::Path::new(&home).join(rel);
        if full.is_file() {
            return Some(format!("~/{rel}"));
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    path.to_string()
}

/// Format measured latency cleanly (`120us` under 1ms, `1.4ms` at or above 1ms).
pub fn format_latency_us(us: f32) -> String {
    if us < 1000.0 {
        format!("{:.0}us", us.max(0.0))
    } else {
        format!("{:.2}ms", us / 1000.0)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn merge_synced_results(
    existing: &mut Vec<TypingResult>,
    incoming: Vec<TypingResult>,
) -> usize {
    let before = existing.len();
    let mut seen: std::collections::HashSet<i64> =
        existing.iter().map(|r| r.timestamp_ms).collect();
    for r in incoming {
        if (0.0..=1.0).contains(&r.accuracy)
            && r.speed_cpm >= 0.0
            && (0..=253_402_300_799_999).contains(&r.timestamp_ms)
            && seen.insert(r.timestamp_ms)
        {
            existing.push(r);
        }
    }
    existing.sort_by_key(|r| r.timestamp_ms);
    existing.len().saturating_sub(before)
}

const CURSOR_IDLE_HIDE_SEC: f32 = 1.5;

fn should_auto_hide_cursor(
    in_play: bool,
    window_focused: bool,
    any_popup: bool,
    pointer_down: bool,
    clock: f32,
    last_pointer_activity_clock: f32,
    last_input_clock: f32,
) -> bool {
    if !in_play || !window_focused || any_popup || pointer_down {
        return false;
    }
    let idle_hide = (clock - last_pointer_activity_clock) >= CURSOR_IDLE_HIDE_SEC;
    let typed_since_move =
        last_input_clock >= 0.0 && last_input_clock >= last_pointer_activity_clock;
    idle_hide || typed_since_move
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_overflows_only_tabs_that_do_not_fit() {
        let fit = |width| nav_fit(width, 200.0, 0.0, [30.0, 40.0, 30.0, 50.0], 55.0);
        assert_eq!(fit(422.0), (4, 18.0));
        assert_eq!(fit(398.0), (4, 12.0));
        assert_eq!(fit(397.0), (2, 12.0));
        assert_eq!(fit(310.0), (1, 12.0));
        assert_eq!(fit(300.0), (0, 12.0));
    }

    #[test]
    fn typing_test_stops_at_deadline_and_word_tests_use_completion_time() {
        let mut input = TextInput::new("abcdefg", InputConfig::default());
        let timed = TestMode::Timed(15);
        assert!(timed.deadline_ms(&input).is_none());
        for (i, ch) in "abcdef".chars().enumerate() {
            input.append_char(1000.0 + i as f64 * 200.0, ch);
        }
        let end = timed.deadline_ms(&input).unwrap();
        assert_eq!(end, 16_000.0);
        let result = TestMetrics::at(&input, end);
        assert_eq!(result.elapsed_sec, 15.0);
        assert!((result.wpm - 4.8).abs() < 1e-6);
        assert!((result.raw_wpm - 4.8).abs() < 1e-6);
        assert!(TestMode::Words(1).deadline_ms(&input).is_none());
        input.append_char(2400.0, 'g');
        let result = TestMetrics::at(&input, 2400.0);
        assert_eq!(result.elapsed_sec, 1.4);
        assert!((result.wpm - 60.0).abs() < 1e-6);
    }

    #[test]
    fn auto_hide_cursor_hides_on_idle_or_typing_and_reveals_on_pointer_move() {
        // Fresh move, no keystrokes yet: stays visible under 1.5s, hides at >= 1.5s
        assert!(!should_auto_hide_cursor(true, true, false, false, 1.0, 0.2, -10.0));
        assert!(should_auto_hide_cursor(true, true, false, false, 1.7, 0.2, -10.0));

        // Keystroke right after previous frame's mouse move: hides immediately
        assert!(should_auto_hide_cursor(true, true, false, false, 1.02, 1.0, 1.0));

        // Mouse moved on same frame (clock incremented past pre-tick input clock): reveals immediately
        assert!(!should_auto_hide_cursor(true, true, false, false, 1.02, 1.02, 1.0));

        // Never hides outside play surfaces, during popups, mouse drag, or unfocused window
        assert!(!should_auto_hide_cursor(false, true, false, false, 10.0, 0.0, 9.0));
        assert!(!should_auto_hide_cursor(true, false, false, false, 10.0, 0.0, 9.0));
        assert!(!should_auto_hide_cursor(true, true, true, false, 10.0, 0.0, 9.0));
        assert!(!should_auto_hide_cursor(true, true, false, true, 10.0, 0.0, 9.0));
    }

    #[test]
    fn latency_formatter_uses_microseconds_sub_ms_and_milliseconds_above() {
        assert_eq!(format_latency_us(115.4), "115us");
        assert_eq!(format_latency_us(999.0), "999us");
        assert_eq!(format_latency_us(1450.0), "1.45ms");
    }
}
