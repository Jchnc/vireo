//! .NET: the tests of a solution or a project, with xUnit, NUnit or MSTest.
//!
//! `dotnet test --list-tests` lists the tests. A run prints a line as each
//! test ends (the console logger) and writes a TRX report, which tells
//! how each test went and why it failed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;
use roxmltree::{Document, Node};
use vireo_language::scan;

use super::exec::{Options, capture_with};
use super::js::folder_name;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::{locate::Finder, walk};
use crate::tasks::{Task, ansi};

const ID: &str = "dotnet";

/// What keeps the tool's output in English and short.
const ENV: [(&str, &str); 3] = [
    ("DOTNET_CLI_UI_LANGUAGE", "en"),
    ("DOTNET_NOLOGO", "1"),
    ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
];

/// What the project files of a test project mention.
const TEST_SDKS: [&str; 4] = ["Microsoft.NET.Test.Sdk", "xunit", "NUnit", "MSTest"];

/// The most names a filter carries.
const NAMES_BUDGET: usize = 8_000;

/// The tests of a .NET solution or project.
pub(crate) struct Dotnet;

impl TestRunner for Dotnet {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        ".NET"
    }

    fn icon(&self) -> &'static str {
        "Program.cs"
    }

    fn detects(&self, dir: &Path) -> bool {
        let has = |ext: &[&str]| {
            std::fs::read_dir(dir).is_ok_and(|entries| {
                entries
                    .filter_map(Result::ok)
                    .any(|entry| ext.contains(&walk::extension(&entry.path()).as_str()))
            })
        };
        (has(&["sln", "slnx"]) || has(&["csproj", "fsproj", "vbproj"]))
            && !test_projects(dir).is_empty()
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let options = Options {
            env: &ENV,
            ..Options::listing()
        };
        let listed = capture_with("dotnet", &["test", "--list-tests"], dir, &options, stop)
            .map_err(|error| {
                error.hinting(
                    "The .NET SDK was not found on the PATH.\nInstall it from https://dot.net.",
                )
            })?;
        let names = listed_names(&listed.stdout);
        if names.is_empty() && !listed.success {
            return Err(Error::Failed(format!(
                "dotnet could not list the tests.\n{}",
                listed.said()
            )));
        }
        Ok(cases(&names, dir))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.trx");
        let mut args = vec![
            "test".to_owned(),
            "--logger".to_owned(),
            format!("trx;LogFileName={}", report.display()),
            "--logger".to_owned(),
            "console;verbosity=normal".to_owned(),
        ];
        if !selection.everything
            && let Some(filter) = filter(selection)
        {
            args.extend(["--filter".to_owned(), filter]);
        }
        let mut task = runner::task(self.label(), "dotnet", args);
        task.env = ENV
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        task
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::reading(
            dir,
            report::path(dir, ID, "report.trx"),
            |line, _| ended(line).into_iter().flatten().collect(),
            events,
        )
    }
}

/// The project files under `dir` that reference a test framework.
fn test_projects(dir: &Path) -> Vec<PathBuf> {
    walk::files(dir, |path| {
        matches!(
            walk::extension(path).as_str(),
            "csproj" | "fsproj" | "vbproj"
        )
    })
    .into_iter()
    .filter(|file| {
        std::fs::read_to_string(file)
            .is_ok_and(|text| TEST_SDKS.iter().any(|sdk| text.contains(sdk)))
    })
    .collect()
}

/// The names `dotnet test --list-tests` printed: the lines indented under
/// "The following Tests are available:".
fn listed_names(output: &str) -> Vec<String> {
    let mut lines = output.lines();
    let mut names = Vec::new();
    for line in lines.by_ref() {
        if line.trim() == "The following Tests are available:" {
            break;
        }
    }
    for line in lines {
        if line.starts_with("    ") {
            names.push(line.trim().to_owned());
        } else if !line.trim().is_empty() {
            break;
        }
    }
    names
}

