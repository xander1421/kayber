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
    /// Subsequent lookahead character buffered during forgiving recovery (no repeat error alarm).
    Buffering,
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

    pub fn target_chars(&self) -> &[char] {
        &self.target
    }

    pub fn target_text(&self) -> String {
        self.target.iter().collect()
    }

    pub fn has_error_state(&self) -> bool {
        self.typo_active || !self.garbage.is_empty()
    }

    pub fn latest_garbage_char(&self) -> Option<char> {
        self.garbage.last().map(|g| g.ch)
    }

    pub fn garbage_len(&self) -> usize {
        self.garbage.len()
    }

    /// Unique lowercase words in this lesson that had at least one mistyped character
    /// (used for immediate interleaved corrective re-encoding in the next burst).
    pub fn missed_words(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut word = String::new();
        let mut had_miss = false;
        for (i, &ch) in self.target.iter().enumerate() {
            if ch == ' ' {
                if had_miss && word.len() >= 2 && !out.contains(&word) {
                    out.push(word.clone());
                }
                word.clear();
                had_miss = false;
            } else {
                word.push(ch.to_ascii_lowercase());
                if self.steps.get(i).is_some_and(|s| s.typo) {
                    had_miss = true;
                }
            }
        }
        if had_miss && word.len() >= 2 && !out.contains(&word) {
            out.push(word);
        }
        out
    }

    /// Rhythmic cadence steadiness in `[0.0, 1.0]` over the last 12 clean inter-keystroke intervals.
    pub fn cadence_steadiness(&self) -> f32 {
        let mut buffer = [0.0; 12];
        let mut count = 0;
        for step in self
            .steps
            .iter()
            .rev()
            .filter(|s| !s.typo && s.time_to_type_ms > 25.0 && s.time_to_type_ms < 1500.0)
            .take(buffer.len())
        {
            buffer[count] = step.time_to_type_ms;
            count += 1;
        }
        let times = &buffer[..count];
        if times.len() < 4 {
            return 0.0;
        }
        let mean = times.iter().sum::<f64>() / (times.len() as f64);
        if mean <= 1.0 {
            return 0.0;
        }
        let var = times.iter().map(|t| (t - mean).powi(2)).sum::<f64>() / (times.len() as f64);
        let cv = var.sqrt() / mean;
        (1.0 - (cv / 0.55)).clamp(0.0, 1.0) as f32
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

    /// Backspace one garbage character, or cleanly rewind 1 char inside the active word.
    pub fn clear_char(&mut self) -> Feedback {
        if self.garbage.pop().is_some() {
            if self.garbage.is_empty() {
                self.typo_active = false;
            }
        } else if !self.steps.is_empty() && self.target[self.steps.len() - 1] != ' ' {
            self.steps.pop();
            self.typo_active = false;
        }
        Feedback::Succeeded
    }

    /// Ctrl+Backspace: clear garbage and cleanly rewind the current partial word.
    pub fn clear_word(&mut self) -> Feedback {
        self.garbage.clear();
        while !self.steps.is_empty() && self.target[self.steps.len() - 1] != ' ' {
            self.steps.pop();
        }
        self.typo_active = false;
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

        let pos = self.pos();
        let expected = self.target[pos];
        let allow_forgive = self.config.forgive_errors && !self.config.stop_on_error;

        // Space-skips-words rule
        if expected != ' ' && ch == ' ' {
            if self.config.space_skips_words
                && ((pos > 0 && self.target[pos - 1] != ' ') || self.typo_active)
            {
                self.skip_word(timestamp_ms);
                self.current_streak = 0;
                return Feedback::Recovered;
            }
            if self.garbage.is_empty() && !self.typo_active {
                // Ignore accidental double-space right at start of word unless in error
                if pos == 0 || self.target[pos - 1] == ' ' {
                    return Feedback::Succeeded;
                }
            }
        }

        let matches = expected == ch || normalize_char(expected) == ch;

        // 2-char transposition recovery (e.g. typed `eh` for `he` in `teh` -> `the`):
        // consumes both chars cleanly with 1 typo, avoiding word desync!
        if allow_forgive
            && matches
            && self.garbage.len() == 1
            && pos + 1 < self.target.len()
            && (self.garbage[0].ch == self.target[pos + 1]
                || normalize_char(self.target[pos + 1]) == self.garbage[0].ch)
        {
            let first_ts = self.garbage[0].timestamp_ms;
            self.garbage.clear();
            self.steps.push(Step {
                timestamp_ms: first_ts,
                code_point: expected as u32,
                time_to_type_ms: 0.0,
                typo: true,
            });
            self.steps.push(Step {
                timestamp_ms,
                code_point: self.target[pos + 1] as u32,
                time_to_type_ms: 0.0,
                typo: false,
            });
            self.typo_active = false;
            self.current_streak = 0;
            return Feedback::Recovered;
        }

        if matches && (allow_forgive || self.garbage.is_empty()) {
            let was_typo = self.typo_active;
            self.steps.push(Step {
                timestamp_ms,
                code_point: expected as u32,
                time_to_type_ms: if was_typo { 0.0 } else { dt },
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

        // Typo / forgiving lookahead path
        let is_lookahead_match = allow_forgive && !self.garbage.is_empty() && {
            let gl = self.garbage.len();
            let matches_replaced = pos + gl < self.target.len()
                && (self.target[pos + gl] == ch || normalize_char(self.target[pos + gl]) == ch);
            let matches_skipped = pos + gl + 1 < self.target.len()
                && (self.target[pos + gl + 1] == ch
                    || normalize_char(self.target[pos + gl + 1]) == ch);
            matches_replaced || matches_skipped
        };

        self.typo_active = true;
        self.current_streak = 0;
        if !is_lookahead_match {
            self.total_errors += 1;
            self.confusions.push((expected, ch));
        }

        if !self.config.stop_on_error {
            if self.garbage.len() < MAX_GARBAGE_BUFFER {
                self.garbage.push(GarbageEntry {
                    ch,
                    timestamp_ms,
                    time_to_type_ms: dt,
                });
            }
        }

        if allow_forgive && (self.try_recover_replaced() || self.try_recover_skipped()) {
            return Feedback::Recovered;
        }

        if is_lookahead_match {
            Feedback::Buffering
        } else {
            Feedback::Failed
        }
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
        self.replay_recovery(1);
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
        self.replay_recovery(0);
        true
    }

    fn replay_recovery(&mut self, skip: usize) {
        let remaining = &self.target[self.steps.len()..];
        for (i, (&expected, g)) in remaining.iter().zip(self.garbage.drain(..).skip(skip)).enumerate() {
            self.steps.push(Step {
                timestamp_ms: g.timestamp_ms,
                code_point: expected as u32,
                // Ignore the first hesitation after an error when computing key speed.
                time_to_type_ms: if i == 0 { 0.0 } else { g.time_to_type_ms },
                typo: false,
            });
        }
        self.typo_active = false;
    }

    /// Build non-shifting display stream (completed hits/misses + cursor + remaining).
    /// Garbage is intentionally decoupled (via `latest_garbage_char()`) so typos never shove
    /// upcoming words right or trigger mid-word line rewraps!
    pub fn display_chars(&self) -> Vec<DisplayChar> {
        let mut out = Vec::with_capacity(self.target.len());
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
    fn forgiving_recovery_handles_replaced_skipped_and_transposed_without_triple_alarm() {
        let mut ti = TextInput::new("abcdef", InputConfig::default());
        assert_eq!(ti.append_char(100.0, 'x'), Feedback::Failed);
        assert_eq!(ti.append_char(200.0, 'b'), Feedback::Buffering);
        assert_eq!(ti.append_char(300.0, 'c'), Feedback::Buffering);
        assert_eq!(ti.append_char(400.0, 'd'), Feedback::Recovered);
        assert_eq!(ti.pos(), 4);
        assert_eq!(ti.confusions, vec![('a', 'x')]);
        assert!(ti.steps()[0].typo);
        assert!(!ti.steps()[1].typo);

        let mut ti2 = TextInput::new("abcdef", InputConfig::default());
        assert_eq!(ti2.append_char(100.0, 'b'), Feedback::Failed);
        assert_eq!(ti2.append_char(200.0, 'c'), Feedback::Buffering);
        assert_eq!(ti2.append_char(300.0, 'd'), Feedback::Recovered);
        assert_eq!(ti2.pos(), 4);
        assert!(ti2.steps()[0].typo);

        // Transposition `teh` for `the` recovers cleanly without desyncing trailing space
        let mut ti3 = TextInput::new("the cat", InputConfig::default());
        assert_eq!(ti3.append_char(100.0, 't'), Feedback::Succeeded);
        assert_eq!(ti3.append_char(200.0, 'e'), Feedback::Failed);
        assert_eq!(ti3.append_char(300.0, 'h'), Feedback::Recovered);
        assert_eq!(ti3.expected_char(), Some(' '));
        assert_eq!(ti3.missed_words(), vec!["the".to_string()]);
    }

    #[test]
    fn cadence_uses_last_twelve_clean_intervals() {
        let mut input = TextInput::new("aaaaaaaaaaaaaaaa", InputConfig::default());
        for i in 0..4 {
            input.append_char(i as f64 * 350.0, 'a');
        }
        assert_eq!(input.cadence_steadiness(), 0.0);
        for i in 1..=12 {
            input.append_char(1050.0 + i as f64 * 100.0, 'a');
        }
        assert_eq!(input.cadence_steadiness(), 1.0);
    }

    #[test]
    fn strict_stop_on_error_blocks_until_correct_char() {
        let cfg = InputConfig {
            stop_on_error: true,
            forgive_errors: true, // even if forgive_errors is left true, stop_on_error strictly blocks!
            space_skips_words: false,
        };
        let mut ti = TextInput::new("hi", cfg);
        assert_eq!(ti.append_char(10.0, 'z'), Feedback::Failed);
        assert_eq!(ti.pos(), 0);
        assert_eq!(ti.garbage_len(), 0);
        assert_eq!(ti.append_char(200.0, 'h'), Feedback::Recovered);
        assert_eq!(ti.pos(), 1);
        assert!(ti.steps()[0].typo);
        assert_eq!(ti.append_char(350.0, 'i'), Feedback::Succeeded);
        assert!(ti.completed());

        let replay = KeystrokeReplay::from_input(&ti, 60.0, 0.5).expect("replay");
        assert_eq!(replay.events.len(), 2);
        assert_eq!(replay.completed_at(0.0), 1);
        assert_eq!(replay.completed_at(160.0), 2);
        let snap = replay.snapshot_input_at(160.0);
        assert_eq!(snap.pos(), 2);
        assert_eq!(snap.total_errors, 1);
    }
}

/// Real recorded single-keystroke timeline event for Typing Test / Lesson Replay playback.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ReplayEvent {
    pub elapsed_ms: f64,
    pub ch: char,
    pub typo: bool,
}

/// Complete real-time replay snapshot built directly from recorded `TextInput::steps()`.
#[derive(Debug, Clone)]
pub struct KeystrokeReplay {
    pub target: Vec<char>,
    pub events: Vec<ReplayEvent>,
    pub duration_ms: f64,
    pub final_wpm: f64,
    pub final_accuracy: f64,
}

impl KeystrokeReplay {
    pub fn from_input(input: &TextInput, final_wpm: f64, final_accuracy: f64) -> Option<Self> {
        let steps = input.steps();
        if steps.len() < 2 {
            return None;
        }
        let t0 = steps.first()?.timestamp_ms;
        let events: Vec<ReplayEvent> = steps
            .iter()
            .filter_map(|s| {
                Some(ReplayEvent {
                    elapsed_ms: (s.timestamp_ms - t0).max(0.0),
                    ch: char::from_u32(s.code_point)?,
                    typo: s.typo,
                })
            })
            .collect();
        if events.len() < 2 {
            return None;
        }
        let duration_ms = events.last().map(|e| e.elapsed_ms).unwrap_or(1.0).max(1.0);
        let typed_len = events.len().min(input.target_chars().len());
        Some(Self {
            target: input.target_chars()[..typed_len].to_vec(),
            events,
            duration_ms,
            final_wpm,
            final_accuracy,
        })
    }

    /// Number of keystrokes completed at or before `playhead_ms`.
    pub fn completed_at(&self, playhead_ms: f64) -> usize {
        self.events.partition_point(|e| e.elapsed_ms <= playhead_ms)
    }

    /// Running net WPM up to `playhead_ms`.
    pub fn wpm_at(&self, playhead_ms: f64) -> f64 {
        let done = self.completed_at(playhead_ms);
        if done < 2 || playhead_ms < 250.0 {
            return 0.0;
        }
        ((done as f64) / 5.0) / (playhead_ms / 60_000.0)
    }

    /// Build a live `TextInput` snapshot at `playhead_ms` for rendering through the exact same
    /// centered Typing Ribbon without duplicating layout logic.
    pub fn snapshot_input_at(&self, playhead_ms: f64) -> TextInput {
        let done = self.completed_at(playhead_ms).min(self.target.len());
        let text: String = self.target.iter().collect();
        let mut inp = TextInput::new(&text, InputConfig::default());
        for (i, ev) in self.events.iter().take(done).enumerate() {
            let prev_ms = if i == 0 { 0.0 } else { self.events[i - 1].elapsed_ms };
            inp.steps.push(Step {
                timestamp_ms: ev.elapsed_ms,
                code_point: ev.ch as u32,
                time_to_type_ms: (ev.elapsed_ms - prev_ms).max(0.0),
                typo: ev.typo,
            });
            if ev.typo {
                inp.total_errors += 1;
            }
            inp.total_keystrokes += 1;
        }
        inp
    }
}
