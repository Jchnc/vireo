//! The palette's tools as rows of the picker: what they answer to what is
//! typed, and the list of what they can do.

use std::time::{SystemTime, UNIX_EPOCH};

use vireo_palette_tools::{self as palette, Answer, OsRng, Request, Suggestion};
use vireo_ui::gpui::SharedString;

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
            tool: Some(answer.tool),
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

/// The tools the typed word starts, as suggestions with what they make of
/// their example. Of tools that match as well, those the user runs most
/// come first, by `standing` of a tool's name.
pub(crate) fn suggestions(text: &str, standing: &dyn Fn(&str) -> f64) -> Vec<Suggestion> {
    palette::suggest(text, now_ms(), &mut OsRng, standing)
}

/// One row for each suggestion: the keyword with the part typed marked, the
/// arguments after it as ghost text, and what the example makes. Choosing
/// it puts the example in the box, after `fill` such as `= `; Tab only
/// completes the keyword.
pub(crate) fn suggestion_hits(suggestions: &[Suggestion], typed: &str, fill: &str) -> Vec<Hit> {
    let typed = typed.trim();
    suggestions
        .iter()
        .map(|suggestion| {
            let usage = suggestion.usage;
            // A keyword typed whole already has its answers: show a way to
            // ask for others in place of what it makes.
            let detail = if suggestion.exact {
                format!("e.g. {}", usage.example)
            } else {
                suggestion.preview.clone()
            };
            let marked = typed.len().min(usage.keyword.len());
            Hit {
                label_ranges: std::iter::once(0..marked).collect(),
                ghost: (!usage.args.is_empty()).then(|| usage.args.into()),
                mono_detail: true,
                complete: Some(format!("{fill}{} ", usage.keyword).into()),
                ..Hit::new(
                    Target::Fill(format!("{fill}{}", usage.example).into()),
                    tool_icon(suggestion.glyph),
                    usage.keyword,
                    detail,
                )
            }
        })
        .collect()
}

/// One row for each tool, which puts an example in the box when chosen and
/// its keyword when completed.
pub(crate) fn catalogue_hits() -> Vec<Hit> {
    palette::tools()
        .iter()
        .filter_map(|tool| {
            let usage = tool.usage().first()?;
            let complete = tool
                .usage()
                .iter()
                .find(|usage| !usage.keyword.is_empty())
                .map(|usage| SharedString::from(format!("= {} ", usage.keyword)));
            Some(Hit {
                ghost: Some(usage.example.into()),
                complete,
                ..Hit::new(
                    Target::Fill(format!("= {}", usage.example).into()),
                    tool_icon(tool.glyph()),
                    tool.name(),
                    tool.about(),
                )
            })
        })
        .collect()
}

/// The row of a tool the user runs, which asks it again as it was last asked
/// when chosen. `None` for a tool that is not known.
pub(crate) fn used_hit(name: &str, request: &str) -> Option<Hit> {
    let tool = palette::tools().iter().find(|tool| tool.name() == name)?;
    Some(Hit {
        ghost: (!request.is_empty()).then(|| request.to_owned().into()),
        ..Hit::new(
            Target::Fill(format!("= {request}").into()),
            tool_icon(tool.glyph()),
            tool.name(),
            tool.about(),
        )
    })
}

/// How many tools there are.
pub(crate) fn catalogue_len() -> usize {
    palette::tools().len()
}

/// Requests worth trying, one for each of the first tools: what the box
/// offers to fill in before anything is typed.
pub(crate) fn try_requests(most: usize) -> Vec<&'static str> {
    palette::tools()
        .iter()
        .filter_map(|tool| tool.usage().first().map(|usage| usage.example))
        .take(most)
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
            assert_eq!(hit.ghost.as_deref(), text.strip_prefix("= "));
        }
    }

    #[test]
    fn a_word_that_starts_a_tool_is_suggested_with_its_arguments() {
        let found = suggestions("passw", &|_| 0.0);
        let hits = suggestion_hits(&found, "passw", "");
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert_eq!(hit.label, "password");
        assert_eq!(hit.label_ranges, vec![0..5]);
        assert_eq!(hit.ghost.as_deref(), Some("[length] [simple]"));
        assert_eq!(hit.complete.as_deref(), Some("password "));
        assert_eq!(hit.target, Target::Fill("password 20".into()));
        assert_eq!(hit.detail.chars().count(), 20);
    }

    #[test]
    fn a_keyword_typed_whole_offers_an_example_in_place_of_a_preview() {
        let found = suggestions("uuid", &|_| 0.0);
        let hits = suggestion_hits(&found, "uuid", "= ");
        assert_eq!(hits[0].detail, "e.g. uuid v7");
        assert_eq!(hits[0].target, Target::Fill("= uuid v7".into()));
        assert_eq!(hits[0].complete.as_deref(), Some("= uuid "));
    }

    #[test]
    fn the_catalogue_completes_the_keyword_of_a_tool_that_has_one() {
        let hits = catalogue_hits();
        let completes = |name: &str| {
            hits.iter()
                .find(|hit| hit.label == name)
                .and_then(|hit| hit.complete.clone())
        };
        assert_eq!(completes("Password").as_deref(), Some("= password "));
        // A tool known by the look of what is typed has no keyword.
        assert_eq!(completes("Calculator"), None);
    }

    #[test]
    fn a_tool_run_before_asks_again_as_it_was_asked() {
        let hit = used_hit("Password", "password 8").expect("a tool");
        assert_eq!(hit.label, "Password");
        assert_eq!(hit.target, Target::Fill("= password 8".into()));
        assert_eq!(hit.ghost.as_deref(), Some("password 8"));
        assert!(used_hit("No such tool", "x").is_none());
        // Without a request there is nothing to show after the name.
        assert!(used_hit("Password", "").expect("a tool").ghost.is_none());
    }

    #[test]
    fn an_answer_says_which_tool_gave_it() {
        let hits = answer_hits(&answers("uuid 2", None, false));
        assert_eq!(hits[0].tool, Some("UUID"));
    }

    #[test]
    fn a_few_requests_are_offered_to_try() {
        let tries = try_requests(4);
        assert_eq!(tries.len(), 4);
        assert!(tries.iter().all(|request| !request.is_empty()));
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
