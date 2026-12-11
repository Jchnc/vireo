//! JavaScript, TypeScript and TSX: `test(...)`, `it(...)` and `describe(...)`
//! calls as vitest and jest write them, Deno's `Deno.test(...)`, and the
//! `require.main === module` guard of a script.

use ropey::Rope;
use tree_sitter as ts;

use super::{Runnable, RunnableKind, line_of, text};

/// Callees that declare a test.
const TESTS: &[&str] = &["test", "it"];
/// Callees that declare a group of tests.
const GROUPS: &[&str] = &["describe", "suite"];
/// Properties that change how a test runs but not what it is.
const MODIFIERS: &[&str] = &[
    "only",
    "skip",
    "concurrent",
    "sequential",
    "serial",
    "fails",
];

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    statements(root, rope, &mut Vec::new(), &mut out);
    out
}

/// Adds the tests among the statements of `block`, `groups` being the
/// titles of the `describe` blocks around it.
fn statements(block: ts::Node<'_>, rope: &Rope, groups: &mut Vec<String>, out: &mut Vec<Runnable>) {
    let mut cursor = block.walk();
    for statement in block.children(&mut cursor) {
        match statement.kind() {
            "expression_statement" => {
                if let Some(call) = statement
                    .named_child(0)
                    .filter(|n| n.kind() == "call_expression")
                {
                    declaration(call, rope, groups, out);
                }
            }
            "if_statement" if groups.is_empty() && is_main_guard(statement, rope) => {
                out.push(Runnable {
                    kind: RunnableKind::Main,
                    line: line_of(statement),
                    path: vec!["main".to_owned()],
                });
            }
            _ => {}
        }
    }
}

/// Adds the test or group `call` declares, if it does.
fn declaration(call: ts::Node<'_>, rope: &Rope, groups: &mut Vec<String>, out: &mut Vec<Runnable>) {
    let Some(callee) = call
        .child_by_field_name("function")
        .and_then(|f| callee_name(f, rope))
    else {
        return;
    };
    let kind = if TESTS.contains(&callee.as_str()) {
        RunnableKind::Test
    } else if GROUPS.contains(&callee.as_str()) {
        RunnableKind::Group
    } else {
        return;
    };
    let Some(arguments) = call.child_by_field_name("arguments") else {
        return;
    };
    let Some(title) = arguments
        .named_child(0)
        .and_then(|first| title(first, rope))
    else {
        return;
    };
    let mut path = groups.clone();
    path.push(title.clone());
    out.push(Runnable {
        kind,
        line: line_of(call),
        path,
    });
    if kind == RunnableKind::Group
        && groups.len() < super::MAX_NESTING
        && let Some(body) = callback_body(arguments)
    {
        groups.push(title);
        statements(body, rope, groups, out);
        groups.pop();
    }
}

/// `test` for `test`, `test.only` and `test.skip`: the name a call is
/// declared with, without the modifier.
fn callee_name(function: ts::Node<'_>, rope: &Rope) -> Option<String> {
    match function.kind() {
        "identifier" => Some(text(rope, function)),
        "member_expression" => {
            let object = function.child_by_field_name("object")?;
            let property = function.child_by_field_name("property")?;
            let modifier = text(rope, property);
            if object.kind() != "identifier" {
                return None;
            }
            let object = text(rope, object);
            if object == "Deno" && modifier == "test" {
                return Some(modifier);
            }
            MODIFIERS.contains(&modifier.as_str()).then_some(object)
        }
        _ => None,
    }
}

/// The text of a string or a template without substitutions.
fn title(node: ts::Node<'_>, rope: &Rope) -> Option<String> {
    let literal = text(rope, node);
    let inner = match node.kind() {
        "string" => literal.get(1..literal.len().checked_sub(1)?)?,
        "template_string" if !literal.contains("${") => {
            literal.get(1..literal.len().checked_sub(1)?)?
        }
        _ => return None,
    };
    Some(inner.to_owned())
}

