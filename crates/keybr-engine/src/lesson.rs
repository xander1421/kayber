//! Adaptive typing lesson engine:
//! - Target speed & per-key confidence model
//! - Progressive key unlocking (min 6 keys, alphabet size slider, recoverKeys, keyboardOrder)
//! - Weakest-key focus selection
//! - Polynomial learning-rate forecast (1..3 deg over latest session, R² >= 0.5, remaining lessons)
//! - All 6 keybr lesson modes: Guided, WordList, Books, Custom, Code, Numbers (Benford's law)

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::corpus::{
    LanguageId, code_snippets, public_domain_books, typing_quotes, word_lexicon,
};
use crate::keyboard::KeyboardLayout;
use crate::keymap::CustomKeymap;
use crate::math::{Polynomial, polynomial_regression, r_squared};
use crate::phonetic::{Letter, LetterFilter, PhoneticModel};
use crate::result::{
    BigramStatsMap, KeySample, KeyStats, KeyStatsMap, TextKind, speed_cpm_to_time_ms,
    time_to_speed_cpm,
};
use crate::rng::Rng;
use crate::settings::LessonSettings;
use crate::sentences::{self, Length};

pub const MIN_UNLOCKED_KEYS: usize = 6;
const SESSION_GAP_MS: i64 = 3_600_000; // 1 hour

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LessonType {
    Guided,
    WordList,
    Books,
    Custom,
    Code,
    Numbers,
    Symbols,
    Sentences,
}

impl LessonType {
    pub const ALL: [Self; 8] = [
        Self::Guided,
        Self::WordList,
        Self::Sentences,
        Self::Books,
        Self::Custom,
        Self::Code,
        Self::Numbers,
        Self::Symbols,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Guided => "Guided",
            Self::WordList => "Word List",
            Self::Sentences => "Sentences (EN)",
            Self::Books => "Books",
            Self::Custom => "Custom",
            Self::Code => "Code",
            Self::Numbers => "Numbers",
            Self::Symbols => "Layers",
        }
    }

    pub const fn text_kind(self) -> TextKind {
        match self {
            Self::Guided | Self::Sentences => TextKind::Generated,
            Self::WordList | Self::Books | Self::Custom => TextKind::Natural,
            Self::Code | Self::Symbols => TextKind::Code,
            Self::Numbers => TextKind::Numbers,
        }
    }
}

/// Target typing speed in CPM (`wpm * 5.0`) used for confidence calculation.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub target_speed_cpm: f64,
}

impl Target {
    pub fn from_wpm(wpm: f64) -> Self {
        Self {
            target_speed_cpm: (wpm.clamp(10.0, 200.0)) * 5.0,
        }
    }

    pub fn target_wpm(&self) -> f64 {
        self.target_speed_cpm / 5.0
    }

    /// Key confidence = `target_time_ms / actual_time_ms` (`= actual_speed / target_speed`).
    pub fn confidence(&self, time_to_type_ms: Option<f64>) -> Option<f64> {
        time_to_type_ms
            .filter(|t| t.is_finite() && *t > 0.0)
            .map(|t| speed_cpm_to_time_ms(self.target_speed_cpm) / t)
    }
}

/// Status of a single letter in the adaptive lesson curriculum.
#[derive(Debug, Clone)]
pub struct LessonKey {
    pub letter: Letter,
    pub time_to_type_ms: Option<f64>,
    pub best_time_to_type_ms: Option<f64>,
    pub confidence: Option<f64>,
    pub best_confidence: Option<f64>,
    pub samples_count: usize,
    pub total_hits: u32,
    pub total_misses: u32,
    pub recent_accuracy: f64,
    pub last_timestamp_ms: Option<i64>,
    pub stability_days: f64,
    pub is_included: bool,
    pub is_focused: bool,
    pub is_forced: bool,
}

impl LessonKey {
    pub fn from_stats(ks: &KeyStats, target: Target) -> Self {
        Self {
            letter: ks.letter.clone(),
            time_to_type_ms: ks.time_to_type_ms,
            best_time_to_type_ms: ks.best_time_to_type_ms,
            confidence: target.confidence(ks.time_to_type_ms),
            best_confidence: target.confidence(ks.best_time_to_type_ms),
            samples_count: ks.samples.len(),
            total_hits: ks.total_hits,
            total_misses: ks.total_misses,
            recent_accuracy: ks.recent_accuracy,
            last_timestamp_ms: ks.last_timestamp_ms,
            stability_days: ks.stability_days,
            is_included: false,
            is_focused: false,
            is_forced: false,
        }
    }

    pub fn current_wpm(&self) -> Option<f64> {
        self.time_to_type_ms.map(|ms| time_to_speed_cpm(ms) / 5.0)
    }

    pub fn mastery_confidence(&self, recover_keys: bool) -> f64 {
        let value = if recover_keys { self.confidence } else { self.best_confidence };
        value.unwrap_or(0.0)
    }

    /// Evidence- and accuracy-gated mastery check (prevents 1-hit fluke or sloppy unlocks).
    pub fn is_ready(&self, recover_keys: bool) -> bool {
        let conf = self.mastery_confidence(recover_keys);
        let has_evidence = (self.samples_count >= 3 && self.total_hits >= 20 && self.recent_accuracy >= 0.92)
            || (self.samples_count >= 1
                && self.total_hits >= 15
                && self.recent_accuracy >= 0.94
                && conf >= 1.12);
        conf >= 1.0 && has_evidence
    }

    pub fn decayed_confidence(&self, now_unix_ms: i64) -> f64 {
        let base = self.confidence.unwrap_or(0.0);
        let Some(last_ts) = self.last_timestamp_ms else {
            return base;
        };
        let elapsed_days = ((now_unix_ms - last_ts).max(0) as f64) / 86_400_000.0;
        let decay = (-elapsed_days / self.stability_days.max(0.5)).exp().max(0.70);
        base * decay
    }
}

/// Auto-calibrated or user-pinned target WPM for optimal flow tension (~110% of current median).
pub fn effective_target_wpm(key_stats: &KeyStatsMap, settings: &LessonSettings) -> f64 {
    if !settings.auto_target {
        return settings.mastery_wpm();
    }
    let mut wpms: Vec<f64> = key_stats
        .iter()
        .filter(|ks| ks.samples.len() >= 2)
        .filter_map(|ks| ks.current_wpm())
        .collect();
    if wpms.len() < 3 {
        return settings.mastery_wpm();
    }
    wpms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = wpms[wpms.len() / 2];
    (median * 1.10).clamp(20.0, 120.0)
}

