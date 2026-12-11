//! Local profile persistence container (JSON + compact `.kbr` binary results).

use serde::{Deserialize, Serialize};

use crate::keyboard::LayoutId;
use crate::race::GhostReplay;
use crate::result::{TextKind, TypingResult};
use crate::settings::AppSettings;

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
}

impl ProfileState {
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
