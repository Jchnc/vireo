//! Kotlin: the functions `JUnit` and `kotlin.test` take for tests, those
//! marked with `@Test` or one of the annotations of its kin, in the classes
//! and objects of a file and those nested in them, which are named as the
//! compiler names them, `Outer$Inner`. A class with tests is a group too.
//!
//! A program is the `main` function at the top of a file, which the compiler
//! makes a method of the class it makes of the file. A file has no one program
//! to start from its source as Java's `java File.java` does, so these are run
//! and debugged by the build tool or the debugger.

use ropey::Rope;
use tree_sitter as ts;

use super::jvm::{class_name, is_test_annotation};
use super::{Runnable, RunnableKind, line_of, text};

/// The kinds of declarations that hold functions.
const TYPES: &[&str] = &["class_declaration", "object_declaration"];

/// The kinds of the part of a type that holds its members.
const BODIES: &[&str] = &["class_body", "enum_class_body"];

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    let mut cursor = root.walk();
    for node in root.children(&mut cursor) {
        if TYPES.contains(&node.kind()) {
            declared_in(node, rope, "", 0, &mut out);
        } else if let Some(name) = main_of(node, rope) {
            out.push(Runnable {
                kind: RunnableKind::Main,
                line: line_of(name),
                path: vec!["main".to_owned()],
            });
        }
    }
    out
}

/// The name of the function `node` when it is `main` of a program: at the top of a file, taking
/// the arguments or nothing.
fn main_of<'a>(node: ts::Node<'a>, rope: &Rope) -> Option<ts::Node<'a>> {
    let name = node
        .child_by_field_name("name")
        .filter(|_| node.kind() == "function_declaration")?;
    if text(rope, name) != "main" {
        return None;
    }
    let mut cursor = node.walk();
    let parameters = node
        .children(&mut cursor)
        .find(|child| child.kind() == "function_value_parameters")?;
    let count = {
        let mut inner = parameters.walk();
        parameters
            .children(&mut inner)
            .filter(|child| child.kind() == "parameter")
            .count()
    };
    (count <= 1).then_some(name)
}

/// Adds the tests of the type `node`, and of the types inside it, named by
/// the type that holds them, as the test tools name them: `outer` is the name
/// of the type around `node`, which a nested type is named after. A type with
/// tests of its own is a group too, which runs them all.
fn declared_in(
    node: ts::Node<'_>,
    rope: &Rope,
    outer: &str,
    depth: usize,
    out: &mut Vec<Runnable>,
) {
    let mut cursor = node.walk();
    let Some(body) = node
        .children(&mut cursor)
        .find(|child| BODIES.contains(&child.kind()))
    else {
        return;
    };
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let class = class_name(outer, &bare(&text(rope, name_node)));
    // The group goes before what it holds, once it is known to hold tests.
    let first = out.len();
    let mut tests = 0;
    let mut cursor = body.walk();
    for member in body.children(&mut cursor) {
        if TYPES.contains(&member.kind()) {
            if depth < super::MAX_NESTING {
                declared_in(member, rope, &class, depth + 1, out);
            }
            continue;
        }
        let Some(name) = member
            .child_by_field_name("name")
            .filter(|_| member.kind() == "function_declaration" && is_test(member, rope))
        else {
            continue;
        };
        tests += 1;
        out.push(Runnable {
            kind: RunnableKind::Test,
            // The button goes beside the name, not the annotations above it.
            line: line_of(name),
            path: vec![class.clone(), bare(&text(rope, name))],
        });
    }
    if tests > 0 {
        out.insert(
            first,
            Runnable {
                kind: RunnableKind::Group,
                line: line_of(name_node),
                path: vec![class],
            },
        );
    }
}

/// `name` without the backquotes that let a name be a sentence.
fn bare(name: &str) -> String {
    name.trim_matches('`').to_owned()
}

/// Whether the function `node` carries a test annotation.
fn is_test(node: ts::Node<'_>, rope: &Rope) -> bool {
    let mut cursor = node.walk();
    let Some(modifiers) = node
        .children(&mut cursor)
        .find(|child| child.kind() == "modifiers")
    else {
        return false;
    };
    let mut cursor = modifiers.walk();
    modifiers.children(&mut cursor).any(|modifier| {
        modifier.kind() == "annotation" && is_test_annotation(&annotated(modifier, rope))
    })
}

