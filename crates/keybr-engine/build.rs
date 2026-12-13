//! Train once on the build host so the first lesson needs no training or file I/O.
#[path = "src/sentence_net.rs"]
mod net;
#[allow(dead_code)]
#[path = "src/rng.rs"]
mod rng;

use net::{Vector, hidden, score};
use std::{env, fs, path::PathBuf};

fn main() {
    for path in [
        "build.rs",
        "sentences.txt",
        "src/rng.rs",
        "src/sentence_net.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let mut tokens_by_role = vec![(usize::MAX, "")];
    let mut rows = Vec::new();
    for line in include_str!("sentences.txt").lines() {
        let tokens: Vec<_> = line
            .split_whitespace()
            .enumerate()
            .map(|(role, word)| {
                assert!(word.bytes().all(|c| c.is_ascii_lowercase()), "{line}");
                tokens_by_role
                    .iter()
                    .position(|&t| t == (role, word))
                    .unwrap_or_else(|| {
                        tokens_by_role.push((role, word));
                        tokens_by_role.len() - 1
                    })
            })
            .collect();
        let row: [usize; 4] = tokens.try_into().expect("subject verb adjective object");
        rows.push(row);
    }

    assert!(!rows.is_empty());
    let vocab: Vec<_> = tokens_by_role.iter().map(|&(_, word)| word).collect();
    // Restrict verb choices to the subject and objects to the verb. The network
    // learns which objects make sense for a particular subject within that set.
    let mut next = vec![Vec::new(); vocab.len()];
    let mut samples = Vec::new();
    for [s, v, a, o] in rows {
        for (from, to) in [(0, s), (s, v), (v, o), (o, a)] {
            if !next[from].contains(&to) {
                next[from].push(to);
            }
        }
        samples.extend([(s, 0, v), (s, v, o)]);
    }
    let mut rng = rng::Rng::from_seed(17);
    let mut weights = || -> Vec<Vector> {
        (0..vocab.len())
            .map(|_| std::array::from_fn(|_| rng.next_f64() as f32 * 0.4 - 0.2))
            .collect()
    };
    let mut input = weights();
    let mut output = weights();
    let mut probs = vec![0.0; vocab.len()];
    for epoch in 0..80 {
        rng.shuffle(&mut samples);
        let rate = 0.15 / (1.0 + epoch as f32 * 0.04);
        for &(s, v, target) in &samples {
            let h = hidden(&input[s], &input[v]);
            let choices = &next[if v == 0 { s } else { v }];
            let mut total = 0.0;
            for &id in choices {
                probs[id] = score(&h, &output[id]).exp();
                total += probs[id];
            }
            let mut gradient = [0.0; 16];
            for &id in choices {
                let step = rate * (f32::from(id == target) - probs[id] / total);
                for i in 0..h.len() {
                    gradient[i] += step * output[id][i];
                    output[id][i] += step * h[i];
                }
            }
            for i in 0..h.len() {
                let step = gradient[i] * (1.0 - h[i] * h[i]);
                input[s][i] += step;
                input[v][i] += step;
            }
        }
    }
    let next: String = next.iter().map(|ids| format!("&{ids:?},")).collect();
    let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("sentences.rs");
    fs::write(
        dest,
        format!(
            "
        static WORDS: &[&str] = &{vocab:?};
        static NEXT: &[&[usize]] = &[{next}];
        static INPUT: &[Vector] = &{input:?};
        static OUTPUT: &[Vector] = &{output:?};
    "
        ),
    )
    .unwrap();
}