/// Where the tests of the `.cs` files declare: by class and method.
struct Sources {
    /// `(namespace, class, method)` of each test with its file and line.
    found: Vec<(String, String, String, PathBuf, usize)>,
}

impl Sources {
    fn read(dir: &Path) -> Self {
        let mut finder = Finder::new();
        let mut found = Vec::new();
        for file in walk::files(dir, |path| walk::extension(path) == "cs") {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let namespace = scan::namespace_of(&text).unwrap_or_default();
            for (path, place) in finder.declared("C#", &file) {
                if let [class, method] = path.as_slice() {
                    found.push((
                        namespace.clone(),
                        class.clone(),
                        method.clone(),
                        file.clone(),
                        place.line,
                    ));
                }
            }
        }
        Self { found }
    }

    /// The test a listed name is: by its full name when the framework lists
    /// them so, else by its method.
    fn find(&self, base: &str) -> Option<&(String, String, String, PathBuf, usize)> {
        self.found
            .iter()
            .find(|(namespace, class, method, ..)| {
                base == format!("{namespace}.{class}.{method}")
                    || base == format!("{class}.{method}")
            })
            .or_else(|| {
                let mut methods = self
                    .found
                    .iter()
                    .filter(|(_, _, method, ..)| method == base);
                let first = methods.next();
                first.filter(|_| methods.next().is_none())
            })
    }
}

/// The cases of the names `dotnet test --list-tests` printed.
fn cases(names: &[String], dir: &Path) -> Vec<TestCase> {
    let sources = Sources::read(dir);
    let label = folder_name(dir);
    names
        .iter()
        .map(|name| {
            // `Ns.Class.Method(n: 1)`: the arguments are part of the name.
            let base = name.split('(').next().unwrap_or(name);
            let source = sources.find(base);
            let (class, method) = source.map_or_else(
                || match base.rsplit_once('.') {
                    Some((class, method)) => (class.to_owned(), method.to_owned()),
                    None => (String::new(), base.to_owned()),
                },
                |(namespace, class, method, ..)| {
                    (
                        if namespace.is_empty() {
                            class.clone()
                        } else {
                            format!("{namespace}.{class}")
                        },
                        method.clone(),
                    )
                },
            );
            let mut groups = vec![Group::new(GroupKind::Package, &label)];
            if let Some((_, _, _, file, _)) = source {
                groups.push(Group::new(GroupKind::File, walk::relative(dir, file)));
            }
            if !class.is_empty() {
                groups.push(Group::new(
                    GroupKind::Module,
                    class.rsplit('.').next().unwrap_or(&class),
                ));
            }
            TestCase {
                runner: ID,
                groups,
                name: name.rsplit_once(base).map_or_else(
                    || name.clone(),
                    |(_, arguments)| format!("{method}{arguments}"),
                ),
                project: String::new(),
                unit: if class.is_empty() {
                    label.clone()
                } else {
                    class
                },
                scope: None,
                filter: name.clone(),
                location: source.map(|(_, class, method, file, line)| super::model::Location {
                    file: file.clone(),
                    line: *line,
                    key: Some(format!("test:{class}::{method}")),
                }),
            }
        })
        .collect()
}

/// The `--filter` that selects the tests of `selection`: the test names
/// without their arguments, so that all the cases of a theory run.
fn filter(selection: &Selection<'_>) -> Option<String> {
    let mut terms: Vec<String> = selection
        .cases
        .iter()
        .map(|case| {
            let base = case.filter.split('(').next().unwrap_or(&case.filter);
            if base.contains('.') {
                format!("FullyQualifiedName={base}")
            } else {
                format!("Name={base}")
            }
        })
        .collect();
    terms.sort_unstable();
    terms.dedup();
    (terms.iter().map(|term| term.len() + 1).sum::<usize>() <= NAMES_BUDGET)
        .then(|| terms.join("|"))
}

static CONSOLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?P<result>Passed|Failed|Skipped) (?P<name>\S.*?)(?: \[(?P<took>[<\d.,\s]+(?:ms|s|m))\])?$")
        .expect("a valid pattern")
});
static STACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" in (?P<path>.+?):line (?P<line>\d+)").expect("a valid pattern"));

/// What a line of the console logger says: a test that ended.
fn ended(line: &str) -> Option<Vec<Event>> {
    let line = ansi::strip(line);
    let found = CONSOLE.captures(&line)?;
    let status = match &found["result"] {
        "Passed" => Status::Passed,
        "Failed" => Status::Failed,
        _ => Status::Skipped,
    };
    let took = found.name("took").and_then(|took| duration(took.as_str()));
    Some(Event::ended(&found["name"], status, took, None))
}

/// The time the console logger prints: `4 ms`, `1.5 s`, `< 1 ms`.
fn duration(text: &str) -> Option<Duration> {
    let text = text.trim_start_matches('<').trim();
    let (number, unit) = text.rsplit_once(' ')?;
    let number: f64 = number.trim().replace(',', "").parse().ok()?;
    let seconds = match unit {
        "ms" => number / 1000.0,
        "s" => number,
        "m" => number * 60.0,
        _ => return None,
    };
    Some(Duration::from_secs_f64(seconds))
}

/// What the TRX report says about each test.
fn events(trx: &str, dir: &Path) -> Vec<Event> {
    let Ok(document) = Document::parse(trx) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    let results = document
        .descendants()
        .filter(|node| node.has_tag_name("UnitTestResult"));
    // Theory cases share one name in the tree, as one test.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for result in results {
        let Some(name) = result.attribute("testName") else {
            continue;
        };
        let status = match result.attribute("outcome") {
            Some("Passed") => Status::Passed,
            Some("Failed") => Status::Failed,
            _ => Status::Skipped,
        };
        let took = result.attribute("duration").and_then(clock);
        let failure = (status == Status::Failed).then(|| failure(result, dir));
        *seen.entry(name.to_owned()).or_default() += 1;
        events.extend(Event::ended(name, status, took, failure));
    }
    events
}

/// The text of the child `tag` of `node`.
fn text_of<'a>(node: Node<'a, 'a>, tag: &str) -> &'a str {
    node.descendants()
        .find(|child| child.has_tag_name(tag))
        .and_then(|child| child.text())
        .unwrap_or_default()
}

fn failure(result: Node<'_, '_>, dir: &Path) -> Failure {
    let message = text_of(result, "Message").replace('\r', "");
    let stack = text_of(result, "StackTrace");
    Failure {
        message: if message.trim().is_empty() {
            "The test failed.".to_owned()
        } else {
            message.trim().to_owned()
        },
        place: STACK.captures(stack).map(|found| {
            super::place::within(
                Place {
                    path: found["path"].to_owned(),
                    line: found["line"].parse().unwrap_or(1),
                    column: 1,
                },
                dir,
            )
        }),
    }
}

