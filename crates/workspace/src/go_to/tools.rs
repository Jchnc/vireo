//! The palette's tools as rows of the picker: what they answer to what is
//! typed, and the list of what they can do.

use std::time::{SystemTime, UNIX_EPOCH};

use vireo_palette_tools::{self as palette, Answer, OsRng, Request};

use super::icons::tool_icon;
use super::list::{Hit, Target};

/// The most of the selection of the editor the tools are given.
pub(crate) const MAX_SELECTION: usize = 1 << 20;

/// What the tools answer to `text`. `forced` says tools were asked for with
/// `=`, which makes them answer what they would leave to files otherwise.
pub(crate) fn answers(text: &str, selection: Option<&str>, forced: bool) -> Vec<Answer> {
    let request = Request {
        text,
        selection,
        forced,
        now_ms: now_ms(),
    };
    palette::answer(&request, &mut OsRng)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// One row for each answer: the result in the code font, what it is after it.
pub(crate) fn answer_hits(answers: &[Answer]) -> Vec<Hit> {
    answers
        .iter()
        .map(|answer| Hit {
            swatch: answer.swatch,
            mono: true,
            ..Hit::new(
                Target::Answer {
                    text: answer.text.clone().into(),
                    fresh: answer.fresh,
                },
                tool_icon(answer.glyph),
                answer.title.clone(),
                answer.detail.clone(),
            )
        })
        .collect()
}

/// One row for each tool, which puts an example in the box when chosen.
pub(crate) fn catalogue_hits() -> Vec<Hit> {
    palette::tools()
        .iter()
        .map(|tool| {
            let example = tool.usage().first().map_or("", |usage| usage.example);
            Hit {
                tag: Some(example.into()),
                ..Hit::new(
                    Target::Fill(format!("= {example}").into()),
                    tool_icon(tool.glyph()),
                    tool.name(),
                    tool.about(),
                )
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_lists_every_tool_with_an_example_to_start_from() {
        let hits = catalogue_hits();
        assert_eq!(hits.len(), palette::tools().len());
        for hit in &hits {
            let Target::Fill(text) = &hit.target else {
                panic!("not a fill");
            };
            assert!(text.starts_with("= "));
            assert_eq!(hit.tag.as_deref(), text.strip_prefix("= "));
        }
    }

    #[test]
    fn an_answer_is_copied_as_a_whole_and_shown_in_one_line() {
        let answers = answers("uuid 3", None, false);
        let hits = answer_hits(&answers);
        assert_eq!(hits.len(), 1);
        let Target::Answer { text, fresh } = &hits[0].target else {
            panic!("not an answer");
        };
        assert_eq!(text.lines().count(), 3);
        assert!(*fresh);
        assert!(hits[0].label.ends_with('…'));
        assert!(hits[0].mono);
    }

    #[test]
    fn a_color_answer_has_a_swatch() {
        let hits = answer_hits(&answers("#ff8800", None, false));
        assert!(hits.iter().all(|hit| hit.swatch == Some([255, 136, 0])));
    }

    #[test]
    fn the_tools_answer_with_the_selection_and_the_time_now() {
        let found = answers("sha1", Some("abc"), false);
        assert_eq!(found[0].text, "a9993e364706816aba3e25717850c26c9cd0d89d");
        let now = answers("now", None, false);
        assert!(now[0].text.starts_with("20"));
        assert_eq!(answers("main.rs", None, false).len(), 0);
    }
}
