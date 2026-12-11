//! Local profile persistence container (JSON + compact `.kbr` binary results).

use serde::{Deserialize, Serialize};

use crate::keyboard::LayoutId;
use crate::race::GhostReplay;
use crate::result::{HabitSummary, TextKind, TypingResult, build_daily_buckets_local};
use crate::settings::{AppSettings, DeckModelId};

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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileState {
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
}

impl ProfileState {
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
            if matches!(
                deck,
                DeckModelId::TotemSplit38 | DeckModelId::Corne42 | DeckModelId::Slab60
            ) {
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

    pub fn from_json(data: &str) -> Result<Self, String> {
        serde_json::from_str(data).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{CharSample, Histogram};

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
    fn deck_unlocks_progress_from_real_typing_milestones() {
        let mut p = ProfileState::default();
        assert!(p.is_deck_unlocked(DeckModelId::TotemSplit38, 6));
        assert!(p.is_deck_unlocked(DeckModelId::Corne42, 6));
        assert!(p.is_deck_unlocked(DeckModelId::Slab60, 6));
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
}