/// A `00:00:00.0053975` duration.
fn clock(text: &str) -> Option<Duration> {
    let mut parts = text.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    Some(Duration::from_secs_f64(
        hours * 3600.0 + minutes * 60.0 + seconds,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    const LIST: &str = include_str!("fixtures/dotnet-list.txt");
    const OUTPUT: &str = include_str!("fixtures/dotnet-output.txt");
    const TRX: &str = include_str!("fixtures/dotnet-report.trx");

    #[test]
    fn the_listed_names_follow_the_heading() {
        assert_eq!(
            listed_names(LIST),
            [
                "Demo.MathTests.Adds",
                "Demo.MathTests.FailsOnPurpose",
                "Demo.MathTests.Skipped",
                "Demo.MathTests.Positive(n: 1)",
                "Demo.MathTests.Positive(n: 2)",
                "Demo.TextTests.Trims",
            ]
        );
        assert_eq!(listed_names("Build FAILED."), Vec::<String>::new());
    }

    #[test]
    fn a_name_is_a_class_and_a_method_with_its_arguments() {
        let names = listed_names(LIST);

        let cases = cases(&names, Path::new("/work/Demo"));

        assert_eq!(cases[3].name, "Positive(n: 1)");
        assert_eq!(cases[3].filter, "Demo.MathTests.Positive(n: 1)");
        assert_eq!(cases[3].unit, "Demo.MathTests");
        let labels: Vec<&str> = cases[3].groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["Demo", "MathTests"]);
    }

    #[test]
    fn the_source_places_the_tests_of_its_classes() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(
            dir.path().join("MathTests.cs"),
            "namespace Demo;\n\npublic class MathTests\n{\n    [Fact]\n    public void Adds() {}\n}\n",
        )
        .expect("written");

        let cases = cases(&["Demo.MathTests.Adds".to_owned()], dir.path());

        let place = cases[0].location.as_ref().expect("a place");
        assert_eq!(place.line, 5);
        assert_eq!(place.key.as_deref(), Some("test:MathTests::Adds"));
        assert_eq!(cases[0].groups[1].label, "MathTests.cs");
    }

    #[test]
    fn the_console_lines_tell_each_test_as_it_ends() {
        let events: Vec<Event> = OUTPUT.lines().filter_map(ended).flatten().collect();

        let finished: Vec<(&str, Status)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.as_str(), *status)),
                _ => None,
            })
            .collect();
        assert_eq!(
            finished,
            [
                ("Demo.MathTests.Skipped", Status::Skipped),
                ("Demo.MathTests.FailsOnPurpose", Status::Failed),
            ]
        );
        assert!(
            events
                .iter()
                .any(|e| e.what == What::Took(Duration::from_millis(4)))
        );
    }

    #[test]
    fn the_trx_report_tells_each_test_and_why_one_failed() {
        let events = events(TRX, Path::new("/work/Demo"));

        let finished: Vec<(&str, Status)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.as_str(), *status)),
                _ => None,
            })
            .collect();
        assert_eq!(finished.len(), 6);
        assert!(finished.contains(&("Demo.MathTests.Positive(n: 2)", Status::Passed)));
        assert!(finished.contains(&("Demo.MathTests.Skipped", Status::Skipped)));
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some((event.name.as_str(), failure)),
            _ => None,
        });
        let (name, failure) = failure.expect("a failure");
        assert_eq!(name, "Demo.MathTests.FailsOnPurpose");
        assert!(failure.message.starts_with("Assert.Equal() Failure"));
        assert_eq!(failure.place.as_ref().map(|p| p.line), Some(14));
    }

    #[test]
    fn a_filter_matches_the_methods_whatever_their_arguments() {
        let theory = TestCase {
            filter: "Demo.MathTests.Positive(n: 1)".to_owned(),
            ..cases(
                &["Demo.MathTests.Positive(n: 1)".to_owned()],
                Path::new("/none"),
            )
            .remove(0)
        };
        let plain = TestCase {
            filter: "Adds".to_owned(),
            ..theory.clone()
        };
        let selection = Selection {
            cases: vec![&theory, &plain],
            whole: false,
            everything: false,
        };

        assert_eq!(
            filter(&selection).as_deref(),
            Some("FullyQualifiedName=Demo.MathTests.Positive|Name=Adds")
        );
    }

    #[test]
    fn durations_are_read_in_each_unit() {
        assert_eq!(duration("4 ms"), Some(Duration::from_millis(4)));
        assert_eq!(duration("< 1 ms"), Some(Duration::from_millis(1)));
        assert_eq!(duration("1.5 s"), Some(Duration::from_millis(1500)));
        assert_eq!(clock("00:00:01.5000000"), Some(Duration::from_millis(1500)));
    }
}
