//! Local profile persistence container (JSON + compact `.kbr` binary results).

use serde::{Deserialize, Serialize};

use crate::keyboard::LayoutId;
use crate::keymap::CustomKeymap;
use crate::race::GhostReplay;
use crate::result::{HabitSummary, TextKind, TypingResult, build_daily_buckets_local};
use crate::settings::{AppSettings, DeckModelId};

pub const CURRENT_SCHEMA_VERSION: u32 = 2;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HighScoreEntry {
    pub timestamp_ms: i64,
    pub player_name: String,
    pub layout: LayoutId,
    pub mode: TextKind,
    pub wpm: f64,
    pub accuracy: f64,
    pub score: f64,
    pub length: u32,
    #[serde(default)]
    pub consistency: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileState {
    /// Persisted profile schema version (`0` = legacy `e705e06` profile before migration).
    #[serde(default)]
    pub schema_version: u32,
    pub settings: AppSettings,
    pub results: Vec<TypingResult>,
    pub high_scores: Vec<HighScoreEntry>,
    pub book_word_cursor: usize,
    pub custom_word_cursor: usize,
    pub best_ghost: Option<GhostReplay>,
    #[serde(default)]
    pub unlocked_decks: Vec<DeckModelId>,
    #[serde(default)]
    pub sandbox_unlock_all_decks: bool,
    /// Optional user-loaded multi-layer keymap (`keymap-drawer` YAML or ZMK `.keymap`).
    #[serde(default)]
    pub custom_keymap: Option<CustomKeymap>,
    /// Native file path to reload `custom_keymap` from (auto-discovers `~/.config/totem-overlay/keymap.yaml`).
    #[serde(default)]
    pub keymap_path: String,
    /// Enable/disable the loaded multi-layer keymap overlay on the 3D deck.
    #[serde(default = "default_true")]
    pub keymap_enabled: bool,
}

impl Default for ProfileState {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            settings: AppSettings::default(),
            results: Vec::new(),
            high_scores: Vec::new(),
            book_word_cursor: 0,
            custom_word_cursor: 0,
            best_ghost: None,
            unlocked_decks: Vec::new(),
            sandbox_unlock_all_decks: false,
            custom_keymap: None,
            keymap_path: String::new(),
            keymap_enabled: true,
        }
    }
}

impl ProfileState {
    /// One-time migration for persisted profiles from earlier releases.
    /// Upgrades legacy `schema_version == 0` profiles that stored `natural_words: false`
    /// from the initial commit before real-words became the default.
    pub fn migrate(&mut self) -> bool {
        if self.schema_version >= CURRENT_SCHEMA_VERSION {
            return false;
        }
        if self.schema_version == 0 {
            self.settings.lesson.natural_words = true;
        }
        self.schema_version = CURRENT_SCHEMA_VERSION;
        true
    }

    pub fn active_keymap(&self) -> Option<&CustomKeymap> {
        if self.keymap_enabled {
            self.custom_keymap.as_ref()
        } else {
            None
        }
    }
    pub fn best_wpm(&self) -> f64 {
        self.results
            .iter()
            .map(|r| r.wpm())
            .fold(0.0f64, f64::max)
    }

    /// Clean progression stats `(clean_lessons, best_clean_wpm, active_days)` gated by `accuracy >= 0.94`.
    pub fn clean_milestone_stats(&self) -> (usize, f64, usize) {
        let mut clean_lessons = 0usize;
        let mut best_clean_wpm = 0.0f64;
        for r in &self.results {
            if r.accuracy >= 0.94 && r.length >= 10 && r.time_ms >= 1000 {
                clean_lessons += 1;
                best_clean_wpm = best_clean_wpm.max(r.wpm());
            }
        }
        let active_days = build_daily_buckets_local(&self.results, 0).len();
        (clean_lessons, best_clean_wpm, active_days)
    }