/// The body of the function given as the last argument.
fn callback_body(arguments: ts::Node<'_>) -> Option<ts::Node<'_>> {
    let callback = arguments.named_child(
        arguments
            .named_child_count()
            .saturating_sub(1)
            .try_into()
            .ok()?,
    )?;
    matches!(
        callback.kind(),
        "arrow_function" | "function_expression" | "function"
    )
    .then(|| callback.child_by_field_name("body"))
    .flatten()
    .filter(|body| body.kind() == "statement_block")
}

/// Whether `statement` is `if (require.main === module) { ... }`.
fn is_main_guard(statement: ts::Node<'_>, rope: &Rope) -> bool {
    statement
        .child_by_field_name("condition")
        .is_some_and(|condition| {
            let condition: String = text(rope, condition)
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            condition == "(require.main===module)"
        })
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    fn script(source: &str) -> Vec<(RunnableKind, usize, String)> {
        found("JavaScript", source)
    }

    #[test]
    fn groups_nested_far_deeper_than_anyone_writes_do_not_overflow_the_walk() {
        let depth = 5_000;
        let source = format!(
            "{}it('x', () => {{}});{}",
            "describe('g', () => { ".repeat(depth),
            " });".repeat(depth)
        );

        let found = script(&source);

        assert!(found.len() <= super::super::MAX_NESTING + 1);
    }

    #[test]
    fn tests_and_groups_nest_with_their_titles() {
        let source = "\
describe('math', () => {
  it('adds', () => {});

  describe('division', function () {
    test(\"by zero\", async () => {});
  });
});
";
        assert_eq!(
            script(source),
            [
                (RunnableKind::Group, 0, "math".to_owned()),
                (RunnableKind::Test, 1, "math/adds".to_owned()),
                (RunnableKind::Group, 3, "math/division".to_owned()),
                (RunnableKind::Test, 4, "math/division/by zero".to_owned()),
            ]
        );
    }

    #[test]
    fn modifiers_do_not_change_what_a_call_is() {
        let source =
            "test.only('a', () => {});\nit.skip('b', () => {});\ndescribe.only('c', () => {});\n";
        let kinds: Vec<_> = script(source).into_iter().map(|item| item.0).collect();
        assert_eq!(
            kinds,
            [RunnableKind::Test, RunnableKind::Test, RunnableKind::Group]
        );
    }

    #[test]
    fn deno_tests_are_declared_with_deno_test() {
        let source = "Deno.test('adds', () => {});
Deno.land('other', () => {});
";
        assert_eq!(script(source), [(RunnableKind::Test, 0, "adds".to_owned())]);
    }

    #[test]
    fn calls_that_are_not_declarations_are_left_out() {
        let source = "\
test.each([1, 2])('case %s', () => {});
test(name, () => {});
test(`with ${value}`, () => {});
expect(1).toBe(1);
helper('it', () => {});
";
        assert_eq!(script(source), []);
    }

    #[test]
    fn a_template_without_substitutions_is_a_title() {
        assert_eq!(
            script("it(`plain`, () => {});"),
            [(RunnableKind::Test, 0, "plain".to_owned())]
        );
    }

    #[test]
    fn the_main_guard_of_a_script_is_the_program() {
        let source = "function run() {}\n\nif (require.main === module) {\n  run();\n}\n";
        assert_eq!(script(source), [(RunnableKind::Main, 2, "main".to_owned())]);
    }

    #[test]
    fn typescript_and_tsx_follow_the_same_rules() {
        let source = "describe('t', () => {\n  it('works', (): void => {});\n});\n";
        for language in ["TypeScript", "TSX"] {
            let kinds: Vec<_> = found(language, source)
                .into_iter()
                .map(|item| item.0)
                .collect();
            assert_eq!(
                kinds,
                [RunnableKind::Group, RunnableKind::Test],
                "{language}"
            );
        }
    }
}
