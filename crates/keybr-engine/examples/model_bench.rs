//! Run with cargo run --release -p keybr-engine --example model_bench
use keybr_engine::{
    build_default_english_model,
    corpus::LanguageId,
    keyboard::{KeyboardLayout, LayoutId},
    lesson::{
        TypingTestSource, compute_lesson_keys, generate_lesson_text,
        generate_typing_test_text_from_source,
    },
    result::KeyStatsMap,
    rng::Rng,
    settings::LessonSettings,
};
use std::{hint::black_box, time::Instant};

fn main() {
    let start = Instant::now();
    let model = build_default_english_model();
    println!("Training: {:?}", start.elapsed());
    let layout = KeyboardLayout::build(LayoutId::QwertyUs);
    let stats = KeyStatsMap::build(&model.letters, &[]);
    for natural_words in [true, false] {
        for alphabet_size in [0.0, 1.0] {
            let cfg = LessonSettings {
                alphabet_size,
                natural_words,
                ..Default::default()
            };
            let keys = compute_lesson_keys(&model, &layout, &stats, &cfg);
            let mut rng = Rng::from_seed(42);
            let mut chars = 0;
            let start = Instant::now();
            for _ in 0..2000 {
                let text = generate_lesson_text(&model, &keys, &cfg, &mut 0, &mut 0, &mut rng);
                chars += black_box(text).chars().count();
            }
            let elapsed = start.elapsed();
            println!(
                "real={natural_words} keys={} {:?}/lesson, {:.0} chars/s ({chars} chars)",
                keys.included().len(),
                elapsed / 2000,
                chars as f64 / elapsed.as_secs_f64()
            );
        }
    }

    let mut rng = Rng::from_seed(42);
    let mut generate = |words| {
        generate_typing_test_text_from_source(
            TypingTestSource::Sentences,
            LanguageId::English,
            None,
            words,
            true,
            false,
            &mut rng,
        )
    };
    println!("{}", generate(100));
    let start = Instant::now();
    for _ in 0..2000 {
        black_box(generate(50));
    }
    println!("Sentences (50 words): {:?}/test", start.elapsed() / 2000);
}
