//! `keybr-engine` — Cleanroom Rust adaptive touch-typing engine.
//!
//! Pure-Rust, UI-agnostic, native + WebAssembly (`wasm32-unknown-unknown`) crate implementing:
//! - Order-3 phonetic Markov transition model & focused weak-key word generator
//! - Per-key EMA speed smoothing (`alpha = 0.1`), target confidence, and progressive key unlocking
//! - Polynomial regression learning-rate predictor (`R² >= 0.5`, remaining lessons forecast)
//! - Low-latency `TextInput` state machine (strict, forgiving 3-char lookahead, space-skips-words)
//! - 8 physical keyboard layouts + real unigram/bigram ergonomic comparison analyzer
//! - All 6 lesson modes (Guided, WordList, Books, Custom, Code, Numbers with Benford's law)
//! - Typing Test, Local Cyber-Race with AI bots + Ghost Replay, and `.kbr` binary result codec

pub mod corpus;
pub mod keyboard;
pub mod lesson;
pub mod math;
pub mod phonetic;
pub mod race;
pub mod result;
pub mod rng;
pub mod settings;
pub mod storage;
pub mod text_input;

use corpus::english_word_lexicon;
use phonetic::PhoneticModel;

/// Build the default cleanroom English order-3 phonetic Markov model.
pub fn build_default_english_model() -> PhoneticModel {
    let lexicon = english_word_lexicon();
    PhoneticModel::train_from_words(
        "en",
        "abcdefghijklmnopqrstuvwxyz",
        lexicon
            .iter()
            .enumerate()
            .map(|(idx, &word)| (word, 1.0 + 3600.0 / ((idx as f64) + 2.0).powf(1.55))),
    )
}
