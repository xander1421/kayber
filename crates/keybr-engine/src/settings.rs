//! Application, lesson, cyberpunk 3D FX, theme, and configurable web ad-slot settings.

use serde::{Deserialize, Serialize};

use crate::corpus::{CodeLanguage, LanguageId};
use crate::keyboard::LayoutId;
use crate::lesson::LessonType;
use crate::text_input::InputConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThemeId {
    Cyberpunk2077,
    ArasakaCrimson,
    NetrunnerMatrix,
    Synthwave84,
    KeybrDark,
    KeybrLight,
    Custom,
}

impl ThemeId {
    pub const ALL: [Self; 7] = [
        Self::Cyberpunk2077,
        Self::ArasakaCrimson,
        Self::NetrunnerMatrix,
        Self::Synthwave84,
        Self::KeybrDark,
        Self::KeybrLight,
        Self::Custom,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Cyberpunk2077 => "Graphite",
            Self::ArasakaCrimson => "Crimson",
            Self::NetrunnerMatrix => "Phosphor",
            Self::Synthwave84 => "Synthwave '84",
            Self::KeybrDark => "Slate Dark",
            Self::KeybrLight => "Alabaster",
            Self::Custom => "Custom",
        }
    }
}

/// User-editable UI surface & accent colors for `ThemeId::Custom` (matching keybr-theme-designer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomThemeColors {
    pub bg_void_rgb: [u8; 3],
    pub panel_bg_rgb: [u8; 3],
    pub accent_primary_rgb: [u8; 3],
    pub accent_secondary_rgb: [u8; 3],
    pub text_primary_rgb: [u8; 3],
}

impl Default for CustomThemeColors {
    fn default() -> Self {
        Self {
            bg_void_rgb: [12, 16, 22],
            panel_bg_rgb: [20, 26, 36],
            accent_primary_rgb: [255, 118, 42],
            accent_secondary_rgb: [64, 214, 232],
            text_primary_rgb: [236, 240, 246],
        }
    }
}

/// Selectable mechanical switch acoustic profiles (pure zero-alloc procedural DSP on native + WebAudio).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SoundProfile {
    #[default]
    PbtThock,
    ClickyBlue,
    SilentLinear,
    Typewriter,
    CyberSynth,
}

impl SoundProfile {
    pub const ALL: [Self; 5] = [
        Self::PbtThock,
        Self::ClickyBlue,
        Self::SilentLinear,
        Self::Typewriter,
        Self::CyberSynth,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::PbtThock => "PBT Thock",
            Self::ClickyBlue => "Clicky Blue",
            Self::SilentLinear => "Silent Linear",
            Self::Typewriter => "Typewriter",
            Self::CyberSynth => "Cyber Synth",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpeedUnit {
    Wpm,
    Cpm,
}

impl SpeedUnit {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wpm => "WPM",
            Self::Cpm => "CPM",
        }
    }

