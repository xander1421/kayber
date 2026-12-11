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

const KBR_MAGIC: &[u8; 8] = b"KBRRES01";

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
        struct Acc {
            hits: u32,
            misses: u32,
            time_sum: f64,
            time_count: u32,
        }
        let mut map: BTreeMap<u32, Acc> = BTreeMap::new();
        for step in steps {
            let entry = map.entry(step.code_point).or_insert(Acc {
                hits: 0,
                misses: 0,
                time_sum: 0.0,
                time_count: 0,
            });
            entry.hits += 1;
            if step.typo {
                entry.misses += 1;
            } else if step.time_to_type_ms > 0.0 {
                entry.time_sum += step.time_to_type_ms;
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
    pub time_to_type_ms: Option<f64>,
    pub best_time_to_type_ms: Option<f64>,
    pub total_hits: u32,
    pub total_misses: u32,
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
                    if sample.time_to_type_ms > 0.0 {
                        let filtered = flt.push(sample.time_to_type_ms);
                        ks.samples.push(KeySample {
                            lesson_index: lesson_idx,
                            timestamp_ms: res.timestamp_ms,
                            hit_count: sample.hit_count,
                            miss_count: sample.miss_count,
                            time_to_type_ms: sample.time_to_type_ms,
                            filtered_time_to_type_ms: filtered,
                        });
                        ks.time_to_type_ms = Some(filtered);
                        ks.best_time_to_type_ms = Some(match ks.best_time_to_type_ms {
                            Some(prev) => prev.min(filtered),
                            None => filtered,
                        });
                    }
                }
            }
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

/// Daily activity totals keyed by UTC day number (`timestamp_ms / 86_400_000`).
#[derive(Debug, Clone)]
pub struct DailyBucket {
    pub day_index: i64,
    pub lessons: u32,
    pub total_time_ms: u64,
    pub avg_wpm: f64,
}

pub fn build_daily_buckets(results: &[TypingResult]) -> Vec<DailyBucket> {
    let mut map: BTreeMap<i64, (u32, u64, f64)> = BTreeMap::new();
    for r in results {
        let day = r.timestamp_ms.div_euclid(86_400_000);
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

/// Encode a slice of results into compact `.kbr` binary format (`KBRRES01`).
pub fn encode_results_binary(results: &[TypingResult]) -> Vec<u8> {
    let mut out = Vec::with_capacity(results.len() * 64 + 16);
    out.extend_from_slice(KBR_MAGIC);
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
    }
    out
}

/// Decode compact `.kbr` binary format back into `Vec<TypingResult>`.
pub fn decode_results_binary(bytes: &[u8]) -> Result<Vec<TypingResult>, String> {
    if bytes.len() < 12 || &bytes[0..8] != KBR_MAGIC {
        return Err("invalid .kbr binary header".into());
    }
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
            confusions: Vec::new(),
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
    }
}
