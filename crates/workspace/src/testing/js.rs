//! What the JavaScript and TypeScript test tools share: the project's
//! `package.json`, the package manager, the tool's own program in
//! `node_modules`, the tests written in the files, and the report the tools
//! that follow Jest's format write.
//!
//! Every test of these tools is named by the file it is in and the titles
//! of the blocks around it and its own, joined with ` > `, as Vitest prints
//! them: `src/math.test.ts > math > adds`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;

use super::exec::{Options, capture_with};
use super::junit;
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Location, Status, TestCase};
use super::place;
use super::runner::{Error, Selection};
use super::walk;
use crate::tasks::ansi;

/// The package managers of a JavaScript project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Manager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

impl Manager {
    /// The manager of the project in `dir`: the one `packageManager` names,
    /// else the one whose lock file is there, else npm.
    fn of(dir: &Path, package_json: &serde_json::Value) -> Self {
        let named = package_json
            .get("packageManager")
            .and_then(serde_json::Value::as_str)
            .and_then(|name| name.split('@').next());
        match named {
            Some("pnpm") => return Self::Pnpm,
            Some("yarn") => return Self::Yarn,
            Some("bun") => return Self::Bun,
            Some("npm") => return Self::Npm,
            _ => {}
        }
        // The lock file of the project, or of the workspace around it.
        dir.ancestors()
            .take(4)
            .find_map(|folder| {
                [
                    ("pnpm-lock.yaml", Self::Pnpm),
                    ("yarn.lock", Self::Yarn),
                    ("bun.lockb", Self::Bun),
                    ("bun.lock", Self::Bun),
                    ("package-lock.json", Self::Npm),
                ]
                .into_iter()
                .find(|(file, _)| folder.join(file).is_file())
                .map(|(_, manager)| manager)
            })
            .unwrap_or(Self::Npm)
    }

    /// The command that adds a development dependency.
    fn add_dev(self, package: &str) -> String {
        match self {
            Self::Npm => format!("npm install --save-dev {package}"),
            Self::Pnpm => format!("pnpm add --save-dev {package}"),
            Self::Yarn => format!("yarn add --dev {package}"),
            Self::Bun => format!("bun add --dev {package}"),
        }
    }
}

/// What a `package.json` says about a project.
pub(crate) struct Package {
    /// The name the package gives itself, or its folder's.
    pub name: String,
    pub manager: Manager,
    dependencies: HashSet<String>,
    scripts: Vec<String>,
}

