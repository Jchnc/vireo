//! Java and Kotlin tests, run by Gradle or Maven.
//!
//! The tests are read from the `src/test` sources, the ones marked
//! `@Test`, since neither build tool lists them. A run selects them by
//! class and method, and the build tool writes a JUnit XML report for each
//! class, which tells how each test went.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use regex::Regex;
use vireo_language::scan;

use super::junit;
use super::locate::Finder;
use super::model::{Event, Group, GroupKind, Place, Status, TestCase};
use super::report;
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::{js::folder_name, walk};
use crate::tasks::Task;

const ID: &str = "java";

/// How deep below the project its modules' reports are looked for.
const MODULE_DEPTH: usize = 2;

/// The most characters of the test names of a command.
const NAMES_BUDGET: usize = 16_000;

/// The build tools, which differ in where they put reports and how they
/// select tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Build {
    Gradle,
    Maven,
}

impl Build {
    /// The build tool of the project in `dir`: Gradle when it has a Gradle
    /// build file.
    fn of(dir: &Path) -> Option<Self> {
        Self::in_files(|name| dir.join(name).is_file())
    }

    /// The build tool of a project whose files `has` tells of.
    pub(crate) fn in_files(has: impl Fn(&str) -> bool) -> Option<Self> {
        if has("build.gradle")
            || has("build.gradle.kts")
            || has("settings.gradle")
            || has("settings.gradle.kts")
        {
            Some(Self::Gradle)
        } else if has("pom.xml") {
            Some(Self::Maven)
        } else {
            None
        }
    }

    /// The folder, below a module, that has the XML report of each class.
    const fn reports(self) -> &'static str {
        match self {
            Self::Gradle => "build/test-results/test",
            Self::Maven => "target/surefire-reports",
        }
    }

    /// The program that runs the build: the project's wrapper, else the
    /// tool on the path.
    pub(crate) fn program(self, dir: &Path) -> String {
        let (wrapper, tool) = match (self, cfg!(windows)) {
            (Self::Gradle, true) => ("gradlew.bat", "gradle"),
            (Self::Gradle, false) => ("gradlew", "gradle"),
            (Self::Maven, true) => ("mvnw.cmd", "mvn"),
            (Self::Maven, false) => ("mvnw", "mvn"),
        };
        if dir.join(wrapper).is_file() {
            dir.join(wrapper).to_string_lossy().into_owned()
        } else {
            tool.to_owned()
        }
    }
}

/// The Java and Kotlin tests of a Gradle or Maven project.
pub(crate) struct Java;

impl TestRunner for Java {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "JUnit"
    }

    fn icon(&self) -> &'static str {
        "pom.xml"
    }

    fn detects(&self, dir: &Path) -> bool {
        Build::of(dir).is_some() && has_test_sources(dir)
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        Ok(cases(dir))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let build = Build::of(dir).unwrap_or(Build::Gradle);
        clean(dir, build);
        let mut names: Vec<&str> = selection
            .cases
            .iter()
            .map(|case| case.filter.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        let classes: Vec<&str> = {
            let mut classes: Vec<&str> = selection
                .cases
                .iter()
                .map(|case| case.unit.as_str())
                .collect();
            classes.sort_unstable();
            classes.dedup();
            classes
        };
        let fits = names.iter().map(|name| name.len() + 1).sum::<usize>() <= NAMES_BUDGET;
        let args = match build {
            Build::Gradle => {
                let mut args = vec!["test".to_owned(), "--continue".to_owned()];
                if !selection.everything && fits {
                    let wanted = if selection.whole { &classes } else { &names };
                    for name in wanted {
                        args.extend(["--tests".to_owned(), (*name).to_owned()]);
                    }
                }
                args
            }
            Build::Maven => {
                let mut args = vec![
                    "test".to_owned(),
                    "-DfailIfNoTests=false".to_owned(),
                    "-Dsurefire.failIfNoSpecifiedTests=false".to_owned(),
                ];
                if !selection.everything && fits {
                    args.push(format!(
                        "-Dtest={}",
                        maven_selector(selection.whole, &classes, &names)
                    ));
                }
                args
            }
        };
        runner::task(self.label(), build.program(dir), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(Reports {
            dir: dir.to_path_buf(),
        })
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::Jvm)
    }
}