/// Full ordered curriculum state for a lesson.
#[derive(Debug, Clone)]
pub struct LessonKeys {
    pub keys: Vec<LessonKey>,
}

impl LessonKeys {
    pub fn included(&self) -> Vec<&LessonKey> {
        self.keys.iter().filter(|k| k.is_included).collect()
    }

    pub fn focused(&self) -> Option<&LessonKey> {
        self.keys.iter().find(|k| k.is_focused)
    }

    pub fn find(&self, code_point: u32) -> Option<&LessonKey> {
        self.keys.iter().find(|k| k.letter.code_point == code_point)
    }

    pub fn unlocked_count(&self) -> usize {
        self.keys.iter().filter(|k| k.is_included).count()
    }

    pub fn mastered_count(&self, recover_keys: bool) -> usize {
        self.keys
            .iter()
            .filter(|k| k.is_ready(recover_keys))
            .count()
    }
}

/// Polynomial learning-rate model predicting remaining lessons until a key hits target speed.
#[derive(Debug, Clone)]
pub struct LearningRate {
    pub xs: Vec<f64>,
    pub ys_cpm: Vec<f64>,
    pub model: Polynomial,
    pub certainty_r2: Option<f64>,
    pub rate_cpm_per_lesson: Option<f64>,
    pub remaining_lessons: Option<usize>,
}

impl LearningRate {
    pub fn compute(samples: &[KeySample], target: Target) -> Option<Self> {
        let start = samples.len().saturating_sub(30);
        let recent = &samples[start..];
        if recent.len() < 3 {
            return None;
        }
        let session = find_latest_session(recent);
        let active = if session.len() >= 3 { session } else { recent };
        let xs: Vec<f64> = active.iter().map(|s| (s.lesson_index + 1) as f64).collect();
        let ys_cpm: Vec<f64> = active
            .iter()
            .map(|s| time_to_speed_cpm(s.filtered_time_to_type_ms))
            .collect();

        let degree = if active.len() > 20 {
            3
        } else if active.len() > 10 {
            2
        } else {
            1
        };

        let model = polynomial_regression(&xs, &ys_cpm, degree)?;
        let r2_val = r_squared(&xs, &ys_cpm, &model);
        let mut certainty_r2 = None;
        let mut rate_cpm_per_lesson = None;
        let mut remaining_lessons = None;

        if r2_val.is_finite() && r2_val >= 0.5 {
            let last_x = *xs.last()?;
            certainty_r2 = Some(r2_val);
            rate_cpm_per_lesson = Some(model.derivative().eval(last_x));
            for step in 1..=50 {
                if model.eval(last_x + (step as f64)) >= target.target_speed_cpm {
                    remaining_lessons = Some(step);
                    break;
                }
            }
        }

        Some(Self {
            xs,
            ys_cpm,
            model,
            certainty_r2,
            rate_cpm_per_lesson,
            remaining_lessons,
        })
    }
}

fn find_latest_session(samples: &[KeySample]) -> &[KeySample] {
    let n = samples.len();
    for i in (1..n).rev() {
        let a = &samples[i - 1];
        let b = &samples[i];
        if b.timestamp_ms - a.timestamp_ms > SESSION_GAP_MS {
            return &samples[i..];
        }
        if b.filtered_time_to_type_ms > a.filtered_time_to_type_ms && (n - i + 1) >= 5 {
            return &samples[i..];
        }
    }
    samples
}

/// Compute adaptive `LessonKeys` progression from historical key statistics and lesson settings.
pub fn compute_lesson_keys(
    model: &PhoneticModel,
    layout: &KeyboardLayout,
    key_stats: &KeyStatsMap,
    settings: &LessonSettings,
) -> LessonKeys {
    // A pace above the current median cannot be a threshold every active key must meet.
    let target = Target::from_wpm(settings.mastery_wpm());

    if settings.lesson_type == LessonType::Numbers {
        let digits: Vec<LessonKey> = ('0'..='9')
            .map(|ch| {
                let letter = Letter::new(ch, 0.1);
                let mut lk = match key_stats.get(ch as u32) {
                    Some(ks) => LessonKey::from_stats(ks, target),
                    None => LessonKey {
                        letter,
                        time_to_type_ms: None,
                        best_time_to_type_ms: None,
                        confidence: None,
                        best_confidence: None,
                        samples_count: 0,
                        total_hits: 0,
                        total_misses: 0,
                        recent_accuracy: 1.0,
                        last_timestamp_ms: None,
                        stability_days: 1.0,
                        is_included: true,
                        is_focused: false,
                        is_forced: false,
                    },
                };
                lk.is_included = true;
                lk
            })
            .collect();
        return LessonKeys { keys: digits };
    }

    let mut ordered_letters = model.letters.clone();
    if settings.keyboard_order {
        ordered_letters.sort_by(|a, b| {
            let wa = a.frequency * layout.key_order_weight(a.ch);
            let wb = b.frequency * layout.key_order_weight(b.ch);
            wb.partial_cmp(&wa)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.code_point.cmp(&b.code_point))
        });
    }

    let mut keys: Vec<LessonKey> = ordered_letters
        .iter()
        .map(|letter| match key_stats.get(letter.code_point) {
            Some(ks) => LessonKey::from_stats(ks, target),
            None => LessonKey {
                letter: letter.clone(),
                time_to_type_ms: None,
                best_time_to_type_ms: None,
                confidence: None,
                best_confidence: None,
                samples_count: 0,
                total_hits: 0,
                total_misses: 0,
                recent_accuracy: 1.0,
                last_timestamp_ms: None,
                stability_days: 1.0,
                is_included: false,
                is_focused: false,
                is_forced: false,
            },
        })
        .collect();

    if settings.lesson_type != LessonType::Guided {
        for k in &mut keys {
            k.is_included = true;
        }
        return LessonKeys { keys };
    }

    let min_size = MIN_UNLOCKED_KEYS.min(keys.len());
    let max_size = min_size
        + (((keys.len().saturating_sub(min_size)) as f64) * settings.alphabet_size.clamp(0.0, 1.0))
            .round() as usize;

    for i in 0..keys.len() {
        let included_count = keys.iter().filter(|k| k.is_included).count();
        if included_count < min_size {
            keys[i].is_included = true;
            continue;
        }
        if included_count < max_size {
            keys[i].is_included = true;
            keys[i].is_forced = true;
            continue;
        }
        if keys[i].is_ready(false) {
            keys[i].is_included = true;
            continue;
        }
        let all_prev_ready = keys
            .iter()
            .filter(|k| k.is_included)
            .all(|k| k.is_ready(settings.recover_keys));
        if all_prev_ready {
            keys[i].is_included = true;
        }
    }

    // Focus the weakest included key below full readiness.
    let mut weakest_idx: Option<(usize, f64)> = None;
    for (i, k) in keys.iter().enumerate() {
        if !k.is_included {
            continue;
        }
        if !k.is_ready(settings.recover_keys) {
            let conf = k.mastery_confidence(settings.recover_keys);
            match weakest_idx {
                None => weakest_idx = Some((i, conf)),
                Some((_, best)) if conf < best => weakest_idx = Some((i, conf)),
                _ => {}
            }
        }
    }
    if let Some((idx, _)) = weakest_idx {
        keys[idx].is_focused = true;
    }

    LessonKeys { keys }
}