impl Package {
    /// The `package.json` of `dir`, when it has one that can be read.
    pub fn read(dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(dir.join("package.json")).ok()?;
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        let keys = |section: &str| -> Vec<String> {
            json.get(section)
                .and_then(serde_json::Value::as_object)
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default()
        };
        let dependencies = ["dependencies", "devDependencies"]
            .into_iter()
            .flat_map(keys)
            .collect();
        let scripts = json
            .get("scripts")
            .and_then(serde_json::Value::as_object)
            .map(|map| {
                map.values()
                    .filter_map(|script| script.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let name = json
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.is_empty())
            .map_or_else(|| folder_name(dir), str::to_owned);
        Some(Self {
            name,
            manager: Manager::of(dir, &json),
            dependencies,
            scripts,
        })
    }

    /// Whether the package depends on `name`.
    pub fn has(&self, name: &str) -> bool {
        self.dependencies.contains(name)
    }

    /// Whether any of its scripts contains `text`.
    pub fn runs(&self, text: &str) -> bool {
        self.scripts.iter().any(|script| script.contains(text))
    }
}

/// The name of the folder `dir`.
pub(crate) fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(
        || "project".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Whether `dir` has a configuration file called `stem` with one of the
/// extensions JavaScript tools read their configuration from.
pub(crate) fn has_config(dir: &Path, stem: &str) -> bool {
    ["js", "mjs", "cjs", "ts", "mts", "cts", "json"]
        .iter()
        .any(|ext| dir.join(format!("{stem}.{ext}")).is_file())
}

/// How far up from a package to look for the `node_modules` of its project.
const MAX_LEVELS: usize = 24;

/// The folders whose `node_modules` may serve the project in `dir`: the folder itself and, when
/// it is inside a git repository, those up to the repository's root, where the packages of a
/// workspace share the one at the top. Never above that: a folder higher up, such as the root of
/// a drive, is not the project's, and a program another user of the machine put in it would run
/// for every project.
fn project_folders(dir: &Path) -> Vec<&Path> {
    let up: Vec<&Path> = dir.ancestors().take(MAX_LEVELS).collect();
    match up.iter().position(|folder| folder.join(".git").exists()) {
        Some(root) => up[..=root].to_vec(),
        None => vec![dir],
    }
}

/// The program of the tool `name` that the project installed: in the
/// `node_modules/.bin` of the folder or of those around it, up to its
/// repository.
pub(crate) fn bin(dir: &Path, name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    };
    project_folders(dir)
        .into_iter()
        .map(|folder| folder.join("node_modules").join(".bin").join(&file))
        .find(|path| path.is_file())
}

/// The program of the tool `name` for the project in `dir`, as the text of
/// a command, or the error that says how to install it.
pub(crate) fn tool(dir: &Path, name: &str, package: &str) -> Result<String, Error> {
    bin(dir, name)
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| missing(dir, package))
}

/// The program of the tool `name` for a command, which is its bare name
/// when the project has not installed it: the command then fails where the
/// listing already said why.
pub(crate) fn program(dir: &Path, name: &str) -> String {
    bin(dir, name).map_or_else(
        || name.to_owned(),
        |path| path.to_string_lossy().into_owned(),
    )
}

/// The script of the program `bin` of the package `package` that the project installed: the file
/// its `package.json` names, which Node runs, and which a debugger can be given where the
/// `.bin` launcher of a shell cannot be.
pub(crate) fn package_script(dir: &Path, package: &str, bin: &str) -> Result<PathBuf, Error> {
    let found = project_folders(dir).into_iter().find_map(|folder| {
        let home = folder.join("node_modules").join(package);
        let text = std::fs::read_to_string(home.join("package.json")).ok()?;
        Some((home, serde_json::from_str::<serde_json::Value>(&text).ok()?))
    });
    let (home, json) = found.ok_or_else(|| missing(dir, package))?;
    let script = match json.get("bin") {
        Some(serde_json::Value::String(only)) => Some(only.as_str()),
        Some(serde_json::Value::Object(named)) => named
            .get(bin)
            .or_else(|| named.values().next())
            .and_then(serde_json::Value::as_str),
        _ => None,
    };
    script
        .map(|script| home.join(script.trim_start_matches("./")))
        .filter(|path| path.is_file())
        .ok_or_else(|| Error::Failed(format!("{package} has no program called {bin}.")))
}

/// The error for a tool that the project has not installed.
pub(crate) fn missing(dir: &Path, package: &str) -> Error {
    let manager = Package::read(dir).map_or(Manager::Npm, |package| package.manager);
    Error::Missing(format!(
        "{package} is not installed in this project.\nInstall it with `{}`.",
        manager.add_dev(package)
    ))
}

/// The language of a file of the JavaScript family, by its extension.
pub(crate) fn language_of(file: &Path) -> Option<&'static str> {
    match walk::extension(file).as_str() {
        "js" | "jsx" | "mjs" | "cjs" => Some("JavaScript"),
        "ts" | "mts" | "cts" => Some("TypeScript"),
        "tsx" => Some("TSX"),
        _ => None,
    }
}

/// The name of a test: the file it is in and its titles, `file > a > b`.
pub(crate) fn name_of(file: &str, titles: &[String]) -> String {
    std::iter::once(file)
        .chain(titles.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" > ")
}

/// The test of `file`, relative to `dir`, with `titles` and a place.
pub(crate) fn case(
    runner: &'static str,
    label: &str,
    file: &str,
    titles: &[String],
    location: Option<Location>,
) -> TestCase {
    let mut groups = vec![
        Group::new(GroupKind::Package, label),
        Group::new(GroupKind::File, file),
    ];
    let (leaf, blocks) = titles
        .split_last()
        .map_or(("", &[][..]), |(l, b)| (l.as_str(), b));
    groups.extend(
        blocks
            .iter()
            .map(|title| Group::new(GroupKind::Module, title)),
    );
    TestCase {
        runner,
        groups,
        name: leaf.to_owned(),
        project: String::new(),
        unit: file.to_owned(),
        scope: None,
        filter: name_of(file, titles),
        location,
    }
}

