//! Java: the methods `JUnit` and `TestNG` take for tests, those marked with
//! `@Test` or one of the annotations of its kin, in the classes of a file and
//! the classes nested in them, which are named as the compiler names them,
//! `Outer$Inner`, and the `main` method of the file's first class,
//! the program `java File.java` starts. The `test` methods of a class that
//! extends `TestCase`, as `JUnit` 3 wrote them, are tests too.

use ropey::Rope;
use tree_sitter as ts;

use super::jvm::{class_name, is_test_annotation};
use super::{Runnable, RunnableKind, field_text, line_of, text};

/// The kinds of declarations that hold methods.
const TYPES: &[&str] = &[
    "class_declaration",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
];

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    let mut cursor = root.walk();
    let mut types = root
        .children(&mut cursor)
        .filter(|node| TYPES.contains(&node.kind()));
    // The launcher starts the first class of the file.
    if let Some(first) = types.next() {
        declared_in(first, rope, ("", true), 0, &mut out);
    }
    for node in types {
        declared_in(node, rope, ("", false), 0, &mut out);
    }
    out
}

/// Adds the tests of the type `node`, and of the types inside it, and its
/// `main` method when `starts` says the program is the type's. A test is
/// named by the type that holds it, as the test tools name it: `outer` is
/// the name of the type around `node`, which a nested type is named after.
/// A type with tests of its own is a group too, which runs them all.
fn declared_in(
    node: ts::Node<'_>,
    rope: &Rope,
    (outer, starts): (&str, bool),
    depth: usize,
    out: &mut Vec<Runnable>,
) {
    let (Some(name), Some(body), Some(name_node)) = (
        field_text(rope, node, "name"),
        node.child_by_field_name("body"),
        node.child_by_field_name("name"),
    ) else {
        return;
    };
    let class = class_name(outer, &name);
    let legacy = extends_test_case(node, rope);
    // The group goes before what it holds, once it is known to hold tests.
    let first = out.len();
    let mut tests = 0;
    let mut cursor = body.walk();
    for member in body.children(&mut cursor) {
        if TYPES.contains(&member.kind()) {
            if depth < super::MAX_NESTING {
                declared_in(member, rope, (&class, false), depth + 1, out);
            }
            continue;
        }
        let Some(name) = member
            .child_by_field_name("name")
            .filter(|_| member.kind() == "method_declaration")
        else {
            continue;
        };
        // The button goes beside the name, not the annotations above it.
        let (kind, path) =
            if is_test(member, rope) || (legacy && is_legacy_test(member, name, rope)) {
                (RunnableKind::Test, vec![class.clone(), text(rope, name)])
            } else if starts && is_main(member, name, rope) {
                (RunnableKind::Main, vec!["main".to_owned()])
            } else {
                continue;
            };
        tests += usize::from(kind == RunnableKind::Test);
        out.push(Runnable {
            kind,
            line: line_of(name),
            path,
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

/// Whether the method `node`, named by `name`, starts a program: `main` taking
/// the arguments, or nothing, as the instance `main` of recent Java does.
fn is_main(node: ts::Node<'_>, name: ts::Node<'_>, rope: &Rope) -> bool {
    if text(rope, name) != "main" {
        return false;
    }
    let Some(parameters) = field_text(rope, node, "parameters") else {
        return false;
    };
    let compact: String = parameters
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let takes_arguments = compact
        .trim_start_matches("(final")
        .trim_start_matches('(')
        .starts_with("String[]")
        || compact.contains("String...");
    compact == "()" || takes_arguments
}

/// Whether the class `node` extends `TestCase`, whose public `test` methods
/// are the tests, with no annotation to say so.
fn extends_test_case(node: ts::Node<'_>, rope: &Rope) -> bool {
    node.child_by_field_name("superclass")
        .is_some_and(|superclass| text(rope, superclass).trim_end().ends_with("TestCase"))
}

/// Whether the method `node`, named by `name`, is a public method of a name
/// starting with `test` that takes nothing.
fn is_legacy_test(node: ts::Node<'_>, name: ts::Node<'_>, rope: &Rope) -> bool {
    let mut cursor = node.walk();
    let public = node
        .children(&mut cursor)
        .any(|child| child.kind() == "modifiers" && text(rope, child).contains("public"));
    public
        && text(rope, name).starts_with("test")
        && field_text(rope, node, "parameters")
            .is_some_and(|parameters| parameters.trim_matches(['(', ')', ' ']).is_empty())
}

/// Whether the method `node` carries a test annotation.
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
        matches!(modifier.kind(), "marker_annotation" | "annotation")
            && modifier
                .child_by_field_name("name")
                .is_some_and(|name| is_test_annotation(&text(rope, name)))
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::*;

    fn java(source: &str) -> Vec<(RunnableKind, usize, String)> {
        found("Java", source)
    }

    #[test]
    fn methods_after_a_test_annotation_are_tests() {
        let source = "\
package demo;

import org.junit.jupiter.api.Test;

class MathTest {
    @Test
    void adds() {}

    @Test void subtracts() {}

    @org.junit.Test(expected = Exception.class)
    public void fails() throws Exception {}

    @ParameterizedTest
    @ValueSource(ints = {1, 2})
    void positive(int n) {}

    void helper() {}

    @Deprecated
    void old() {}
}
";
        assert_eq!(
            java(source),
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
    fn a_nested_class_names_its_own_tests() {
        let source = "\
class OuterTest {
    @Test
    void first() {}

    @Nested
    class WhenEmpty {
        @Test
        void second() {}
    }

    @Test
    void third() {}
}
";
        assert_eq!(
            java(source),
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
    fn the_main_method_of_the_first_class_is_the_program() {
        let source = "public class App {
    public static void main(String[] args) {}
}

class Other {
    public static void main(String[] args) {}
}
";
        assert_eq!(java(source), [(RunnableKind::Main, 1, "main".to_owned())]);
        let source = "class App {
    static void main(String... args) {}
}
";
        assert_eq!(java(source), [(RunnableKind::Main, 1, "main".to_owned())]);
        let source = "class App {
    void main() {}
}
";
        assert_eq!(java(source), [(RunnableKind::Main, 1, "main".to_owned())]);
    }

    #[test]
    fn a_main_that_takes_something_else_is_not_the_program() {
        let source = "class App {
    static void main(int count) {}

    class Inner {
        void main() {}
    }
}
";
        assert_eq!(java(source), []);
    }

    #[test]
    fn the_public_test_methods_of_a_test_case_are_tests() {
        let source = "public class OldTest extends TestCase {
    public void testAdds() {}

    void testHidden() {}

    public void testWith(int n) {}

    public void helper() {}
}

class NotOne {
    public void testAdds() {}
}
";
        assert_eq!(
            java(source),
            [
                (RunnableKind::Group, 0, "OldTest".to_owned()),
                (RunnableKind::Test, 1, "OldTest/testAdds".to_owned()),
            ]
        );
    }

    #[test]
    fn what_looks_like_a_test_is_not() {
        let source = "\
class Helper {
    // @Test
    void commented() {}

    @TestHelper
    void marked() {}

    void body() {
        String text = \"@Test void inside() {}\";
    }
}

@interface Test {}
";
        assert_eq!(java(source), []);
    }
}
