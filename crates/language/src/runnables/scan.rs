//! Finding the tests a file declares in the languages that have no grammar
//! here.
//!
//! A grammar is a parser of several megabytes for each language, and what
//! the gutter needs of Java, C#, PHP, Ruby, Elixir, Dart and Swift is only
//! where their tests start. What a language calls a test is a convention, a
//! name or an attribute, so each language has a small rule over the lines
//! of the file, the way the rules of the languages that are parsed look at
//! the syntax tree. They give the same [`Runnable`]s: the names of the
//! groups around the test, and its own, and the line it starts on.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::{Runnable, RunnableKind};

/// The language the file `path` is written in, when it is one of those
/// whose tests are found by [`find`].
pub fn language_of(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "cs" => "C#",
        "php" => "PHP",
        "rb" => "Ruby",
        "ex" | "exs" => "Elixir",
        "dart" => "Dart",
        "swift" => "Swift",
        _ => return None,
    })
}

/// The tests of `text`, written in `language`, in the order of the file.
/// A language without a rule has none.
pub fn find(language: &str, text: &str) -> Vec<Runnable> {
    match language {
        "Java" => attributed(text, &JAVA),
        "Kotlin" => attributed(text, &KOTLIN),
        "C#" => attributed(text, &CSHARP),
        "PHP" => php(text),
        "Ruby" => ruby(text),
        "Elixir" => elixir(text),
        "Dart" => dart(text),
        "Swift" => attributed(text, &SWIFT),
        _ => Vec::new(),
    }
}

/// What the language's tests are marked with, and how its classes and
/// methods are written.
struct Rules {
    /// A line that marks the declaration after it as a test.
    mark: LazyLock<Regex>,
    /// A line that declares a class, a struct or a type that holds tests.
    class: LazyLock<Regex>,
    /// A line that declares a method, whose name is the first group.
    method: LazyLock<Regex>,
    /// Whether the mark and the method may be on one line.
    same_line: bool,
}

static JAVA: Rules = Rules {
    mark: LazyLock::new(|| {
        Regex::new(
            r"@(?:[\w.]+\.)?(?:Test|ParameterizedTest|RepeatedTest|TestFactory|TestTemplate)\b",
        )
        .expect("a valid pattern")
    }),
    class: LazyLock::new(|| {
        Regex::new(r"\b(?:class|interface|enum|record)\s+(\w+)").expect("a valid pattern")
    }),
    method: LazyLock::new(|| {
        Regex::new(r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|synchronized|abstract)\s+)*[\w<>\[\],.? ]+?\s+(\w+)\s*\(")
            .expect("a valid pattern")
    }),
    same_line: true,
};

static KOTLIN: Rules = Rules {
    mark: LazyLock::new(|| {
        Regex::new(r"@(?:[\w.]+\.)?(?:Test|ParameterizedTest|RepeatedTest|TestFactory)\b")
            .expect("a valid pattern")
    }),
    class: LazyLock::new(|| {
        Regex::new(r"\b(?:class|object|interface)\s+(\w+)").expect("a valid pattern")
    }),
    method: LazyLock::new(|| {
        Regex::new(r"\bfun\s+(?:`([^`]+)`|(\w+))\s*\(").expect("a valid pattern")
    }),
    same_line: true,
};

static CSHARP: Rules = Rules {
    mark: LazyLock::new(|| {
        Regex::new(r"^\s*\[(?:Fact|Theory|Test|TestCase|TestCaseSource|TestMethod|DataTestMethod|Property)\b")
            .expect("a valid pattern")
    }),
    class: LazyLock::new(|| {
        Regex::new(r"\b(?:class|record|struct)\s+(\w+)").expect("a valid pattern")
    }),
    method: LazyLock::new(|| {
        Regex::new(r"^\s*(?:(?:public|internal|protected|private|static|async|override|virtual|sealed|unsafe)\s+)*[\w<>\[\],.?]+\s+(\w+)\s*\(")
            .expect("a valid pattern")
    }),
    same_line: false,
};

static SWIFT: Rules = Rules {
    mark: LazyLock::new(|| Regex::new(r"^\s*@Test\b").expect("a valid pattern")),
    class: LazyLock::new(|| {
        Regex::new(r"\b(?:class|struct|actor)\s+(\w+)").expect("a valid pattern")
    }),
    method: LazyLock::new(|| Regex::new(r"\bfunc\s+(\w+)\s*\(").expect("a valid pattern")),
    same_line: true,
};