/// The name of the annotation `node`, as written after the `@`: without a
/// target such as `@get:` and without the arguments.
fn annotated(node: ts::Node<'_>, rope: &Rope) -> String {
    let written = text(rope, node);
    let name = written.trim_start_matches('@');
    let end = name
        .find(|ch: char| ch == '(' || ch.is_whitespace())
        .unwrap_or(name.len());
    let name = &name[..end];
    name.rsplit_once(':')
        .map_or(name, |(_, name)| name)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    fn kotlin(source: &str) -> Vec<(RunnableKind, usize, String)> {
        found("Kotlin", source)
    }

    #[test]
    fn functions_after_a_test_annotation_are_tests() {
        let source = "\
package demo

import kotlin.test.Test

class MathTest {
    @Test
    fun adds() {}

    @Test fun subtracts() {}

    @org.junit.Test(expected = Exception::class)
    fun fails() {}

    @ParameterizedTest
    @ValueSource(ints = [1, 2])
    fun positive(n: Int) {}

    fun helper() {}

    @Deprecated(\"no\")
    fun old() {}
}
";
        assert_eq!(
            kotlin(source),
            [
                (RunnableKind::Group, 4, "MathTest".to_owned()),
                (RunnableKind::Test, 6, "MathTest/adds".to_owned()),
                (RunnableKind::Test, 8, "MathTest/subtracts".to_owned()),
                (RunnableKind::Test, 11, "MathTest/fails".to_owned()),
                (RunnableKind::Test, 15, "MathTest/positive".to_owned()),
            ]
        );
    }

    #[test]
    fn a_name_in_backquotes_is_a_sentence_without_them() {
        let source = "class MathTest {\n    @Test\n    fun `adds two numbers`() {}\n}\n";
        assert_eq!(
            kotlin(source),
            [
                (RunnableKind::Group, 0, "MathTest".to_owned()),
                (
                    RunnableKind::Test,
                    2,
                    "MathTest/adds two numbers".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_nested_class_names_its_own_tests() {
        let source = "\
class OuterTest {
    @Test
    fun first() {}

    @Nested
    inner class WhenEmpty {
        @Test
        fun second() {}
    }

    @Test
    fun third() {}
}
";
        assert_eq!(
            kotlin(source),
            [
                (RunnableKind::Group, 0, "OuterTest".to_owned()),
                (RunnableKind::Test, 2, "OuterTest/first".to_owned()),
                (RunnableKind::Group, 5, "OuterTest$WhenEmpty".to_owned()),
                (
                    RunnableKind::Test,
                    7,
                    "OuterTest$WhenEmpty/second".to_owned()
                ),
                (RunnableKind::Test, 11, "OuterTest/third".to_owned()),
            ]
        );
    }

    #[test]
    fn objects_hold_tests_and_what_only_looks_like_one_is_not() {
        let source = "\
object ObjectTest {
    @Test
    fun runs() {}
}

class Helper {
    // @Test
    fun commented() {}

    @TestHelper
    fun marked() {}

    fun body() {
        val text = \"@Test fun inside() {}\"
    }
}

fun main() {}

annotation class Test
";
        assert_eq!(
            kotlin(source),
            [
                (RunnableKind::Group, 0, "ObjectTest".to_owned()),
                (RunnableKind::Test, 2, "ObjectTest/runs".to_owned()),
                (RunnableKind::Main, 17, "main".to_owned()),
            ]
        );
    }

    #[test]
    fn a_main_at_the_top_of_a_file_is_a_program_and_one_inside_a_class_is_not() {
        let source = "package demo

fun main(args: Array<String>) {
}

suspend fun other() {}

class Tool {
    fun main() {}
}
";
        assert_eq!(kotlin(source), [(RunnableKind::Main, 2, "main".to_owned())]);
        assert_eq!(
            kotlin("fun main() {}"),
            [(RunnableKind::Main, 0, "main".to_owned())]
        );
        assert_eq!(kotlin("fun main(a: Int, b: Int) {}"), Vec::new());
    }

    #[test]
    fn a_target_on_the_annotation_does_not_hide_it() {
        let source = "class MathTest {\n    @get:Test\n    fun adds() {}\n}\n";
        assert_eq!(kotlin(source).len(), 2);
    }
}
