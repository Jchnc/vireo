//! PHPUnit: the tests of a PHP project.
//!
//! Tests are listed with `--list-tests-xml`, which names each test method
//! with its class. A run writes a JUnit report (`--log-junit`), which tells
//! how each test went.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use roxmltree::Document;

use super::exec::{Options, capture_with};
use super::js::folder_name;
use super::junit;
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Location, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::{place, walk};
use crate::tasks::Task;

const ID: &str = "phpunit";

/// The most characters of the `--filter` of a command.
const NAMES_BUDGET: usize = 16_000;

/// The tests of a project that uses PHPUnit.
pub(crate) struct Phpunit;

impl TestRunner for Phpunit {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "PHPUnit"
    }

    fn icon(&self) -> &'static str {
        "composer.json"
    }

    fn detects(&self, dir: &Path) -> bool {
        dir.join("phpunit.xml").is_file()
            || dir.join("phpunit.xml.dist").is_file()
            || std::fs::read_to_string(dir.join("composer.json"))
                .is_ok_and(|text| text.contains("phpunit/phpunit"))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let file = report::fresh(dir, ID, "list.xml");
        let args = [
            "--list-tests-xml".to_owned(),
            file.to_string_lossy().into_owned(),
        ];
        let listed = capture_with(&program(dir), &args, dir, &Options::listing(), stop).map_err(
            |error| error.hinting("PHPUnit is not installed in this project.\nInstall it with `composer require --dev phpunit/phpunit`."),
        )?;
        let Some(xml) = report::read(&file) else {
            return if listed.success {
                Ok(Vec::new())
            } else {
                Err(Error::Failed(format!(
                    "PHPUnit could not list the tests.\n{}",
                    listed.said()
                )))
            };
        };
        Ok(cases(&listed_tests(&xml), dir))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.xml");
        let mut args = vec![
            "--log-junit".to_owned(),
            report.to_string_lossy().into_owned(),
        ];
        if !selection.everything {
            if selection.whole {
                let mut files: Vec<&str> =
                    selection.cases.iter().map(|c| c.unit.as_str()).collect();
                files.sort_unstable();
                files.dedup();
                args.extend(files.into_iter().map(str::to_owned));
            } else if let Some(filter) = filter(selection) {
                args.extend(["--filter".to_owned(), filter]);
            }
        }
        runner::task(self.label(), program(dir), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, ID, "report.xml"), events)
    }
}

/// PHPUnit as the project installed it, else the one on the path.
fn program(dir: &Path) -> String {
    let local = dir.join("vendor").join("bin").join(if cfg!(windows) {
        "phpunit.bat"
    } else {
        "phpunit"
    });
    if local.is_file() {
        local.to_string_lossy().into_owned()
    } else {
        "phpunit".to_owned()
    }
}

/// A test method `--list-tests-xml` listed.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    class: String,
    method: String,
}

/// The methods of the XML that `--list-tests-xml` writes: a class element
/// for each class, with a method element for each test, named
/// `testCaseClass` and `testCaseMethod` up to PHPUnit 10, `testClass` and
/// `testMethod` from 11. A method with a data provider has an element for
/// each of its data sets, which are one test here.
fn listed_tests(xml: &str) -> Vec<Listed> {
    let Ok(document) = Document::parse(xml) else {
        return Vec::new();
    };
    let named = |node: &roxmltree::Node, names: [&str; 2]| {
        names.iter().any(|name| node.has_tag_name(*name))
    };
    let mut tests: Vec<Listed> = Vec::new();
    for class in document
        .descendants()
        .filter(|node| named(node, ["testCaseClass", "testClass"]))
    {
        let Some(name) = class.attribute("name") else {
            continue;
        };
        for method in class
            .children()
            .filter(|node| named(node, ["testCaseMethod", "testMethod"]))
        {
            let Some(method) = method.attribute("name") else {
                continue;
            };
            let listed = Listed {
                class: name.to_owned(),
                method: method.to_owned(),
            };
            if !tests.contains(&listed) {
                tests.push(listed);
            }
        }
    }
    tests
}