/// Test declarations that are an attribute or an annotation before a
/// method, as in Java, Kotlin, C# and Swift. Swift's XCTest methods are
/// found by their `test` prefix too.
fn attributed(text: &str, rules: &Rules) -> Vec<Runnable> {
    let mut out = Vec::new();
    let mut class: Option<String> = None;
    let mut pending = false;
    for (line_number, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }
        if let Some(found) = rules.class.captures(line) {
            class = Some(found[1].to_owned());
            pending = false;
        }
        let marked = rules.mark.is_match(line);
        let method = rules.method.captures(line).and_then(|found| {
            found
                .get(1)
                .or_else(|| found.get(2))
                .map(|name| name.as_str().to_owned())
        });
        let declared = match (marked || pending, method) {
            (true, Some(name)) if rules.same_line || !marked => Some(name),
            (_, Some(name)) if is_xctest(&name, line) => Some(name),
            _ => None,
        };
        if let (Some(name), Some(class)) = (declared, &class) {
            out.push(test(line_number, [class.clone(), name]));
            pending = false;
        } else if marked {
            pending = true;
        } else if pending && !trimmed.starts_with('@') && !trimmed.starts_with('[') {
            pending = !trimmed.is_empty() && rules.method.captures(line).is_none();
        }
    }
    out
}

/// Whether `name` on `line` is an XCTest method: `func testX()` in Swift.
fn is_xctest(name: &str, line: &str) -> bool {
    line.contains("func ")
        && name
            .strip_prefix("test")
            .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_uppercase() || ch == '_'))
}

fn test<const N: usize>(line: usize, path: [String; N]) -> Runnable {
    Runnable {
        kind: RunnableKind::Test,
        line,
        path: Vec::from(path),
    }
}

/// PHPUnit: `public function testX()`, or any method with `#[Test]` or
/// `@test` before it, in a class.
fn php(text: &str) -> Vec<Runnable> {
    static CLASS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bclass\s+(\w+)").expect("a valid pattern"));
    static METHOD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bfunction\s+(\w+)\s*\(").expect("a valid pattern"));
    let mut out = Vec::new();
    let mut class: Option<String> = None;
    let mut marked = false;
    for (line_number, line) in text.lines().enumerate() {
        if let Some(found) = CLASS.captures(line) {
            class = Some(found[1].to_owned());
        }
        if line.contains("#[Test") || line.contains("@test") {
            marked = true;
        }
        if let Some(found) = METHOD.captures(line) {
            let name = found[1].to_owned();
            if let Some(class) = &class
                && (marked || name.starts_with("test"))
                && !line.contains("private")
                && !line.contains("protected")
            {
                out.push(test(line_number, [class.clone(), name]));
            }
            marked = false;
        }
    }
    out
}

/// Minitest and `Test::Unit`: `def test_x` in a class, and the `test "x"`
/// blocks of Rails, whose name is made of the words. And RSpec: `it` and
/// `specify` blocks inside `describe` and `context` ones, which end with the
/// `end` that is indented as their opening.
fn ruby(text: &str) -> Vec<Runnable> {
    static CLASS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*class\s+([\w:]+)\s*<").expect("a valid pattern"));
    static DEF: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*def\s+(test_\w+)").expect("a valid pattern"));
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*test\s+["'](.+?)["']\s+do\b"#).expect("a valid pattern")
    });
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^(\s*)(?:RSpec\.)?(?:describe|context|feature)\s+(?:"([^"]*)"|'([^']*)'|([\w:]+))[^\n]*\s+do\b"#,
        )
        .expect("a valid pattern")
    });
    static EXAMPLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^\s*(?:it|specify|example|scenario)\s*\(?\s*(?:"([^"]*)"|'([^']*)')[^\n]*\s+do\b"#,
        )
        .expect("a valid pattern")
    });
    let mut out = Vec::new();
    let mut class: Option<String> = None;
    // The groups around the line being read, with the indent of each.
    let mut groups: Vec<(usize, String)> = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        if line.trim() == "end" {
            while groups.last().is_some_and(|(at, _)| *at >= indent) {
                groups.pop();
            }
        }
        if let Some(found) = GROUP.captures(line) {
            let title = (2..=4)
                .find_map(|at| found.get(at))
                .map_or_else(String::new, |title| title.as_str().to_owned());
            groups.push((found[1].len(), title));
        } else if let Some(found) = EXAMPLE.captures(line) {
            let title = found
                .get(1)
                .or_else(|| found.get(2))
                .map_or_else(String::new, |title| title.as_str().to_owned());
            let mut path: Vec<String> = groups.iter().map(|(_, name)| name.clone()).collect();
            path.push(title);
            out.push(Runnable {
                kind: RunnableKind::Test,
                line: line_number,
                path,
            });
            continue;
        }
        if let Some(found) = CLASS.captures(line) {
            class = Some(found[1].to_owned());
        }
        let name = DEF
            .captures(line)
            .map(|found| found[1].to_owned())
            .or_else(|| {
                BLOCK.captures(line).map(|found| {
                    let words: String = found[1]
                        .chars()
                        .map(|ch| if ch.is_alphanumeric() { ch } else { '_' })
                        .collect();
                    format!("test_{words}")
                })
            });
        if let (Some(name), Some(class)) = (name, &class) {
            out.push(test(line_number, [class.clone(), name]));
        }
    }
    out
}