/// The tests the files `files` of the project in `dir` declare, found in
/// their source: the way to list the tests of a tool that cannot list them.
pub(crate) fn declared_cases(
    runner: &'static str,
    label: &str,
    dir: &Path,
    files: &[PathBuf],
) -> Vec<TestCase> {
    let mut finder = Finder::new();
    let mut cases = Vec::new();
    for file in files {
        let Some(language) = language_of(file) else {
            continue;
        };
        let relative = walk::relative(dir, file);
        for (titles, place) in finder.declared(language, file) {
            cases.push(case(runner, label, &relative, &titles, Some(place)));
        }
    }
    cases
}

/// The titles of the blocks around `case` and its own, which follow the
/// file in its name.
pub(crate) fn titles_of(case: &TestCase) -> Vec<&str> {
    case.filter
        .strip_prefix(case.unit.as_str())
        .and_then(|rest| rest.strip_prefix(" > "))
        .unwrap_or(&case.filter)
        .split(" > ")
        .collect()
}

/// A command's arguments that pick tests: the files of the selection and,
/// when only some of their tests are meant, a pattern of their names.
pub(crate) struct Picked {
    pub files: Vec<String>,
    /// A regular expression that matches the full names of the tests, or
    /// `None` when whole files are run.
    pub pattern: Option<String>,
}

/// The longest the names of a command may be together.
const NAMES_BUDGET: usize = 16_000;

/// What `selection` picks. A selection of everything picks nothing, so that
/// the tool runs what its own configuration says.
pub(crate) fn pick(selection: &Selection<'_>) -> Picked {
    pick_joined(selection, " ")
}