    pub fn is_deck_unlocked(&self, deck: DeckModelId, unlocked_keys: usize) -> bool {
        if self.sandbox_unlock_all_decks {
            return true;
        }
        if self.unlocked_decks.contains(&deck) {
            return true;
        }
        let (clean_lessons, best_clean_wpm, active_days) = self.clean_milestone_stats();
        deck.meets_milestone(clean_lessons, best_clean_wpm, unlocked_keys, active_days)
    }

    /// Evaluate accuracy-gated typing milestones and permanently unlock newly earned 3D decks.
    pub fn evaluate_deck_unlocks(&mut self, unlocked_keys: usize) -> Vec<DeckModelId> {
        let mut newly = Vec::new();
        let (clean_lessons, best_clean_wpm, active_days) = self.clean_milestone_stats();
        for deck in DeckModelId::ALL {
            if deck.meets_milestone(0, 0.0, 0, 0) {
                continue;
            }
            if !self.unlocked_decks.contains(&deck)
                && deck.meets_milestone(clean_lessons, best_clean_wpm, unlocked_keys, active_days)
            {
                self.unlocked_decks.push(deck);
                newly.push(deck);
            }
        }
        newly
    }

    pub fn record_result(&mut self, result: TypingResult) {
        self.record_result_with_consistency(result, None);
    }

    pub fn record_result_with_consistency(&mut self, result: TypingResult, consistency: Option<f64>) {
        let entry = HighScoreEntry {
            timestamp_ms: result.timestamp_ms,
            player_name: self.settings.player_name.clone(),
            layout: result.layout,
            mode: result.text_kind,
            wpm: result.wpm(),
            accuracy: result.accuracy,
            score: result.score,
            length: result.length,
            consistency,
        };
        self.high_scores.push(entry);
        self.high_scores.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if self.high_scores.len() > 250 {
            self.high_scores.truncate(250);
        }
        self.results.push(result);
    }

    /// Delete one recorded lesson by its timestamp (and remove matching HighScoreEntry)
    /// so users can remove interrupted/outlier sessions without wiping their profile.
    pub fn delete_result_by_timestamp(&mut self, timestamp_ms: i64) -> bool {
        self.take_result_by_timestamp(timestamp_ms).is_some()
    }

    /// Remove and return `(original_index, TypingResult)` for undoable single-row deletion.
    pub fn take_result_by_timestamp(&mut self, timestamp_ms: i64) -> Option<(usize, TypingResult)> {
        let pos = self.results.iter().rposition(|r| r.timestamp_ms == timestamp_ms)?;
        let removed = self.results.remove(pos);
        if let Some(hs_pos) = self.high_scores.iter().position(|h| h.timestamp_ms == timestamp_ms) {
            self.high_scores.remove(hs_pos);
        }
        Some((pos, removed))
    }

    /// Re-insert a previously removed `TypingResult` at its original index (and restore high score).
    pub fn restore_deleted_result(&mut self, original_index: usize, result: TypingResult) {
        let entry = HighScoreEntry {
            timestamp_ms: result.timestamp_ms,
            player_name: self.settings.player_name.clone(),
            layout: result.layout,
            mode: result.text_kind,
            wpm: result.wpm(),
            accuracy: result.accuracy,
            score: result.score,
            length: result.length,
            consistency: None,
        };
        self.high_scores.push(entry);
        self.high_scores.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if self.high_scores.len() > 250 {
            self.high_scores.truncate(250);
        }
        let idx = original_index.min(self.results.len());
        self.results.insert(idx, result);
    }

    pub fn results_for_layout(&self, layout: LayoutId) -> Vec<TypingResult> {
        self.results
            .iter()
            .filter(|r| r.layout == layout)
            .cloned()
            .collect()
    }

    /// Guided curriculum results only (`Generated | Natural`) so Typing Test / Cyber-Race
    /// never accidentally bypass progressive key unlocking.
    pub fn guided_results_for_layout(&self, layout: LayoutId) -> Vec<TypingResult> {
        self.results
            .iter()
            .filter(|r| {
                r.layout == layout
                    && matches!(r.text_kind, TextKind::Generated | TextKind::Natural)
            })
            .cloned()
            .collect()
    }

