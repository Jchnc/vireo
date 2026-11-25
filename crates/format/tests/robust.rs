//! What the formatters do with text that is almost right: every golden input cut short and
//! damaged in many places. A formatter may refuse, but it may not panic, and what it accepts it
//! must format the same the second time.

use std::fs;
use std::path::Path;

use vireo_format::{Error, Language, Options, format};

/// A small deterministic generator, so that a failure can be repeated.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).expect("fits") % below.max(1)
    }
}

fn inputs() -> Vec<(Language, String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let mut found = Vec::new();
    for kind in fs::read_dir(&root).expect("golden folder") {
        for entry in fs::read_dir(kind.expect("kind").path()).expect("kind folder") {
            let path = entry.expect("entry").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("name");
            if !name.contains(".in.") {
                continue;
            }
            let plain = name.replacen(".in.", ".", 1);
            let Some(language) = Language::detect(Some(Path::new(&plain)), None) else {
                continue;
            };
            let text = fs::read_to_string(&path)
                .expect("input")
                .replace("\r\n", "\n");
            found.push((language, name.to_owned(), text));
        }
    }
    found
}

/// `text` with a character cut, doubled or swapped for another one, `count` times.
fn damaged(text: &str, dice: &mut Dice, count: usize) -> String {
    const SPARE: &[char] = &[
        '<', '>', '"', '\'', '{', '}', '[', ']', '/', '\\', ':', ',', '\n', ' ', '\u{3000}',
    ];
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..count {
        if chars.is_empty() {
            break;
        }
        let at = dice.next(chars.len());
        match dice.next(3) {
            0 => {
                chars.remove(at);
            }
            1 => chars.insert(at, chars[at]),
            _ => chars[at] = SPARE[dice.next(SPARE.len())],
        }
    }
    chars.into_iter().collect()
}

fn check(language: Language, name: &str, text: &str) {
    let options = Options::default();
    match format(language, text, &options) {
        Ok(once) => {
            let twice = format(language, &once, &options).unwrap_or_else(|err| {
                panic!("{name}: the result of {text:?} does not format: {err}")
            });
            assert_eq!(once, twice, "{name}: {text:?} does not settle");
        }
        // The formatters written here are not to give a result they cannot stand by.
        Err(Error::Unsafe(why))
            if matches!(language, Language::Xml | Language::Json | Language::Jsonc) =>
        {
            panic!("{name}: {text:?} gave an unsafe result: {why}")
        }
        Err(_) => {}
    }
}

#[test]
fn text_that_is_cut_short_is_refused_or_formatted_but_never_a_panic() {
    for (language, name, text) in inputs() {
        let cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).step_by(37).collect();
        for cut in cuts {
            check(language, &name, &text[..cut]);
        }
    }
}

#[test]
fn text_that_is_damaged_is_refused_or_formatted_but_never_a_panic() {
    let mut dice = Dice(0x5eed);
    for (language, name, text) in inputs() {
        for round in 0..40 {
            let text = damaged(&text, &mut dice, 1 + round % 4);
            check(language, &name, &text);
        }
    }
}