/// Generate the next typing lesson text (backward-compatible wrapper).
pub fn generate_lesson_text(
    model: &PhoneticModel,
    lesson_keys: &LessonKeys,
    settings: &LessonSettings,
    book_word_cursor: &mut usize,
    custom_word_cursor: &mut usize,
    rng: &mut Rng,
) -> String {
    generate_lesson_text_adaptive(
        model,
        lesson_keys,
        None,
        &[],
        &[],
        settings.target_wpm * 5.0,
        0,
        settings,
        book_word_cursor,
        custom_word_cursor,
        rng,
    )
}

/// Adaptive lesson generator with WPM-scaled ~25-30s bursts, 3-bucket spaced interleaving
/// (Acquisition / Spaced Review / Flow Anchors), weak-bigram weighting, 1-click drill targeting,
/// and interleaved corrective missed-word re-encoding.
#[allow(clippy::too_many_arguments)]
pub fn generate_lesson_text_adaptive(
    model: &PhoneticModel,
    lesson_keys: &LessonKeys,
    bigram_stats: Option<&BigramStatsMap>,
    remediation_words: &[String],
    drill_chars: &[char],
    recent_cpm: f64,
    now_unix_ms: i64,
    settings: &LessonSettings,
    book_word_cursor: &mut usize,
    custom_word_cursor: &mut usize,
    rng: &mut Rng,
) -> String {
    generate_lesson_text_for_keymap(
        model,
        lesson_keys,
        bigram_stats,
        remediation_words,
        drill_chars,
        None,
        recent_cpm,
        now_unix_ms,
        settings,
        book_word_cursor,
        custom_word_cursor,
        &mut WordHistory::default(),
        rng,
    )
}

/// Session-only cooldown for practice. Stores generated words, never typed input.
#[derive(Default)]
pub struct WordHistory(VecDeque<String>);

impl WordHistory {
    fn remember(&mut self, word: &str, limit: usize) {
        while self.0.len() >= limit {
            self.0.pop_front();
        }
        self.0.push_back(word.to_owned());
    }

    fn contains(&self, word: &str) -> bool {
        self.0.iter().any(|seen| seen == word)
    }

    fn draw(
        &self,
        pick: &mut impl FnMut(&mut Rng) -> String,
        preferred: &[(&str, f64)],
        unlocked: &[(&str, f64)],
        reserved: &VecDeque<String>,
        rng: &mut Rng,
    ) -> String {
        let mut chosen = pick(rng);
        let fresh = |w: &str| !self.contains(w) && !reserved.iter().any(|r| r == w);
        // Keep weighted draws on the fast path. When a focus pool runs
        // dry, use another unlocked word instead of accepting a repeat.
        for _ in 1..8 {
            if fresh(&chosen) {
                break;
            }
            chosen = pick(rng);
        }
        if !fresh(&chosen) && !unlocked.is_empty() {
            let mut find = |pool: &[(&str, f64)]| {
                let start = rng.next_usize(pool.len());
                pool[start..].iter().chain(&pool[..start])
                    .find(|(word, _)| fresh(word))
                    .map(|(word, _)| word.to_string())
            };
            if let Some(word) = find(preferred).or_else(|| find(unlocked)) {
                chosen = word;
            }
        }
        chosen
    }
}

