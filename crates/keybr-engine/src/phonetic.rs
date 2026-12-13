//! Cleanroom phonetic Markov chain word generator (`TransitionTable` order 3).
//! Builds a quantized character transition table from any word lexicon, computes
//! unigram/bigram distributions, indexes valid prefixes for focused weak-key generation,
//! and supports compact binary serialization.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::rng::Rng;

const SPACE: u32 = 0x0020;
const MIN_WORD_LEN: usize = 3;
const MAX_WORD_LEN: usize = 10;
const KPM_MAGIC: &[u8; 8] = b"KBRPM001";

/// Weighted letter metadata in a language alphabet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Letter {
    pub ch: char,
    pub code_point: u32,
    /// Relative frequency in `[0.0, 1.0]` normalized across the alphabet.
    pub frequency: f64,
}

impl Letter {
    pub fn new(ch: char, frequency: f64) -> Self {
        Self {
            ch,
            code_point: ch as u32,
            frequency,
        }
    }
}

/// Filter restricting generated words to currently unlocked letters plus an optional focus key.
#[derive(Debug, Clone)]
pub struct LetterFilter {
    ascii: u128,
    other: HashSet<u32>,
    focused: Option<u32>,
}

impl LetterFilter {
    pub fn new(included: impl IntoIterator<Item = u32>, focused: Option<u32>) -> Self {
        let mut ascii = 0u128;
        let mut other = HashSet::new();
        for cp in included {
            if cp < 128 {
                ascii |= 1 << cp;
            } else {
                other.insert(cp);
            }
        }
        Self {
            ascii,
            other,
            focused,
        }
    }

    pub fn includes(&self, cp: u32) -> bool {
        if cp < 128 {
            self.ascii & (1 << cp) != 0
        } else {
            self.other.contains(&cp)
        }
    }

    pub fn focused(&self) -> Option<u32> {
        self.focused
    }