    pub fn format(self, cpm: f64) -> f64 {
        match self {
            Self::Wpm => cpm / 5.0,
            Self::Cpm => cpm,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraPreset {
    CyberdeckIso,
    HeroLow,
    TacticalTop,
    FreeOrbit,
}

impl CameraPreset {
    pub const ALL: [Self; 4] = [
        Self::CyberdeckIso,
        Self::HeroLow,
        Self::TacticalTop,
        Self::FreeOrbit,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::CyberdeckIso => "Cyberdeck 3D",
            Self::HeroLow => "Hero Low-Angle",
            Self::TacticalTop => "Tactical Top",
            Self::FreeOrbit => "Free Orbit",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LessonSettings {
    pub layout: LayoutId,
    #[serde(default)]
    pub language: LanguageId,
    pub lesson_type: LessonType,
    /// Fixed per-letter mastery target in WPM.
    pub target_wpm: f64,
    /// Adapt the practice pace independently of per-letter mastery.
    #[serde(default = "default_true")]
    pub auto_target: bool,
    /// Additional unlocked keys fraction in `[0.0, 1.0]`.
    pub alphabet_size: f64,
    /// Require keys to stay above target speed before unlocking next key.
    pub recover_keys: bool,
    /// Weight letter unlock order by home-row proximity on active layout.
    pub keyboard_order: bool,
    /// Prefer real dictionary words over phonetic pseudo-words in Guided mode (stronger motor chunk transfer).
    pub natural_words: bool,
    /// Lesson length factor in `[0.0, 2.0]` (calibrates ~20-55s WPM-scaled acquisition bursts).
    pub length_factor: f64,
    pub repeat_words: usize,
    pub capitals_ratio: f64,
    pub punctuation_ratio: f64,
    /// Daily practice goal in minutes (default 15m: optimal daily motor-consolidation dose).
    pub daily_goal_minutes: u32,
    pub wordlist_size: usize,
    pub book_index: usize,
    pub code_language: CodeLanguage,
    pub benford_numbers: bool,
    pub custom_text: String,
    pub custom_shuffle: bool,
    pub custom_repeat: bool,
}

fn default_true() -> bool {
    true
}

impl LessonSettings {
    pub fn guided_seconds(&self) -> f64 {
        24.0 + self.length_factor.clamp(0.0, 2.0) * 18.0
    }

    pub fn lesson_chars(&self) -> usize {
        100 + (self.length_factor.clamp(0.0, 2.0) * 100.0).round() as usize
    }

    pub fn mastery_wpm(&self) -> f64 {
        self.target_wpm.clamp(15.0, 140.0)
    }
}

impl Default for LessonSettings {
    fn default() -> Self {
        Self {
            layout: LayoutId::QwertyUs,
            language: LanguageId::English,
            lesson_type: LessonType::Guided,
            target_wpm: 35.0,
            auto_target: true,
            alphabet_size: 0.0,
            recover_keys: true,
            keyboard_order: false,
            natural_words: true,
            length_factor: 0.5,
            repeat_words: 1,
            capitals_ratio: 0.0,
            punctuation_ratio: 0.0,
            daily_goal_minutes: 15,
            wordlist_size: 400,
            book_index: 0,
            code_language: CodeLanguage::Rust,
            benford_numbers: true,
            custom_text: String::new(),
            custom_shuffle: false,
            custom_repeat: true,
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdSlotSettings {
    pub enabled: bool,
    pub top_banner_970x90: bool,
    pub left_sidebar_160x600: bool,
    pub top_slot_id: String,
    pub left_slot_id: String,
    pub provider_script_url: String,
    pub show_placeholder_in_local_mode: bool,
}

#[cfg(target_arch = "wasm32")]
impl Default for AdSlotSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            top_banner_970x90: true,
            left_sidebar_160x600: true,
            top_slot_id: "keybr_728x90_970x90_ATF".to_string(),
            left_slot_id: "keybr_160x600_Left".to_string(),
            provider_script_url: String::new(),
            show_placeholder_in_local_mode: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeckModelId {
    TotemSplit38,
    Corne42,
    Slab60,
    Sweep34,
    Ortho48,
    Sofle58,
    AliceErgo,
    Dactyl2077,
    KeychronK2,
    HyperXOriginsCore,
    MacBookPro,
    KeychronK6,
    KeychronK8,
    KeychronK10,
}

impl DeckModelId {
    pub const ALL: [Self; 14] = [
        Self::TotemSplit38,
        Self::KeychronK2,
        Self::KeychronK6,
        Self::KeychronK8,
        Self::KeychronK10,
        Self::HyperXOriginsCore,
        Self::MacBookPro,
        Self::Corne42,
        Self::Slab60,
        Self::Sweep34,
        Self::Ortho48,
        Self::Sofle58,
        Self::AliceErgo,
        Self::Dactyl2077,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::TotemSplit38 => "Totem Split 38",
            Self::Corne42 => "Corne CRKBD 42",
            Self::KeychronK2 => "Keychron K2",
            Self::KeychronK6 => "Keychron K6",
            Self::KeychronK8 => "Keychron K8",
            Self::KeychronK10 => "Keychron K10",
            Self::HyperXOriginsCore => "HyperX Alloy Origins Core",
            Self::MacBookPro => "MacBook Pro",
            Self::Slab60 => "MK-IV Slab 60%",
            Self::Sweep34 => "Ferris Sweep 34",
            Self::Ortho48 => "Planck Ortho 48",
            Self::Sofle58 => "Sofle RGB 58",
            Self::AliceErgo => "Alice Ergo 65",
            Self::Dactyl2077 => "Dactyl Keywell 2077",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::TotemSplit38 => "38-Key Splayed Split + Thumb Arc + TRRS",
            Self::Corne42 => "42-Key Split + Dual OLED Screens",
            Self::KeychronK2 => "84 keys · 75% ANSI",
            Self::KeychronK6 => "68 keys · 65% ANSI",
            Self::KeychronK8 => "87 keys · Tenkeyless ANSI",
            Self::KeychronK10 => "104 keys · Full-size ANSI",
            Self::HyperXOriginsCore => "87 keys · Tenkeyless ANSI",
            Self::MacBookPro => "Built-in · Low profile",
            Self::Slab60 => "CNC Anodized Titanium 60% Monolith",
            Self::Sweep34 => "34-Key Ultralight Frameless Split",
            Self::Ortho48 => "12x4 Ortholinear Matrix + Hex Bolts",
            Self::Sofle58 => "58-Key Split + Dual Rotary Encoder Knobs",
            Self::AliceErgo => "Angled Gull-Wing Ergonomic Unibody",
            Self::Dactyl2077 => "3D Tented Concave Keywell Cyberdeck",
        }
    }

    pub const fn unlock_requirement_text(self) -> &'static str {
        match self {
            Self::Sweep34 => "4 clean lessons (>=94%) or 40+ WPM x2",
            Self::Ortho48 => "10 clean lessons, 52+ WPM x4, or 9 keys",
            Self::Sofle58 => "20 clean lessons, 60+ WPM (2d), or 13 keys",
            Self::AliceErgo => "35 clean lessons, 70+ WPM (4d), or 18 keys",
            Self::Dactyl2077 => "60 clean lessons, 82+ WPM (7d), or 24 keys",
            _ => "Starter Deck (Unlocked)",
        }
    }

    pub fn meets_milestone(
        self,
        clean_lessons: usize,
        best_clean_wpm: f64,
        unlocked_keys: usize,
        active_days: usize,
    ) -> bool {
        match self {
            Self::Sweep34 => clean_lessons >= 4 || (clean_lessons >= 2 && best_clean_wpm >= 40.0),
            Self::Ortho48 => {
                clean_lessons >= 10
                    || (clean_lessons >= 4 && best_clean_wpm >= 52.0)
                    || unlocked_keys >= 9
            }
            Self::Sofle58 => {
                clean_lessons >= 20
                    || (active_days >= 2 && best_clean_wpm >= 60.0)
                    || unlocked_keys >= 13
            }
            Self::AliceErgo => {
                clean_lessons >= 35
                    || (active_days >= 4 && best_clean_wpm >= 70.0)
                    || unlocked_keys >= 18
            }
            Self::Dactyl2077 => {
                clean_lessons >= 60
                    || (active_days >= 7 && best_clean_wpm >= 82.0)
                    || unlocked_keys >= 24
            }
            _ => true,
        }
    }
}

/// User-customizable per-zone RGB colors for the 3D hardware keyboard.
/// Default matches the user's real GEIGEIGEIST Totem colorway (Charcoal Case + Dusty Teal Alphas
/// + Smoky Plum-Slate Modifiers + Blazing Coral-Red Center Thumb + Dark/Coral Legends).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckColors {
    pub preset_name: String,
    pub use_custom_colors: bool,
    pub case_rgb: [u8; 3],
    pub alpha_rgb: [u8; 3],
    pub modifier_rgb: [u8; 3],
    pub accent_key_rgb: [u8; 3],
    pub alpha_legend_rgb: [u8; 3],
    pub mod_legend_rgb: [u8; 3],
    pub led_rgb: [u8; 3],
}

impl DeckColors {
    /// Default preset modeled directly from the user's real Totem split keyboard photo,
    /// calibrated for WCAG AA+ legend legibility under 3D PBR shading.
    pub fn totem_teal_coral() -> Self {
        Self {
            preset_name: "Totem Teal & Coral".to_string(),
            use_custom_colors: true,
            case_rgb: [28, 30, 36],          // Bead-blasted matte charcoal
            alpha_rgb: [90, 178, 182],       // Vibrant teal PBT alphas
            modifier_rgb: [88, 72, 114],     // Smoky plum-slate PBT mods
            accent_key_rgb: [236, 68, 48],   // Signal coral-red primary thumb
            alpha_legend_rgb: [14, 18, 22],  // Deep obsidian dye-sub legends
            mod_legend_rgb: [244, 240, 250], // High-contrast alabaster legends on plum
            led_rgb: [245, 58, 62],          // Warm crimson indicator LEDs
        }
    }

    pub fn stealth_carbon() -> Self {
        Self {
            preset_name: "Stealth Carbon".to_string(),
            use_custom_colors: true,
            case_rgb: [16, 19, 25],
            alpha_rgb: [28, 32, 41],
            modifier_rgb: [20, 23, 30],
            accent_key_rgb: [255, 107, 26],
            alpha_legend_rgb: [232, 238, 248],
            mod_legend_rgb: [255, 130, 56],
            led_rgb: [56, 232, 255],
        }
    }

    pub fn gmk_laser() -> Self {
        Self {
            preset_name: "GMK Laser 2077".to_string(),
            use_custom_colors: true,
            case_rgb: [22, 18, 42],
            alpha_rgb: [44, 34, 92],
            modifier_rgb: [30, 22, 68],
            accent_key_rgb: [255, 42, 128],
            alpha_legend_rgb: [54, 240, 255],
            mod_legend_rgb: [255, 68, 152],
            led_rgb: [255, 42, 128],
        }
    }

    pub fn dolch_industrial() -> Self {
        Self {
            preset_name: "Dolch Industrial".to_string(),
            use_custom_colors: true,
            case_rgb: [32, 35, 40],
            alpha_rgb: [82, 86, 94],
            modifier_rgb: [46, 50, 56],
            accent_key_rgb: [242, 114, 24],
            alpha_legend_rgb: [240, 243, 248],
            mod_legend_rgb: [242, 140, 52],
            led_rgb: [242, 114, 24],
        }
    }

    pub fn botanical_slate() -> Self {
        Self {
            preset_name: "Botanical Slate".to_string(),
            use_custom_colors: true,
            case_rgb: [26, 36, 32],
            alpha_rgb: [198, 208, 196],
            modifier_rgb: [64, 94, 82],
            accent_key_rgb: [118, 166, 134],
            alpha_legend_rgb: [28, 44, 38],
            mod_legend_rgb: [220, 232, 220],
            led_rgb: [118, 220, 156],
        }
    }

    pub fn matrix_phosphor() -> Self {
        Self {
            preset_name: "Matrix Phosphor".to_string(),
            use_custom_colors: true,
            case_rgb: [10, 18, 14],
            alpha_rgb: [18, 30, 24],
            modifier_rgb: [14, 24, 18],
            accent_key_rgb: [16, 228, 126],
            alpha_legend_rgb: [42, 255, 148],
            mod_legend_rgb: [140, 255, 196],
            led_rgb: [16, 238, 132],
        }
    }

    pub fn all_presets() -> [Self; 6] {
        [
            Self::totem_teal_coral(),
            Self::stealth_carbon(),
            Self::gmk_laser(),
            Self::dolch_industrial(),
            Self::botanical_slate(),
            Self::matrix_phosphor(),
        ]
    }
}

impl Default for DeckColors {
    fn default() -> Self {
        Self::totem_teal_coral()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CyberFxSettings {
    pub gpu_shader_bg: bool,
    pub fx_intensity: f32,
    pub particles: bool,
    pub shockwaves: bool,
    pub camera_recoil: bool,
    pub error_glitch: bool,
    pub finger_guides: bool,
    pub show_heatmap_on_deck: bool,
    pub sound_enabled: bool,
    #[serde(default)]
    pub sound_profile: SoundProfile,
    pub camera_preset: CameraPreset,
    #[serde(default = "default_deck_model")]
    pub deck_model: DeckModelId,
    #[serde(default = "default_true")]
    pub auto_detect_keyboard: bool,
    #[serde(skip)]
    pub detected_deck: Option<DeckModelId>,
    #[serde(default)]
    pub deck_colors: DeckColors,
    /// Calmly dim peripheral chrome & freeze flickering metrics while actively typing.
    #[serde(default = "default_true")]
    pub flight_focus: bool,
    /// Show optional 10s wakeful micro-consolidation rest overlay after lessons (opt-in).
    #[serde(default)]
    pub post_lesson_rest: bool,
    /// Fade target reticle/glow as key confidence climbs (anti-crutch proprioceptive training).
    #[serde(default = "default_true")]
    pub adaptive_scaffolding: bool,
    /// Fade legends on mastered keys into stealth blank caps (snaps back on error).
    #[serde(default)]
    pub mastery_blank_caps: bool,
}

fn default_deck_model() -> DeckModelId {
    DeckModelId::TotemSplit38
}

impl CyberFxSettings {
    pub fn active_deck(&self) -> DeckModelId {
        if self.auto_detect_keyboard {
            self.detected_deck.unwrap_or(self.deck_model)
        } else {
            self.deck_model
        }
    }

    pub fn select_deck(&mut self, deck: DeckModelId) {
        self.deck_model = deck;
        self.auto_detect_keyboard = false;
    }
}

impl Default for CyberFxSettings {
    fn default() -> Self {
        Self {
            gpu_shader_bg: true,
            fx_intensity: 0.72,
            particles: false,
            shockwaves: false,
            camera_recoil: false,
            error_glitch: false,
            finger_guides: true,
            show_heatmap_on_deck: false,
            sound_enabled: true,
            sound_profile: SoundProfile::PbtThock,
            camera_preset: CameraPreset::CyberdeckIso,
            deck_model: DeckModelId::TotemSplit38,
            auto_detect_keyboard: true,
            detected_deck: None,
            deck_colors: DeckColors::totem_teal_coral(),
            flight_focus: true,
            post_lesson_rest: false,
            adaptive_scaffolding: true,
            mastery_blank_caps: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub player_name: String,
    pub theme: ThemeId,
    #[serde(default)]
    pub custom_theme: CustomThemeColors,
    pub speed_unit: SpeedUnit,
    pub lesson: LessonSettings,
    pub input: InputConfig,
    pub cyber_fx: CyberFxSettings,
    #[cfg(target_arch = "wasm32")]
    #[serde(default)]
    pub ads: AdSlotSettings,
    pub bot_race_wpm: f64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            player_name: "Typist".to_string(),
            theme: ThemeId::Cyberpunk2077,
            custom_theme: CustomThemeColors::default(),
            speed_unit: SpeedUnit::Wpm,
            lesson: LessonSettings::default(),
            input: InputConfig::default(),
            cyber_fx: CyberFxSettings::default(),
            #[cfg(target_arch = "wasm32")]
            ads: AdSlotSettings::default(),
            bot_race_wpm: 55.0,
        }
    }
}
