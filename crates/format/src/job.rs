//! One run of a formatter on a file, as the editor asks for it: everything it needs is in the
//! [`Job`], so that it can be sent to a thread of its own, and what comes back is the changes to
//! make, not the whole text.

use std::ops::Range;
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
        && let (Engine::Builtin(_), Some(found)) =
            (&job.engine, job.path.as_deref().and_then(config::discover))
    {
        found.apply(&mut options);
    }
    let formatted = produce(job, &options, &text)?;
    let changes = diff(&text, &formatted);
    let Some(range) = &job.range else {
        return Ok(changes);
    };
    let mut taken: Vec<bool> = changes.iter().map(|change| change.touches(range)).collect();
    // Each step takes a neighbour of what is taken, so there are at most as many as changes.
    for _ in 0..=changes.len() {
        if taken.iter().all(|taken| *taken) || taken.iter().all(|taken| !*taken) {
            break;
        }
        let partial = apply(&text, &chosen(&changes, &taken));
        if produce(job, &options, &partial).is_ok_and(|again| again == formatted) {
            break;
        }
        let first = taken.iter().position(|taken| *taken).unwrap_or(0);
        let last = taken.iter().rposition(|taken| *taken).unwrap_or(0);
        if last + 1 < taken.len() {
            taken[last + 1] = true;
        } else if first > 0 {
            taken[first - 1] = true;
        }
    }
    Ok(chosen(&changes, &taken))
}

/// The changes that are `taken`.
fn chosen(changes: &[Change], taken: &[bool]) -> Vec<Change> {
    changes
        .iter()
        .zip(taken)
        .filter(|(_, taken)| **taken)
        .map(|(change, _)| change.clone())
        .collect()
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