    pub fn matches_word(&self, word: &str) -> bool {
        let mut has_focus = self.focused.is_none();
        for ch in word.chars() {
            let cp = ch as u32;
            if !self.includes(cp) {
                return false;
            }
            if self.focused == Some(cp) {
                has_focus = true;
            }
        }
        has_focus
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionEntry {
    pub code_point: u32,
    pub weight: u8,
}

/// N-gram chain addressing helper over an ordered alphabet (index 0 is always space `0x20`).
#[derive(Debug, Clone)]
pub struct Chain {
    pub order: usize,
    pub alphabet: Vec<u32>,
    lookup: HashMap<u32, usize>,
    offsets: Vec<usize>,
    pub segments_count: usize,
    pub total_entries: usize,
}

impl Chain {
    pub fn new(order: usize, mut alphabet: Vec<u32>) -> Self {
        assert!(order >= 2, "Markov chain order must be >= 2");
        if !alphabet.contains(&SPACE) {
            alphabet.insert(0, SPACE);
        }
        let size = alphabet.len();
        let lookup: HashMap<u32, usize> = alphabet
            .iter()
            .enumerate()
            .map(|(idx, &cp)| (cp, idx))
            .collect();
        let mut offsets = vec![1usize; order];
        for i in 0..order {
            offsets[i] = size.pow((order - 1 - i) as u32);
        }
        let segments_count = size.pow((order - 1) as u32);
        let total_entries = size.pow(order as u32);
        Self {
            order,
            alphabet,
            lookup,
            offsets,
            segments_count,
            total_entries,
        }
    }

    #[inline]
    pub fn size(&self) -> usize {
        self.alphabet.len()
    }

    #[inline]
    pub fn index_of(&self, cp: u32) -> Option<usize> {
        self.lookup.get(&cp).copied()
    }

    #[inline]
    pub fn code_point_at(&self, idx: usize) -> u32 {
        self.alphabet[idx]
    }

    pub fn segment_index(&self, prefix: &[u32]) -> usize {
        let len = prefix.len();
        let ctx_len = self.order - 1;
        let mut idx = 0usize;
        for i in 0..ctx_len {
            let pos_signed = (len as isize) - (ctx_len as isize) + (i as isize);
            let cp = if pos_signed >= 0 {
                prefix[pos_signed as usize]
            } else {
                SPACE
            };
            let alpha_idx = self.index_of(cp).unwrap_or(0);
            idx += alpha_idx * self.offsets[i + 1];
        }
        idx
    }

    pub fn entry_index(&self, window: &[u32]) -> usize {
        let len = window.len();
        let mut idx = 0usize;
        for i in 0..self.order {
            let pos_signed = (len as isize) - (self.order as isize) + (i as isize);
            let cp = if pos_signed >= 0 {
                window[pos_signed as usize]
            } else {
                SPACE
            };
            let alpha_idx = self.index_of(cp).unwrap_or(0);
            idx += alpha_idx * self.offsets[i];
        }
        idx
    }
}

/// Sparse quantized Markov transition table.
#[derive(Debug, Clone)]
pub struct TransitionTable {
    pub chain: Chain,
    pub segments: Vec<Vec<TransitionEntry>>,
    /// Raw pre-quantization unigram counts aligned with `chain.alphabet` (prevents rare-prefix distortion).
    pub unigram_counts: Vec<f64>,
}

impl TransitionTable {
    pub fn segment(&self, prefix: &[u32]) -> &[TransitionEntry] {
        let idx = self.chain.segment_index(prefix);
        &self.segments[idx]
    }

    /// Build normalized letter frequencies (excluding space) from true corpus unigrams.
    pub fn letters(&self) -> Vec<Letter> {
        let mut totals: HashMap<u32, f64> = self
            .chain
            .alphabet
            .iter()
            .copied()
            .filter(|&cp| cp != SPACE)
            .map(|cp| (cp, 0.0))
            .collect();
        let has_raw = self.unigram_counts.len() == self.chain.alphabet.len()
            && self.unigram_counts.iter().any(|&c| c > 0.0);
        if has_raw {
            for (&cp, &count) in self.chain.alphabet.iter().zip(self.unigram_counts.iter()) {
                if let Some(slot) = totals.get_mut(&cp) {
                    *slot = count;
                }
            }
        } else {
            for seg in &self.segments {
                for entry in seg {
                    if let Some(slot) = totals.get_mut(&entry.code_point) {
                        *slot += entry.weight as f64;
                    }
                }
            }
        }
        let sum: f64 = totals.values().sum();
        let denom = if sum > 0.0 { sum } else { 1.0 };
        let mut letters: Vec<Letter> = totals
            .into_iter()
            .filter_map(|(cp, count)| char::from_u32(cp).map(|ch| Letter::new(ch, count / denom)))
            .collect();
        letters.sort_by(|a, b| {
            b.frequency
                .partial_cmp(&a.frequency)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.code_point.cmp(&b.code_point))
        });
        letters
    }

    /// Unigram frequency table (`code_point -> weight`).
    pub fn ngram1(&self) -> HashMap<u32, f64> {
        let mut out = HashMap::new();
        for seg in &self.segments {
            for entry in seg {
                *out.entry(entry.code_point).or_insert(0.0) += entry.weight as f64;
            }
        }
        out
    }

    /// Bigram frequency table (`(prev_cp, next_cp) -> weight`).
    pub fn ngram2(&self) -> HashMap<(u32, u32), f64> {
        let mut out = HashMap::new();
        let size = self.chain.size();
        for (seg_idx, seg) in self.segments.iter().enumerate() {
            let prev_cp = self.chain.code_point_at(seg_idx % size);
            for entry in seg {
                *out.entry((prev_cp, entry.code_point)).or_insert(0.0) += entry.weight as f64;
            }
        }
        out
    }

    /// Encode to compact binary format (`KBRPM001`).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8192);
        out.extend_from_slice(KPM_MAGIC);
        out.push(self.chain.order as u8);
        out.push(self.chain.size() as u8);
        for &cp in &self.chain.alphabet {
            out.extend_from_slice(&cp.to_le_bytes());
        }
        for seg in &self.segments {
            out.push(seg.len() as u8);
            for entry in seg {
                let alpha_idx = self.chain.index_of(entry.code_point).unwrap_or(0) as u8;
                out.push(alpha_idx);
                out.push(entry.weight);
            }
        }
        out
    }

