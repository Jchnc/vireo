//! .NET (xUnit) against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const PROJECT: &str = r#"<Project Sdk="Microsoft.NET.Sdk">

  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <ImplicitUsings>enable</ImplicitUsings>
    <Nullable>enable</Nullable>
    <IsPackable>false</IsPackable>
  </PropertyGroup>

  <ItemGroup>
    <PackageReference Include="Microsoft.NET.Test.Sdk" Version="17.14.1" />
    <PackageReference Include="xunit" Version="2.9.3" />
    <PackageReference Include="xunit.runner.visualstudio" Version="3.1.4" />
  </ItemGroup>

  <ItemGroup>
    <Using Include="Xunit" />
  </ItemGroup>

</Project>
"#;

const TESTS: &str = r#"namespace Sample;

public class MathTests
{
    private readonly Xunit.Abstractions.ITestOutputHelper output;

    public MathTests(Xunit.Abstractions.ITestOutputHelper output)
    {
        this.output = output;
    }

    static int Add(int a, int b) => a + b;

    [Fact]
    public void Adds()
    {
        Assert.Equal(4, Add(2, 2));
    }

    [Fact]
    public void AddsWrongly()
    {
        Assert.Equal(5, Add(2, 2));
    }

    [Fact(Skip = "not on this machine")]
    public void Skipped()
    {
    }

    [Fact]
    public void Prints()
    {
        output.WriteLine("hello from a passing test");
        Console.WriteLine("hello from the console");
    }

    [Theory]
    [InlineData(1, 1, 2)]
    [InlineData(3, 3, 7)]
    public void Table(int a, int b, int want)
    {
        Assert.Equal(want, Add(a, b));
    }

    [Fact]
    public async Task Slow()
    {
        await Task.Delay(400);
    }

    [Fact]
    public void Throws()
    {
        throw new InvalidOperationException("boom");
    }
}

public class MoreTests
{
    [Fact]
    public void InAnotherClass()
    {
    }
}
"#;

pub(super) fn project() -> Project {
    let project = Project::new("dotnet");
    project
        .write("Sample.csproj", PROJECT)
        .write("MathTests.cs", TESTS);
    project
}

#[test]
#[ignore = "runs .NET, which may not be installed, and restores packages"]
fn a_dotnet_project_is_listed_run_and_read() {
    if !available(&["dotnet"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "dotnet");
    assert_eq!(explorer.tree().len(), 9, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("Sample.{name}"));
    assert_eq!(
        status("MathTests.Adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("MathTests.AddsWrongly"), Status::Failed);
    assert_eq!(status("MathTests.Skipped"), Status::Skipped);
    assert_eq!(status("MathTests.Prints"), Status::Passed);
    assert_eq!(
        status("MathTests.Table(a: 1, b: 1, want: 2)"),
        Status::Passed
    );
    assert_eq!(
        status("MathTests.Table(a: 3, b: 3, want: 7)"),
        Status::Failed
    );
    assert_eq!(status("MathTests.Throws"), Status::Failed);
    assert_eq!(status("MoreTests.InAnotherClass"), Status::Passed);
    let failure = explorer
        .outcome("Sample.MathTests.AddsWrongly")
        .failure
        .clone()
        .expect("a failure");
    assert!(failure.message.contains("Expected: 5"), "{failure:?}");
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("MathTests.cs"), "{place:?}");
    assert!(place.path.contains("dotnet project"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "Assert.Equal(5, Add(2, 2))"));
    let thrown = explorer
        .outcome("Sample.MathTests.Throws")
        .failure
        .clone()
        .expect("a failure");
    assert!(thrown.message.contains("boom"), "{thrown:?}");
    assert_eq!(
        thrown.place.map(|place| place.line),
        Some(line_of(TESTS, "throw new InvalidOperationException"))
    );
    assert!(
        explorer
            .outcome("Sample.MathTests.Slow")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs .NET, which may not be installed, and restores packages"]
fn some_dotnet_tests_are_run_alone() {
    if !available(&["dotnet"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "dotnet");

    let ran = explorer.run_filters(&[
        "Sample.MathTests.Adds",
        "Sample.MathTests.Table(a: 1, b: 1, want: 2)",
    ]);

    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    assert_eq!(explorer.status("Sample.MathTests.Adds"), Status::Passed);
    // The other case of a theory runs with the one asked for, as the tool
    // runs a method, but a method named alike is not run.
    assert_eq!(
        explorer.status("Sample.MathTests.Table(a: 3, b: 3, want: 7)"),
        Status::Failed
    );
    assert_eq!(
        explorer.status("Sample.MathTests.AddsWrongly"),
        Status::NotRun,
        "{}",
        ran[0].said()
    );
}
