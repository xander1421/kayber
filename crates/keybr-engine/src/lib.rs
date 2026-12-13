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
pub mod developer;
pub mod keyboard;
pub mod keymap;
pub mod lesson;
pub mod math;
pub mod phonetic;
pub mod race;
pub mod result;
pub mod rng;
mod sentence_net;
mod sentences;
pub mod settings;
pub mod storage;
pub mod text_input;
pub mod zmk_studio;

use corpus::{LanguageId, word_lexicon};
use keyboard::KeyboardLayout;
use phonetic::PhoneticModel;

/// Build the default cleanroom English order-3 phonetic Markov model.
pub fn build_default_english_model() -> PhoneticModel {
    build_model_for_language(LanguageId::English, None)
}

/// Build an order-3 phonetic Markov model for any supported language.
/// If `layout` is supplied, native diacritics (`äöüß`, `éèçàù`, `ñ`) are automatically included
/// whenever that physical layout directly maps them, while omitting unreachable characters on ANSI.
pub fn build_model_for_language(
    lang: LanguageId,
    layout: Option<&KeyboardLayout>,
) -> PhoneticModel {
    let mut alphabet = String::from("abcdefghijklmnopqrstuvwxyz");
    for ch in lang.optional_diacritics().chars() {
        let supported = layout.map(|kb| kb.find_char(ch).is_some()).unwrap_or(false);
        if supported && !alphabet.contains(ch) {
            alphabet.push(ch);
        }
    }
    let lexicon = match lang {
        LanguageId::English => corpus::english_training_words(),
        _ => word_lexicon(lang),
    };
    let filtered = lexicon
        .iter()
        .enumerate()
        .filter(|(_, w)| w.chars().all(|c| alphabet.contains(c)))
        .map(|(idx, &word)| (word, 1.0 + 3600.0 / ((idx as f64) + 2.0).powf(1.55)));
    PhoneticModel::train_from_words(lang.code(), &alphabet, filtered)
}
