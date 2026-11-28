//! PHPUnit against a project written for the purpose. PHPUnit is the phar
//! next to the `php` program, which the project's `vendor/bin` reaches
//! through a script, as the one Composer writes does.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const PHPUNIT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<phpunit bootstrap="vendor/autoload.php" colors="false">
  <testsuites>
    <testsuite name="all">
      <directory>tests</directory>
    </testsuite>
  </testsuites>
</phpunit>
"#;

const AUTOLOAD: &str = r"<?php
spl_autoload_register(function ($class) {
    $file = __DIR__ . '/../src/' . $class . '.php';
    if (is_file($file)) {
        require $file;
    }
});
";

const MATH: &str = r"<?php
class Math
{
    public static function add(int $a, int $b): int
    {
        return $a + $b;
    }
}
";

const TESTS: &str = r#"<?php
use PHPUnit\Framework\TestCase;

final class MathTest extends TestCase
{
    public function testAdds(): void
    {
        $this->assertSame(4, Math::add(2, 2));
    }

    public function testAddsWrongly(): void
    {
        $this->assertSame(5, Math::add(2, 2), 'two and two are four');
    }

    public function testSkipped(): void
    {
        $this->markTestSkipped('not on this machine');
    }

    public function testPrints(): void
    {
        echo "hello from a passing test\n";
        $this->assertTrue(true);
    }

    /** @dataProvider table */
    public function testTable(int $a, int $b, int $want): void
    {
        $this->assertSame($want, Math::add($a, $b));
    }

    public static function table(): array
    {
        return [
            'one' => [1, 1, 2],
            'two words' => [3, 3, 7],
        ];
    }

    public function testSlow(): void
    {
        usleep(400000);
        $this->assertTrue(true);
    }

    public function testThrows(): void
    {
        throw new RuntimeException('boom');
    }
}

"#;

const MORE: &str = r"<?php
use PHPUnit\Framework\TestCase;

final class MoreTest extends TestCase
{
    public function testInAnotherClass(): void
    {
        $this->assertTrue(true);
    }
}
";

pub(super) fn project() -> Option<Project> {
    let phar = which::which("php").ok()?.parent()?.join("phpunit.phar");
    if !phar.is_file() {
        eprintln!("skipped: no phpunit.phar next to php");
        return None;
    }
    let project = Project::new("php");
    project
        .write(
            "composer.json",
            r#"{"require-dev":{"phpunit/phpunit":"*"}}"#,
        )
        .write("phpunit.xml", PHPUNIT_XML)
        .write("vendor/autoload.php", AUTOLOAD)
        .write(
            "vendor/bin/phpunit.bat",
            &format!("@php \"{}\" %*\r\n", phar.display()),
        )
        .write("src/Math.php", MATH)
        .write("tests/MathTest.php", TESTS)
        .write("tests/MoreTest.php", MORE);
    Some(project)
}

#[test]
#[ignore = "runs PHPUnit, which may not be installed"]
fn a_php_project_is_listed_run_and_read() {
    if !available(&["php"]) {
        return;
    }
    let Some(project) = project() else {
        return;
    };
    let mut explorer = Explorer::list(project.path(), "phpunit");
    assert_eq!(explorer.tree().len(), 8, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_ne!(ran[0].code, Some(0), "{}", ran[0].said());
    let status = |name: &str| explorer.status(name);
    assert_eq!(
        status("MathTest::testAdds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("MathTest::testAddsWrongly"), Status::Failed);
    assert_eq!(status("MathTest::testSkipped"), Status::Skipped);
    assert_eq!(status("MathTest::testPrints"), Status::Passed);
    assert_eq!(status("MathTest::testTable"), Status::Failed);
    assert_eq!(status("MathTest::testThrows"), Status::Failed);
    assert_eq!(status("MoreTest::testInAnotherClass"), Status::Passed);
    let failure = explorer
        .outcome("MathTest::testAddsWrongly")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.starts_with("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("MathTest.php"), "{place:?}");
    assert!(place.path.contains("php project"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "two and two are four"));
    let thrown = explorer
        .outcome("MathTest::testThrows")
        .failure
        .clone()
        .expect("a failure");
    assert!(thrown.message.contains("boom"), "{thrown:?}");
    assert_eq!(
        thrown.place.map(|place| place.line),
        Some(line_of(TESTS, "throw new RuntimeException"))
    );
    assert!(
        explorer
            .outcome("MathTest::testSlow")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs PHPUnit, which may not be installed"]
fn some_php_tests_are_run_alone() {
    if !available(&["php"]) {
        return;
    }
    let Some(project) = project() else {
        return;
    };
    let mut explorer = Explorer::list(project.path(), "phpunit");

    let ran = explorer.run_filters(&["MathTest::testAdds", "MoreTest::testInAnotherClass"]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(explorer.status("MathTest::testAdds"), Status::Passed);
    assert_eq!(
        explorer.status("MoreTest::testInAnotherClass"),
        Status::Passed
    );
    assert_eq!(explorer.status("MathTest::testAddsWrongly"), Status::NotRun);
}