/// Adaptive lesson generator with optional multi-layer `CustomKeymap` support for `LessonType::Symbols`.
#[allow(clippy::too_many_arguments)]
pub fn generate_lesson_text_for_keymap(
    model: &PhoneticModel,
    lesson_keys: &LessonKeys,
    bigram_stats: Option<&BigramStatsMap>,
    remediation_words: &[String],
    drill_chars: &[char],
    custom_keymap: Option<&CustomKeymap>,
    recent_cpm: f64,
    now_unix_ms: i64,
    settings: &LessonSettings,
    book_word_cursor: &mut usize,
    custom_word_cursor: &mut usize,
    history: &mut WordHistory,
    rng: &mut Rng,
) -> String {
    let base_target_chars = settings.lesson_chars();
    let target_chars = if settings.lesson_type == LessonType::Guided {
        let burst_secs = settings.guided_seconds();
        let cpm = recent_cpm.clamp(120.0, 520.0);
        ((cpm / 60.0) * burst_secs).round().clamp(115.0, 240.0) as usize
    } else {
        base_target_chars
    };

    match settings.lesson_type {
        LessonType::Guided => {
            let mut included_cps: Vec<u32> = lesson_keys
                .included()
                .iter()
                .map(|k| k.letter.code_point)
                .collect();
            for &dc in drill_chars {
                let cp = dc.to_ascii_lowercase() as u32;
                if !included_cps.contains(&cp) {
                    included_cps.push(cp);
                }
            }
            let focused_cp = drill_chars
                .first()
                .map(|c| c.to_ascii_lowercase() as u32)
                .or_else(|| lesson_keys.focused().map(|k| k.letter.code_point));

            let focus_filter = LetterFilter::new(included_cps.iter().copied(), focused_cp);
            let anchor_filter = LetterFilter::new(included_cps.iter().copied(), None);

            // Pick stalest / lowest decayed-confidence previously unlocked key for Spaced Retrieval (25% bucket)
            let review_cp = lesson_keys
                .included()
                .into_iter()
                .filter(|k| Some(k.letter.code_point) != focused_cp && k.samples_count > 0)
                .min_by(|a, b| {
                    a.decayed_confidence(now_unix_ms)
                        .partial_cmp(&b.decayed_confidence(now_unix_ms))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|k| k.letter.code_point);
            let review_filter = LetterFilter::new(included_cps.iter().copied(), review_cp);

            let target_ms = speed_cpm_to_time_ms(settings.mastery_wpm() * 5.0);
            let bigram_boost = bigram_stats.map(|bs| bs.boost_weights(target_ms));

            let lang_lexicon = word_lexicon(settings.language);
            // Score each unlocked word once. Cumulative weights let each draw use binary search.
            let mut focus_dict = Vec::new();
            let mut review_dict = Vec::new();
            let mut anchor_dict = Vec::new();
            if settings.natural_words {
                for &word in lang_lexicon {
                    if word.chars().nth(1).is_none() || !anchor_filter.matches_word(word) {
                        continue;
                    }
                    let mut score = 1.0;
                    let mut prev = None;
                    for ch in word.chars() {
                        if drill_chars.contains(&ch) {
                            score += 2.2;
                        }
                        if let (Some(boosts), Some(cp)) = (&bigram_boost, prev) {
                            if let Some(&m) = boosts.get(&(cp, ch as u32)) {
                                score += (m - 1.0) * 1.4;
                            }
                        }
                        prev = Some(ch as u32);
                    }
                    let add = |pool: &mut Vec<(&str, f64)>| {
                        let total = pool.last().map_or(0.0, |&(_, w)| w);
                        pool.push((word, total + score));
                    };
                    add(&mut anchor_dict);
                    if focused_cp.and_then(char::from_u32).is_some_and(|c| word.contains(c)) {
                        add(&mut focus_dict);
                    }
                    if review_cp.and_then(char::from_u32).is_some_and(|c| word.contains(c)) {
                        add(&mut review_dict);
                    }
                }
            }

            // Keep the review probability unchanged when there is no current focus.
            let focus_pool = if focus_dict.is_empty() { &anchor_dict } else { &focus_dict };
            let review_pool = if review_dict.is_empty() { &anchor_dict } else { &review_dict };
            let boosts = bigram_boost.as_ref();
            let mut pick_focus = lesson_picker(model, &focus_filter, boosts, focus_pool);
            let mut pick_review = lesson_picker(model, &review_filter, boosts, review_pool);
            let mut pick_anchor = lesson_picker(model, &anchor_filter, boosts, &anchor_dict);

            // Ramp acquisition density gently (42% -> 60%) for a brand-new unlocked key so
            // learners don't hit a jarring 0% -> 100% cliff on lesson 1 of a new letter!
            let is_brand_new_focus = drill_chars.is_empty()
                && lesson_keys.focused().is_some_and(|k| k.samples_count < 2);
            let acq_prob = if !drill_chars.is_empty() {
                0.85
            } else if is_brand_new_focus {
                0.42
            } else {
                0.60
            };
            let review_prob = if review_cp.is_some() { 0.25 } else { 0.0 };

            let mut words: Vec<String> = Vec::new();
            let mut chars_acc = 0usize;
            // Leave enough choices for random sampling even with only six letters.
            let pool_size = if drill_chars.is_empty() { anchor_dict.len() } else { focus_pool.len() };
            let cooldown = if pool_size == 0 { 6 } else { (pool_size * 4 / 5).clamp(1, 128) };
            while history.0.len() > cooldown {
                history.0.pop_front();
            }

            // Filter missed words for spaced corrective re-encoding: when `natural_words` is active,
            // only accept real dictionary words so leftover Markov pseudo-words never leak back in.
            let mut queued_remediation: VecDeque<String> = remediation_words
                .iter()
                .take(3)
                .filter_map(|missed| {
                    let clean: String = missed
                        .chars()
                        .filter(|c| c.is_ascii_alphabetic())
                        .map(|c| c.to_ascii_lowercase())
                        .collect();
                    if clean.len() < 2 || !anchor_filter.matches_word(&clean) {
                        return None;
                    }
                    if settings.natural_words && !lang_lexicon.contains(&clean.as_str()) {
                        return None;
                    }
                    Some(clean)
                })
                .collect();

            let mut unique = std::collections::HashSet::new();
            queued_remediation.retain(|word| unique.insert(word.clone()));
            let mut words_since_remed = 2usize;
            while chars_acc < target_chars {
                let raw_word = if words_since_remed >= 4 && !queued_remediation.is_empty() {
                    words_since_remed = 0;
                    queued_remediation.pop_front().unwrap()
                } else {
                    words_since_remed += 1;
                    let roll = rng.next_f64();
                    let (pick, preferred) = if roll < acq_prob {
                        (&mut pick_focus, focus_pool)
                    } else if roll < acq_prob + review_prob {
                        (&mut pick_review, review_pool)
                    } else {
                        (&mut pick_anchor, &anchor_dict)
                    };
                    history.draw(pick, preferred, &anchor_dict, &queued_remediation, rng)
                };
                history.remember(&raw_word, cooldown);
                let mangled = mangle_word(
                    &raw_word,
                    settings.capitals_ratio,
                    settings.punctuation_ratio,
                    rng,
                    |r| {
                        let extra = history.draw(&mut pick_anchor, &anchor_dict, &anchor_dict, &queued_remediation, r);
                        history.remember(&extra, cooldown);
                        extra
                    },
                );
                let repeat = settings.repeat_words.clamp(1, 5);
                for _ in 0..repeat {
                    chars_acc += mangled.len() + 1;
                    words.push(mangled.clone());
                    if chars_acc >= target_chars {
                        break;
                    }
                }
            }
            words.join(" ")
        }
        LessonType::Sentences => sentences::generate(
            Length::Characters(target_chars),
            settings.capitals_ratio,
            settings.punctuation_ratio,
            false,
            rng,
        ),
        LessonType::WordList => {
            let mut pool = common_words(settings.language, Some(model), settings.wordlist_size.max(50), rng);
            // Pop unseen words first while preserving the shuffled order of each group.
            let blocked: std::collections::HashSet<_> = history.0.iter().map(String::as_str).collect();
            pool.sort_by_key(|w| !blocked.contains(w));
            let mut draw = shuffled_draw(pool);
            let mut next_word = |rng: &mut Rng| {
                let word = draw(rng);
                history.remember(&word, 128);
                word
            };
            let mut words = Vec::new();
            let mut chars_acc = 0usize;
            while chars_acc < target_chars {
                let word = next_word(rng);
                let mangled = mangle_word(
                    &word,
                    settings.capitals_ratio,
                    settings.punctuation_ratio,
                    rng,
                    &mut next_word,
                );
                chars_acc += mangled.chars().count() + 1;
                words.push(mangled);
            }
            words.join(" ")
        }
        LessonType::Books => {
            let books = public_domain_books();
            let book = &books[settings.book_index % books.len()];
            let all_words: Vec<&str> = book.text.split_whitespace().collect();
            if all_words.is_empty() {
                return "No book text available.".to_string();
            }
            let mut words = Vec::new();
            let mut chars_acc = 0usize;
            while chars_acc < target_chars {
                if *book_word_cursor >= all_words.len() {
                    *book_word_cursor = 0;
                }
                let w = all_words[*book_word_cursor];
                *book_word_cursor += 1;
                chars_acc += w.len() + 1;
                words.push(w);
            }
            words.join(" ")
        }
        LessonType::Custom => {
            let src = if settings.custom_text.trim().is_empty() {
                "Paste your own text in Practice Settings to drill any vocabulary, notes, or technical terms."
            } else {
                settings.custom_text.as_str()
            };
            let mut pool: Vec<&str> = src.split_whitespace().collect();
            if pool.is_empty() {
                return "custom text".to_string();
            }
            if settings.custom_shuffle {
                rng.shuffle(&mut pool);
            }
            let mut words = Vec::new();
            let mut chars_acc = 0usize;
            while chars_acc < target_chars {
                if *custom_word_cursor >= pool.len() {
                    *custom_word_cursor = 0;
                }
                let w = pool[*custom_word_cursor];
                *custom_word_cursor += 1;
                chars_acc += w.len() + 1;
                words.push(w);
                if words.len() >= pool.len() && !settings.custom_repeat {
                    break;
                }
            }
            words.join(" ")
        }
        LessonType::Code => {
            let snippets = code_snippets(settings.code_language);
            let mut chosen: Vec<&str> = Vec::new();
            let mut chars_acc = 0usize;
            while chars_acc < target_chars.min(180) {
                let s = *rng.choose(snippets).unwrap_or(&snippets[0]);
                chars_acc += s.len() + 1;
                chosen.push(s);
                if chosen.len() >= 2 {
                    break;
                }
            }
            chosen.join(" ")
        }
        LessonType::Numbers => generate_numbers_lesson(settings.benford_numbers, rng),
        LessonType::Symbols => generate_symbols_lesson(custom_keymap, target_chars.min(130), rng),
    }
}

/// Generate targeted split-keyboard layer-chord drills (brackets, operators, quotes, digits, symbols)
/// drawn directly from the loaded keymap's non-base layers, interleaved with short real anchor words.
fn generate_symbols_lesson(
    custom_keymap: Option<&CustomKeymap>,
    target_chars: usize,
    rng: &mut Rng,
) -> String {
    const FALLBACK_SYMS: &[char] = &[
        '{', '}', '[', ']', '(', ')', '=', '+', '-', '*', '!', '@', '#', '$', '%', '^', '&', '\'',
        '"', '\\', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
    ];
    const ANCHORS: &[&str] = &[
        "key", "val", "idx", "len", "sum", "max", "min", "map", "vec", "cfg", "set", "get", "run",
        "tag", "row", "col", "bit", "net", "out", "err",
    ];

    let pool: Vec<char> = custom_keymap
        .map(CustomKeymap::layer_drill_chars)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| FALLBACK_SYMS.to_vec());

    let has = |c: char| pool.contains(&c);
    let digits: Vec<char> = pool.iter().copied().filter(|c| c.is_ascii_digit()).collect();
    let ops: Vec<char> = pool
        .iter()
        .copied()
        .filter(|c| matches!(c, '=' | '+' | '-' | '*' | '/' | '&' | '^' | '%' | '\\'))
        .collect();
    let sym_only: Vec<char> = pool
        .iter()
        .copied()
        .filter(|c| !c.is_ascii_digit() && !matches!(c, '{' | '}' | '[' | ']' | '(' | ')'))
        .collect();

    let mut pairs: Vec<(char, char)> = Vec::new();
    for (o, c) in [('{', '}'), ('[', ']'), ('(', ')'), ('"', '"'), ('\'', '\'')] {
        if has(o) && has(c) {
            pairs.push((o, c));
        }
    }

    let mut tokens: Vec<String> = Vec::new();
    let mut chars_acc = 0usize;
    while chars_acc < target_chars {
        let anchor = *rng.choose(ANCHORS).unwrap_or(&"key");
        let roll = rng.next_usize(4);
        let tok = match roll {
            0 if !pairs.is_empty() => {
                let &(o, c) = rng.choose(&pairs).unwrap();
                format!("{o}{anchor}{c}")
            }
            1 if !digits.is_empty() && !ops.is_empty() => {
                let d1 = *rng.choose(&digits).unwrap();
                let d2 = *rng.choose(&digits).unwrap();
                let op = *rng.choose(&ops).unwrap();
                format!("{anchor}{op}{d1}{d2}")
            }
            2 if !sym_only.is_empty() => {
                let s1 = *rng.choose(&sym_only).unwrap();
                let s2 = *rng.choose(&sym_only).unwrap();
                format!("{s1}{anchor}{s2}")
            }
            _ => {
                let c1 = *rng.choose(&pool).unwrap_or(&'=');
                let c2 = *rng.choose(&pool).unwrap_or(&'+');
                format!("{c1}{c2}{anchor}")
            }
        };
        chars_acc += tok.len() + 1;
        tokens.push(tok);
    }
    tokens.join(" ")
}

