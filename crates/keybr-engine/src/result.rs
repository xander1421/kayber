//! Keystroke histograms, typing results, per-key EMA mastery maps, summary stats,
//! confusion matrix, daily buckets, and compact binary `.kbr` serialization.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::keyboard::LayoutId;
use crate::math::EmaFilter;
use crate::phonetic::Letter;
use crate::text_input::Step;

/// Minimum valid inter-keystroke time (40 ms == 1500 CPM == 300 WPM).
pub const MIN_KEY_TIME_MS: f64 = 40.0;
/// Maximum valid inter-keystroke time (12000 ms == 5 CPM == 1 WPM).
pub const MAX_KEY_TIME_MS: f64 = 12_000.0;
/// Exponential smoothing factor for per-key speed tracking (matches keybr.com).
pub const KEY_EMA_ALPHA: f64 = 0.1;

const KBR_MAGIC_V1: &[u8; 8] = b"KBRRES01";
const KBR_MAGIC_V2: &[u8; 8] = b"KBRRES02";

/// Per-bigram transition latency & error aggregate inside one completed lesson.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BigramSample {
    pub prev_cp: u32,
    pub next_cp: u32,
    pub hit_count: u32,
    pub miss_count: u32,
    pub time_to_type_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextKind {
    Generated,
    Natural,
    Code,
    Numbers,
    TypingTest,
    CyberRace,
}

impl TextKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Generated => "Guided",
            Self::Natural => "Natural",
            Self::Code => "Code",
            Self::Numbers => "Numbers",
            Self::TypingTest => "Typing Test",
            Self::CyberRace => "Cyber Race",
        }
    }
}

/// Per-character aggregate inside one completed lesson.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharSample {
    pub code_point: u32,
    pub hit_count: u32,
    pub miss_count: u32,
    /// Mean non-typo inter-keystroke latency in milliseconds (`0.0` if no clean hits).
    pub time_to_type_ms: f64,
}

impl CharSample {
    pub fn is_valid(&self) -> bool {
        if self.time_to_type_ms > 0.0 {
            (MIN_KEY_TIME_MS..=MAX_KEY_TIME_MS).contains(&self.time_to_type_ms)
        } else {
            true
        }
    }
}

/// Lesson keystroke histogram sorted by `code_point`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Histogram {
    pub samples: Vec<CharSample>,
}

impl Histogram {
    pub fn from_steps(steps: &[Step]) -> Self {
        // Compute winsorization ceiling from median clean inter-keystroke latency
        // so a single multi-second distraction pause never poisons key EMA.
        let cap_ms = winsor_ceiling_ms(steps);

        struct Acc {
            hits: u32,
            misses: u32,
            time_sum: f64,
            time_count: u32,
        }
        let mut map: BTreeMap<u32, Acc> = BTreeMap::new();
        for step in steps {
            let folded_cp = char::from_u32(step.code_point)
                .and_then(|c| c.to_lowercase().next())
                .map(|c| c as u32)
                .unwrap_or(step.code_point);
            let entry = map.entry(folded_cp).or_insert(Acc {
                hits: 0,
                misses: 0,
                time_sum: 0.0,
                time_count: 0,
            });
            entry.hits += 1;
            if step.typo {
                entry.misses += 1;
            } else if step.time_to_type_ms >= MIN_KEY_TIME_MS {
                entry.time_sum += step.time_to_type_ms.min(cap_ms);
                entry.time_count += 1;
            }
        }
        let samples = map
            .into_iter()
            .map(|(cp, a)| CharSample {
                code_point: cp,
                hit_count: a.hits,
                miss_count: a.misses,
                time_to_type_ms: if a.time_sum > 0.0 && a.time_count > 0 {
                    (a.time_sum / (a.time_count as f64)).round()
                } else {
                    0.0
                },
            })
            .filter(CharSample::is_valid)
            .collect();
        Self { samples }
    }

    pub fn complexity(&self) -> usize {
        self.samples.len()
    }

    pub fn get(&self, code_point: u32) -> Option<&CharSample> {
        self.samples
            .binary_search_by_key(&code_point, |s| s.code_point)
            .ok()
            .map(|idx| &self.samples[idx])
    }

    pub fn is_valid(&self) -> bool {
        self.samples.len() >= 3 && self.samples.iter().all(CharSample::is_valid)
    }
}

/// One completed typing lesson or test result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypingResult {
    pub layout: LayoutId,
    pub text_kind: TextKind,
    /// Unix timestamp in milliseconds (UTC).
    pub timestamp_ms: i64,
    pub length: u32,
    pub time_ms: u32,
    pub errors: u32,
    pub complexity: u32,
    /// Typing speed in characters per minute (CPM). Divide by 5.0 for WPM.
    pub speed_cpm: f64,
    /// Accuracy in `[0.0, 1.0]`.
    pub accuracy: f64,
    /// Composite keybr score: `(speed_cpm * complexity / (errors + 1)) * (length / 50)`.
    pub score: f64,
    pub histogram: Histogram,
    #[serde(default)]
    pub confusions: Vec<(char, char)>,
    #[serde(default)]
    pub bigrams: Vec<BigramSample>,
}