/// What `selection` picks, with a pattern that expects the titles of a test
/// to be joined by `join`, which is a regular expression: Vitest 5 joins
/// them with ` > `, the versions before it with a space, and Jest and the
/// others with a space.
pub(crate) fn pick_joined(selection: &Selection<'_>, join: &str) -> Picked {
    if selection.everything {
        return Picked {
            files: Vec::new(),
            pattern: None,
        };
    }
    let mut files: Vec<String> = selection
        .cases
        .iter()
        .map(|case| case.unit.clone())
        .collect();
    files.sort_unstable();
    files.dedup();
    let mut names: Vec<String> = selection
        .cases
        .iter()
        .map(|case| {
            titles_of(case)
                .into_iter()
                .map(place::escape_js)
                .collect::<Vec<_>>()
                .join(join)
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    let pattern = (!selection.whole
        && names.iter().map(|name| name.len() + 1).sum::<usize>() <= NAMES_BUDGET)
        .then(|| format!("^(?:{})$", names.join("|")));
    Picked { files, pattern }
}

/// The report Jest writes with `--json`, which Vitest's JSON reporter
/// follows.
#[derive(Deserialize)]
struct Report {
    #[serde(rename = "testResults", default)]
    files: Vec<FileReport>,
}

#[derive(Deserialize)]
struct FileReport {
    #[serde(default)]
    name: String,
    #[serde(rename = "assertionResults", default)]
    tests: Vec<TestReport>,
}

#[derive(Deserialize)]
struct TestReport {
    #[serde(rename = "ancestorTitles", default)]
    ancestors: Vec<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(rename = "failureMessages", default)]
    failures: Vec<String>,
}

/// What the report `json` of a Jest-style tool says about each test of the
/// project in `dir`, which `runner` runs, with the tests it names declared.
/// The tools cannot list the tests that a loop or `test.each` makes, so the
/// report of a run is where the Test Explorer learns of them.
pub(crate) fn report_events(runner: &'static str, json: &str, dir: &Path) -> Vec<Event> {
    let Ok(report) = serde_json::from_str::<Report>(json) else {
        return Vec::new();
    };
    let label = Package::read(dir).map_or_else(|| folder_name(dir), |package| package.name);
    let mut events = Vec::new();
    for file in report.files {
        let relative = walk::relative(dir, Path::new(&file.name));
        for test in file.tests {
            let status = match test.status.as_str() {
                "passed" => Status::Passed,
                "failed" => Status::Failed,
                _ => Status::Skipped,
            };
            let mut titles = test.ancestors;
            titles.push(test.title);
            events.push(Event::declared(made_case(
                runner, &label, dir, &relative, &titles,
            )));
            let took = test
                .duration
                .filter(|ms| ms.is_finite() && *ms >= 0.0)
                .map(|ms| Duration::from_secs_f64(ms / 1000.0));
            let failure = (status == Status::Failed).then(|| {
                let joined = test.failures.join("\n");
                let text = ansi::strip(&joined);
                Failure {
                    message: summary_or(&text),
                    place: place::find(&text).map(|found| place::within(found, dir)),
                }
            });
            events.extend(Event::ended(
                name_of(&relative, &titles),
                status,
                took,
                failure,
            ));
        }
    }
    events
}

/// The test of `file`, relative to `dir`, that a loop or a table of cases
/// made, which the file's source does not show. It is placed at the top of
/// the file.
fn made_case(
    runner: &'static str,
    label: &str,
    dir: &Path,
    file: &str,
    titles: &[String],
) -> TestCase {
    let place = Location {
        file: dir.join(file),
        line: 0,
        key: None,
    };
    case(runner, label, file, titles, Some(place))
}

/// The tests the report `json` names, as cases of `runner`, made by a loop
/// or a table of cases or not: a run that matches no test name reports each
/// test as skipped, which lists them without running them.
pub(crate) fn report_cases(runner: &'static str, json: &str, dir: &Path) -> Vec<TestCase> {
    let Ok(report) = serde_json::from_str::<Report>(json) else {
        return Vec::new();
    };
    let label = Package::read(dir).map_or_else(|| folder_name(dir), |package| package.name);
    let mut cases = Vec::new();
    for file in &report.files {
        let relative = walk::relative(dir, Path::new(&file.name));
        for test in &file.tests {
            let mut titles = test.ancestors.clone();
            titles.push(test.title.clone());
            cases.push(made_case(runner, &label, dir, &relative, &titles));
        }
    }
    cases
}

/// A name no test has: a tool told to run the tests of that name runs none,
/// and reports each test it collected as skipped, which lists them without
/// running them.
pub(crate) const NO_TEST: &str = "vireo-lists-without-running";

/// The tests of `files` by loading them and running none: runs `program`
/// with `args`, which make it write a Jest-style report to `report` of a run
/// of the tests named [`NO_TEST`]. A tool that fails leaves the tests the
/// source shows; being stopped is an error.
pub(crate) fn collected(
    runner: &'static str,
    program: &str,
    dir: &Path,
    args: &[String],
    report: &Path,
    stop: &AtomicBool,
) -> Result<Vec<TestCase>, Error> {
    match capture_with(program, args, dir, &Options::listing(), stop) {
        Err(error) if stop.load(Ordering::Relaxed) => Err(error),
        Err(_) => Ok(Vec::new()),
        Ok(_) => Ok(super::report::read(report)
            .map(|json| report_cases(runner, &json, dir))
            .unwrap_or_default()),
    }
}

/// The files of `cases` that declare tests the editor's reading of them
/// cannot list.
pub(crate) fn dynamic_files(cases: &[TestCase]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = cases
        .iter()
        .filter_map(|case| case.location.as_ref().map(|at| at.file.clone()))
        .filter(|file| declares_dynamically(file))
        .collect();
    files.sort_unstable();
    files.dedup();
    files
}

/// `listed`, where the tests of the `dynamic` files are those `found`
/// names, which a run collected: the placeholders a table of cases or a
/// loop leaves in a list (`adds %i`, `loops ${word}`) are replaced by the
/// tests they make. A file `found` says nothing of keeps what was listed.
pub(crate) fn with_collected(
    listed: Vec<TestCase>,
    found: Vec<TestCase>,
    dynamic: &[PathBuf],
) -> Vec<TestCase> {
    let known: HashSet<&str> = found.iter().map(|case| case.unit.as_str()).collect();
    let of_dynamic = |case: &TestCase| {
        case.location
            .as_ref()
            .is_some_and(|at| dynamic.contains(&at.file))
    };
    let names: HashSet<String> = found.iter().map(|case| case.filter.clone()).collect();
    let mut cases: Vec<TestCase> = listed
        .into_iter()
        .filter(|case| {
            !of_dynamic(case) || !known.contains(case.unit.as_str()) || names.contains(&case.filter)
        })
        .collect();
    let kept: HashSet<String> = cases.iter().map(|case| case.filter.clone()).collect();
    cases.extend(
        found
            .into_iter()
            .filter(|case| !kept.contains(&case.filter)),
    );
    cases
}

/// Matches a test or group declared with a title that is not plain text, or
/// a table of cases: what the source of a file cannot name the tests of.
static DYNAMIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\.each\b|\b(?:test|it|describe|suite)(?:\.\w+)*\s*\(\s*(?:[^'\x22`\s)]|`[^`]*\$\{)",
    )
    .expect("valid pattern")
});

/// Whether the file declares tests that the editor's reading of it cannot
/// list: a table of cases (`test.each`), or titles that are worked out.
pub(crate) fn declares_dynamically(file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|text| DYNAMIC.is_match(&text))
}

