use keybr_engine::{
    build_default_english_model,
    corpus::LanguageId,
    keyboard::{KeyboardLayout, LayoutId},
    lesson::{
        LessonType, TypingTestSource, compute_lesson_keys, generate_lesson_text,
        generate_typing_test_text_from_source,
    },
    result::KeyStatsMap,
    rng::Rng,
    settings::LessonSettings,
};

#[test]
fn practice_uses_complete_sentences_and_respects_formatting() {
    assert!(LessonType::ALL.contains(&LessonType::Sentences));
    let model = build_default_english_model();
    let layout = KeyboardLayout::build(LayoutId::QwertyUs);
    let stats = KeyStatsMap::build(&model.letters, &[]);
    let settings = LessonSettings {
        lesson_type: LessonType::Sentences,
        capitals_ratio: 1.0,
        punctuation_ratio: 1.0,
        ..Default::default()
    };
    let keys = compute_lesson_keys(&model, &layout, &stats, &settings);
    let mut rng = Rng::from_seed(19);
    let text = generate_lesson_text(&model, &keys, &settings, &mut 0, &mut 0, &mut rng);
    assert!(text.len() >= settings.lesson_chars());
    assert!(text.starts_with(|c: char| c.is_ascii_uppercase()));
    assert!(text.ends_with(['.', '?']));
}

#[test]
fn test_source_replays_by_seed_and_varies_across_restarts() {
    assert!(TypingTestSource::ALL.contains(&TypingTestSource::Sentences));
    let sample = |rng: &mut Rng| {
        generate_typing_test_text_from_source(
            TypingTestSource::Sentences,
            LanguageId::English,
            None,
            25,
            false,
            true,
            rng,
        )
    };
    let mut rng = Rng::from_seed(8);
    let first = sample(&mut rng);
    assert_eq!(first, sample(&mut Rng::from_seed(8)));
    assert_ne!(first, sample(&mut rng));
    assert_eq!(first.split_whitespace().count(), 25);
    assert!(first.contains(|c: char| c.is_ascii_digit()));
    assert!(
        first
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b' ')
    );
}