fn generate_numbers_lesson(benford: bool, rng: &mut Rng) -> String {
    // Benford's law first-digit probabilities: log10(1 + 1/d)
    const BENFORD_WEIGHTS: [(char, f64); 9] = [
        ('1', 0.30103),
        ('2', 0.17609),
        ('3', 0.12494),
        ('4', 0.09691),
        ('5', 0.07918),
        ('6', 0.06695),
        ('7', 0.05799),
        ('8', 0.05115),
        ('9', 0.04576),
    ];
    const ALL_DIGITS: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

    let mut words = Vec::new();
    let mut len_acc = 0usize;
    while len_acc < 55 {
        let digits_len = 3 + rng.next_usize(4);
        let mut word = String::with_capacity(digits_len);
        let mut last = '\0';
        for i in 0..digits_len {
            let mut picked;
            loop {
                picked = if i == 0 {
                    if benford {
                        rng.weighted_choose(&BENFORD_WEIGHTS, |&(_, w)| w)
                            .map(|&(c, _)| c)
                            .unwrap_or('1')
                    } else {
                        BENFORD_WEIGHTS[rng.next_usize(9)].0
                    }
                } else {
                    ALL_DIGITS[rng.next_usize(10)]
                };
                if picked != last {
                    break;
                }
            }
            last = picked;
            word.push(picked);
        }
        len_acc += word.len();
        words.push(word);
    }
    words.join(" ")
}