    /// Decode from compact binary format (`KBRPM001`).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 10 || &bytes[0..8] != KPM_MAGIC {
            return Err("invalid phonetic model header".to_string());
        }
        let mut pos = 8;
        let order = bytes[pos] as usize;
        pos += 1;
        let size = bytes[pos] as usize;
        pos += 1;
        if order < 2 || size == 0 || pos + size * 4 > bytes.len() {
            return Err("corrupted phonetic model chain".to_string());
        }
        let mut alphabet = Vec::with_capacity(size);
        for _ in 0..size {
            let cp = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
            pos += 4;
            alphabet.push(cp);
        }
        let chain = Chain::new(order, alphabet);
        let mut segments = Vec::with_capacity(chain.segments_count);
        for _ in 0..chain.segments_count {
            if pos >= bytes.len() {
                return Err("truncated phonetic model segment".to_string());
            }
            let count = bytes[pos] as usize;
            pos += 1;
            if count > chain.size() || pos + count * 2 > bytes.len() {
                return Err("invalid phonetic model segment length".to_string());
            }
            let mut seg = Vec::with_capacity(count);
            for _ in 0..count {
                let alpha_idx = bytes[pos] as usize;
                let weight = bytes[pos + 1];
                pos += 2;
                if alpha_idx >= chain.size() || weight == 0 {
                    return Err("invalid phonetic model entry".to_string());
                }
                seg.push(TransitionEntry {
                    code_point: chain.code_point_at(alpha_idx),
                    weight,
                });
            }
            segments.push(seg);
        }
        if pos != bytes.len() {
            return Err("trailing bytes in phonetic model".to_string());
        }
        Ok(Self {
            chain,
            segments,
            unigram_counts: Vec::new(),
        })
    }
}

/// Builds a quantized order-N `TransitionTable` from words and optional weights.
pub struct TransitionTableBuilder {
    window: Vec<u32>,
    chain: Chain,
    counts: Vec<f64>,
    unigram_counts: Vec<f64>,
}

impl TransitionTableBuilder {
    pub fn new(order: usize, alphabet: Vec<u32>) -> Self {
        let chain = Chain::new(order, alphabet);
        let counts = vec![0.0; chain.total_entries];
        let unigram_counts = vec![0.0; chain.size()];
        Self {
            window: vec![SPACE; order],
            chain,
            counts,
            unigram_counts,
        }
    }

    pub fn append_word(&mut self, word: &str, weight: f64) {
        if weight <= 0.0 {
            return;
        }
        let window = &mut self.window;
        window.fill(SPACE);
        for ch in word.chars() {
            let cp = ch as u32;
            let next_cp = if cp != SPACE {
                if let Some(alpha_idx) = self.chain.index_of(cp) {
                    self.unigram_counts[alpha_idx] += weight;
                    cp
                } else {
                    SPACE
                }
            } else {
                SPACE
            };
            if shift_window(window, next_cp) {
                let idx = self.chain.entry_index(window);
                self.counts[idx] += weight;
            }
        }
        if shift_window(window, SPACE) {
            let idx = self.chain.entry_index(window);
            self.counts[idx] += weight;
        }
    }

    pub fn build(self) -> TransitionTable {
        let size = self.chain.size();
        let mut segments = Vec::with_capacity(self.chain.segments_count);
        for seg_idx in 0..self.chain.segments_count {
            let base = seg_idx * size;
            let mut raw: Vec<(u32, f64)> = Vec::new();
            for entry_idx in 0..size {
                let freq = self.counts[base + entry_idx];
                if freq > 0.0 {
                    raw.push((self.chain.code_point_at(entry_idx), freq));
                }
            }
            segments.push(quantize_segment(raw));
        }
        TransitionTable {
            chain: self.chain,
            segments,
            unigram_counts: self.unigram_counts,
        }
    }
}

fn shift_window(window: &mut [u32], next: u32) -> bool {
    let last = window.len() - 1;
    if next == SPACE && window[last] == SPACE {
        return false;
    }
    window.copy_within(1.., 0);
    window[last] = next;
    true
}

