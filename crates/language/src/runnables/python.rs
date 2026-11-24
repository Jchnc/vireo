//! Python: `def test_*` functions and the methods of `Test*` and
//! `TestCase` classes, as pytest finds them, and the `__main__` block of a
//! script.

use ropey::Rope;
use tree_sitter as ts;

use super::{Runnable, RunnableKind, field_text, line_of, text};

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    let mut cursor = root.walk();
    for node in root.children(&mut cursor) {
        let node = definition(node);
        match node.kind() {
            "function_definition" => function(node, rope, None, &mut out),
            "class_definition" => class(node, rope, &mut out),
            "if_statement" if is_main_guard(node, rope) => out.push(Runnable {
                kind: RunnableKind::Main,
                line: line_of(node),
                path: vec!["main".to_owned()],
            }),
            _ => {}
        }
    }
    out
}

/// The definition a decorator wraps, or the node itself.
fn definition(node: ts::Node<'_>) -> ts::Node<'_> {
    if node.kind() == "decorated_definition" {
        node.child_by_field_name("definition").unwrap_or(node)
    } else {
        node
    }
}

/// Adds `node` when it is a test function, inside `class` when it is a
/// method.
fn function(node: ts::Node<'_>, rope: &Rope, class: Option<&str>, out: &mut Vec<Runnable>) {
    let Some(name) = field_text(rope, node, "name").filter(|name| name.starts_with("test_")) else {
        return;
    };
    let path = class.map(str::to_owned).into_iter().chain([name]).collect();
    out.push(Runnable {
        kind: RunnableKind::Test,
        line: line_of(node),
        path,
    });
}

/// Adds a class pytest collects, with its test methods.
fn class(node: ts::Node<'_>, rope: &Rope, out: &mut Vec<Runnable>) {
    let Some(name) = field_text(rope, node, "name") else {
        return;
    };
    let unittest = node
        .child_by_field_name("superclasses")
        .is_some_and(|bases| text(rope, bases).contains("TestCase"));
    if !name.starts_with("Test") && !unittest {
        return;
    }
    out.push(Runnable {
        kind: RunnableKind::Group,
        line: line_of(node),
        path: vec![name.clone()],
    });
    let Some(body) = node.child_by_field_name("body") else {
        return;
    };
    let mut cursor = body.walk();
    for method in body.children(&mut cursor) {
        let method = definition(method);
        if method.kind() == "function_definition" {
            function(method, rope, Some(&name), out);
        }
    }
}

/// Whether `node` is `if __name__ == "__main__":`.
fn is_main_guard(node: ts::Node<'_>, rope: &Rope) -> bool {
    let Some(condition) = node.child_by_field_name("condition") else {
        return false;
    };
    let condition: String = text(rope, condition)
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    matches!(
        condition.as_str(),
        "__name__==\"__main__\"" | "__name__=='__main__'"
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    fn python(source: &str) -> Vec<(RunnableKind, usize, String)> {
        found("Python", source)
    }

    #[test]
    fn test_functions_and_the_main_block_are_found() {
        let source = "\
import pytest

def helper():
    pass

def test_adds():
    assert 1 + 1 == 2

async def test_later():
    pass

if __name__ == \"__main__\":
    helper()
";
        assert_eq!(
            python(source),
            [
                (RunnableKind::Test, 5, "test_adds".to_owned()),
                (RunnableKind::Test, 8, "test_later".to_owned()),
                (RunnableKind::Main, 11, "main".to_owned()),
            ]
        );
    }

    #[test]
    fn classes_group_their_test_methods() {
        let source = "\
class TestMath:
    def test_adds(self):
        pass

    def helper(self):
        pass

class Helpers:
    def test_ignored(self):
        pass

class Cases(unittest.TestCase):
    def test_one(self):
        pass
";
        assert_eq!(
            python(source),
            [
                (RunnableKind::Group, 0, "TestMath".to_owned()),
                (RunnableKind::Test, 1, "TestMath/test_adds".to_owned()),
                (RunnableKind::Group, 11, "Cases".to_owned()),
                (RunnableKind::Test, 12, "Cases/test_one".to_owned()),
            ]
        );
    }

    #[test]
    fn decorated_tests_are_found_on_their_def_line() {
        let source = "@pytest.mark.slow\ndef test_slow():\n    pass\n";
        assert_eq!(
            python(source),
            [(RunnableKind::Test, 1, "test_slow".to_owned())]
        );
    }

    #[test]
    fn other_conditions_are_not_the_main_block() {
        let source = "if __name__ != '__main__':\n    pass\nif debug:\n    pass\n";
        assert_eq!(python(source), []);
        assert_eq!(
            python("if __name__ == '__main__':\n    pass\n").len(),
            1,
            "single quotes count"
        );
    }
}
