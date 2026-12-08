//! Filler text, for `lorem` and `lorem30`.

const WORDS: &[&str] = &[
    "lorem",
    "ipsum",
    "dolor",
    "sit",
    "amet",
    "consectetur",
    "adipisicing",
    "elit",
    "sed",
    "do",
    "eiusmod",
    "tempor",
    "incididunt",
    "ut",
    "labore",
    "et",
    "dolore",
    "magna",
    "aliqua",
    "enim",
    "ad",
    "minim",
    "veniam",
    "quis",
    "nostrud",
    "exercitation",
    "ullamco",
    "laboris",
    "nisi",
    "aliquip",
    "ex",
    "ea",
    "commodo",
    "consequat",
    "duis",
    "aute",
    "irure",
    "in",
    "reprehenderit",
    "voluptate",
    "velit",
    "esse",
    "cillum",
    "fugiat",
    "nulla",
    "pariatur",
    "excepteur",
    "sint",
    "occaecat",
    "cupidatat",
    "non",
    "proident",
    "sunt",
    "culpa",
    "qui",
    "officia",
    "deserunt",
    "mollit",
    "anim",
    "id",
    "est",
    "laborum",
    "perspiciatis",
    "unde",
    "omnis",
    "iste",
    "natus",
    "error",
    "voluptatem",
    "accusantium",
    "doloremque",
    "laudantium",
    "totam",
    "rem",
    "aperiam",
    "eaque",
    "ipsa",
    "quae",
    "ab",
    "illo",
    "inventore",
    "veritatis",
    "quasi",
    "architecto",
    "beatae",
    "vitae",
    "dicta",
    "explicabo",
    "nemo",
    "ipsam",
    "quia",
    "voluptas",
    "aspernatur",
    "aut",
    "odit",
    "fugit",
    "consequuntur",
    "magni",
    "dolores",
    "eos",
    "ratione",
    "sequi",
    "nesciunt",
];

/// How many words the opening of the text is the same for, as the first of an expansion is.
const OPENING: usize = 8;

/// `count` words, in sentences. The `number` of the text in its expansion changes the words
/// that it picks, so that paragraphs that repeat do not read alike; the same number gives the
/// same words, which keeps what is shown while typing from changing under the eyes.
pub(super) fn text(count: usize, number: u32) -> String {
    let mut state = number.wrapping_mul(2_654_435_761).wrapping_add(12_345);
    let mut next = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize
    };
    let mut words: Vec<&str> = Vec::with_capacity(count);
    if number == 0 {
        words.extend(WORDS.iter().take(OPENING.min(count)));
    }
    while words.len() < count {
        let word = WORDS[next() % WORDS.len()];
        if words.last() != Some(&word) {
            words.push(word);
        }
    }
    let mut out = String::new();
    let mut at = 0;
    while at < words.len() {
        // A sentence of four to ten words, and a shorter one at the end.
        let length = (4 + next() % 7).min(words.len() - at);
        for (place, word) in words[at..at + length].iter().enumerate() {
            if place == 0 {
                if at > 0 {
                    out.push(' ');
                }
                let mut letters = word.chars();
                if let Some(first) = letters.next() {
                    out.extend(first.to_uppercase());
                    out.push_str(letters.as_str());
                }
            } else {
                out.push(' ');
                out.push_str(word);
            }
            if length > 7 && place == length / 2 - 1 {
                out.push(',');
            }
        }
        out.push('.');
        at += length;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_as_many_words_as_asked_for() {
        for count in [1, 5, 30, 100] {
            assert_eq!(text(count, 0).split_whitespace().count(), count);
        }
    }

    #[test]
    fn the_first_text_opens_as_lorem_ipsum_does() {
        assert!(text(30, 0).starts_with("Lorem ipsum dolor sit amet"));
    }

    #[test]
    fn it_is_in_sentences_and_is_the_same_each_time() {
        let paragraph = text(30, 3);
        assert!(paragraph.starts_with(|c: char| c.is_uppercase()));
        assert!(paragraph.ends_with('.'));
        assert_eq!(paragraph, text(30, 3));
        assert_ne!(paragraph, text(30, 4));
    }
}