/// The value of Surefire's `-Dtest`: whole classes, or `Class#method`
/// terms, which are joined with a comma. A method of several classes is
/// written `Class#method1+method2`.
fn maven_selector(whole: bool, classes: &[&str], names: &[&str]) -> String {
    if whole {
        return classes.join(",");
    }
    let mut by_class: Vec<(&str, Vec<&str>)> = Vec::new();
    for name in names {
        let Some((class, method)) = name.rsplit_once('.') else {
            continue;
        };
        match by_class.iter_mut().find(|(known, _)| known == &class) {
            Some((_, methods)) => methods.push(method),
            None => by_class.push((class, vec![method])),
        }
    }
    by_class
        .into_iter()
        .map(|(class, methods)| format!("{class}#{}", methods.join("+")))
        .collect::<Vec<_>>()
        .join(",")
}

/// Whether the project, or a module a level below it, has test sources.
fn has_test_sources(dir: &Path) -> bool {
    let tests = |at: &Path| at.join("src").join("test").is_dir();
    tests(dir)
        || std::fs::read_dir(dir).is_ok_and(|entries| {
            entries
                .filter_map(Result::ok)
                .any(|entry| tests(&entry.path()))
        })
}

/// The cases of the test sources of the project.
fn cases(dir: &Path) -> Vec<TestCase> {
    let label = folder_name(dir);
    let mut finder = Finder::new();
    let mut cases = Vec::new();
    let files = walk::files(dir, |path| {
        let text = path.to_string_lossy().replace('\\', "/");
        text.contains("/src/test/") && matches!(walk::extension(path).as_str(), "java" | "kt")
    });
    for file in files {
        let language = if walk::extension(&file) == "kt" {
            "Kotlin"
        } else {
            "Java"
        };
        let package = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| scan::package_of(&text));
        for (path, place) in finder.declared(language, &file) {
            let [class, method] = path.as_slice() else {
                continue;
            };
            let class_name = package
                .as_ref()
                .map_or_else(|| class.clone(), |package| format!("{package}.{class}"));
            cases.push(TestCase {
                runner: ID,
                groups: vec![
                    Group::new(GroupKind::Package, &label),
                    Group::new(GroupKind::File, walk::relative(dir, &file)),
                    Group::new(GroupKind::Module, class),
                ],
                name: method.clone(),
                project: String::new(),
                unit: class_name.clone(),
                scope: None,
                filter: format!("{class_name}.{method}"),
                location: Some(place),
            });
        }
    }
    cases
}

/// The folders that hold reports in a project of `build`: those of the
/// project and of its modules.
fn report_folders(dir: &Path, build: Build) -> Vec<PathBuf> {
    walk_modules(dir, MODULE_DEPTH)
        .into_iter()
        .map(|module| module.join(build.reports()))
        .filter(|folder| folder.is_dir())
        .collect()
}

/// `dir` and the folders below it that may be modules, down to `depth`.
fn walk_modules(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found = vec![dir.to_path_buf()];
    if depth > 0 {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return found;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let name = entry.file_name();
            let hidden = name.to_string_lossy().starts_with('.');
            if path.is_dir()
                && !hidden
                && !matches!(
                    name.to_string_lossy().as_ref(),
                    "target" | "build" | "node_modules" | "src"
                )
            {
                found.extend(walk_modules(&path, depth - 1));
            }
        }
    }
    found
}

/// Deletes the reports of earlier runs, so that the next run's are the
/// only ones read.
fn clean(dir: &Path, build: Build) {
    for folder in report_folders(dir, build) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "xml") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Reads the XML report of each test class once the run ends.
struct Reports {
    dir: PathBuf,
}

impl OutputParser for Reports {
    fn feed(&mut self, _: &str) -> Vec<Event> {
        Vec::new()
    }

    fn finish(&mut self) -> Vec<Event> {
        let build = Build::of(&self.dir).unwrap_or(Build::Gradle);
        let mut events = Vec::new();
        for folder in report_folders(&self.dir, build) {
            let Ok(entries) = std::fs::read_dir(folder) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension().is_some_and(|ext| ext == "xml")
                        && path
                            .file_name()
                            .is_some_and(|name| name.to_string_lossy().starts_with("TEST-"))
                })
                .collect();
            files.sort();
            for file in files {
                if let Some(xml) = report::read(&file) {
                    events.extend(report_events(&xml, &self.dir));
                }
            }
        }
        events
    }
}