impl TypingResult {
    pub fn from_steps(
        layout: LayoutId,
        text_kind: TextKind,
        timestamp_ms: i64,
        steps: &[Step],
        confusions: Vec<(char, char)>,
    ) -> Option<Self> {
        if steps.len() < 2 {
            return None;
        }
        let started = steps.first()?.timestamp_ms;
        let ended = steps.last()?.timestamp_ms;
        let time_ms = (ended - started).round().max(1.0) as u32;
        let length = steps.len() as u32;
        let errors = steps.iter().filter(|s| s.typo).count() as u32;
        // Skip the trigger keystroke (index 0) when building per-key latency histogram.
        let histogram = Histogram::from_steps(&steps[1..]);
        let bigrams = build_bigram_samples(steps);
        let complexity = histogram.complexity() as u32;
        let (speed_cpm, accuracy, score) = if length > 0 && time_ms > 0 && complexity > 0 {
            let speed = (length as f64) / ((time_ms as f64) / 1000.0) * 60.0;
            let acc = (length.saturating_sub(errors) as f64) / (length as f64);
            let sc = ((speed * (complexity as f64)) / ((errors + 1) as f64)) * ((length as f64) / 50.0);
            (speed, acc, sc)
        } else {
            (0.0, 0.0, 0.0)
        };
        Some(Self {
            layout,
            text_kind,
            timestamp_ms,
            length,
            time_ms,
            errors,
            complexity,
            speed_cpm,
            accuracy,
            score,
            histogram,
            confusions,
            bigrams,
        })
    }

    pub fn wpm(&self) -> f64 {
        self.speed_cpm / 5.0
    }

    pub fn is_valid(&self) -> bool {
        self.length >= 10
            && self.time_ms >= 1000
            && self.complexity >= 1
            && self.speed_cpm >= 1.0
            && self.histogram.is_valid()
    }
}

/// Convert inter-keystroke time in ms to speed in CPM (`60_000 / ms`).
#[inline]
pub fn time_to_speed_cpm(ms: f64) -> f64 {
    debug_assert!(ms > 0.0 && ms.is_finite());
    60_000.0 / ms.max(1e-6)
}

/// Convert speed in CPM to inter-keystroke time in ms (`60_000 / cpm`).
#[inline]
pub fn speed_cpm_to_time_ms(cpm: f64) -> f64 {
    debug_assert!(cpm > 0.0 && cpm.is_finite());
    60_000.0 / cpm.max(1e-6)
}

/// Single longitudinal sample for one key across lesson history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeySample {
    pub lesson_index: usize,
    pub timestamp_ms: i64,
    pub hit_count: u32,
    pub miss_count: u32,
    pub time_to_type_ms: f64,
    pub filtered_time_to_type_ms: f64,
}

/// Aggregated longitudinal performance of one letter.
#[derive(Debug, Clone)]
pub struct KeyStats {
    pub letter: Letter,
    pub samples: Vec<KeySample>,
    /// Effective accuracy-penalized EMA latency in ms.
    pub time_to_type_ms: Option<f64>,
    pub best_time_to_type_ms: Option<f64>,
    pub total_hits: u32,
    pub total_misses: u32,
    /// Accuracy over the most recent 5 lessons for this key (`1.0` when unseen).
    pub recent_accuracy: f64,
    pub last_timestamp_ms: Option<i64>,
    /// Leitner-like spaced-review stability in days (`[0.5, 60.0]`).
    pub stability_days: f64,
}

impl KeyStats {
    pub fn current_wpm(&self) -> Option<f64> {
        self.time_to_type_ms.map(|ms| time_to_speed_cpm(ms) / 5.0)
    }

    pub fn best_wpm(&self) -> Option<f64> {
        self.best_time_to_type_ms.map(|ms| time_to_speed_cpm(ms) / 5.0)
    }

    pub fn miss_ratio(&self) -> f64 {
        if self.total_hits == 0 {
            0.0
        } else {
            (self.total_misses as f64) / (self.total_hits as f64)
        }
    }

    /// Time-decayed confidence strictly for spaced-retrieval scheduling priority.
    pub fn decayed_confidence(&self, target_ms: f64, now_unix_ms: i64) -> f64 {
        let base = match self.time_to_type_ms {
            Some(ms) if ms > 0.0 => target_ms / ms,
            _ => 0.0,
        };
        let Some(last_ts) = self.last_timestamp_ms else {
            return base;
        };
        let elapsed_days = ((now_unix_ms - last_ts).max(0) as f64) / 86_400_000.0;
        let decay = (-elapsed_days / self.stability_days.max(0.5)).exp().max(0.70);
        base * decay
    }
}

/// Longitudinal per-key mastery map rebuilt from historical `TypingResult`s.
#[derive(Debug, Clone)]
pub struct KeyStatsMap {
    pub letters: Vec<Letter>,
    stats: HashMap<u32, KeyStats>,
}