/// What a JUnit report of Node's test runner, Bun or Deno says about each
/// test of the project in `dir`, which `runner` runs: the file is the one
/// the case names, or the suite that stands for it, and the titles are the
/// suites inside it. The tests it names are declared as cases of `runner`,
/// which cannot list the tests that a loop makes: the report of a run is
/// where the Test Explorer learns of them.
pub(crate) fn junit_events(runner: &'static str, xml: &str, dir: &Path) -> Vec<Event> {
    let label = Package::read(dir).map_or_else(|| folder_name(dir), |package| package.name);
    let mut events = Vec::new();
    for case in junit::parse(xml) {
        let Some(file) = case
            .file
            .clone()
            .or_else(|| case.suites.first().cloned())
            .or_else(|| (!case.classname.is_empty()).then(|| case.classname.clone()))
        else {
            continue;
        };
        let file = place::from_url(&file);
        let relative = walk::relative(dir, Path::new(&file));
        let slashed = file.replace('\\', "/");
        let mut titles: Vec<String> = case
            .suites
            .iter()
            .filter(|suite| {
                // The suite that stands for the file is not a block.
                let suite = place::from_url(suite).replace('\\', "/");
                !(slashed.ends_with(&suite) && suite.contains('.'))
            })
            .cloned()
            .collect();
        titles.push(case.name.clone());
        events.push(Event::declared(made_case(
            runner, &label, dir, &relative, &titles,
        )));
        let failure = (case.status == Status::Failed).then(|| {
            let failure = case.failure();
            Failure {
                place: failure.place.map(|found| place::within(found, dir)),
                ..failure
            }
        });
        events.extend(Event::ended(
            name_of(&relative, &titles),
            case.status,
            case.took,
            failure,
        ));
    }
    events
}

