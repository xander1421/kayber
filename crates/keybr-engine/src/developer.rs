//! Session-only code exercises. Imported source never enters lesson settings or saved profiles.
use crate::corpus::{CodeLanguage, code_snippets};
use crate::rng::Rng;

pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

#[derive(Default)]
pub struct CodePractice {
    language: Option<CodeLanguage>,
    remaining: Vec<usize>,
    last: Option<usize>,
    source: String,
    cursor: usize,
}

impl CodePractice {
    pub fn is_local(&self) -> bool {
        !self.source.is_empty()
    }

    pub fn import(&mut self, source: &str) -> Result<(), &'static str> {
        if source.len() > MAX_SOURCE_BYTES {
            return Err("Choose up to 256 KiB of source.");
        }
        let mut text = String::with_capacity(source.len());
        for token in source.split_whitespace() {
            if !token.bytes().all(|b| b.is_ascii_graphic()) {
                return Err("Use plain ASCII code. Remove binary data or non-ASCII characters.");
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(token);
        }
        if text.is_empty() {
            return Err("Source contains no code.");
        }
        self.source = text;
        self.cursor = 0;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.source = String::new();
        self.cursor = 0;
    }

    pub(crate) fn lesson(
        &mut self,
        language: CodeLanguage,
        target: usize,
        rng: &mut Rng,
    ) -> String {
        if self.is_local() {
            // Normalized ASCII lets the ribbon use byte offsets. Prefer breaks between tokens.
            let rest = &self.source[self.cursor..];
            let end = if rest.len() <= target || rest.as_bytes()[target] == b' ' {
                rest.len().min(target)
            } else {
                rest[..target].rfind(' ').unwrap_or(target)
            };
            self.cursor += end + usize::from(rest.as_bytes().get(end) == Some(&b' '));
            if self.cursor == self.source.len() {
                self.cursor = 0;
            }
            return rest[..end].to_owned();
        }

        if self.language != Some(language) {
            self.language = Some(language);
            self.remaining.clear();
            self.last = None;
        }
        let snippets = code_snippets(language);
        if self.remaining.is_empty() {
            self.remaining.extend(0..snippets.len());
            rng.shuffle(&mut self.remaining);
            if self.remaining.last().copied() == self.last {
                self.remaining.rotate_right(1);
            }
        }
        // Keep snippets whole and finish the deck before recycling anything.
        let mut lesson = String::new();
        while let Some(&index) = self.remaining.last() {
            let snippet = snippets[index];
            if !lesson.is_empty() {
                if lesson.len() + 1 + snippet.len() > target && lesson.len() >= target / 2 {
                    break;
                }
                lesson.push(' ');
            }
            lesson.push_str(snippet);
            self.last = self.remaining.pop();
            if lesson.len() >= target {
                break;
            }
        }
        lesson
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_languages_rotate_complete_snippets_before_reuse() {
        let mut code = CodePractice::default();
        let mut rng = Rng::from_seed(718);
        for language in CodeLanguage::ALL {
            let snippets = code_snippets(language);
            let mut seen = std::collections::HashSet::new();
            for _ in snippets {
                let text = code.lesson(language, 1, &mut rng);
                assert!(text.bytes().all(|b| b == b' ' || b.is_ascii_graphic()));
                assert_eq!(text, text.trim());
                assert!(snippets.contains(&text.as_str()));
                assert!(seen.insert(text));
            }
            let last = code.last;
            code.lesson(language, 1, &mut rng);
            assert_ne!(last, code.last);
        }
    }

    #[test]
    fn local_input_wraps_without_padding_and_invalid_import_preserves_source() {
        let mut code = CodePractice::default();
        let mut rng = Rng::from_seed(5);
        code.import("  let\tval =\r\n 1234567890; ").unwrap();
        for invalid in [
            "",
            "  ",
            "ab\0",
            "a\u{200b}b",
            &"x".repeat(MAX_SOURCE_BYTES + 1),
        ] {
            assert!(code.import(invalid).is_err());
        }
        for expected in ["let val", "=", "1234567", "890;", "let val"] {
            assert_eq!(code.lesson(CodeLanguage::Rust, 7, &mut rng), expected);
        }
        code.clear();
        assert!(!code.is_local());
        assert!(!code.lesson(CodeLanguage::Go, 100, &mut rng).is_empty());
    }
}