impl KeyStatsMap {
    pub fn build(letters: &[Letter], results: &[TypingResult]) -> Self {
        let mut filters: HashMap<u32, EmaFilter> = letters
            .iter()
            .map(|l| (l.code_point, EmaFilter::new(KEY_EMA_ALPHA)))
            .collect();
        let mut stats: HashMap<u32, KeyStats> = letters
            .iter()
            .map(|l| {
                (
                    l.code_point,
                    KeyStats {
                        letter: l.clone(),
                        samples: Vec::new(),
                        time_to_type_ms: None,
                        best_time_to_type_ms: None,
                        total_hits: 0,
                        total_misses: 0,
                        recent_accuracy: 1.0,
                        last_timestamp_ms: None,
                        stability_days: 1.0,
                    },
                )
            })
            .collect();

        for (lesson_idx, res) in results.iter().enumerate() {
            for sample in &res.histogram.samples {
                if let (Some(ks), Some(flt)) = (
                    stats.get_mut(&sample.code_point),
                    filters.get_mut(&sample.code_point),
                ) {
                    ks.total_hits += sample.hit_count;
                    ks.total_misses += sample.miss_count;
                    ks.last_timestamp_ms = Some(res.timestamp_ms);

                    // If every occurrence was missed (0 clean hits), apply a real penalty sample
                    // instead of silently skipping the lesson!
                    let observed_ms = if sample.time_to_type_ms > 0.0 {
                        Some(sample.time_to_type_ms)
                    } else if sample.miss_count > 0 {
                        Some(
                            flt.value()
                                .map(|prev| (prev * 1.28).min(2400.0))
                                .unwrap_or(720.0),
                        )
                    } else {
                        None
                    };

                    if let Some(raw_ms) = observed_ms {
                        let sample_miss_rate = if sample.hit_count > 0 {
                            (sample.miss_count as f64) / (sample.hit_count as f64)
                        } else {
                            0.0
                        };
                        let penalized_ms = (raw_ms * (1.0 + 3.0 * sample_miss_rate)).min(3000.0);
                        let prev_ema = flt.value();
                        let filtered = flt.push_adaptive(penalized_ms);

                        ks.samples.push(KeySample {
                            lesson_index: lesson_idx,
                            timestamp_ms: res.timestamp_ms,
                            hit_count: sample.hit_count,
                            miss_count: sample.miss_count,
                            time_to_type_ms: raw_ms,
                            filtered_time_to_type_ms: filtered,
                        });
                        ks.time_to_type_ms = Some(filtered);
                        if sample_miss_rate <= 0.10 {
                            ks.best_time_to_type_ms = Some(match ks.best_time_to_type_ms {
                                Some(prev) => prev.min(filtered),
                                None => filtered,
                            });
                        }
                        if sample_miss_rate <= 0.06 && prev_ema.is_none_or(|p| filtered <= p * 1.05) {
                            ks.stability_days = (ks.stability_days * 1.65).min(60.0);
                        } else if sample_miss_rate > 0.12 {
                            ks.stability_days = (ks.stability_days * 0.6).max(0.5);
                        }
                    }
                }
            }
        }

        // Compute sliding 5-lesson recent accuracy for each key.
        for ks in stats.values_mut() {
            let tail = &ks.samples[ks.samples.len().saturating_sub(5)..];
            let hits: u32 = tail.iter().map(|s| s.hit_count).sum();
            let misses: u32 = tail.iter().map(|s| s.miss_count).sum();
            ks.recent_accuracy = if hits > 0 {
                (hits.saturating_sub(misses) as f64) / (hits as f64)
            } else {
                1.0
            };
        }

        Self {
            letters: letters.to_vec(),
            stats,
        }
    }

    pub fn get(&self, code_point: u32) -> Option<&KeyStats> {
        self.stats.get(&code_point)
    }

    pub fn iter(&self) -> impl Iterator<Item = &KeyStats> {
        self.letters.iter().filter_map(|l| self.stats.get(&l.code_point))
    }
}

/// Longitudinal motor-chunk bigram transition statistics `(prev_cp, next_cp)`.
#[derive(Debug, Clone)]
pub struct BigramStats {
    pub prev_cp: u32,
    pub next_cp: u32,
    pub ema_ms: f64,
    pub total_hits: u32,
    pub total_misses: u32,
}

impl BigramStats {
    pub fn miss_rate(&self) -> f64 {
        if self.total_hits == 0 {
            0.0
        } else {
            (self.total_misses as f64) / (self.total_hits as f64)
        }
    }

    pub fn weakness_score(&self, target_ms: f64) -> f64 {
        let speed_ratio = (self.ema_ms / target_ms.max(40.0)).max(0.5);
        speed_ratio * (1.0 + 3.0 * self.miss_rate())
    }
}

#[derive(Debug, Clone, Default)]
pub struct BigramStatsMap {
    map: HashMap<(u32, u32), BigramStats>,
}