fn quantize_segment(mut raw: Vec<(u32, f64)>) -> Vec<TransitionEntry> {
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let total: f64 = raw.iter().map(|(_, f)| *f).sum();
    let mut scaled: Vec<(u32, i32)> = raw
        .into_iter()
        .map(|(cp, f)| {
            let q = ((255.0 / total) * f).round() as i32;
            (cp, q.max(1))
        })
        .collect();
    let mut sum: i32 = scaled.iter().map(|(_, q)| *q).sum();
    while sum > 255 {
        let mut changed = false;
        for (_, q) in &mut scaled {
            if sum <= 255 {
                break;
            }
            if *q > 1 {
                *q -= 1;
                sum -= 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    while sum < 255 {
        for (_, q) in &mut scaled {
            if sum >= 255 {
                break;
            }
            if *q < 255 {
                *q += 1;
                sum += 1;
            }
        }
    }
    scaled.sort_by_key(|(cp, _)| *cp);
    scaled
        .into_iter()
        .map(|(cp, q)| TransitionEntry {
            code_point: cp,
            weight: q.clamp(1, 255) as u8,
        })
        .collect()
}

/// Complete phonetic word generator with corpus-weighted prefix index for focused weak keys.
#[derive(Debug, Clone)]
pub struct PhoneticModel {
    pub language_id: String,
    pub table: TransitionTable,
    pub letters: Vec<Letter>,
    prefixes_by_letter: HashMap<u32, Vec<(Vec<u32>, f64)>>,
}

impl PhoneticModel {
    pub fn from_table(language_id: impl Into<String>, table: TransitionTable) -> Self {
        let letters = table.letters();
        let prefixes_by_letter = build_prefix_index(&table);
        Self {
            language_id: language_id.into(),
            table,
            letters,
            prefixes_by_letter,
        }
    }

    pub fn train_from_words<'a>(
        language_id: impl Into<String>,
        alphabet_chars: &str,
        words: impl IntoIterator<Item = (&'a str, f64)>,
    ) -> Self {
        let mut alphabet: Vec<u32> = vec![SPACE];
        for ch in alphabet_chars.chars() {
            let cp = ch as u32;
            if !alphabet.contains(&cp) {
                alphabet.push(cp);
            }
        }
        let mut builder = TransitionTableBuilder::new(3, alphabet);
        for (w, weight) in words {
            builder.append_word(w, weight);
        }
        Self::from_table(language_id, builder.build())
    }

    pub fn next_word(&self, filter: &LetterFilter, rng: &mut Rng) -> String {
        self.next_word_biased(filter, None, rng)
    }

    /// Generate a phonetic word with probability-weighted prefix seeding and optional
    /// weak-bigram transition boosts (`(prev_cp, next_cp) -> multiplier in [1.0, 6.0]`).
    pub fn next_word_biased(
        &self,
        filter: &LetterFilter,
        bigram_boost: Option<&HashMap<(u32, u32), f64>>,
        rng: &mut Rng,
    ) -> String {
        self.sampler(filter, bigram_boost)(rng)
    }

    /// Prepare focus prefixes once and reuse scratch space across a stream of words.
    pub(crate) fn sampler(
        &self,
        filter: &LetterFilter,
        bigram_boost: Option<&HashMap<(u32, u32), f64>>,
    ) -> impl FnMut(&mut Rng) -> String {
        let prefixes = self.find_prefixes(filter, bigram_boost);
        let mut word: Vec<u32> = Vec::with_capacity(MAX_WORD_LEN + 2);
        let mut candidates = Vec::with_capacity(self.table.chain.size());
        move |rng| {
            let mut attempts = 0usize;

            let seed_word = |word: &mut Vec<u32>, rng: &mut Rng| {
                word.clear();
                if let Some((pref, _)) = rng.weighted_choose(&prefixes, |(_, w)| *w) {
                    word.extend_from_slice(pref);
                }
            };

            seed_word(&mut word, rng);

            loop {
                let seg = self.table.segment(&word);
                let prev_cp = word.last().copied().unwrap_or(SPACE);
                candidates.clear();
                for entry in seg {
                    // Temperature 2 keeps frequent transitions from dominating small alphabets.
                    let weight = (entry.weight as f64).sqrt();
                    if entry.code_point == SPACE {
                        if word.len() >= MIN_WORD_LEN {
                            let boosted = weight * 1.3f64.powi(word.len() as i32);
                            candidates.push((SPACE, boosted));
                        }
                    } else if filter.includes(entry.code_point) {
                        let mult = bigram_boost
                            .and_then(|m| m.get(&(prev_cp, entry.code_point)).copied())
                            .unwrap_or(1.0)
                            .clamp(1.0, 6.0);
                        candidates.push((entry.code_point, weight * mult));
                    }
                }

                if candidates.is_empty() || word.len() > MAX_WORD_LEN {
                    if attempts < 5 {
                        attempts += 1;
                        seed_word(&mut word, rng);
                        continue;
                    }
                    break;
                }

                if let Some(&(picked_cp, _)) = rng.weighted_choose(&candidates, |&(_, w)| w) {
                    if picked_cp == SPACE {
                        break;
                    }
                    word.push(picked_cp);
                } else {
                    break;
                }
            }

            // Guarantee minimum usable word when filter is extremely sparse.
            if word.is_empty() {
                if let Some(focus) = filter.focused() {
                    word.push(focus);
                }
                for letter in &self.letters {
                    if filter.includes(letter.code_point) && word.len() < MIN_WORD_LEN {
                        word.push(letter.code_point);
                    }
                }
            }

            word.iter().copied().filter_map(char::from_u32).collect()
        }
    }

    fn find_prefixes(
        &self,
        filter: &LetterFilter,
        bigram_boost: Option<&HashMap<(u32, u32), f64>>,
    ) -> Vec<(Vec<u32>, f64)> {
        let Some(focused) = filter.focused() else {
            return Vec::new();
        };
        let matched: Vec<(Vec<u32>, f64)> = self
            .prefixes_by_letter
            .get(&focused)
            .map(|list| {
                list.iter()
                    .filter(|(pref, _)| pref.iter().all(|&cp| filter.includes(cp)))
                    .map(|(pref, base_w)| {
                        let mut mult = 1.0f64;
                        if let Some(boosts) = bigram_boost {
                            for pair in pref.windows(2) {
                                if let Some(&b) = boosts.get(&(pair[0], pair[1])) {
                                    mult = mult.max(b.clamp(1.0, 5.0));
                                }
                            }
                        }
                        (pref.clone(), (base_w.sqrt() * mult).max(1e-4))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if matched.is_empty() {
            vec![(vec![focused], 1.0)]
        } else {
            matched
        }
    }
}

fn build_prefix_index(table: &TransitionTable) -> HashMap<u32, Vec<(Vec<u32>, f64)>> {
    let mut map: HashMap<u32, Vec<(Vec<u32>, f64)>> = table
        .chain
        .alphabet
        .iter()
        .copied()
        .map(|cp| (cp, Vec::new()))
        .collect();

    fn walk(
        table: &TransitionTable,
        word: &mut Vec<u32>,
        prob: f64,
        map: &mut HashMap<u32, Vec<(Vec<u32>, f64)>>,
    ) {
        let seg = table.segment(word);
        let seg_total: f64 = seg.iter().map(|e| e.weight as f64).sum::<f64>().max(1.0);
        for entry in seg {
            if entry.code_point != SPACE {
                let next_p = prob * ((entry.weight as f64) / seg_total);
                word.push(entry.code_point);
                for (i, &cp) in word.iter().enumerate() {
                    if !word[..i].contains(&cp) {
                        if let Some(bucket) = map.get_mut(&cp) {
                            bucket.push((word.clone(), next_p.max(1e-5)));
                        }
                    }
                }
                if word.len() < MIN_WORD_LEN {
                    walk(table, word, next_p, map);
                }
                word.pop();
            }
        }
    }

    let mut scratch = Vec::with_capacity(MIN_WORD_LEN);
    walk(table, &mut scratch, 1.0, &mut map);
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::english_word_lexicon;

    #[test]
    fn prepared_sampler_preserves_seeded_output_and_unicode_filters() {
        let filter = LetterFilter::new("café".chars().map(u32::from), Some('é' as u32));
        assert!(filter.matches_word("café"));
        assert!(!filter.matches_word("cafe"));
        assert!(!filter.matches_word("caféz"));
        assert!(!filter.matches_word("çafé"));
        let model = PhoneticModel::train_from_words(
            "fr", "café", [("café", 1.0), ("féca", 2.0), ("caféé", 1.0)],
        );
        let boosts = HashMap::from([(('f' as u32, 'é' as u32), 3.0)]);
        let mut sample = model.sampler(&filter, Some(&boosts));
        let mut rng = Rng::from_seed(7);
        let mut reference = rng.clone();
        for _ in 0..100 {
            let word = sample(&mut rng);
            assert!(filter.matches_word(&word));
            assert_eq!(word, model.next_word_biased(&filter, Some(&boosts), &mut reference));
        }
    }

    #[test]
    fn phonetic_model_roundtrips_binary_and_respects_filter() {
        let lexicon = english_word_lexicon();
        let model = PhoneticModel::train_from_words(
            "en",
            "abcdefghijklmnopqrstuvwxyz",
            lexicon
                .iter()
                .enumerate()
                .map(|(i, &w)| (w, 1.0 + 300.0 / ((i + 10) as f64))),
        );
        let bytes = model.table.to_bytes();
        let decoded = TransitionTable::from_bytes(&bytes).expect("decode binary model");
        assert_eq!(decoded.segments.len(), model.table.segments.len());

        let top6: Vec<u32> = model.letters.iter().take(6).map(|l| l.code_point).collect();
        let focus = top6[5];
        let filter = LetterFilter::new(top6.iter().copied(), Some(focus));
        let mut rng = Rng::from_seed(1337);
        let mut saw_focus = 0;
        for _ in 0..40 {
            let w = model.next_word(&filter, &mut rng);
            assert!(!w.is_empty());
            for ch in w.chars() {
                assert!(
                    filter.includes(ch as u32),
                    "word '{w}' contained disallowed char '{ch}'"
                );
            }
            if w.chars().any(|c| c as u32 == focus) {
                saw_focus += 1;
            }
        }
        assert!(
            saw_focus >= 30,
            "expected focus key in most words, got {saw_focus}/40"
        );
    }
}
