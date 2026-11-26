//! One run of a formatter on a file, as the editor asks for it: everything it needs is in the
//! [`Job`], so that it can be sent to a thread of its own, and what comes back is the changes to
//! make, not the whole text.

use std::ops::{Range, RangeInclusive};
use std::path::PathBuf;

use crate::external::{self, Installed};
use crate::{Change, Error, Language, Options, apply, config, diff, format};

/// The most text that is formatted, in bytes; past it formatting takes longer than anyone waits.
const MAX_TEXT: usize = 24 * 1024 * 1024;

/// Which formatter runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Engine {
    /// Vireo's own, for this kind of file.
    Builtin(Language),
    /// The `prettier` or `biome` a project has installed.
    External(Installed),
}

impl Engine {
    /// What it is called.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Builtin(_) => "Vireo",
            Self::External(installed) => installed.tool.name(),
        }
    }
}

/// The text of a file to format and what to format it with.
#[derive(Debug, Clone)]
pub struct Job {
    /// Who formats it.
    pub engine: Engine,
    /// Where the file is, when it is saved; the configuration of the project is looked for from
    /// there.
    pub path: Option<PathBuf>,
    /// The text, with `\n` line endings.
    pub text: String,
    /// What to follow unless the project says otherwise.
    pub options: Options,
    /// Whether a configuration file of the project, as `.prettierrc` is, takes the place of
    /// `options`.
    pub project_config: bool,
    /// The bytes of the text whose lines are formatted, or all of it.
    pub range: Option<Range<usize>>,
    /// The Node that runs a configuration of the project that is a program, such as
    /// `prettier.config.js`, which the user allows by giving it; without one such a
    /// configuration is not read.
    pub node: Option<PathBuf>,
}

/// Formats the text of the job and returns the changes that make the result of it, none when it
/// is formatted already. The result is never the text of a file that did not parse.
///
/// When only the lines of a range are to change, the changes that touch them are taken, with
/// as many of their neighbours as it takes for the text that results to be formatted as the
/// whole is: formatting it again gives what formatting everything does.
pub fn run(job: &Job) -> Result<Vec<Change>, Error> {
    if job.text.len() > MAX_TEXT {
        return Err(Error::TooLarge);
    }
    let text = job.text.replace("\r\n", "\n");
    let mut options = job.options.clone();
    if job.project_config
        && let (Engine::Builtin(_), Some(path)) = (&job.engine, job.path.as_deref())
    {
        let programs = job
            .node
            .as_deref()
            .map_or(config::Programs::Skip, config::Programs::Node);
        if let Some(found) = config::discover_with(path, programs)? {
            found.apply(&mut options);
        }
    }
    let formatted = produce(job, &options, &text)?;
    let changes = diff(&text, &formatted);
    let Some(range) = &job.range else {
        return Ok(changes);
    };
    let touched: Vec<usize> = (0..changes.len())
        .filter(|at| changes[*at].touches(range))
        .collect();
    let (Some(&first), Some(&last)) = (touched.first(), touched.last()) else {
        return Ok(Vec::new());
    };
    let formats_the_same =
        |partial: &str| produce(job, &options, partial).is_ok_and(|again| again == formatted);
    Ok(smallest_valid(
        &text,
        &changes,
        first..=last,
        formats_the_same,
    ))
}

/// How many windows of changes are tried before all of them are taken.
const MAX_TRIES: usize = 48;

/// The fewest changes, next to each other and around `touched`, that leave a text `valid` accepts:
/// the ones that were asked for, and then the nearest neighbours on either side, since which of
/// them belongs with a change is not known beforehand.
fn smallest_valid(
    text: &str,
    changes: &[Change],
    touched: RangeInclusive<usize>,
    valid: impl Fn(&str) -> bool,
) -> Vec<Change> {
    let (first, last) = touched.into_inner();
    let mut tries = 0;
    for extra in 0..changes.len() {
        for before in 0..=extra {
            let Some(from) = first.checked_sub(before) else {
                continue;
            };
            let to = last + (extra - before);
            if to >= changes.len() {
                continue;
            }
            let window = &changes[from..=to];
            if from == 0 && to + 1 == changes.len() {
                return window.to_vec();
            }
            tries += 1;
            if tries > MAX_TRIES {
                return changes.to_vec();
            }
            if valid(&apply(text, window)) {
                return window.to_vec();
            }
        }
    }
    changes.to_vec()
}