impl BigramStatsMap {
    pub fn build(results: &[TypingResult]) -> Self {
        let mut filters: HashMap<(u32, u32), EmaFilter> = HashMap::new();
        let mut map: HashMap<(u32, u32), BigramStats> = HashMap::new();

        for res in results {
            for b in &res.bigrams {
                let key = (b.prev_cp, b.next_cp);
                let flt = filters.entry(key).or_insert_with(|| EmaFilter::new(0.2));
                let entry = map.entry(key).or_insert(BigramStats {
                    prev_cp: b.prev_cp,
                    next_cp: b.next_cp,
                    ema_ms: b.time_to_type_ms.max(120.0),
                    total_hits: 0,
                    total_misses: 0,
                });
                entry.total_hits += b.hit_count;
                entry.total_misses += b.miss_count;
                if b.time_to_type_ms > 0.0 {
                    entry.ema_ms = flt.push_adaptive(b.time_to_type_ms);
                } else if b.miss_count > 0 {
                    entry.ema_ms = flt.push_adaptive((entry.ema_ms * 1.25).min(2000.0));
                }
            }
        }
        Self { map }
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Top slowest / most error-prone bigrams `(prev, next, ema_ms, miss_rate)` with at least 2 hits.
    pub fn slowest_bigrams(&self, target_ms: f64, limit: usize) -> Vec<(char, char, f64, f64)> {
        let mut items: Vec<&BigramStats> = self
            .map
            .values()
            .filter(|b| b.total_hits >= 2)
            .collect();
        items.sort_by(|a, b| {
            b.weakness_score(target_ms)
                .partial_cmp(&a.weakness_score(target_ms))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        items
            .into_iter()
            .take(limit)
            .filter_map(|b| {
                Some((
                    char::from_u32(b.prev_cp)?,
                    char::from_u32(b.next_cp)?,
                    b.ema_ms,
                    b.miss_rate(),
                ))
            })
            .collect()
    }

    /// Transition boost multipliers `(prev_cp, next_cp) -> [1.0, 5.0]` for adaptive word generation.
    pub fn boost_weights(&self, target_ms: f64) -> HashMap<(u32, u32), f64> {
        let mut out = HashMap::new();
        for (&k, b) in &self.map {
            if b.total_hits >= 2 {
                let w = b.weakness_score(target_ms);
                if w > 1.05 {
                    out.insert(k, (1.0 + (w - 1.0) * 2.2).clamp(1.0, 5.0));
                }
            }
        }
        out
    }
}

fn winsor_ceiling_ms(steps: &[Step]) -> f64 {
    let mut clean: Vec<f64> = steps
        .iter()
        .filter(|s| !s.typo && s.time_to_type_ms >= MIN_KEY_TIME_MS && s.time_to_type_ms <= MAX_KEY_TIME_MS)
        .map(|s| s.time_to_type_ms)
        .collect();
    if clean.is_empty() {
        return 1800.0;
    }
    clean.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = clean[clean.len() / 2];
    (median * 2.5).clamp(600.0, 2500.0)
}

fn build_bigram_samples(steps: &[Step]) -> Vec<BigramSample> {
    let cap_ms = winsor_ceiling_ms(steps);
    struct Acc {
        hits: u32,
        misses: u32,
        time_sum: f64,
        time_count: u32,
    }
    let mut map: BTreeMap<(u32, u32), Acc> = BTreeMap::new();
    for pair in steps.windows(2) {
        let a = char::from_u32(pair[0].code_point).and_then(|c| c.to_lowercase().next());
        let b = char::from_u32(pair[1].code_point).and_then(|c| c.to_lowercase().next());
        let (Some(ca), Some(cb)) = (a, b) else {
            continue;
        };
        if !ca.is_alphabetic() || !cb.is_alphabetic() {
            continue;
        }
        let key = (ca as u32, cb as u32);
        let entry = map.entry(key).or_insert(Acc {
            hits: 0,
            misses: 0,
            time_sum: 0.0,
            time_count: 0,
        });
        entry.hits += 1;
        if pair[1].typo {
            entry.misses += 1;
        } else if !pair[0].typo && pair[1].time_to_type_ms >= MIN_KEY_TIME_MS {
            entry.time_sum += pair[1].time_to_type_ms.min(cap_ms);
            entry.time_count += 1;
        }
    }
    map.into_iter()
        .map(|((prev_cp, next_cp), a)| BigramSample {
            prev_cp,
            next_cp,
            hit_count: a.hits,
            miss_count: a.misses,
            time_to_type_ms: if a.time_count > 0 {
                (a.time_sum / (a.time_count as f64)).round()
            } else {
                0.0
            },
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MetricSummary {
    pub last: f64,
    pub delta: f64,
    pub min: f64,
    pub max: f64,
    pub avg: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SummaryStats {
    pub count: usize,
    pub total_time_ms: u64,
    pub speed_cpm: MetricSummary,
    pub accuracy: MetricSummary,
    pub score: MetricSummary,
}

impl SummaryStats {
    pub fn from_results(results: &[TypingResult]) -> Self {
        let mut s = Self::default();
        if results.is_empty() {
            return s;
        }
        let mut sum_speed = 0.0;
        let mut sum_acc = 0.0;
        let mut sum_score = 0.0;
        for (i, r) in results.iter().enumerate() {
            s.count += 1;
            s.total_time_ms += r.time_ms as u64;
            if i == 0 {
                s.speed_cpm = MetricSummary {
                    last: r.speed_cpm,
                    delta: r.speed_cpm,
                    min: r.speed_cpm,
                    max: r.speed_cpm,
                    avg: r.speed_cpm,
                };
                s.accuracy = MetricSummary {
                    last: r.accuracy,
                    delta: r.accuracy,
                    min: r.accuracy,
                    max: r.accuracy,
                    avg: r.accuracy,
                };
                s.score = MetricSummary {
                    last: r.score,
                    delta: r.score,
                    min: r.score,
                    max: r.score,
                    avg: r.score,
                };
                sum_speed = r.speed_cpm;
                sum_acc = r.accuracy;
                sum_score = r.score;
            } else {
                s.speed_cpm.delta = r.speed_cpm - s.speed_cpm.avg;
                s.speed_cpm.last = r.speed_cpm;
                s.speed_cpm.min = s.speed_cpm.min.min(r.speed_cpm);
                s.speed_cpm.max = s.speed_cpm.max.max(r.speed_cpm);
                sum_speed += r.speed_cpm;
                s.speed_cpm.avg = sum_speed / (s.count as f64);

                s.accuracy.delta = r.accuracy - s.accuracy.avg;
                s.accuracy.last = r.accuracy;
                s.accuracy.min = s.accuracy.min.min(r.accuracy);
                s.accuracy.max = s.accuracy.max.max(r.accuracy);
                sum_acc += r.accuracy;
                s.accuracy.avg = sum_acc / (s.count as f64);

                s.score.delta = r.score - s.score.avg;
                s.score.last = r.score;
                s.score.min = s.score.min.min(r.score);
                s.score.max = s.score.max.max(r.score);
                sum_score += r.score;
                s.score.avg = sum_score / (s.count as f64);
            }
        }
        s
    }
}

/// Top character confusion counts `(expected, actual, count)` sorted descending.
pub fn build_confusion_list(results: &[TypingResult]) -> Vec<(char, char, u32)> {
    let mut map: HashMap<(char, char), u32> = HashMap::new();
    for r in results {
        for &(exp, act) in &r.confusions {
            *map.entry((exp, act)).or_insert(0) += 1;
        }
    }
    let mut out: Vec<(char, char, u32)> = map
        .into_iter()
        .map(|((e, a), c)| (e, a, c))
        .collect();
    out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Accuracy streak achievements across lesson history (matching keybr.com Profile AccuracyStreaks).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccuracyStreaks {
    pub current_95: usize,
    pub best_95: usize,
    pub best_98: usize,
    pub best_100: usize,
    pub total_perfect_100: usize,
}

impl AccuracyStreaks {
    pub fn from_results(results: &[TypingResult]) -> Self {
        let mut cur_95 = 0usize;
        let mut best_95 = 0usize;
        let mut cur_98 = 0usize;
        let mut best_98 = 0usize;
        let mut cur_100 = 0usize;
        let mut best_100 = 0usize;
        let mut total_perfect_100 = 0usize;
        for r in results {
            if r.accuracy >= 0.95 {
                cur_95 += 1;
                best_95 = best_95.max(cur_95);
            } else {
                cur_95 = 0;
            }
            if r.accuracy >= 0.98 {
                cur_98 += 1;
                best_98 = best_98.max(cur_98);
            } else {
                cur_98 = 0;
            }
            if r.errors == 0 && r.length >= 10 {
                cur_100 += 1;
                best_100 = best_100.max(cur_100);
                total_perfect_100 += 1;
            } else {
                cur_100 = 0;
            }
        }
        Self {
            current_95: cur_95,
            best_95,
            best_98,
            best_100,
            total_perfect_100,
        }
    }
}

/// Daily activity totals keyed by UTC day number (`timestamp_ms / 86_400_000`).
#[derive(Debug, Clone)]
pub struct DailyBucket {
    pub day_index: i64,
    pub lessons: u32,
    pub total_time_ms: u64,
    pub avg_wpm: f64,
}

pub fn build_daily_buckets(results: &[TypingResult]) -> Vec<DailyBucket> {
    build_daily_buckets_local(results, 0)
}

pub fn build_daily_buckets_local(results: &[TypingResult], tz_offset_ms: i64) -> Vec<DailyBucket> {
    let mut map: BTreeMap<i64, (u32, u64, f64)> = BTreeMap::new();
    for r in results {
        let day = (r.timestamp_ms + tz_offset_ms).div_euclid(86_400_000);
        let entry = map.entry(day).or_insert((0, 0, 0.0));
        entry.0 += 1;
        entry.1 += r.time_ms as u64;
        entry.2 += r.wpm();
    }
    map.into_iter()
        .map(|(day_index, (lessons, total_time_ms, sum_wpm))| DailyBucket {
            day_index,
            lessons,
            total_time_ms,
            avg_wpm: sum_wpm / (lessons.max(1) as f64),
        })
        .collect()
}

/// Non-punitive habit consistency summary (local day + 1 rest/grace day per 7-day cadence).
#[derive(Debug, Clone, Copy, Default)]
pub struct HabitSummary {
    pub today_ms: u64,
    pub today_ratio: f64,
    pub days_active_last_7: usize,
    pub goal_days_last_7: usize,
    pub cadence_streak_days: usize,
    pub total_active_days: usize,
}

impl HabitSummary {
    pub fn from_results(
        results: &[TypingResult],
        daily_goal_minutes: u32,
        now_unix_ms: i64,
        tz_offset_ms: i64,
    ) -> Self {
        let buckets = build_daily_buckets_local(results, tz_offset_ms);
        let today = (now_unix_ms + tz_offset_ms).div_euclid(86_400_000);
        let goal_ms = (daily_goal_minutes.max(1) as u64) * 60_000;
        let by_day: HashMap<i64, u64> = buckets.iter().map(|b| (b.day_index, b.total_time_ms)).collect();

        let today_ms = by_day.get(&today).copied().unwrap_or(0);
        let today_ratio = (today_ms as f64) / (goal_ms as f64);

        let mut days_active_last_7 = 0usize;
        let mut goal_days_last_7 = 0usize;
        for d in (today - 6)..=today {
            if let Some(&ms) = by_day.get(&d) {
                if ms > 0 {
                    days_active_last_7 += 1;
                }
                if ms >= goal_ms {
                    goal_days_last_7 += 1;
                }
            }
        }

        // Non-punitive cadence streak: counts active days backwards from today (or yesterday if
        // user hasn't started yet today), allowing 1 rest/recovery day per 7-day block.
        let mut streak = 0usize;
        let mut day = if today_ms > 0 { today } else { today - 1 };
        let mut rest_used_in_block = 0usize;
        let mut block_len = 0usize;
        for _ in 0..365 {
            let active = by_day.get(&day).copied().unwrap_or(0) > 0;
            if active {
                streak += 1;
                block_len += 1;
                if block_len >= 7 {
                    block_len = 0;
                    rest_used_in_block = 0;
                }
            } else if streak > 0 && rest_used_in_block == 0 {
                rest_used_in_block = 1;
                block_len += 1;
            } else {
                break;
            }
            day -= 1;
        }

        Self {
            today_ms,
            today_ratio,
            days_active_last_7,
            goal_days_last_7,
            cadence_streak_days: streak,
            total_active_days: buckets.len(),
        }
    }
}

/// Encode a slice of results into compact `.kbr` binary format (`KBRRES02`: includes confusions + bigrams).
pub fn encode_results_binary(results: &[TypingResult]) -> Vec<u8> {
    let mut out = Vec::with_capacity(results.len() * 96 + 16);
    out.extend_from_slice(KBR_MAGIC_V2);
    out.extend_from_slice(&(results.len() as u32).to_le_bytes());
    for r in results {
        out.push(layout_to_u8(r.layout));
        out.push(kind_to_u8(r.text_kind));
        out.extend_from_slice(&r.timestamp_ms.to_le_bytes());
        out.extend_from_slice(&r.length.to_le_bytes());
        out.extend_from_slice(&r.time_ms.to_le_bytes());
        out.extend_from_slice(&r.errors.to_le_bytes());
        out.extend_from_slice(&(r.histogram.samples.len() as u16).to_le_bytes());
        for s in &r.histogram.samples {
            out.extend_from_slice(&s.code_point.to_le_bytes());
            out.extend_from_slice(&s.hit_count.to_le_bytes());
            out.extend_from_slice(&s.miss_count.to_le_bytes());
            out.extend_from_slice(&(s.time_to_type_ms.round() as u32).to_le_bytes());
        }
        let conf_len = r.confusions.len().min(u16::MAX as usize);
        out.extend_from_slice(&(conf_len as u16).to_le_bytes());
        for &(exp, act) in r.confusions.iter().take(conf_len) {
            out.extend_from_slice(&(exp as u32).to_le_bytes());
            out.extend_from_slice(&(act as u32).to_le_bytes());
        }
        let bg_len = r.bigrams.len().min(u16::MAX as usize);
        out.extend_from_slice(&(bg_len as u16).to_le_bytes());
        for b in r.bigrams.iter().take(bg_len) {
            out.extend_from_slice(&b.prev_cp.to_le_bytes());
            out.extend_from_slice(&b.next_cp.to_le_bytes());
            out.extend_from_slice(&b.hit_count.to_le_bytes());
            out.extend_from_slice(&b.miss_count.to_le_bytes());
            out.extend_from_slice(&(b.time_to_type_ms.round() as u32).to_le_bytes());
        }
    }
    out
}

/// Decode compact `.kbr` binary format (`KBRRES01` or `KBRRES02`) back into `Vec<TypingResult>`.
pub fn decode_results_binary(bytes: &[u8]) -> Result<Vec<TypingResult>, String> {
    if bytes.len() < 12 {
        return Err("invalid .kbr binary header".into());
    }
    let is_v2 = if &bytes[0..8] == KBR_MAGIC_V2 {
        true
    } else if &bytes[0..8] == KBR_MAGIC_V1 {
        false
    } else {
        return Err("invalid .kbr binary header".into());
    };
    let mut pos = 8;
    let count = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
    pos += 4;
    let mut out = Vec::with_capacity(count.min(100_000));
    for _ in 0..count {
        if pos + 24 > bytes.len() {
            return Err("truncated .kbr record".into());
        }
        let layout = u8_to_layout(bytes[pos])?;
        let text_kind = u8_to_kind(bytes[pos + 1])?;
        pos += 2;
        let timestamp_ms = i64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
        pos += 8;
        let length = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let time_ms = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let errors = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
        pos += 4;
        let sample_count = u16::from_le_bytes(bytes[pos..pos + 2].try_into().unwrap()) as usize;
        pos += 2;
        if pos + sample_count * 16 > bytes.len() {
            return Err("truncated .kbr histogram".into());
        }
        let mut samples = Vec::with_capacity(sample_count);
        for _ in 0..sample_count {
            let code_point = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
            let hit_count = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            let miss_count = u32::from_le_bytes(bytes[pos + 8..pos + 12].try_into().unwrap());
            let time_to_type_ms =
                u32::from_le_bytes(bytes[pos + 12..pos + 16].try_into().unwrap()) as f64;
            pos += 16;
            samples.push(CharSample {
                code_point,
                hit_count,
                miss_count,
                time_to_type_ms,
            });
        }
        let mut confusions = Vec::new();
        let mut bigrams = Vec::new();
        if is_v2 {
            if pos + 2 > bytes.len() {
                return Err("truncated .kbr confusions header".into());
            }
            let conf_len = u16::from_le_bytes(bytes[pos..pos + 2].try_into().unwrap()) as usize;
            pos += 2;
            if pos + conf_len * 8 > bytes.len() {
                return Err("truncated .kbr confusions".into());
            }
            confusions.reserve(conf_len);
            for _ in 0..conf_len {
                let exp = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
                let act = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
                pos += 8;
                if let (Some(ce), Some(ca)) = (char::from_u32(exp), char::from_u32(act)) {
                    confusions.push((ce, ca));
                }
            }
            if pos + 2 > bytes.len() {
                return Err("truncated .kbr bigrams header".into());
            }
            let bg_len = u16::from_le_bytes(bytes[pos..pos + 2].try_into().unwrap()) as usize;
            pos += 2;
            if pos + bg_len * 20 > bytes.len() {
                return Err("truncated .kbr bigrams".into());
            }
            bigrams.reserve(bg_len);
            for _ in 0..bg_len {
                let prev_cp = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
                let next_cp = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
                let hit_count = u32::from_le_bytes(bytes[pos + 8..pos + 12].try_into().unwrap());
                let miss_count = u32::from_le_bytes(bytes[pos + 12..pos + 16].try_into().unwrap());
                let time_to_type_ms =
                    u32::from_le_bytes(bytes[pos + 16..pos + 20].try_into().unwrap()) as f64;
                pos += 20;
                bigrams.push(BigramSample {
                    prev_cp,
                    next_cp,
                    hit_count,
                    miss_count,
                    time_to_type_ms,
                });
            }
        }
        let histogram = Histogram { samples };
        let complexity = histogram.complexity() as u32;
        let speed_cpm = if time_ms > 0 {
            (length as f64) / ((time_ms as f64) / 1000.0) * 60.0
        } else {
            0.0
        };
        let accuracy = if length > 0 {
            (length.saturating_sub(errors) as f64) / (length as f64)
        } else {
            0.0
        };
        let score = ((speed_cpm * (complexity as f64)) / ((errors + 1) as f64))
            * ((length as f64) / 50.0);
        out.push(TypingResult {
            layout,
            text_kind,
            timestamp_ms,
            length,
            time_ms,
            errors,
            complexity,
            speed_cpm,
            accuracy,
            score,
            histogram,
            confusions,
            bigrams,
        });
    }
    Ok(out)
}

fn layout_to_u8(id: LayoutId) -> u8 {
    match id {
        LayoutId::QwertyUs => 0,
        LayoutId::QwertyUk => 1,
        LayoutId::Dvorak => 2,
        LayoutId::Colemak => 3,
        LayoutId::ColemakDh => 4,
        LayoutId::Workman => 5,
        LayoutId::AzertyFr => 6,
        LayoutId::QwertzDe => 7,
    }
}

fn u8_to_layout(v: u8) -> Result<LayoutId, String> {
    Ok(match v {
        0 => LayoutId::QwertyUs,
        1 => LayoutId::QwertyUk,
        2 => LayoutId::Dvorak,
        3 => LayoutId::Colemak,
        4 => LayoutId::ColemakDh,
        5 => LayoutId::Workman,
        6 => LayoutId::AzertyFr,
        7 => LayoutId::QwertzDe,
        _ => return Err(format!("unknown layout code {v}")),
    })
}

fn kind_to_u8(k: TextKind) -> u8 {
    match k {
        TextKind::Generated => 0,
        TextKind::Natural => 1,
        TextKind::Code => 2,
        TextKind::Numbers => 3,
        TextKind::TypingTest => 4,
        TextKind::CyberRace => 5,
    }
}

fn u8_to_kind(v: u8) -> Result<TextKind, String> {
    Ok(match v {
        0 => TextKind::Generated,
        1 => TextKind::Natural,
        2 => TextKind::Code,
        3 => TextKind::Numbers,
        4 => TextKind::TypingTest,
        5 => TextKind::CyberRace,
        _ => return Err(format!("unknown text kind {v}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_codec_roundtrips_typing_results() {
        let steps: Vec<Step> = "enter letter silent"
            .chars()
            .enumerate()
            .map(|(i, c)| Step {
                timestamp_ms: 1000.0 + (i as f64) * 180.0,
                code_point: c as u32,
                time_to_type_ms: if i == 0 { 0.0 } else { 180.0 },
                typo: i == 4,
            })
            .collect();
        let res = TypingResult::from_steps(
            LayoutId::Colemak,
            TextKind::Generated,
            1_700_000_000_000,
            &steps,
            vec![('r', 't')],
        )
        .expect("result");
        assert!(res.is_valid());
        let bytes = encode_results_binary(&[res.clone()]);
        let decoded = decode_results_binary(&bytes).expect("decode");
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].layout, LayoutId::Colemak);
        assert_eq!(decoded[0].length, res.length);
        assert_eq!(decoded[0].histogram.samples.len(), res.histogram.samples.len());
        assert_eq!(decoded[0].confusions, res.confusions);
        assert_eq!(decoded[0].bigrams.len(), res.bigrams.len());
        assert!(!decoded[0].bigrams.is_empty());
    }

    #[test]
    fn outlier_pause_winsorized_and_zero_hit_miss_penalized() {
        // One 8-second distraction pause among 180ms strokes must be winsorized
        let mut steps: Vec<Step> = "enter enter enter"
            .chars()
            .enumerate()
            .map(|(i, c)| Step {
                timestamp_ms: 1000.0 + (i as f64) * 180.0,
                code_point: c as u32,
                time_to_type_ms: if i == 0 {
                    0.0
                } else if i == 5 {
                    8500.0
                } else {
                    180.0
                },
                typo: false,
            })
            .collect();
        let h = Histogram::from_steps(&steps[1..]);
        let e_sample = h.get('e' as u32).expect("e");
        assert!(e_sample.time_to_type_ms < 450.0, "pause should be winsorized: {}", e_sample.time_to_type_ms);

        // Zero-clean-hit 100% miss lesson must still push penalty into KeyStatsMap
        steps.clear();
        let letter_e = Letter::new('e', 0.12);
        let bad = TypingResult {
            layout: LayoutId::QwertyUs,
            text_kind: TextKind::Generated,
            timestamp_ms: 1_700_000_000_000,
            length: 20,
            time_ms: 5000,
            errors: 20,
            complexity: 1,
            speed_cpm: 100.0,
            accuracy: 0.0,
            score: 0.0,
            histogram: Histogram {
                samples: vec![CharSample {
                    code_point: 'e' as u32,
                    hit_count: 5,
                    miss_count: 5,
                    time_to_type_ms: 0.0,
                }],
            },
            confusions: vec![],
            bigrams: vec![],
        };
        let ksm = KeyStatsMap::build(&[letter_e], &[bad]);
        let ks = ksm.get('e' as u32).expect("ks");
        assert!(ks.time_to_type_ms.unwrap_or(0.0) >= 600.0);
        assert!(ks.recent_accuracy < 0.01);
    }

    #[test]
    fn non_punitive_habit_streak_allows_one_rest_day_per_week() {
        let day_ms = 86_400_000i64;
        let base = 1_700_000_000_000i64;
        // Practiced days 0, 1, 2, (rest day 3), 4, 5
        let make = |d: i64| TypingResult {
            layout: LayoutId::QwertyUs,
            text_kind: TextKind::Generated,
            timestamp_ms: base + d * day_ms,
            length: 100,
            time_ms: 900_000, // 15m
            errors: 0,
            complexity: 6,
            speed_cpm: 220.0,
            accuracy: 0.99,
            score: 400.0,
            histogram: Histogram::default(),
            confusions: vec![],
            bigrams: vec![],
        };
        let results = vec![make(0), make(1), make(2), make(4), make(5)];
        let h = HabitSummary::from_results(&results, 15, base + 5 * day_ms, 0);
        assert_eq!(h.cadence_streak_days, 5);
        assert_eq!(h.days_active_last_7, 5);
        assert_eq!(h.goal_days_last_7, 5);
    }
}
