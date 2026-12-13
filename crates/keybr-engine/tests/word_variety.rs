use keybr_engine::{
    build_default_english_model,
    corpus::english_word_lexicon,
    keyboard::{KeyboardLayout, LayoutId},
    lesson::{
        LessonType, WordHistory, compute_lesson_keys, generate_lesson_text_for_keymap,
        generate_typing_test_text,
    },
    result::KeyStatsMap,
    rng::Rng,
    settings::LessonSettings,
};
use std::collections::HashSet;

#[test]
fn starting_words_rotate_without_changing_unlock_order() {
    let model = build_default_english_model();
    let layout = KeyboardLayout::build(LayoutId::QwertyUs);
    let stats = KeyStatsMap::build(&model.letters, &[]);
    let mut cfg = LessonSettings::default();
    let keys = compute_lesson_keys(&model, &layout, &stats, &cfg);
    let alphabet: String = keys.keys.iter().map(|k| k.letter.ch).collect();
    assert_eq!(alphabet, "tehaonrisdluywcmfvpgbkzxjq");
    let dict: HashSet<_> = english_word_lexicon().iter().copied().collect();
    assert_eq!(dict.len(), english_word_lexicon().len());
    for mode in [LessonType::Guided, LessonType::WordList] {
        cfg.lesson_type = mode;
        let mut rng = Rng::from_seed(445);
        let mut history = WordHistory::default();
        let mut previous = HashSet::new();
        let mut seen = HashSet::new();
        for _ in 0..100 {
            let text = generate_lesson_text_for_keymap(
                &model,
                &keys,
                None,
                &[],
                &[],
                None,
                175.,
                0,
                &cfg,
                &mut 0,
                &mut 0,
                &mut history,
                &mut rng,
            );
            let mut current = HashSet::new();
            for word in text.split_whitespace() {
                assert!(dict.contains(word));
                if mode == LessonType::Guided {
                    assert!(word.chars().all(|c| alphabet[..6].contains(c)));
                }
                assert!(!previous.contains(word), "reused {word} from last lesson");
                assert!(
                    current.insert(word.to_owned()),
                    "duplicate {word} within {text}"
                );
                seen.insert(word.to_owned());
            }
            previous = current;
        }
        assert!(seen.len() >= 80);
    }
}

#[test]
fn word_tests_use_the_full_dictionary_before_recycling() {
    let words = english_word_lexicon();
    let text = generate_typing_test_text(words.len() + 1, false, false, &mut Rng::from_seed(445));
    let sample: Vec<_> = text.split_whitespace().collect();
    assert_eq!(
        sample[..words.len()].iter().collect::<HashSet<_>>().len(),
        words.len()
    );
    assert_ne!(sample[words.len() - 1], sample[words.len()]);
}