fn common_words(language: LanguageId, model: Option<&PhoneticModel>, limit: usize, rng: &mut Rng) -> Vec<&'static str> {
    let mut seen = std::collections::HashSet::new();
    let mut words: Vec<_> = word_lexicon(language).iter().copied()
        .filter(|word| model.is_none_or(|m| word.chars().all(|c| m.table.chain.index_of(c as u32).is_some())))
        .filter(|word| seen.insert(*word))
        .take(limit)
        .collect();
    if words.is_empty() {
        words.push("time");
    }
    rng.shuffle(&mut words);
    words
}

fn shuffled_draw(mut pool: Vec<&'static str>) -> impl FnMut(&mut Rng) -> String {
    let mut remaining = pool.len();
    move |rng| {
        if remaining == 0 {
            let last = pool[0];
            rng.shuffle(&mut pool);
            remaining = pool.len();
            if pool[remaining - 1] == last {
                pool.swap(0, remaining - 1);
            }
        }
        remaining -= 1;
        pool[remaining].to_owned()
    }
}

fn lesson_picker(
    model: &PhoneticModel,
    filter: &LetterFilter,
    boosts: Option<&std::collections::HashMap<(u32, u32), f64>>,
    dict: &[(&str, f64)],
) -> impl FnMut(&mut Rng) -> String {
    let mut generate = dict.is_empty().then(|| model.sampler(filter, boosts));
    move |rng| {
        if let Some(generate) = &mut generate {
            return generate(rng);
        }
        let total = dict.last().unwrap().1;
        let draw = rng.next_f64() * total;
        let index = dict.partition_point(|&(_, weight)| weight <= draw);
        dict[index.min(dict.len() - 1)].0.to_owned()
    }
}

fn mangle_word<F: FnMut(&mut Rng) -> String>(
    word: &str,
    capitals_ratio: f64,
    punct_ratio: f64,
    rng: &mut Rng,
    mut next_word: F,
) -> String {
    let mut out = if capitals_ratio > 0.0 && rng.next_f64() <= capitals_ratio {
        let mut chars = word.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => String::new(),
        }
    } else {
        word.to_string()
    };

    if punct_ratio > 0.0 && rng.next_f64() <= punct_ratio {
        const PUNCT: [(char, f64); 9] = [
            ('.', 0.30),
            (',', 0.28),
            ('-', 0.12),
            ('?', 0.08),
            ('!', 0.06),
            ('"', 0.05),
            ('\'', 0.05),
            (':', 0.03),
            (';', 0.03),
        ];
        if let Some(&(p, _)) = rng.weighted_choose(&PUNCT, |&(_, w)| w) {
            match p {
                '"' => out = format!("\"{out}\""),
                '\'' => out = format!("'{out}'"),
                '-' => out = format!("{out}-{}", next_word(rng)),
                other => out.push(other),
            }
        }
    }
    out
}

/// Text source selector for Typing Test mode (matching keybr.com's test text generators).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TypingTestSource {
    #[default]
    CommonWords,
    Phonetic,
    Quotes,
    Book,
    Sentences,
}

impl TypingTestSource {
    pub const ALL: [Self; 5] = [Self::CommonWords, Self::Phonetic, Self::Sentences, Self::Quotes, Self::Book];

    pub const fn label(self) -> &'static str {
        match self {
            Self::CommonWords => "Words",
            Self::Phonetic => "Phonetic",
            Self::Sentences => "Sentences (EN)",
            Self::Quotes => "Quotes",
            Self::Book => "Books",
        }
    }
}

/// Generate text for timed / word-count Typing Test mode (default English common words).
pub fn generate_typing_test_text(word_count: usize, punctuation: bool, numbers: bool, rng: &mut Rng) -> String {
    generate_typing_test_text_from_source(
        TypingTestSource::CommonWords,
        LanguageId::English,
        None,
        word_count,
        punctuation,
        numbers,
        rng,
    )
}

