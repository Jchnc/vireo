//! Rust: `fn main`, functions marked `#[test]` (or by a runtime's own
//! `test` attribute, such as `#[tokio::test]`), and `mod tests`.

use ropey::Rope;
use tree_sitter as ts;

use super::{Runnable, RunnableKind, field_text, line_of, text};

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    items(root, rope, &mut Vec::new(), &mut out);
    out
}

/// Adds what the items inside `parent` hold, `modules` being the modules
/// around it.
fn items(parent: ts::Node<'_>, rope: &Rope, modules: &mut Vec<String>, out: &mut Vec<Runnable>) {
    // The attributes of the item that comes next.
    let mut attributes: Vec<String> = Vec::new();
    let mut cursor = parent.walk();
    for node in parent.children(&mut cursor) {
        match node.kind() {
            "attribute_item" => attributes.push(text(rope, node)),
            "line_comment" | "block_comment" => {}
            "function_item" => {
                function(node, rope, modules, &attributes, out);
                attributes.clear();
            }
            "mod_item" => {
                module(node, rope, modules, &attributes, out);
                attributes.clear();
            }
            _ => attributes.clear(),
        }
    }
}

fn function(
    node: ts::Node<'_>,
    rope: &Rope,
    modules: &[String],
    attributes: &[String],
    out: &mut Vec<Runnable>,
) {
    let Some(name) = field_text(rope, node, "name") else {
        return;
    };
    let kind = if attributes.iter().any(|attribute| marks_test(attribute)) {
        RunnableKind::Test
    } else if name == "main" && modules.is_empty() {
        RunnableKind::Main
    } else {
        return;
    };
    let mut path = modules.to_vec();
    path.push(name);
    out.push(Runnable {
        kind,
        line: line_of(node),
        path,
    });
}

fn module(
    node: ts::Node<'_>,
    rope: &Rope,
    modules: &mut Vec<String>,
    attributes: &[String],
    out: &mut Vec<Runnable>,
) {
    let Some(name) = field_text(rope, node, "name") else {
        return;
    };
    if modules.len() >= super::MAX_NESTING {
        return;
    }
    modules.push(name.clone());
    if name == "tests" || attributes.iter().any(|attribute| marks_cfg_test(attribute)) {
        out.push(Runnable {
            kind: RunnableKind::Group,
            line: line_of(node),
            path: modules.clone(),
        });
    }
    if let Some(body) = node.child_by_field_name("body") {
        items(body, rope, modules, out);
    }
    modules.pop();
}

/// What is between `#[` and `]`, without spaces.
fn attribute_body(attribute: &str) -> String {
    let inner = attribute
        .trim()
        .trim_start_matches('#')
        .trim_start_matches('[')
        .trim_end_matches(']');
    inner.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// Whether `attribute` makes the function after it a test: `test`, or a
/// path ending in it, with or without arguments.
fn marks_test(attribute: &str) -> bool {
    let body = attribute_body(attribute);
    let path = body.split(['(', '=']).next().unwrap_or_default();
    path.rsplit("::").next() == Some("test")
}

/// Whether `attribute` is `cfg(test)`.
fn marks_cfg_test(attribute: &str) -> bool {
    attribute_body(attribute) == "cfg(test)"
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    fn rust(source: &str) -> Vec<(RunnableKind, usize, String)> {
        found("Rust", source)
    }

    #[test]
    fn main_and_tests_are_found_with_their_lines() {
        let source = "\
fn helper() {}

fn main() {
    helper();
}

#[test]
fn adds() {}
";
        assert_eq!(
            rust(source),
            [
                (RunnableKind::Main, 2, "main".to_owned()),
                (RunnableKind::Test, 7, "adds".to_owned()),
            ]
        );
    }

    #[test]
    fn tests_in_modules_have_the_path_of_the_modules() {
        let source = "\
mod outer {
    #[cfg(test)]
    mod tests {
        #[test]
        fn works() {}

        mod nested {
            #[test]
            fn deep() {}
        }
    }
}
";
        assert_eq!(
            rust(source),
            [
                (RunnableKind::Group, 2, "outer/tests".to_owned()),
                (RunnableKind::Test, 4, "outer/tests/works".to_owned()),
                (RunnableKind::Test, 8, "outer/tests/nested/deep".to_owned()),
            ]
        );
    }

    #[test]
    fn modules_nested_far_deeper_than_anyone_writes_do_not_overflow_the_walk() {
        let depth = 5_000;
        let source = format!(
            "{}#[test] fn deep() {{}}{}",
            "mod m { ".repeat(depth),
            " }".repeat(depth)
        );

        assert_eq!(rust(&source).len(), 0);
    }

    #[test]
    fn runtimes_own_test_attributes_count() {
        let source = "\
#[tokio::test]
async fn one() {}

#[tokio::test(flavor = \"multi_thread\")]
async fn two() {}

#[async_std::test]
async fn three() {}

#[ test ]
#[ignore]
fn four() {}

#[tokio::main]
async fn main() {}
";
        let names: Vec<_> = rust(source).into_iter().map(|item| item.2).collect();
        assert_eq!(names, ["one", "two", "three", "four", "main"]);
    }

    #[test]
    fn a_module_named_tests_is_a_group_even_without_cfg() {
        let source = "mod tests {\n    fn helper() {}\n}\n";
        assert_eq!(rust(source), [(RunnableKind::Group, 0, "tests".to_owned())]);
    }

    #[test]
    fn other_functions_and_nested_mains_are_not_runnable() {
        let source = "\
#[derive(Debug)]
struct Plain;

fn not_a_test() {}

#[cfg(test)]
fn helper() {}

mod inner {
    fn main() {}
}
";
        assert_eq!(rust(source), []);
    }

    #[test]
    fn an_attribute_does_not_carry_over_to_a_later_item() {
        let source = "\
#[test]
struct Misplaced;

fn later() {}
";
        assert_eq!(rust(source), []);
    }

    #[test]
    fn comments_between_an_attribute_and_its_function_are_skipped() {
        let source = "#[test]\n// slow\n/// docs\nfn commented() {}\n";
        assert_eq!(
            rust(source),
            [(RunnableKind::Test, 3, "commented".to_owned())]
        );
    }
}