/// What one class's JUnit report says. The cases of a parameterized test
/// are one test: it fails when any case did.
fn report_events(xml: &str, dir: &Path) -> Vec<Event> {
    let mut tests: Vec<(String, Status, Option<std::time::Duration>, junit::Case)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for case in junit::parse(xml) {
        // `adds()`, `positive(int)[1]`: the name without what follows.
        let method = case
            .name
            .split(['(', '['])
            .next()
            .unwrap_or(&case.name)
            .trim()
            .to_owned();
        let name = format!("{}.{method}", case.classname);
        if let Some(at) = index.get(&name) {
            let (_, status, took, shown) = &mut tests[*at];
            if case.status == Status::Failed && *status != Status::Failed {
                *shown = case.clone();
            }
            *status = worst(*status, case.status);
            *took = match (*took, case.took) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            };
        } else {
            index.insert(name.clone(), tests.len());
            tests.push((name, case.status, case.took, case));
        }
    }
    tests
        .into_iter()
        .flat_map(|(name, status, took, case)| {
            let failure = (status == Status::Failed).then(|| super::model::Failure {
                place: java_place(&case, dir),
                ..case.failure()
            });
            Event::ended(name, status, took, failure)
        })
        .collect()
}

/// What the frames of a stack that are not the project's own start with.
const LIBRARIES: [&str; 9] = [
    "org.junit.",
    "org.opentest4j.",
    "junit.",
    "java.",
    "jdk.",
    "sun.",
    "org.apache.",
    "org.gradle.",
    "org.testng.",
];

static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"at (?:\S+//)?(?P<method>[\w.$]+)\((?P<file>[\w$-]+\.(?:java|kt)):(?P<line>\d+)\)")
        .expect("a valid pattern")
});

/// Where the failure of `case` stood: the first frame of its stack that is
/// in the project's own code, whose file is found by the package of the
/// test's class.
fn java_place(case: &junit::Case, dir: &Path) -> Option<Place> {
    let frame = case.detail.lines().find_map(|line| {
        let found = FRAME.captures(line)?;
        (!LIBRARIES
            .iter()
            .any(|library| found["method"].starts_with(library)))
        .then_some(found)
    })?;
    let package = case
        .classname
        .rsplit_once('.')
        .map_or("", |(package, _)| package);
    let tail = format!("{}/{}", package.replace('.', "/"), &frame["file"]);
    let file = walk::files(dir, |path| {
        path.to_string_lossy().replace('\\', "/").ends_with(&tail)
    })
    .into_iter()
    .next()?;
    Some(Place {
        path: file.to_string_lossy().into_owned(),
        line: frame["line"].parse().ok()?,
        column: 1,
    })
}

