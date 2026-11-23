//! Go: `func Test*(t *testing.T)` and `func main` of a `main` package.

use ropey::Rope;
use tree_sitter as ts;

use super::{Runnable, RunnableKind, field_text, line_of, text};

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    let mut is_main_package = false;
    let mut cursor = root.walk();
    for node in root.children(&mut cursor) {
        match node.kind() {
            "package_clause" => {
                is_main_package = text(rope, node).split_whitespace().last() == Some("main");
            }
            "function_declaration" => {
                let Some(name) = field_text(rope, node, "name") else {
                    continue;
                };
                let parameters = field_text(rope, node, "parameters").unwrap_or_default();
                let kind = if is_test(&name, &parameters) {
                    RunnableKind::Test
                } else if is_main_package && name == "main" && is_empty_list(&parameters) {
                    RunnableKind::Main
                } else {
                    continue;
                };
                out.push(Runnable {
                    kind,
                    line: line_of(node),
                    path: vec![name],
                });
            }
            _ => {}
        }
    }
    out
}

/// Whether the function `name` with `parameters` is a test: `Test` followed
/// by anything but a lowercase letter, taking a `*testing.T`.
fn is_test(name: &str, parameters: &str) -> bool {
    let Some(rest) = name.strip_prefix("Test") else {
        return false;
    };
    let compact: String = parameters
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    !rest.starts_with(|ch: char| ch.is_lowercase()) && compact.contains("*testing.T")
}

fn is_empty_list(parameters: &str) -> bool {
    parameters.trim_matches(['(', ')']).trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    fn go(source: &str) -> Vec<(RunnableKind, usize, String)> {
        found("Go", source)
    }

    #[test]
    fn tests_and_main_are_found() {
        let source = "\
package main

import \"testing\"

func main() {}

func TestAdd(t *testing.T) {}

func Test_snake(t *testing.T) {}

func Test(t *testing.T) {}
";
        assert_eq!(
            go(source),
            [
                (RunnableKind::Main, 4, "main".to_owned()),
                (RunnableKind::Test, 6, "TestAdd".to_owned()),
                (RunnableKind::Test, 8, "Test_snake".to_owned()),
                (RunnableKind::Test, 10, "Test".to_owned()),
            ]
        );
    }

    #[test]
    fn main_needs_the_main_package() {
        let source = "package util\n\nfunc main() {}\n";
        assert_eq!(go(source), []);
    }

    #[test]
    fn lookalikes_are_not_tests() {
        let source = "\
package demo

func Testing(t *testing.T) {}

func TestNoParam() {}

func TestOther(x int) {}

func helper(t *testing.T) {}
";
        assert_eq!(go(source), []);
    }
}