/// The cases of the listed tests, placed in the PHP files of the project
/// that declare their classes.
fn cases(tests: &[Listed], dir: &Path) -> Vec<TestCase> {
    let label = folder_name(dir);
    let mut finder = Finder::new();
    let files = walk::files(dir, |path| walk::extension(path) == "php");
    // The class names the files declare, by short name.
    let mut declared: HashMap<String, (PathBuf, Vec<(String, Location)>)> = HashMap::new();
    for file in files {
        let mut by_class: HashMap<String, Vec<(String, Location)>> = HashMap::new();
        for (path, place) in finder.declared("PHP", &file) {
            if let [class, method] = path.as_slice() {
                by_class
                    .entry(class.clone())
                    .or_default()
                    .push((method.clone(), place));
            }
        }
        for (class, methods) in by_class {
            declared.insert(class, (file.clone(), methods));
        }
    }
    tests
        .iter()
        .map(|test| {
            let short = test.class.rsplit('\\').next().unwrap_or(&test.class);
            let found = declared.get(short);
            let file = found.map(|(file, _)| walk::relative(dir, file));
            let location = found.and_then(|(_, methods)| {
                methods
                    .iter()
                    .find(|(method, _)| method == &test.method)
                    .map(|(_, place)| place.clone())
            });
            let mut groups = vec![Group::new(GroupKind::Package, &label)];
            groups.extend(file.as_ref().map(|file| Group::new(GroupKind::File, file)));
            groups.push(Group::new(GroupKind::Module, short));
            TestCase {
                runner: ID,
                groups,
                name: test.method.clone(),
                project: String::new(),
                unit: file.unwrap_or_else(|| test.class.clone()),
                scope: None,
                filter: format!("{}::{}", test.class, test.method),
                location,
            }
        })
        .collect()
}

/// PHPUnit's `--filter`: a pattern that matches the names of the tests, a
/// class and a method, with the data set of a test that has some.
fn filter(selection: &Selection<'_>) -> Option<String> {
    let mut names: Vec<String> = selection
        .cases
        .iter()
        .map(|case| case.filter.replace('\\', "\\\\"))
        .collect();
    names.sort_unstable();
    names.dedup();
    let pattern = format!("/^(?:{})(?: with data set .+)?$/", names.join("|"));
    (pattern.len() <= NAMES_BUDGET).then_some(pattern)
}

/// The message of a failure without its first line when that names the test,
/// as PHPUnit's report starts it: `Class::method with data set #0`.
fn without_title(message: &str, class: &str, name: &str) -> String {
    let title = format!(
        "{class}::{}",
        name.split(" with data set").next().unwrap_or(name)
    );
    match message.split_once('\n') {
        Some((first, rest)) if first.starts_with(&title) && !rest.trim().is_empty() => {
            rest.trim_start().to_owned()
        }
        _ => message.to_owned(),
    }
}

