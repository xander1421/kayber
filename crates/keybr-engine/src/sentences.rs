//! English sentence practice. Only the allowed next tokens are scored.
use crate::{
    rng::Rng,
    sentence_net::{Vector, hidden, score},
};

include!(concat!(env!("OUT_DIR"), "/sentences.rs"));

fn predict(s: usize, v: usize, rng: &mut Rng, choices: &mut Vec<(usize, f64)>) -> usize {
    let h = hidden(&INPUT[s], &INPUT[v]);
    choices.clear();
    for &id in NEXT[if v == 0 { s } else { v }] {
        choices.push((id, score(&h, &OUTPUT[id]).exp() as f64));
    }
    // Drop improbable combinations, such as pilots checking ropes.
    let peak = choices.iter().map(|p| p.1).fold(0.0, f64::max);
    choices.retain(|p| p.1 >= peak * 0.1);
    rng.weighted_choose(choices, |p| p.1).unwrap().0
}

pub enum Length {
    Words(usize),
    Characters(usize),
}

pub fn generate(
    length: Length,
    capitals: f64,
    punctuation: f64,
    numbers: bool,
    rng: &mut Rng,
) -> String {
    let mut text = String::new();
    let mut choices = Vec::new();
    let mut recent = [0; 5];
    let mut times = [
        " at dawn",
        " before lunch",
        " after work",
        " every spring",
        " each week",
        " on weekends",
        " before sunset",
        " every morning",
        " after breakfast",
        " at noon",
        " each afternoon",
        " before dinner",
    ];
    rng.shuffle(&mut times);
    let mut time_index = 0;
    let mut count = 0;
    loop {
        let remaining = match length {
            Length::Words(n) => n - count,
            Length::Characters(n) if text.len() >= n => break,
            Length::Characters(_) => usize::MAX,
        };
        if remaining == 0 {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        let start = text.len();
        let punctuate = rng.next_f64() < punctuation;
        let mut question = false;
        if remaining <= 2 {
            text.push_str(if remaining == 1 { "go" } else { "keep going" });
            count += remaining;
        } else {
            // Reserve three words for the next clause to avoid cut-off sentences.
            let mut size = (5 + rng.next_usize(5)).min(remaining);
            if remaining - size < 3 {
                size = if remaining <= 9 {
                    remaining
                } else {
                    remaining - 3
                };
            }
            let mut s = *rng.choose(NEXT[0]).unwrap();
            for _ in 0..8 {
                if !recent.contains(&s) {
                    break;
                }
                s = *rng.choose(NEXT[0]).unwrap();
            }
            recent.rotate_left(1);
            recent[4] = s;
            let v = predict(s, 0, rng, &mut choices);
            let o = predict(s, v, rng, &mut choices);
            let mut extra = size - 3;
            let numeric = numbers && extra > 0 && (count == 0 || rng.next_usize(3) == 0);
            extra -= numeric as usize;
            let time = extra >= 2 && (extra > 4 - numeric as usize || rng.next_usize(2) == 0);
            extra -= 2 * time as usize;
            // Choose the remaining modifiers without replacement.
            let mut slots = [0, 1, 2, 3];
            rng.shuffle(&mut slots[..4 - numeric as usize]);
            let picked = &slots[..extra];
            if picked.contains(&0) {
                question = punctuate && rng.next_usize(3) == 0;
                text.push_str(if question { "do " } else { "the " });
            }
            text.push_str(WORDS[s]);
            text.push(' ');
            if picked.contains(&1) {
                text.push_str(
                    rng.choose(&["often ", "sometimes ", "usually ", "always ", "regularly "])
                        .unwrap(),
                );
            }
            text.push_str(WORDS[v]);
            text.push(' ');
            if numeric {
                use std::fmt::Write;
                write!(text, "{} ", 2 + rng.next_usize(19)).unwrap();
            } else if picked.contains(&3) {
                text.push_str(rng.choose(&["the ", "several ", "some "]).unwrap());
            }
            if picked.contains(&2) {
                text.push_str(WORDS[*rng.choose(NEXT[o]).unwrap()]);
                text.push(' ');
            }
            text.push_str(WORDS[o]);
            if time {
                text.push_str(times[time_index]);
                time_index = (time_index + 1) % times.len();
            }
            count += size;
        }
        if rng.next_f64() < capitals {
            text[start..start + 1].make_ascii_uppercase();
        }
        if punctuate {
            text.push(if question { '?' } else { '.' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_changes_predictions_for_shared_verbs() {
        let id = |word| WORDS.iter().position(|&w| w == word).unwrap();
        let v = id("check");
        for (subject, preferred, unlikely) in [
            ("pilots", "reports", "brakes"),
            ("mechanics", "brakes", "reports"),
        ] {
            let h = hidden(&INPUT[id(subject)], &INPUT[v]);
            assert!(score(&h, &OUTPUT[id(preferred)]) > score(&h, &OUTPUT[id(unlikely)]) + 2.0);
        }
    }

    #[test]
    fn sentences_fit_exactly_and_respect_options() {
        let mut rng = Rng::from_seed(12);
        for n in (0..=100).chain([180, 360]) {
            let text = generate(Length::Words(n), 1.0, 1.0, true, &mut rng);
            assert_eq!(text.split_whitespace().count(), n, "{text}");
            if n >= 4 {
                assert!(text.contains(|c: char| c.is_ascii_digit()));
            }
            if n >= 3 {
                assert!(text.ends_with(['.', '?']));
                for sentence in text.split_terminator(['.', '?']) {
                    assert!(
                        sentence
                            .trim()
                            .starts_with(|c: char| c.is_ascii_uppercase())
                    );
                    assert!(sentence.split_whitespace().count() >= 3);
                }
            }
        }
        let text = generate(Length::Characters(300), 0.0, 0.0, false, &mut rng);
        assert!(text.len() >= 300 && text.len() < 400);
        assert!(text.bytes().all(|b| b == b' ' || b.is_ascii_lowercase()));
    }
}