/// The text formatted by the engine of the job.
fn produce(job: &Job, options: &Options, text: &str) -> Result<String, Error> {
    match &job.engine {
        Engine::Builtin(language) => format(*language, text, options),
        Engine::External(installed) => {
            let path = job.path.as_deref().unwrap_or(installed.project.as_path());
            let output = external::run(installed, path, text)?.replace("\r\n", "\n");
            if output.trim().is_empty() && !text.trim().is_empty() {
                return Err(Error::External(format!(
                    "{} answered with nothing",
                    installed.tool.name()
                )));
            }
            Ok(output)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Indent;

    fn job(language: Language, text: &str) -> Job {
        Job {
            engine: Engine::Builtin(language),
            path: None,
            text: text.to_owned(),
            options: Options::default(),
            project_config: true,
            range: None,
            node: None,
        }
    }

    fn formatted(language: Language, text: &str, range: Range<usize>) -> String {
        let mut selected = job(language, text);
        selected.range = Some(range);
        apply(text, &run(&selected).expect("formats"))
    }

    #[test]
    fn returns_the_changes_that_format_the_text() {
        let changes = run(&job(Language::Json, "{\"a\":1}")).expect("formats");
        assert_eq!(changes.len(), 1);
        assert_eq!(apply("{\"a\":1}", &changes), "{ \"a\": 1 }\n");
    }

    #[test]
    fn nothing_changes_when_the_text_is_formatted() {
        assert_eq!(run(&job(Language::Json, "{ \"a\": 1 }\n")), Ok(Vec::new()));
    }

    #[test]
    fn a_file_that_does_not_parse_is_refused() {
        assert!(matches!(
            run(&job(Language::Json, "{\"a\":")),
            Err(Error::Syntax { .. })
        ));
    }

    #[test]
    fn the_configuration_of_the_project_comes_before_the_options() {
        let dir = tempfile::tempdir().expect("folder");
        std::fs::write(dir.path().join(".prettierrc"), "{ \"semi\": false }").expect("file");
        let mut with = job(Language::JavaScript, "const a = 1;\n");
        with.path = Some(dir.path().join("a.js"));
        let changes = run(&with).expect("formats");
        assert_eq!(changes.len(), 1);
        with.project_config = false;
        assert_eq!(run(&with), Ok(Vec::new()));
    }

    #[test]
    fn a_configuration_that_is_a_program_is_run_only_when_node_is_given() {
        let Some(node) = config::find_node() else {
            return;
        };
        let dir = tempfile::tempdir().expect("folder");
        std::fs::write(
            dir.path().join("prettier.config.cjs"),
            "module.exports = { semi: false };",
        )
        .expect("file");
        let mut with = job(
            Language::JavaScript,
            "const a = 1;
",
        );
        with.path = Some(dir.path().join("a.js"));
        assert_eq!(run(&with), Ok(Vec::new()));
        with.node = Some(node);
        let changes = run(&with).expect("formats");
        assert_eq!(
            apply(
                "const a = 1;
",
                &changes
            ),
            "const a = 1
"
        );
        std::fs::write(
            dir.path().join("prettier.config.cjs"),
            "throw new Error('no');",
        )
        .expect("file");
        assert!(matches!(run(&with), Err(Error::External(_))));
    }

    #[test]
    fn text_that_is_too_long_is_refused() {
        let text = " ".repeat(MAX_TEXT + 1);
        assert_eq!(run(&job(Language::Json, &text)), Err(Error::TooLarge));
    }

    #[test]
    fn a_range_takes_the_lines_it_touches_and_leaves_the_rest() {
        let css = "a{b:c}\nd {\n  e: f;\n}\ng{h:i}\n";
        assert_eq!(
            formatted(Language::Css, css, 0..3),
            "a {\n  b: c;\n}\nd {\n  e: f;\n}\ng{h:i}\n"
        );
        assert_eq!(
            formatted(Language::Css, css, css.len() - 3..css.len() - 3),
            "a{b:c}\nd {\n  e: f;\n}\ng {\n  h: i;\n}\n"
        );
        // Where nothing needs formatting, nothing changes.
        assert_eq!(formatted(Language::Css, css, 8..14), css);
    }

    #[test]
    fn a_range_takes_the_neighbours_that_belong_with_its_changes() {
        // The line diff of this takes the end of the last rule for the end of the one before,
        // so the two changes are halves of one: the first alone leaves two copies of the rule.
        let css = "a{color:red;background:URL(x.png)}\n.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(200px,1fr))}\n.keep {\n  margin: 0;\n}\n@media (min-width:768px){.nav{display:none}}\n";
        let mut whole = job(Language::Css, css);
        whole.options.indent = Indent::Spaces(4);
        let all = apply(css, &run(&whole).expect("formats"));
        let mut first = whole.clone();
        first.range = Some(0..34);
        let partial = apply(css, &run(&first).expect("formats"));
        assert_eq!(partial.matches("@media").count(), 1);
        assert_eq!(partial, all);
    }

    #[test]
    fn the_neighbour_that_is_needed_is_found_on_either_side() {
        // Five lines that each change; the third needs the second, which the first and the
        // fourth do not.
        let old = "a\nb\nc\nd\ne\n";
        let lines: Vec<Change> = (0..5)
            .map(|at| {
                let (start, end) = (at * 2, at * 2 + 2);
                Change {
                    lines: start..end,
                    edits: vec![crate::Edit {
                        range: start..end - 1,
                        text: old[start..end - 1].to_uppercase(),
                    }],
                }
            })
            .collect();
        let valid = |partial: &str| partial.contains('B') == partial.contains('C');
        let taken = smallest_valid(old, &lines, 2..=2, valid);
        assert_eq!(taken, lines[1..=2]);
        let none_needed = smallest_valid(old, &lines, 3..=3, |_| true);
        assert_eq!(none_needed, lines[3..=3]);
        let everything = smallest_valid(old, &lines, 2..=2, |_| false);
        assert_eq!(everything, lines);
    }

    #[test]
    fn what_a_range_takes_formats_as_the_whole_does() {
        let json = "{\"a\":1,\n  \"b\": { \"c\":2 },\n\"d\":[1,2]}\n";
        let partial = formatted(Language::Json, json, 0..8);
        let options = Options::default();
        assert_eq!(
            format(Language::Json, &partial, &options),
            format(Language::Json, json, &options)
        );
    }
}