/// The first paragraph of a failure, or all of it when it has none.
fn summary_or(text: &str) -> String {
    let summary = place::summary(text);
    if summary.is_empty() {
        "The test failed.".to_owned()
    } else {
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// Makes a program of the tool `name` in the `node_modules` of `folder`.
    fn install(folder: &Path, name: &str) -> PathBuf {
        let bin = folder.join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin).expect("a folder");
        let file = bin.join(if cfg!(windows) {
            format!("{name}.cmd")
        } else {
            name.to_owned()
        });
        std::fs::write(&file, "").expect("a program");
        file
    }

    #[test]
    fn the_program_of_a_tool_is_not_taken_from_above_the_repository() {
        let outer = tempfile::tempdir().expect("a folder");
        let repository = outer.path().join("repo");
        let package = repository.join("packages").join("app");
        std::fs::create_dir_all(repository.join(".git")).expect("a repository");
        std::fs::create_dir_all(&package).expect("a package");
        install(outer.path(), "vitest");

        assert_eq!(bin(&package, "vitest"), None);

        // The one at the top of the workspace is shared by its packages.
        let shared = install(&repository, "vitest");
        assert_eq!(bin(&package, "vitest"), Some(shared));
    }

    #[test]
    fn the_program_of_a_tool_outside_a_repository_is_the_folders_own() {
        let outer = tempfile::tempdir().expect("a folder");
        let package = outer.path().join("app");
        std::fs::create_dir_all(&package).expect("a package");
        install(outer.path(), "jest");

        assert_eq!(bin(&package, "jest"), None);

        let own = install(&package, "jest");
        assert_eq!(bin(&package, "jest"), Some(own));
    }

    #[test]
    fn the_script_of_a_package_is_not_taken_from_above_the_repository() {
        let outer = tempfile::tempdir().expect("a folder");
        let repository = outer.path().join("repo");
        std::fs::create_dir_all(repository.join(".git")).expect("a repository");
        let planted = outer.path().join("node_modules").join("vitest");
        std::fs::create_dir_all(&planted).expect("a package");
        std::fs::write(planted.join("package.json"), r#"{"bin":"cli.js"}"#).expect("written");
        std::fs::write(planted.join("cli.js"), "").expect("written");

        assert!(package_script(&repository, "vitest", "vitest").is_err());
    }

    #[test]
    fn a_test_is_named_by_its_file_and_titles() {
        assert_eq!(
            name_of("src/math.test.ts", &titles(&["math", "adds"])),
            "src/math.test.ts > math > adds"
        );
    }

    #[test]
    fn a_case_has_the_package_the_file_and_the_blocks_as_groups() {
        let case = case(
            "vitest",
            "app",
            "src/math.test.ts",
            &titles(&["math", "division", "by zero"]),
            None,
        );

        let groups: Vec<&str> = case.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(groups, ["app", "src/math.test.ts", "math", "division"]);
        assert_eq!(case.name, "by zero");
        assert_eq!(case.unit, "src/math.test.ts");
        assert_eq!(titles_of(&case).join(" "), "math division by zero");
    }

    #[test]
    fn a_selection_of_some_tests_picks_files_and_a_pattern() {
        let a = case("vitest", "app", "a.test.ts", &titles(&["x (1)"]), None);
        let b = case("vitest", "app", "b.test.ts", &titles(&["s", "y"]), None);
        let selection = |whole, everything| Selection {
            cases: vec![&a, &b],
            whole,
            everything,
        };

        let some = pick(&selection(false, false));
        assert_eq!(some.files, ["a.test.ts", "b.test.ts"]);
        assert_eq!(some.pattern.as_deref(), Some(r"^(?:s y|x \(1\))$"));
        let whole = pick(&selection(true, false));
        assert_eq!(whole.files.len(), 2);
        assert_eq!(whole.pattern, None);
        let all = pick(&selection(true, true));
        assert_eq!(all.files, Vec::<String>::new());
    }

    #[test]
    fn the_package_manager_is_named_or_follows_the_lock_file() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("package.json"), r#"{"name":"app"}"#).expect("written");
        assert_eq!(
            Package::read(dir.path()).map(|p| p.manager),
            Some(Manager::Npm)
        );
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").expect("written");
        assert_eq!(
            Package::read(dir.path()).map(|p| p.manager),
            Some(Manager::Pnpm)
        );
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"packageManager":"yarn@4.1.0","devDependencies":{"vitest":"^3"},"scripts":{"test":"vitest run"}}"#,
        )
        .expect("written");

        let package = Package::read(dir.path()).expect("a package");

        assert_eq!(package.manager, Manager::Yarn);
        assert!(package.has("vitest") && !package.has("jest"));
        assert!(package.runs("vitest run") && !package.runs("jest"));
        assert_eq!(package.name, folder_name(dir.path()));
    }

    #[test]
    fn a_tool_that_is_not_installed_says_how_to_install_it() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("package.json"), "{}").expect("written");
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").expect("written");

        let error = tool(dir.path(), "vireo-no-such-tool", "vitest").expect_err("missing");

        assert_eq!(
            error,
            Error::Missing(
                "vitest is not installed in this project.\nInstall it with `pnpm add --save-dev vitest`."
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_tool_is_found_in_the_modules_of_the_folder_or_those_around_it() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join(".git")).expect("a repository");
        let name = if cfg!(windows) { "x.cmd" } else { "x" };
        let bin_dir = dir.path().join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin_dir).expect("a folder");
        std::fs::write(bin_dir.join(name), "").expect("written");
        let package = dir.path().join("packages").join("a");
        std::fs::create_dir_all(&package).expect("a folder");

        assert!(bin(&package, "x").is_some());
        assert!(bin(&package, "y").is_none());
    }

    /// What Vitest 5's JSON reporter wrote for the sample project, with the
    /// paths shortened and the stacks cut.
    const REPORT: &str = include_str!("fixtures/vitest-report.json");

    #[test]
    fn a_jest_style_report_gives_each_test_its_outcome() {
        let events = report_events("vitest", REPORT, Path::new("/work/vt"));

        let ended = |name: &str| {
            events
                .iter()
                .find_map(|event| match (&event.what, event.name == name) {
                    (super::super::model::What::Finished(status), true) => Some(*status),
                    _ => None,
                })
        };
        assert_eq!(
            ended("src/math.test.ts > math > adds"),
            Some(Status::Passed)
        );
        assert_eq!(
            ended("src/math.test.ts > math > division > is skipped"),
            Some(Status::Skipped)
        );
        assert_eq!(
            ended("src/math.test.ts > math > fails on purpose"),
            Some(Status::Failed)
        );
        assert_eq!(ended("src/text.test.ts > trims"), Some(Status::Passed));
        let failure = events.iter().find_map(|event| match &event.what {
            super::super::model::What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert_eq!(
            failure.message,
            "AssertionError: expected 2 to be 3 // Object.is equality"
        );
        assert_eq!(failure.place.as_ref().map(|p| p.line), Some(5));
    }

    #[test]
    fn a_report_names_the_tests_that_were_not_run_as_cases() {
        let cases = report_cases("vitest", REPORT, Path::new("/work/vt"));

        assert_eq!(cases.len(), 6);
        let adds = &cases[0];
        assert_eq!(adds.filter, "src/math.test.ts > math > adds");
        assert_eq!(
            adds.location.as_ref().map(|place| place.line),
            Some(0),
            "the top of its file"
        );
        assert_eq!(report_cases("vitest", "not json", Path::new("/p")), []);
    }

    #[test]
    fn tables_of_cases_and_made_up_titles_are_what_the_source_cannot_name() {
        let dir = tempfile::tempdir().expect("a folder");
        let write = |name: &str, text: &str| {
            let file = dir.path().join(name);
            std::fs::write(&file, text).expect("written");
            file
        };
        let table = write("a.test.js", "test.each([1, 2])('case %i', () => {});\n");
        let group = write("b.test.js", "describe.each(rows)('row %s', () => {});\n");
        let looped = write(
            "c.test.js",
            "for (const n of ns) { test(`n ${n}`, () => {}); }\n",
        );
        let named = write(
            "d.test.js",
            "for (const n of ns) { it(n.title, () => {}); }\n",
        );
        let plain = write(
            "e.test.js",
            "describe('math', () => {\n  it.skip('adds', () => {});\n  test.only(\"b\", () => {});\n});\n",
        );

        assert!(declares_dynamically(&table));
        assert!(declares_dynamically(&group));
        assert!(declares_dynamically(&looped));
        assert!(declares_dynamically(&named));
        assert!(!declares_dynamically(&plain));
        assert!(!declares_dynamically(&dir.path().join("gone.js")));
    }

    #[test]
    fn the_script_of_a_tool_is_the_file_its_package_names_as_its_program() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join(".git")).expect("a repository");
        let package = dir.path().join("node_modules/vitest");
        std::fs::create_dir_all(package.join("bin")).expect("folders");
        std::fs::write(
            package.join("package.json"),
            r#"{"name": "vitest", "bin": {"vitest": "./vitest.mjs"}}"#,
        )
        .expect("a package");
        std::fs::write(package.join("vitest.mjs"), "").expect("the script");
        let inside = dir.path().join("packages/app");
        std::fs::create_dir_all(&inside).expect("folders");
        // A package of a workspace uses the tool the top installed.
        assert_eq!(
            package_script(&inside, "vitest", "vitest").ok(),
            Some(package.join("vitest.mjs"))
        );
        // A bin that is one file, as the smaller packages write it.
        let jest = dir.path().join("node_modules/jest");
        std::fs::create_dir_all(jest.join("bin")).expect("folders");
        std::fs::write(jest.join("package.json"), r#"{"bin": "bin/jest.js"}"#).expect("a package");
        std::fs::write(jest.join("bin/jest.js"), "").expect("the script");
        assert_eq!(
            package_script(dir.path(), "jest", "jest").ok(),
            Some(jest.join("bin/jest.js"))
        );
        assert!(matches!(
            package_script(dir.path(), "mocha", "mocha"),
            Err(Error::Missing(_))
        ));
        std::fs::remove_file(jest.join("bin/jest.js")).expect("removed");
        assert!(matches!(
            package_script(dir.path(), "jest", "jest"),
            Err(Error::Failed(_))
        ));
    }

    #[test]
    fn a_report_that_is_not_json_says_nothing() {
        assert_eq!(report_events("x", "not json", Path::new("/p")), []);
        assert_eq!(report_events("x", "{}", Path::new("/p")), []);
    }
}