/// Generate Typing Test text. Sentence, book and quote sources use English.
pub fn generate_typing_test_text_from_source(
    source: TypingTestSource,
    language: LanguageId,
    model: Option<&PhoneticModel>,
    word_count: usize,
    punctuation: bool,
    numbers: bool,
    rng: &mut Rng,
) -> String {
    match source {
        TypingTestSource::Sentences => sentences::generate(
            Length::Words(word_count),
            f64::from(punctuation),
            f64::from(punctuation),
            numbers,
            rng,
        ),
        TypingTestSource::Quotes => {
            let quotes = typing_quotes();
            let mut words = Vec::with_capacity(word_count);
            while words.len() < word_count {
                let q = *rng.choose(quotes).unwrap_or(&quotes[0]);
                for w in q.split_whitespace() {
                    words.push(w.to_string());
                    if words.len() >= word_count {
                        break;
                    }
                }
            }
            words.join(" ")
        }
        TypingTestSource::Book => {
            let books = public_domain_books();
            let book = &books[rng.next_usize(books.len())];
            let all: Vec<&str> = book.text.split_whitespace().collect();
            if all.is_empty() {
                return "No book text available.".to_string();
            }
            let start = rng.next_usize(all.len());
            let mut words = Vec::with_capacity(word_count);
            for i in 0..word_count {
                words.push(all[(start + i) % all.len()]);
            }
            words.join(" ")
        }
        TypingTestSource::Phonetic => {
            if let Some(m) = model {
                let flt = LetterFilter::new(m.letters.iter().map(|l| l.code_point), None);
                let mut sample = m.sampler(&flt, None);
                let mut words = Vec::with_capacity(word_count);
                for i in 0..word_count {
                    if numbers && i > 0 && rng.next_f64() < 0.12 {
                        words.push(format!("{}", 10 + rng.next_usize(9990)));
                        continue;
                    }
                    let raw = sample(rng);
                    let cap = if punctuation && (i == 0 || rng.next_f64() < 0.14) { 1.0 } else { 0.0 };
                    let p = if punctuation { 0.18 } else { 0.0 };
                    words.push(mangle_word(&raw, cap, p, rng, &mut sample));
                }
                return words.join(" ");
            }
            generate_typing_test_text_from_source(
                TypingTestSource::CommonWords,
                language,
                None,
                word_count,
                punctuation,
                numbers,
                rng,
            )
        }
        TypingTestSource::CommonWords => {
            let mut draw = shuffled_draw(common_words(language, model, usize::MAX, rng));
            let mut words = Vec::with_capacity(word_count);
            for i in 0..word_count {
                if numbers && i > 0 && rng.next_f64() < 0.12 {
                    words.push(format!("{}", 10 + rng.next_usize(9990)));
                    continue;
                }
                let w = draw(rng);
                let cap = if punctuation && (i == 0 || rng.next_f64() < 0.14) { 1.0 } else { 0.0 };
                let p = if punctuation { 0.18 } else { 0.0 };
                words.push(mangle_word(&w, cap, p, rng, &mut draw));
            }
            words.join(" ")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::{CodeLanguage, english_word_lexicon};
    use crate::keyboard::LayoutId;
    use crate::result::{CharSample, Histogram, TypingResult};

    #[test]
    fn guided_lesson_unlocks_next_key_once_initial_six_reach_target() {
        let model = crate::build_default_english_model();
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let settings = LessonSettings {
            target_wpm: 40.0, // 200 CPM => 300ms per key
            auto_target: false,
            ..LessonSettings::default()
        };

        // True English unigram order must start with real top-6 letters (no rare-prefix `y` hijack!)
        let starter_chars: String = model.letters.iter().take(6).map(|l| l.ch).collect();
        assert!(
            !starter_chars.contains('y'),
            "starter 6 letters should not be distorted by post-quantization 'y': {starter_chars}"
        );

        // Initially 0 results => exactly 6 unlocked keys, first key focused.
        let empty_stats = KeyStatsMap::build(&model.letters, &[]);
        let initial = compute_lesson_keys(&model, &layout, &empty_stats, &settings);
        assert_eq!(initial.unlocked_count(), 6);
        assert!(initial.focused().is_some());

        // Now feed a clean result where all 6 initial letters are typed at 250ms (48 WPM > 40 WPM).
        let top6: Vec<CharSample> = model
            .letters
            .iter()
            .take(6)
            .map(|l| CharSample {
                code_point: l.code_point,
                hit_count: 15,
                miss_count: 0,
                time_to_type_ms: 250.0,
            })
            .collect();
        let fast_result = TypingResult {
            layout: LayoutId::QwertyUs,
            text_kind: TextKind::Generated,
            timestamp_ms: 1_700_000_000_000,
            length: 90,
            time_ms: 22_500,
            errors: 0,
            complexity: 6,
            speed_cpm: 240.0,
            accuracy: 1.0,
            score: 400.0,
            histogram: Histogram { samples: top6 },
            confusions: vec![],
            bigrams: vec![],
        };
        let trained_stats = KeyStatsMap::build(&model.letters, std::slice::from_ref(&fast_result));
        let next = compute_lesson_keys(&model, &layout, &trained_stats, &settings);
        assert_eq!(next.unlocked_count(), 7, "7th key should unlock");
        assert_eq!(
            next.focused().map(|k| k.letter.code_point),
            Some(model.letters[6].code_point),
            "newly unlocked 7th key should become focused"
        );

        // With auto pace, six equally fast keys can never all exceed 110% of their median.
        let repeats = [fast_result.clone(), fast_result.clone(), fast_result];
        let trained_stats = KeyStatsMap::build(&model.letters, &repeats);
        let auto = LessonSettings {
            auto_target: true,
            ..settings
        };
        assert!(effective_target_wpm(&trained_stats, &auto) > 48.0);
        let adaptive = compute_lesson_keys(&model, &layout, &trained_stats, &auto);
        assert_eq!(adaptive.unlocked_count(), 7);
        assert_eq!(adaptive.focused().unwrap().letter.ch, model.letters[6].ch);
    }

    #[test]
    fn learning_rate_predicts_remaining_lessons() {
        let samples: Vec<KeySample> = (0..14)
            .map(|i| {
                let ms = 500.0 - (i as f64) * 12.0;
                KeySample {
                    lesson_index: i,
                    timestamp_ms: 1_700_000_000_000 + (i as i64) * 60_000,
                    hit_count: 25,
                    miss_count: 0,
                    time_to_type_ms: ms,
                    filtered_time_to_type_ms: ms,
                }
            })
            .collect();
        let lr = LearningRate::compute(&samples, Target::from_wpm(45.0)).expect("lr");
        assert!(lr.certainty_r2.unwrap_or(0.0) > 0.95);
        assert!(lr.rate_cpm_per_lesson.unwrap_or(0.0) > 0.0);
        assert!(lr.remaining_lessons.is_some());
    }

    #[test]
    fn code_and_numbers_modes_generate_real_content() {
        let model = crate::build_default_english_model();
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let stats = KeyStatsMap::build(&model.letters, &[]);
        let mut rng = Rng::from_seed(99);
        let mut bc = 0;
        let mut cc = 0;

        let mut cfg = LessonSettings::default();
        cfg.lesson_type = LessonType::Numbers;
        let lk = compute_lesson_keys(&model, &layout, &stats, &cfg);
        let num_text = generate_lesson_text(&model, &lk, &cfg, &mut bc, &mut cc, &mut rng);
        assert!(num_text.chars().all(|c| c.is_ascii_digit() || c == ' '));

        cfg.lesson_type = LessonType::Code;
        cfg.code_language = CodeLanguage::Rust;
        let code_text = generate_lesson_text(&model, &lk, &cfg, &mut bc, &mut cc, &mut rng);
        assert!(code_text.len() > 40);
    }

    #[test]
    fn phonetic_starter_lessons_vary_within_the_unlocked_alphabet() {
        let model = crate::build_default_english_model();
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let stats = KeyStatsMap::build(&model.letters, &[]);
        let cfg = LessonSettings {
            natural_words: false,
            punctuation_ratio: 0.0,
            capitals_ratio: 0.0,
            ..LessonSettings::default()
        };
        let keys = compute_lesson_keys(&model, &layout, &stats, &cfg);
        let allowed = LetterFilter::new(keys.included().iter().map(|k| k.letter.code_point), None);
        let mut rng = Rng::from_seed(42);
        for _ in 0..32 {
            let text = generate_lesson_text(&model, &keys, &cfg, &mut 0, &mut 0, &mut rng);
            let words: std::collections::HashSet<_> = text.split_whitespace().collect();
            assert!(words.iter().all(|w| allowed.matches_word(w)));
            assert!(words.len() >= 10, "insufficient variety: {text}");
        }
    }

    #[test]
    fn real_words_guided_mode_never_leaks_pseudo_words_on_initial_six_keys() {
        let model = crate::build_default_english_model();
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let stats = KeyStatsMap::build(&model.letters, &[]);
        let cfg = LessonSettings {
            punctuation_ratio: 1.0,
            ..LessonSettings::default()
        };
        let mut lk = compute_lesson_keys(&model, &layout, &stats, &cfg);
        let dict: std::collections::HashSet<&str> = english_word_lexicon().iter().copied().collect();
        let mut rng = Rng::from_seed(42);
        let mut bc = 0;
        let mut cc = 0;

        // Test every one of the 6 starter keys as focus key — must emit 100% real English words!
        for focus_idx in 0..6 {
            for (i, k) in lk.keys.iter_mut().enumerate() {
                k.is_focused = i == focus_idx;
            }
            let text = generate_lesson_text(&model, &lk, &cfg, &mut bc, &mut cc, &mut rng);
            for w in text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()) {
                assert!(
                    dict.contains(w),
                    "focus idx {focus_idx} leaked non-dictionary pseudo-word '{w}' in: {text}"
                );
            }
        }
    }

    #[test]
    fn guided_english_has_real_words_for_each_new_letter() {
        let model = crate::build_default_english_model();
        let words = english_word_lexicon();
        for count in MIN_UNLOCKED_KEYS..=model.letters.len() {
            let active = &model.letters[..count];
            let focus = active[count - 1].code_point;
            let filter = LetterFilter::new(active.iter().map(|l| l.code_point), Some(focus));
            assert!(words.iter().any(|w| w.len() >= 2 && filter.matches_word(w)),
                "no real words for {}", active[count - 1].ch);
        }
    }

    #[test]
    fn real_words_mode_filters_pseudo_remediation_and_avoids_short_repeats() {
        let model = crate::build_default_english_model();
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let stats = KeyStatsMap::build(&model.letters, &[]);
        let cfg = LessonSettings::default();
        let lk = compute_lesson_keys(&model, &layout, &stats, &cfg);
        let dict: std::collections::HashSet<&str> = english_word_lexicon().iter().copied().collect();
        let mut rng = Rng::from_seed(77);
        let mut bc = 0;
        let mut cc = 0;

        let bad_remed = vec!["anot".to_string(), "tho".to_string(), "not".to_string()];
        let text = generate_lesson_text_adaptive(
            &model,
            &lk,
            None,
            &bad_remed,
            &[],
            cfg.target_wpm * 5.0,
            0,
            &cfg,
            &mut bc,
            &mut cc,
            &mut rng,
        );
        let ws: Vec<&str> = text.split_whitespace().collect();
        assert!(!ws.contains(&"anot"), "pseudo-word remediation leaked: {text}");
        assert!(!ws.contains(&"tho"), "pseudo-word remediation leaked: {text}");
        for w in &ws {
            assert!(dict.contains(w), "non-dict word '{w}' in: {text}");
        }
        for pair in ws.windows(2) {
            assert_ne!(pair[0], pair[1], "adjacent repeat in: {text}");
        }
    }

    #[test]
    fn symbols_mode_uses_loaded_totem_layer_chords() {
        let model = crate::build_default_english_model();
        let layout = KeyboardLayout::build(LayoutId::QwertyUs);
        let stats = KeyStatsMap::build(&model.letters, &[]);
        let mut cfg = LessonSettings::default();
        cfg.lesson_type = LessonType::Symbols;
        let lk = compute_lesson_keys(&model, &layout, &stats, &cfg);
        let km = CustomKeymap::builtin_totem_38();
        let mut rng = Rng::from_seed(123);
        let mut bc = 0;
        let mut cc = 0;

        let text = generate_lesson_text_for_keymap(
            &model,
            &lk,
            None,
            &[],
            &[],
            Some(&km),
            200.0,
            0,
            &cfg,
            &mut bc,
            &mut cc,
            &mut WordHistory::default(),
            &mut rng,
        );
        assert!(text.len() > 40);
        let mut layer_hits = 0usize;
        for ch in text.chars() {
            let chord = km
                .resolve_char(ch)
                .unwrap_or_else(|| panic!("char '{ch}' in symbols drill must resolve on Totem"));
            if chord.layer_idx > 0 {
                layer_hits += 1;
            }
        }
        assert!(layer_hits >= 10, "expected >=10 non-base layer chords, got {layer_hits} in: {text}");
    }
}