/// What the JUnit report of a run says about each test.
fn events(xml: &str, dir: &Path) -> Vec<Event> {
    junit::parse(xml)
        .into_iter()
        .flat_map(|case| {
            let class = case.classname.replace('.', "\\");
            // `testAdds with data set #0`: the data sets are one test.
            let method = case
                .name
                .split(" with data set")
                .next()
                .unwrap_or(&case.name);
            let failure = (case.status == super::model::Status::Failed).then(|| {
                let failure = case.failure();
                Failure {
                    message: without_title(&failure.message, &class, &case.name),
                    place: failure.place.map(|found| place::within(found, dir)),
                }
            });
            Event::ended(
                format!("{class}::{method}"),
                case.status,
                case.took,
                failure,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::{Status, What};

    /// What `phpunit --list-tests-xml` writes, after PHPUnit's documentation.
    const LIST: &str = r#"<?xml version="1.0"?>
<tests>
  <testCaseClass name="App\Tests\MathTest">
    <testCaseMethod id="App\Tests\MathTest::testAdds" name="testAdds" groups="default"/>
    <testCaseMethod id="App\Tests\MathTest::testSubtracts#0" name="testSubtracts" groups="default"/>
  </testCaseClass>
</tests>
"#;

    /// What `phpunit --log-junit` writes, after PHPUnit's documentation.
    const REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="Unit" tests="3" failures="1">
    <testsuite name="App\Tests\MathTest" file="/p/tests/MathTest.php" tests="3" failures="1">
      <testcase name="testAdds" file="/p/tests/MathTest.php" line="10" class="App\Tests\MathTest" classname="App.Tests.MathTest" time="0.001"/>
      <testcase name="testSubtracts with data set #0" file="/p/tests/MathTest.php" line="16" class="App\Tests\MathTest" classname="App.Tests.MathTest" time="0.002">
        <failure type="PHPUnit\Framework\ExpectationFailedException">App\Tests\MathTest::testSubtracts with data set #0
Failed asserting that 3 matches expected 2.

/p/tests/MathTest.php:18
</failure>
      </testcase>
      <testcase name="testSkipped" file="/p/tests/MathTest.php" line="22" class="App\Tests\MathTest" classname="App.Tests.MathTest" time="0"><skipped/></testcase>
    </testsuite>
  </testsuite>
</testsuites>
"#;

    #[test]
    fn the_listed_methods_have_their_classes() {
        assert_eq!(
            listed_tests(LIST),
            [
                Listed {
                    class: "App\\Tests\\MathTest".to_owned(),
                    method: "testAdds".to_owned(),
                },
                Listed {
                    class: "App\\Tests\\MathTest".to_owned(),
                    method: "testSubtracts".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_class_is_placed_in_the_file_that_declares_it() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("tests")).expect("a folder");
        std::fs::write(
            dir.path().join("tests").join("MathTest.php"),
            "<?php\nclass MathTest\n{\n    public function testAdds() {}\n}\n",
        )
        .expect("written");
        let listed = [Listed {
            class: "App\\Tests\\MathTest".to_owned(),
            method: "testAdds".to_owned(),
        }];

        let cases = cases(&listed, dir.path());

        assert_eq!(cases[0].unit, "tests/MathTest.php");
        assert_eq!(cases[0].filter, "App\\Tests\\MathTest::testAdds");
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(3));
    }

    #[test]
    fn the_report_tells_each_test_and_the_data_sets_are_one() {
        let events = events(REPORT, Path::new("/p"));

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
                ("App\\Tests\\MathTest::testAdds", Status::Passed),
                ("App\\Tests\\MathTest::testSubtracts", Status::Failed),
                ("App\\Tests\\MathTest::testSkipped", Status::Skipped),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(18));
        // The report starts the message with the name of the test.
        assert_eq!(
            failure.message,
            "Failed asserting that 3 matches expected 2."
        );
    }

    /// What PHPUnit 11 writes: the elements are named `testClass` and
    /// `testMethod`, and a method has one for each of its data sets.
    const LIST_11: &str = r#"<?xml version="1.0"?>
<testSuite xmlns="https://xml.phpunit.de/testSuite">
 <tests>
  <testClass name="MathTest" file="/p/tests/MathTest.php">
   <testMethod id="MathTest::testAdds" name="testAdds"/>
   <testMethod id="MathTest::testTable#one" name="testTable"/>
   <testMethod id="MathTest::testTable#two words" name="testTable"/>
  </testClass>
 </tests>
</testSuite>
"#;

    #[test]
    fn the_list_of_phpunit_11_is_read_with_each_method_once() {
        let names: Vec<String> = listed_tests(LIST_11)
            .into_iter()
            .map(|test| format!("{}::{}", test.class, test.method))
            .collect();

        assert_eq!(names, ["MathTest::testAdds", "MathTest::testTable"]);
    }

    #[test]
    fn a_filter_matches_the_tests_with_their_data_sets() {
        let case = TestCase {
            filter: "App\\MathTest::testAdds".to_owned(),
            ..cases(
                &[Listed {
                    class: "App\\MathTest".to_owned(),
                    method: "testAdds".to_owned(),
                }],
                Path::new("/none"),
            )
            .remove(0)
        };
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = Phpunit.command(Path::new("/none"), &selection);

        assert_eq!(task.args[0], "--log-junit");
        assert_eq!(task.args[2], "--filter");
        assert_eq!(
            task.args[3],
            r"/^(?:App\\MathTest::testAdds)(?: with data set .+)?$/"
        );
    }
}