/// `ExUnit`: `test "name" do`, inside a `describe "group" do` when there is
/// one. The block ends with the `end` that is indented as its opening.
fn elixir(text: &str) -> Vec<Runnable> {
    static DESCRIBE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(\s*)describe\s+"(.+?)"\s+do\b"#).expect("a valid pattern")
    });
    static TEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*test\s+"(.+?)"(?:\s*,.*)?\s+do\b"#).expect("a valid pattern")
    });
    let mut out = Vec::new();
    let mut describe: Option<(usize, String)> = None;
    for (line_number, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        if let Some((at, _)) = &describe
            && line.trim() == "end"
            && indent == *at
        {
            describe = None;
        }
        if let Some(found) = DESCRIBE.captures(line) {
            describe = Some((found[1].len(), found[2].to_owned()));
        } else if let Some(found) = TEST.captures(line) {
            let mut path: Vec<String> = describe.iter().map(|(_, name)| name.clone()).collect();
            path.push(found[1].to_owned());
            out.push(Runnable {
                kind: RunnableKind::Test,
                line: line_number,
                path,
            });
        }
    }
    out
}

/// `package:test`: `test('name', ...)` and `testWidgets('name', ...)`
/// inside `group('name', ...)` calls, which end where the closing line is
/// indented as the call.
fn dart(text: &str) -> Vec<Runnable> {
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(\s*)(group|test|testWidgets)\(\s*(?:'([^']*)'|"([^"]*)")"#)
            .expect("a valid pattern")
    });
    let mut out = Vec::new();
    // The groups around the line being read, with the indent of each.
    let mut groups: Vec<(usize, String)> = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        if !line.trim().is_empty() && !line.trim_start().starts_with("//") {
            let closes = line.trim_start().starts_with('}');
            while groups.last().is_some_and(|(at, _)| {
                indent < *at || (closes && indent == *at) || (!closes && indent <= *at)
            }) {
                groups.pop();
            }
        }
        let Some(found) = CALL.captures(line) else {
            continue;
        };
        let title = found
            .get(3)
            .or_else(|| found.get(4))
            .map_or_else(String::new, |title| title.as_str().to_owned());
        if &found[2] == "group" {
            groups.push((found[1].len(), title));
        } else if !title.contains('$') {
            let mut path: Vec<String> = groups.iter().map(|(_, name)| name.clone()).collect();
            path.push(title);
            out.push(Runnable {
                kind: RunnableKind::Test,
                line: line_number,
                path,
            });
        }
    }
    out
}

/// The package a Java or Kotlin file declares, which qualifies its classes.
pub fn package_of(text: &str) -> Option<String> {
    static PACKAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*package\s+([\w.]+)").expect("a valid pattern"));
    PACKAGE.captures(text).map(|found| found[1].to_owned())
}

