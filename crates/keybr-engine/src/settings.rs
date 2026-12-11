//! Application, lesson, cyberpunk 3D FX, theme, and configurable web ad-slot settings.

use serde::{Deserialize, Serialize};

use crate::corpus::CodeLanguage;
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
}

impl ThemeId {
    pub const ALL: [Self; 6] = [
        Self::Cyberpunk2077,
        Self::ArasakaCrimson,
        Self::NetrunnerMatrix,
        Self::Synthwave84,
        Self::KeybrDark,
        Self::KeybrLight,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Cyberpunk2077 => "Cyberpunk 2077",
            Self::ArasakaCrimson => "Arasaka Crimson",
            Self::NetrunnerMatrix => "Netrunner Matrix",
            Self::Synthwave84 => "Synthwave '84",
            Self::KeybrDark => "Keybr Dark",
            Self::KeybrLight => "Keybr Light",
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
    pub lesson_type: LessonType,
    /// Target speed in WPM (`default = 35.0`, matching keybr.com).
    pub target_wpm: f64,
    /// Additional unlocked keys fraction in `[0.0, 1.0]`.
    pub alphabet_size: f64,
    /// Require keys to stay above target speed before unlocking next key.
    pub recover_keys: bool,
    /// Weight letter unlock order by home-row proximity on active layout.
    pub keyboard_order: bool,
    /// Prefer dictionary words over phonetic pseudo-words in Guided mode.
    pub natural_words: bool,
    /// Lesson length factor in `[0.0, 2.0]` (`100 + factor * 100` chars).
    pub length_factor: f64,
    pub repeat_words: usize,
    pub capitals_ratio: f64,
    pub punctuation_ratio: f64,
    /// Daily practice goal in minutes.
    pub daily_goal_minutes: u32,
    pub wordlist_size: usize,
    pub book_index: usize,
    pub code_language: CodeLanguage,
    pub benford_numbers: bool,
    pub custom_text: String,
    pub custom_shuffle: bool,
    pub custom_repeat: bool,
}

impl Default for LessonSettings {
    fn default() -> Self {
        Self {
            layout: LayoutId::QwertyUs,
            lesson_type: LessonType::Guided,
            target_wpm: 35.0,
            alphabet_size: 0.0,
            recover_keys: true,
            keyboard_order: false,
            natural_words: false,
            length_factor: 0.5,
            repeat_words: 1,
            capitals_ratio: 0.0,
            punctuation_ratio: 0.0,
            daily_goal_minutes: 30,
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

/// Configurable ad banner slots matching keybr.com's layout (`970x90` top + `160x600` left).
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

impl Default for AdSlotSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            top_banner_970x90: true,
            left_sidebar_160x600: true,
            top_slot_id: "keybr_728x90_970x90_ATF".to_string(),
            left_slot_id: "keybr_160x600_Left".to_string(),
            provider_script_url: String::new(),
            show_placeholder_in_local_mode: true,
        }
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
    pub camera_preset: CameraPreset,
}

impl Default for CyberFxSettings {
    fn default() -> Self {
        Self {
            gpu_shader_bg: true,
            fx_intensity: 0.85,
            particles: true,
            shockwaves: true,
            camera_recoil: true,
            error_glitch: true,
            finger_guides: true,
            show_heatmap_on_deck: true,
            sound_enabled: true,
            camera_preset: CameraPreset::CyberdeckIso,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub player_name: String,
    pub theme: ThemeId,
    pub speed_unit: SpeedUnit,
    pub lesson: LessonSettings,
    pub input: InputConfig,
    pub cyber_fx: CyberFxSettings,
    pub ads: AdSlotSettings,
    pub bot_race_wpm: f64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            player_name: "NETRUNNER".to_string(),
            theme: ThemeId::Cyberpunk2077,
            speed_unit: SpeedUnit::Wpm,
            lesson: LessonSettings::default(),
            input: InputConfig::default(),
            cyber_fx: CyberFxSettings::default(),
            ads: AdSlotSettings::default(),
            bot_race_wpm: 55.0,
        }
    }
}