/// Of two statuses, the one that matters more to the test's group.
fn worst(a: Status, b: Status) -> Status {
    match (a, b) {
        (Status::Failed, _) | (_, Status::Failed) => Status::Failed,
        (Status::Passed, _) | (_, Status::Passed) => Status::Passed,
        _ => Status::Skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    /// What Gradle writes for a class, after JUnit 5's naming, written
    /// after Gradle's documentation.
    const REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="demo.MathTest" tests="5" skipped="1" failures="1" errors="0" timestamp="2026-11-24T10:00:00" hostname="host" time="0.05">
  <testcase name="adds()" classname="demo.MathTest" time="0.01"/>
  <testcase name="fails()" classname="demo.MathTest" time="0.02">
    <failure message="expected: &lt;3&gt; but was: &lt;2&gt;" type="org.opentest4j.AssertionFailedError">org.opentest4j.AssertionFailedError: expected: &lt;3&gt; but was: &lt;2&gt;
	at app//org.junit.jupiter.api.AssertionFailureBuilder.build(AssertionFailureBuilder.java:151)
	at app//demo.MathTest.fails(MathTest.java:14)
</failure>
  </testcase>
  <testcase name="skipped()" classname="demo.MathTest" time="0"><skipped/></testcase>
  <testcase name="positive(int)[1]" classname="demo.MathTest" time="0.01"/>
  <testcase name="positive(int)[2]" classname="demo.MathTest" time="0.01"/>
</testsuite>
"#;

    #[test]
    fn a_report_names_each_test_by_class_and_method() {
        let dir = tempfile::tempdir().expect("a folder");
        let tests = dir.path().join("src/test/java/demo");
        std::fs::create_dir_all(&tests).expect("a folder");
        std::fs::write(tests.join("MathTest.java"), "package demo;\n").expect("written");
        let events = report_events(REPORT, dir.path());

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
                ("demo.MathTest.adds", Status::Passed),
                ("demo.MathTest.fails", Status::Failed),
                ("demo.MathTest.skipped", Status::Skipped),
                ("demo.MathTest.positive", Status::Passed),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert_eq!(failure.message, "expected: <3> but was: <2>");
        let place = failure.place.as_ref().expect("a place");
        assert_eq!(place.line, 14);
        assert!(
            place
                .path
                .replace('\\', "/")
                .ends_with("demo/MathTest.java")
        );
    }

    #[test]
    fn a_theory_fails_when_any_of_its_cases_does() {
        let xml = r#"<testsuite name="s"><testcase name="p(int)[1]" classname="C" time="0.1"/><testcase name="p(int)[2]" classname="C" time="0.1"><failure message="no"/></testcase></testsuite>"#;

        let events = report_events(xml, Path::new("/p"));

        assert_eq!(events[0].what, What::Finished(Status::Failed));
        assert!(
            events
                .iter()
                .any(|event| event.what == What::Took(std::time::Duration::from_millis(200)))
        );
    }

    #[test]
    fn the_sources_are_read_for_marked_methods_with_their_package() {
        let dir = tempfile::tempdir().expect("a folder");
        let tests = dir.path().join("src/test/java/demo");
        std::fs::create_dir_all(&tests).expect("a folder");
        std::fs::write(
            tests.join("MathTest.java"),
            "package demo;\n\nclass MathTest {\n    @Test\n    void adds() {}\n}\n",
        )
        .expect("written");
        std::fs::write(dir.path().join("pom.xml"), "<project/>").expect("written");

        let cases = cases(dir.path());

        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].filter, "demo.MathTest.adds");
        assert_eq!(cases[0].unit, "demo.MathTest");
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(4));
        assert!(Java.detects(dir.path()));
    }

    #[test]
    fn gradle_selects_by_class_and_method_and_maven_by_hash() {
        let case = |class: &str, method: &str| TestCase {
            filter: format!("{class}.{method}"),
            unit: class.to_owned(),
            ..cases_stub()
        };
        let (a, b, c) = (
            case("demo.A", "x"),
            case("demo.A", "y"),
            case("demo.B", "z"),
        );
        let selection = Selection {
            cases: vec![&a, &b, &c],
            whole: false,
            everything: false,
        };
        let dir = tempfile::tempdir().expect("a folder");

        std::fs::write(dir.path().join("build.gradle"), "").expect("written");
        let gradle = Java.command(dir.path(), &selection);
        std::fs::remove_file(dir.path().join("build.gradle")).expect("removed");
        std::fs::write(dir.path().join("pom.xml"), "").expect("written");
        let maven = Java.command(dir.path(), &selection);

        assert_eq!(
            gradle.args,
            [
                "test",
                "--continue",
                "--tests",
                "demo.A.x",
                "--tests",
                "demo.A.y",
                "--tests",
                "demo.B.z"
            ]
        );
        assert_eq!(maven.args[3], "-Dtest=demo.A#x+y,demo.B#z");
        assert_eq!(maven.command, "mvn");
    }

    fn cases_stub() -> TestCase {
        TestCase {
            runner: ID,
            groups: Vec::new(),
            name: String::new(),
            project: String::new(),
            unit: String::new(),
            scope: None,
            filter: String::new(),
            location: None,
        }
    }

    #[test]
    fn stale_reports_are_deleted_before_a_run() {
        let dir = tempfile::tempdir().expect("a folder");
        let reports = dir.path().join("target/surefire-reports");
        std::fs::create_dir_all(&reports).expect("a folder");
        std::fs::write(reports.join("TEST-demo.MathTest.xml"), REPORT).expect("written");
        std::fs::write(dir.path().join("pom.xml"), "").expect("written");
        let mut parser = Java.parser(dir.path());
        assert_ne!(parser.finish(), []);

        clean(dir.path(), Build::Maven);

        assert_eq!(parser.finish(), []);
    }
}
