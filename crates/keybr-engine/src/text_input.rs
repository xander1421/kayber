//! Zero-allocation-hot-path typing input state machine.
//! Supports stop-on-error, forgiving 3-char lookahead recovery (replaced & skipped chars),
//! space-skips-words, garbage buffer, backspace/word-backspace, and per-keystroke confusion tracking.

use serde::{Deserialize, Serialize};

const RECOVER_LOOKAHEAD: usize = 3;
const MAX_GARBAGE_BUFFER: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Feedback {
    Succeeded,
    Recovered,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharState {
    Pending,
    Cursor,
    Hit,
    Miss,
    Garbage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayChar {
    pub ch: char,
    pub state: CharState,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Step {
    pub timestamp_ms: f64,
    pub code_point: u32,
    pub time_to_type_ms: f64,
    pub typo: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct InputConfig {
    pub stop_on_error: bool,
    pub forgive_errors: bool,
    pub space_skips_words: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            stop_on_error: false,
            forgive_errors: true,
            space_skips_words: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct GarbageEntry {
    ch: char,
    timestamp_ms: f64,
    time_to_type_ms: f64,
}

/// Real-time typing session state machine.
#[derive(Debug, Clone)]
pub struct TextInput {
    target: Vec<char>,
    pub config: InputConfig,
    steps: Vec<Step>,
    garbage: Vec<GarbageEntry>,
    typo_active: bool,
    last_keystroke_ms: Option<f64>,
    pub total_keystrokes: usize,
    pub total_errors: usize,
    pub current_streak: usize,
    pub best_streak: usize,
    /// `(expected, actual)` pairs recorded on every typo for confusion matrix analytics.
    pub confusions: Vec<(char, char)>,
}

impl TextInput {
    pub fn new(text: &str, config: InputConfig) -> Self {
        Self {
            target: text.chars().collect(),
            config,
            steps: Vec::with_capacity(text.len()),
            garbage: Vec::new(),
            typo_active: false,
            last_keystroke_ms: None,
            total_keystrokes: 0,
            total_errors: 0,
            current_streak: 0,
            best_streak: 0,
            confusions: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.steps.clear();
        self.garbage.clear();
        self.typo_active = false;
        self.last_keystroke_ms = None;
        self.total_keystrokes = 0;
        self.total_errors = 0;
        self.current_streak = 0;
        self.best_streak = 0;
        self.confusions.clear();
    }

    pub fn len(&self) -> usize {
        self.target.len()
    }

    pub fn is_empty(&self) -> bool {
        self.target.is_empty()
    }

    pub fn pos(&self) -> usize {
        self.steps.len()
    }

    pub fn completed(&self) -> bool {
        self.steps.len() >= self.target.len()
    }

    pub fn expected_char(&self) -> Option<char> {
        self.target.get(self.pos()).copied()
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub fn has_error_state(&self) -> bool {
        self.typo_active || !self.garbage.is_empty()
    }

    pub fn progress_ratio(&self) -> f32 {
        if self.target.is_empty() {
            1.0
        } else {
            (self.steps.len() as f32) / (self.target.len() as f32)
        }
    }

    /// Compute instantaneous elapsed ms from first keystroke to `now_ms`.
    pub fn elapsed_ms(&self, now_ms: f64) -> f64 {
        match self.steps.first() {
            Some(first) => (now_ms - first.timestamp_ms).max(0.0),
            None => 0.0,
        }
    }

    /// Live WPM computed from real elapsed time since the first keystroke.
    pub fn live_wpm(&self, now_ms: f64) -> f64 {
        let elapsed = self.elapsed_ms(now_ms);
        if self.steps.len() < 2 || elapsed < 200.0 {
            return 0.0;
        }
        let cpm = (self.steps.len() as f64) / (elapsed / 1000.0) * 60.0;
        cpm / 5.0
    }

    /// Live accuracy in `[0.0, 1.0]`.
    pub fn live_accuracy(&self) -> f64 {
        if self.steps.is_empty() {
            return 1.0;
        }
        let misses = self.steps.iter().filter(|s| s.typo).count();
        (self.steps.len().saturating_sub(misses) as f64) / (self.steps.len() as f64)
    }

    /// Backspace one garbage character (or mark typo if none).
    pub fn clear_char(&mut self) -> Feedback {
        if self.garbage.pop().is_some() {
            if self.garbage.is_empty() {
                self.typo_active = true;
            }
        } else {
            self.typo_active = true;
        }
        Feedback::Succeeded
    }

    /// Ctrl+Backspace: clear garbage and rewind current partial word.
    pub fn clear_word(&mut self) -> Feedback {
        self.garbage.clear();
        while !self.steps.is_empty() && self.target[self.steps.len() - 1] != ' ' {
            self.steps.pop();
        }
        self.typo_active = true;
        self.current_streak = 0;
        Feedback::Succeeded
    }

    /// Process a typed character at monotonic timestamp `timestamp_ms`.
    pub fn append_char(&mut self, timestamp_ms: f64, ch: char) -> Feedback {
        if self.completed() {
            return Feedback::Succeeded;
        }

        let dt = match self.last_keystroke_ms {
            Some(prev) => (timestamp_ms - prev).max(0.0),
            None => 0.0,
        };
        self.last_keystroke_ms = Some(timestamp_ms);
        self.total_keystrokes += 1;

        let expected = self.target[self.pos()];

        // Space-skips-words rule
        if expected != ' ' && ch == ' ' {
            if self.config.space_skips_words
                && ((self.pos() > 0 && self.target[self.pos() - 1] != ' ') || self.typo_active)
            {
                self.skip_word(timestamp_ms);
                self.current_streak = 0;
                return Feedback::Recovered;
            }
            if self.garbage.is_empty() && !self.typo_active {
                // Ignore accidental double-space right at start of word unless in error
                if self.pos() == 0 || self.target[self.pos() - 1] == ' ' {
                    return Feedback::Succeeded;
                }
            }
        }

        let matches = expected == ch || normalize_char(expected) == ch;
        if matches && (self.config.forgive_errors || self.garbage.is_empty()) {
            let was_typo = self.typo_active;
            self.steps.push(Step {
                timestamp_ms,
                code_point: expected as u32,
                time_to_type_ms: dt,
                typo: was_typo,
            });
            self.garbage.clear();
            self.typo_active = false;
            if was_typo {
                self.current_streak = 0;
                return Feedback::Recovered;
            }
            self.current_streak += 1;
            if self.current_streak > self.best_streak {
                self.best_streak = self.current_streak;
            }
            return Feedback::Succeeded;
        }

        // Typo path
        self.typo_active = true;
        self.total_errors += 1;
        self.current_streak = 0;
        self.confusions.push((expected, ch));

        if !self.config.stop_on_error || self.config.forgive_errors {
            if self.garbage.len() < MAX_GARBAGE_BUFFER {
                self.garbage.push(GarbageEntry {
                    ch,
                    timestamp_ms,
                    time_to_type_ms: dt,
                });
            }
        }

        if self.config.forgive_errors
            && (self.try_recover_replaced() || self.try_recover_skipped())
        {
            return Feedback::Recovered;
        }

        Feedback::Failed
    }

    fn skip_word(&mut self, timestamp_ms: f64) {
        while self.pos() < self.target.len() && self.target[self.pos()] != ' ' {
            let cp = self.target[self.pos()] as u32;
            self.steps.push(Step {
                timestamp_ms,
                code_point: cp,
                time_to_type_ms: 0.0,
                typo: true,
            });
        }
        if self.pos() < self.target.len() && self.target[self.pos()] == ' ' {
            self.steps.push(Step {
                timestamp_ms,
                code_point: ' ' as u32,
                time_to_type_ms: 0.0,
                typo: false,
            });
        }
        self.garbage.clear();
        self.typo_active = false;
    }

    /// Forgiving recovery: user typed `xbcd` when target was `abcd`.
    fn try_recover_replaced(&mut self) -> bool {
        let pos = self.pos();
        if pos + RECOVER_LOOKAHEAD + 1 > self.target.len()
            || self.garbage.len() < RECOVER_LOOKAHEAD + 1
        {
            return false;
        }
        for i in 0..RECOVER_LOOKAHEAD {
            if self.target[pos + i + 1] != self.garbage[i + 1].ch {
                return false;
            }
        }
        let first_ts = self.garbage[0].timestamp_ms;
        self.steps.push(Step {
            timestamp_ms: first_ts,
            code_point: self.target[pos] as u32,
            time_to_type_ms: 0.0,
            typo: true,
        });
        let rest: Vec<GarbageEntry> = self.garbage.drain(1..).collect();
        self.garbage.clear();
        for g in rest {
            if !self.completed() {
                let expected = self.target[self.pos()];
                self.steps.push(Step {
                    timestamp_ms: g.timestamp_ms,
                    code_point: expected as u32,
                    time_to_type_ms: g.time_to_type_ms,
                    typo: false,
                });
            }
        }
        self.typo_active = false;
        true
    }

    /// Forgiving recovery: user typed `bcd` when target was `abcd` (skipped `a`).
    fn try_recover_skipped(&mut self) -> bool {
        let pos = self.pos();
        if pos + RECOVER_LOOKAHEAD + 1 > self.target.len()
            || self.garbage.len() < RECOVER_LOOKAHEAD
        {
            return false;
        }
        for i in 0..RECOVER_LOOKAHEAD {
            if self.target[pos + i + 1] != self.garbage[i].ch {
                return false;
            }
        }
        let first_ts = self.garbage[0].timestamp_ms;
        self.steps.push(Step {
            timestamp_ms: first_ts,
            code_point: self.target[pos] as u32,
            time_to_type_ms: 0.0,
            typo: true,
        });
        let all: Vec<GarbageEntry> = self.garbage.drain(..).collect();
        for g in all {
            if !self.completed() {
                let expected = self.target[self.pos()];
                self.steps.push(Step {
                    timestamp_ms: g.timestamp_ms,
                    code_point: expected as u32,
                    time_to_type_ms: g.time_to_type_ms,
                    typo: false,
                });
            }
        }
        self.typo_active = false;
        true
    }

    /// Build flat display stream (completed hits/misses + optional garbage + cursor + remaining).
    pub fn display_chars(&self) -> Vec<DisplayChar> {
        let mut out = Vec::with_capacity(self.target.len() + self.garbage.len());
        for (i, step) in self.steps.iter().enumerate() {
            out.push(DisplayChar {
                ch: self.target[i],
                state: if step.typo {
                    CharState::Miss
                } else {
                    CharState::Hit
                },
            });
        }
        if !self.config.stop_on_error {
            for g in &self.garbage {
                out.push(DisplayChar {
                    ch: g.ch,
                    state: CharState::Garbage,
                });
            }
        }
        for (offset, &ch) in self.target[self.pos()..].iter().enumerate() {
            out.push(DisplayChar {
                ch,
                state: if offset == 0 {
                    CharState::Cursor
                } else {
                    CharState::Pending
                },
            });
        }
        out
    }
}

fn normalize_char(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        '\u{2013}' | '\u{2014}' => '-',
        '\u{00A0}' => ' ',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgiving_recovery_handles_replaced_and_skipped_chars() {
        let mut ti = TextInput::new("abcdef", InputConfig::default());
        assert_eq!(ti.append_char(100.0, 'x'), Feedback::Failed);
        assert_eq!(ti.append_char(200.0, 'b'), Feedback::Failed);
        assert_eq!(ti.append_char(300.0, 'c'), Feedback::Failed);
        assert_eq!(ti.append_char(400.0, 'd'), Feedback::Recovered);
        assert_eq!(ti.pos(), 4);
        assert!(ti.steps()[0].typo);
        assert!(!ti.steps()[1].typo);

        let mut ti2 = TextInput::new("abcdef", InputConfig::default());
        assert_eq!(ti2.append_char(100.0, 'b'), Feedback::Failed);
        assert_eq!(ti2.append_char(200.0, 'c'), Feedback::Failed);
        assert_eq!(ti2.append_char(300.0, 'd'), Feedback::Recovered);
        assert_eq!(ti2.pos(), 4);
        assert!(ti2.steps()[0].typo);
    }

    #[test]
    fn strict_stop_on_error_blocks_until_correct_char() {
        let cfg = InputConfig {
            stop_on_error: true,
            forgive_errors: false,
            space_skips_words: false,
        };
        let mut ti = TextInput::new("hi", cfg);
        assert_eq!(ti.append_char(10.0, 'z'), Feedback::Failed);
        assert_eq!(ti.pos(), 0);
        assert_eq!(ti.append_char(200.0, 'h'), Feedback::Recovered);
        assert_eq!(ti.pos(), 1);
        assert!(ti.steps()[0].typo);
        assert_eq!(ti.append_char(350.0, 'i'), Feedback::Succeeded);
        assert!(ti.completed());
    }
}
