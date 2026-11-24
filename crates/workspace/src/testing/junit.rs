//! JUnit XML, which most test tools can write: the results of the tests in
//! it, with the groups around each.
//!
//! The format has no one meaning for its attributes, so a case keeps what
//! it was given, the `classname`, the `file`, the `line`, and each tool's
//! runner decides what names the test.

use std::time::Duration;

use roxmltree::{Document, Node};

use super::model::{Failure, Status};
use super::place;

/// A test case of a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Case {
    /// The names of the suites around it, outermost first.
    pub suites: Vec<String>,
    pub classname: String,
    pub name: String,
    pub file: Option<String>,
    /// Counted from 1.
    pub line: Option<u32>,
    pub took: Option<Duration>,
    pub status: Status,
    /// What the failure, error or skip said in its `message`.
    pub message: String,
    /// The text of the failure: the stack and what the tool added.
    pub detail: String,
}

impl Case {
    /// Why it failed, for a case that did: the message, or the first lines
    /// of the detail, and where the stack says the test stood.
    pub fn failure(&self) -> Failure {
        let message = if self.message.trim().is_empty() {
            place::summary(&self.detail)
        } else {
            self.message.trim().to_owned()
        };
        Failure {
            message: if message.is_empty() {
                "The test failed.".to_owned()
            } else {
                message
            },
            place: place::find(&self.detail),
        }
    }
}

/// The cases of the report `xml`, in its order. A report that is not XML
/// has none.
pub(crate) fn parse(xml: &str) -> Vec<Case> {
    let Ok(document) = Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    ) else {
        return Vec::new();
    };
    let mut cases = Vec::new();
    walk(document.root_element(), &mut Vec::new(), &mut cases);
    cases
}

fn walk(node: Node<'_, '_>, suites: &mut Vec<String>, cases: &mut Vec<Case>) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "testsuite" => {
                suites.push(child.attribute("name").unwrap_or_default().to_owned());
                walk(child, suites, cases);
                suites.pop();
            }
            "testsuites" => walk(child, suites, cases),
            "testcase" => cases.push(case(child, suites)),
            _ => {}
        }
    }
}

fn case(node: Node<'_, '_>, suites: &[String]) -> Case {
    let mut status = Status::Passed;
    let (mut message, mut detail) = (String::new(), String::new());
    for child in node.children().filter(Node::is_element) {
        let next = match child.tag_name().name() {
            "failure" | "error" => Status::Failed,
            "skipped" => Status::Skipped,
            _ => continue,
        };
        if status == Status::Failed && next != Status::Failed {
            continue;
        }
        status = next;
        if next == Status::Failed {
            message = child
                .attribute("message")
                .map(str::to_owned)
                .unwrap_or_default();
            detail = child.text().map(str::to_owned).unwrap_or_default();
        }
    }
    Case {
        suites: suites.to_vec(),
        classname: node.attribute("classname").unwrap_or_default().to_owned(),
        name: node.attribute("name").unwrap_or_default().to_owned(),
        file: node.attribute("file").map(str::to_owned),
        line: node.attribute("line").and_then(|line| line.parse().ok()),
        took: node
            .attribute("time")
            .and_then(|time| time.parse::<f64>().ok())
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map(Duration::from_secs_f64),
        status,
        message,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `node --test --test-reporter=junit` wrote, shortened.
    const NODE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuites>
	<testsuite name="math" time="0.003" tests="3" failures="1" skipped="1">
		<testcase name="adds" time="0.000628" classname="math" file="C:\p\test\math.test.js"/>
		<testcase name="fails on purpose" time="0.000773" classname="math" file="C:\p\test\math.test.js" failure="Expected values to be strictly equal">
			<failure type="testCodeFailure" message="Expected values to be strictly equal:&#10;&#10;2 !== 3">
Error [ERR_TEST_FAILURE]: Expected values to be strictly equal:
    at TestContext.&lt;anonymous> (C:\p\test\math.test.js:5:41)
			</failure>
		</testcase>
		<testsuite name="division" time="0.001" tests="2">
			<testcase name="by zero" time="0.0009" classname="math.division" file="C:\p\test\math.test.js"/>
			<testcase name="is skipped" time="0.0001" classname="math.division" file="C:\p\test\math.test.js">
				<skipped type="skipped" message="true"/>
			</testcase>
		</testsuite>
	</testsuite>
	<testcase name="top level" time="0.000155" classname="test" file="C:\p\test\math.test.js"/>
</testsuites>
"#;

    #[test]
    fn suites_nest_around_the_cases_they_hold() {
        let cases = parse(NODE);

        let found: Vec<(String, Vec<&str>, Status)> = cases
            .iter()
            .map(|c| {
                (
                    c.name.clone(),
                    c.suites.iter().map(String::as_str).collect(),
                    c.status,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("adds".to_owned(), vec!["math"], Status::Passed),
                ("fails on purpose".to_owned(), vec!["math"], Status::Failed),
                (
                    "by zero".to_owned(),
                    vec!["math", "division"],
                    Status::Passed
                ),
                (
                    "is skipped".to_owned(),
                    vec!["math", "division"],
                    Status::Skipped
                ),
                ("top level".to_owned(), Vec::new(), Status::Passed),
            ]
        );
    }

    #[test]
    fn a_failure_has_its_message_and_where_the_stack_stood() {
        let cases = parse(NODE);

        let failure = cases[1].failure();

        assert!(
            failure
                .message
                .starts_with("Expected values to be strictly equal")
        );
        assert_eq!(failure.place.map(|p| (p.line, p.column)), Some((5, 41)));
        assert_eq!(cases[1].file.as_deref(), Some(r"C:\p\test\math.test.js"));
        assert_eq!(cases[0].took, Some(Duration::from_secs_f64(0.000_628)));
    }

    #[test]
    fn a_report_that_is_not_xml_has_no_cases() {
        assert_eq!(parse("not xml at all"), []);
        assert_eq!(parse(""), []);
        assert_eq!(parse("<testsuites/>"), []);
    }

    #[test]
    fn a_failure_without_a_message_says_what_its_text_says() {
        let xml = r#"<testsuite name="s"><testcase classname="C" name="t" line="7"><error>Boom happened
more</error></testcase></testsuite>"#;

        let cases = parse(xml);

        assert_eq!(cases[0].status, Status::Failed);
        assert_eq!(cases[0].line, Some(7));
        assert_eq!(cases[0].failure().message, "Boom happened\nmore");
    }
}