    /// Daily goal progress in `[0.0, +inf)` for UTC day (backward-compatible helper).
    pub fn daily_goal_progress(&self, now_unix_ms: i64) -> (f64, u64) {
        self.daily_goal_progress_local(now_unix_ms, 0)
    }

    /// Daily goal progress using local timezone offset in milliseconds.
    pub fn daily_goal_progress_local(&self, now_unix_ms: i64, tz_offset_ms: i64) -> (f64, u64) {
        let h = self.habit_summary(now_unix_ms, tz_offset_ms);
        (h.today_ratio, h.today_ms)
    }

    pub fn habit_summary(&self, now_unix_ms: i64, tz_offset_ms: i64) -> HabitSummary {
        HabitSummary::from_results(
            &self.results,
            self.settings.lesson.daily_goal_minutes,
            now_unix_ms,
            tz_offset_ms,
        )
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    /// Compact single-line JSON for fast low-overhead background/exit persistence.
    pub fn to_json_compact(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|e| e.to_string())
    }

    pub fn from_json(data: &str) -> Result<Self, String> {
        let mut p: Self = serde_json::from_str(data).map_err(|e| e.to_string())?;
        p.migrate();
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{CharSample, Histogram};

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn desktop_drops_legacy_ads_and_keeps_progress() {
        let mut profile = ProfileState::default();
        profile.results.push(dummy_result(200.0, 0.98, 0));
        let mut legacy = serde_json::to_value(&profile).unwrap();
        legacy["settings"]["ads"] = serde_json::json!({"enabled": true, "show_desktop_preview": true});

        let loaded = ProfileState::from_json(&legacy.to_string()).unwrap();
        let saved = serde_json::to_value(loaded).unwrap();
        assert_eq!(saved["results"], legacy["results"]);
        assert!(saved["settings"].get("ads").is_none());
    }

    fn dummy_result(speed_cpm: f64, accuracy: f64, day_offset: i64) -> TypingResult {
        TypingResult {
            layout: LayoutId::QwertyUs,
            text_kind: TextKind::Generated,
            timestamp_ms: 1_700_000_000_000 + day_offset * 86_400_000,
            length: 100,
            time_ms: 20_000,
            errors: if accuracy < 0.94 { 15 } else { 0 },
            complexity: 6,
            speed_cpm,
            accuracy,
            score: 500.0,
            histogram: Histogram {
                samples: vec![CharSample {
                    code_point: 'e' as u32,
                    hit_count: 20,
                    miss_count: 0,
                    time_to_type_ms: 150.0,
                }],
            },
            confusions: vec![],
            bigrams: vec![],
        }
    }

    #[test]
    fn default_keyboard_and_manual_override() {
        let mut profile = ProfileState::default();
        let fx = &mut profile.settings.cyber_fx;
        assert_eq!(fx.active_deck(), DeckModelId::KeychronK2);
        fx.detected_deck = Some(DeckModelId::KeychronK10);
        assert_eq!(fx.active_deck(), DeckModelId::KeychronK10);
        fx.select_deck(DeckModelId::TotemSplit38);
        assert_eq!(fx.active_deck(), DeckModelId::TotemSplit38);
    }

    #[test]
    fn deck_unlocks_progress_from_real_typing_milestones() {
        let mut p = ProfileState::default();
        assert!(p.is_deck_unlocked(DeckModelId::TotemSplit38, 6));
        assert!(p.is_deck_unlocked(DeckModelId::Corne42, 6));
        assert!(p.is_deck_unlocked(DeckModelId::Slab60, 6));
        for deck in [DeckModelId::KeychronK2, DeckModelId::KeychronK6,
                     DeckModelId::KeychronK8, DeckModelId::KeychronK10] {
            assert!(DeckModelId::ALL.contains(&deck));
            assert!(p.is_deck_unlocked(deck, 6));
        }
        assert!(!p.is_deck_unlocked(DeckModelId::Sweep34, 6));

        // Sloppy high-WPM spam (<94% accuracy) must NOT unlock anything!
        p.record_result(dummy_result(450.0, 0.80, 0));
        p.record_result(dummy_result(450.0, 0.80, 1));
        assert!(p.evaluate_deck_unlocks(6).is_empty());

        // 2 clean 46 WPM lessons unlock Sweep34
        p.record_result(dummy_result(230.0, 0.98, 0));
        p.record_result(dummy_result(230.0, 0.97, 0));
        assert_eq!(p.evaluate_deck_unlocks(6), vec![DeckModelId::Sweep34]);

        // 2 more clean 56 WPM lessons (4 total) unlock Ortho48
        p.record_result(dummy_result(280.0, 0.98, 1));
        p.record_result(dummy_result(280.0, 0.98, 1));
        assert_eq!(p.evaluate_deck_unlocks(6), vec![DeckModelId::Ortho48]);

        // Unlocking 13 keys unlocks Sofle58
        assert_eq!(p.evaluate_deck_unlocks(13), vec![DeckModelId::Sofle58]);
    }

    #[test]
    fn delete_result_removes_from_history_and_high_scores() {
        let mut p = ProfileState::default();
        let r1 = dummy_result(220.0, 0.98, 0);
        let ts1 = r1.timestamp_ms;
        let r2 = dummy_result(300.0, 0.99, 1);
        p.record_result(r1);
        p.record_result(r2);
        assert_eq!(p.results.len(), 2);
        assert_eq!(p.high_scores.len(), 2);

        assert!(p.delete_result_by_timestamp(ts1));
        assert_eq!(p.results.len(), 1);
        assert_eq!(p.high_scores.len(), 1);
        assert!(!p.delete_result_by_timestamp(ts1));
    }

    #[test]
    fn multi_language_models_adapt_diacritics_to_layout() {
        let us = crate::keyboard::KeyboardLayout::build(LayoutId::QwertyUs);
        let de = crate::keyboard::KeyboardLayout::build(LayoutId::QwertzDe);
        let fr = crate::keyboard::KeyboardLayout::build(LayoutId::AzertyFr);

        let de_on_us = crate::build_model_for_language(crate::corpus::LanguageId::German, Some(&us));
        assert!(de_on_us.letters.iter().all(|l| us.find_char(l.ch).is_some()));

        let de_on_qwertz = crate::build_model_for_language(crate::corpus::LanguageId::German, Some(&de));
        assert!(de_on_qwertz.letters.iter().any(|l| l.ch == 'ü' || l.ch == 'ö' || l.ch == 'ä'));
        assert!(de_on_qwertz.letters.iter().all(|l| de.find_char(l.ch).is_some()));

        let fr_on_azerty = crate::build_model_for_language(crate::corpus::LanguageId::French, Some(&fr));
        assert!(fr_on_azerty.letters.iter().any(|l| l.ch == 'é' || l.ch == 'è'));
        assert!(fr_on_azerty.letters.iter().all(|l| fr.find_char(l.ch).is_some()));
    }

    #[test]
    fn legacy_profile_migrates_natural_words_once_and_preserves_future_opt_out() {
        let mut legacy = ProfileState::default();
        legacy.schema_version = 0;
        legacy.settings.lesson.natural_words = false;
        let json = legacy.to_json_pretty().unwrap();

        let loaded = ProfileState::from_json(&json).unwrap();
        assert_eq!(loaded.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(loaded.settings.lesson.natural_words);

        // Once migrated to v2, an explicit user opt-out must persist.
        let mut opted_out = loaded;
        opted_out.settings.lesson.natural_words = false;
        let json2 = opted_out.to_json_pretty().unwrap();
        let reloaded = ProfileState::from_json(&json2).unwrap();
        assert!(!reloaded.settings.lesson.natural_words);
    }
}