/// The namespace a C# file declares, in either of the two ways to write it.
pub fn namespace_of(text: &str) -> Option<String> {
    static NAMESPACE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*namespace\s+([\w.]+)").expect("a valid pattern"));
    NAMESPACE.captures(text).map(|found| found[1].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(language: &str, text: &str) -> Vec<(usize, String)> {
        find(language, text)
            .into_iter()
            .map(|item| (item.line, item.path.join("/")))
            .collect()
    }

    #[test]
    fn java_methods_after_an_annotation_are_tests() {
        let source = "package demo;\n\nimport org.junit.jupiter.api.Test;\n\nclass MathTest {\n    @Test\n    void adds() {}\n\n    @Test void subtracts() {}\n\n    @org.junit.Test(expected = Exception.class)\n    public void fails() throws Exception {}\n\n    @ParameterizedTest\n    @ValueSource(ints = {1, 2})\n    void positive(int n) {}\n\n    void helper() {}\n}\n";

        assert_eq!(
            found("Java", source),
            [
                (6, "MathTest/adds".to_owned()),
                (8, "MathTest/subtracts".to_owned()),
                (11, "MathTest/fails".to_owned()),
                (15, "MathTest/positive".to_owned()),
            ]
        );
        assert_eq!(package_of(source).as_deref(), Some("demo"));
    }

    #[test]
    fn kotlin_functions_after_an_annotation_are_tests() {
        let source = "class MathTest {\n    @Test\n    fun adds() {}\n\n    @Test\n    fun `subtracts two`() {}\n\n    fun helper() {}\n}\n";

        assert_eq!(
            found("Kotlin", source),
            [
                (2, "MathTest/adds".to_owned()),
                (5, "MathTest/subtracts two".to_owned()),
            ]
        );
    }

    #[test]
    fn csharp_methods_after_an_attribute_are_tests() {
        let source = "namespace Demo;\n\npublic class MathTests\n{\n    [Fact]\n    public void Adds()\n    {\n    }\n\n    [Theory]\n    [InlineData(1)]\n    [InlineData(2)]\n    public async Task Positive(int n) {}\n\n    [Test]\n    public void NUnit() {}\n\n    public void Helper() {}\n}\n";

        assert_eq!(
            found("C#", source),
            [
                (5, "MathTests/Adds".to_owned()),
                (12, "MathTests/Positive".to_owned()),
                (15, "MathTests/NUnit".to_owned()),
            ]
        );
        assert_eq!(namespace_of(source).as_deref(), Some("Demo"));
    }

    #[test]
    fn swift_has_xctest_methods_and_marked_functions() {
        let source = "final class MathTests: XCTestCase {\n    func testAdds() {}\n    func helper() {}\n}\n\n@Test func subtracts() {}\n";

        let tests = found("Swift", source);

        assert_eq!(tests[0], (1, "MathTests/testAdds".to_owned()));
        assert_eq!(tests.len(), 2);
    }

    #[test]
    fn php_test_methods_are_prefixed_or_marked() {
        let source = "<?php\nclass MathTest extends TestCase\n{\n    public function testAdds(): void {}\n\n    #[Test]\n    public function subtracts(): void {}\n\n    private function testHelper() {}\n\n    public function helper() {}\n}\n";

        assert_eq!(
            found("PHP", source),
            [
                (3, "MathTest/testAdds".to_owned()),
                (6, "MathTest/subtracts".to_owned()),
            ]
        );
    }

    #[test]
    fn ruby_minitest_has_methods_and_rails_blocks() {
        let source = "class MathTest < Minitest::Test\n  def test_adds\n  end\n\n  test \"it subtracts\" do\n  end\n\n  def helper\n  end\nend\n";

        assert_eq!(
            found("Ruby", source),
            [
                (1, "MathTest/test_adds".to_owned()),
                (4, "MathTest/test_it_subtracts".to_owned()),
            ]
        );
    }

    #[test]
    fn rspec_examples_are_nested_in_their_groups() {
        let source = "RSpec.describe Calculator do\n  it 'adds' do\n  end\n\n  context \"with zero\" do\n    specify \"it is identity\" do\n    end\n  end\n\n  it \"after\", :slow do\n  end\nend\n\nit 'outside' do\nend\n";

        assert_eq!(
            found("Ruby", source),
            [
                (1, "Calculator/adds".to_owned()),
                (5, "Calculator/with zero/it is identity".to_owned()),
                (9, "Calculator/after".to_owned()),
                (13, "outside".to_owned()),
            ]
        );
    }

    #[test]
    fn files_are_told_by_their_extension() {
        let language = |name: &str| language_of(Path::new(name));

        assert_eq!(language("src/test/MathTest.java"), Some("Java"));
        assert_eq!(language("Tests/MathTests.CS"), Some("C#"));
        assert_eq!(language("spec/calc_spec.rb"), Some("Ruby"));
        assert_eq!(language("test/math_test.exs"), Some("Elixir"));
        assert_eq!(language("test/math_test.dart"), Some("Dart"));
        assert_eq!(language("Tests/MathTests.swift"), Some("Swift"));
        assert_eq!(language("tests/MathTest.php"), Some("PHP"));
        assert_eq!(language("src/lib.rs"), None);
        assert_eq!(language("Makefile"), None);
    }

    #[test]
    fn elixir_tests_are_nested_in_their_describe() {
        let source = "defmodule MathTest do\n  use ExUnit.Case\n\n  test \"top\" do\n  end\n\n  describe \"adding\" do\n    test \"adds\", %{a: a} do\n    end\n  end\n\n  test \"after\" do\n  end\nend\n";

        assert_eq!(
            found("Elixir", source),
            [
                (3, "top".to_owned()),
                (7, "adding/adds".to_owned()),
                (11, "after".to_owned()),
            ]
        );
    }

    #[test]
    fn dart_tests_are_nested_in_their_groups() {
        let source = "void main() {\n  test('top', () {});\n\n  group('math', () {\n    test('adds', () {\n    });\n    testWidgets(\"widget\", (tester) async {});\n  });\n\n  test('after', () {});\n}\n";

        assert_eq!(
            found("Dart", source),
            [
                (1, "top".to_owned()),
                (4, "math/adds".to_owned()),
                (6, "math/widget".to_owned()),
                (9, "after".to_owned()),
            ]
        );
    }

    #[test]
    fn languages_without_a_rule_have_no_tests() {
        assert_eq!(found("Lua", "function test() end"), []);
    }
}
