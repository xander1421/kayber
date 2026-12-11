//! Local profile persistence container (JSON + compact `.kbr` binary results).

use serde::{Deserialize, Serialize};

use crate::keyboard::LayoutId;
use crate::race::GhostReplay;
use crate::result::{TextKind, TypingResult};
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

    pub fn is_deck_unlocked(&self, deck: DeckModelId, unlocked_keys: usize) -> bool {
        if self.sandbox_unlock_all_decks {
            return true;
        }
        if self.unlocked_decks.contains(&deck) {
            return true;
        }
        deck.meets_milestone(self.results.len(), self.best_wpm(), unlocked_keys)
    }

    /// Evaluate typing progression milestones and permanently unlock any newly earned 3D decks.
    /// Returns the list of newly unlocked decks for HUD notification.
    pub fn evaluate_deck_unlocks(&mut self, unlocked_keys: usize) -> Vec<DeckModelId> {
        let mut newly = Vec::new();
        let lessons = self.results.len();
        let best = self.best_wpm();
        for deck in DeckModelId::ALL {
            if matches!(
                deck,
                DeckModelId::TotemSplit38 | DeckModelId::Corne42 | DeckModelId::Slab60
            ) {
                continue;
            }
            if !self.unlocked_decks.contains(&deck) && deck.meets_milestone(lessons, best, unlocked_keys) {
                self.unlocked_decks.push(deck);
                newly.push(deck);
            }
        }
        newly
    }
    pub fn record_result(&mut self, result: TypingResult) {
        let entry = HighScoreEntry {
            timestamp_ms: result.timestamp_ms,
            player_name: self.settings.player_name.clone(),
            layout: result.layout,
            mode: result.text_kind,
            wpm: result.wpm(),
            accuracy: result.accuracy,
            score: result.score,
            length: result.length,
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

    /// Daily goal progress in `[0.0, +inf)` for the current UTC day.
    pub fn daily_goal_progress(&self, now_unix_ms: i64) -> (f64, u64) {
        let today = now_unix_ms.div_euclid(86_400_000);
        let today_ms: u64 = self
            .results
            .iter()
            .filter(|r| r.timestamp_ms.div_euclid(86_400_000) == today)
            .map(|r| r.time_ms as u64)
            .sum();
        let goal_min = self.settings.lesson.daily_goal_minutes;
        let ratio = if goal_min > 0 {
            (today_ms as f64) / 60_000.0 / (goal_min as f64)
        } else {
            0.0
        };
        (ratio, today_ms)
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

    fn dummy_result(speed_cpm: f64) -> TypingResult {
        TypingResult {
            layout: LayoutId::QwertyUs,
            text_kind: TextKind::Generated,
            timestamp_ms: 1_700_000_000_000,
            length: 100,
            time_ms: 20_000,
            errors: 0,
            complexity: 6,
            speed_cpm,
            accuracy: 1.0,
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
        }
    }

    #[test]
    fn deck_unlocks_progress_from_real_typing_milestones() {
        let mut p = ProfileState::default();
        assert!(p.is_deck_unlocked(DeckModelId::TotemSplit38, 6));
        assert!(p.is_deck_unlocked(DeckModelId::Corne42, 6));
        assert!(p.is_deck_unlocked(DeckModelId::Slab60, 6));
        assert!(!p.is_deck_unlocked(DeckModelId::Sweep34, 6));
        assert!(!p.is_deck_unlocked(DeckModelId::Ortho48, 6));
        assert!(!p.is_deck_unlocked(DeckModelId::Sofle58, 6));
        assert!(!p.is_deck_unlocked(DeckModelId::AliceErgo, 6));
        assert!(!p.is_deck_unlocked(DeckModelId::Dactyl2077, 6));

        // 46 WPM (230 CPM) unlocks Sweep34 and Ortho48
        p.record_result(dummy_result(230.0));
        let newly = p.evaluate_deck_unlocks(6);
        assert_eq!(newly, vec![DeckModelId::Sweep34, DeckModelId::Ortho48]);
        assert!(p.is_deck_unlocked(DeckModelId::Ortho48, 6));
        assert!(!p.is_deck_unlocked(DeckModelId::Sofle58, 6));

        // 82 WPM (410 CPM) unlocks Sofle58, AliceErgo, and Dactyl2077
        p.record_result(dummy_result(410.0));
        let newly2 = p.evaluate_deck_unlocks(6);
        assert_eq!(
            newly2,
            vec![DeckModelId::Sofle58, DeckModelId::AliceErgo, DeckModelId::Dactyl2077]
        );
    }
}
