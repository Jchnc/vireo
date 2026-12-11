//! Test providers of extensions: tests listed by a script in place of a tool Vireo knows.
//!
//! A provider is named by the id its manifest declares, which stands in the model where the id
//! of a tool does. The model holds ids as `&'static str`, so each provider's is kept for good
//! the first time it is seen; there are as many as extensions declare, and no more.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use vireo_extensions::{TestItem, TestOutcome, TestStatus};

use super::model::{Event, Failure, Group, GroupKind, Location, Place, Status, TestCase};
use crate::roots::lexical;

/// What the Testing view knows of a provider.
#[derive(Debug, Clone, Copy)]
struct Known {
    /// The label its tests are grouped under.
    label: &'static str,
    /// Whether the extension takes requests to debug.
    debug: bool,
}

static PROVIDERS: Mutex<Option<HashMap<&'static str, Known>>> = Mutex::new(None);

/// A string kept for the life of the program, one copy for each distinct text.
fn leaked(text: &str) -> &'static str {
    static KEPT: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = kept.get_or_insert_with(HashMap::new);
    if let Some(known) = kept.get(text) {
        return known;
    }
    let text_static: &'static str = Box::leak(text.to_owned().into_boxed_str());
    kept.insert(text.to_owned(), text_static);
    text_static
}

/// Says which providers there are, replacing what was known: `(id, label, debug)`.
pub(crate) fn sync(providers: &[(String, String, bool)]) {
    let known = providers
        .iter()
        .map(|(id, label, debug)| {
            (
                leaked(id),
                Known {
                    label: leaked(label),
                    debug: *debug,
                },
            )
        })
        .collect();
    *PROVIDERS.lock().unwrap_or_else(PoisonError::into_inner) = Some(known);
}

fn lookup(runner: &str) -> Option<Known> {
    PROVIDERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(runner)
        .copied()
}

/// Whether `runner` is the id of a provider of an extension.
pub(crate) fn is_provider(runner: &str) -> bool {
    lookup(runner).is_some()
}

/// Whether the provider `runner` takes requests to debug its tests.
pub(crate) fn debuggable(runner: &str) -> bool {
    lookup(runner).is_some_and(|known| known.debug)
}

/// The id of the provider `id`, as the model holds it; `None` for an id no extension declares.
pub(crate) fn runner_of(id: &str) -> Option<&'static str> {
    PROVIDERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get_key_value(id)
        .map(|(runner, _)| *runner)
}

/// The label the tests of provider `runner` are grouped under.
pub(crate) fn label_of(runner: &str) -> Option<&'static str> {
    lookup(runner).map(|known| known.label)
}

/// Which files the tests of a provider may point at: a click on a test opens its file, so a
/// provider that does not hold `files:outside-project` names only files inside the open folders,
/// and none that is a share of another machine, which Windows connects to when it only looks at
/// the path.
pub(crate) struct Reach {
    /// The open folders.
    pub roots: Vec<PathBuf>,
    /// Whether the extension holds `files:outside-project`.
    pub anywhere: bool,
}

impl Reach {
    /// The file `file` of a test, taken from `root` when it is relative, with its `.` and `..`
    /// worked out; `None` when the provider may not name it.
    fn file(&self, root: &Path, file: &str) -> Option<PathBuf> {
        let path = lexical(&root.join(file));
        let inside = self
            .roots
            .iter()
            .any(|folder| path.starts_with(lexical(folder)));
        (inside || (self.anywhere && !is_network(&path))).then_some(path)
    }
}

/// Whether `path` names a share on another machine (`\\host\share`).
fn is_network(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

/// The case for `item` of the provider `runner`, whose files are taken from `root` and may be
/// those `reach` allows.
pub(crate) fn case_of(
    runner: &'static str,
    item: &TestItem,
    root: &Path,
    reach: &Reach,
) -> TestCase {
    let mut groups = vec![Group::new(
        GroupKind::Tool(runner),
        label_of(runner).unwrap_or(runner),
    )];
    groups.extend(
        item.groups
            .iter()
            .map(|label| Group::new(GroupKind::Module, label.clone())),
    );
    TestCase {
        runner,
        groups,
        name: item.name.clone(),
        project: String::new(),
        unit: runner.to_owned(),
        scope: None,
        filter: item.id.clone(),
        location: item
            .file
            .as_deref()
            .and_then(|file| reach.file(root, file))
            .map(|file| Location {
                file,
                line: item.line.map_or(0, |line| line.saturating_sub(1) as usize),
                key: None,
            }),
    }
}

/// The index in `roots` of the folder that holds the file of `item`, which is the first when it
/// has none, a relative one, or one in no folder.
pub(crate) fn folder_of(item: &TestItem, roots: &[PathBuf]) -> usize {
    item.file
        .as_deref()
        .map(Path::new)
        .filter(|file| file.is_absolute())
        .and_then(|file| roots.iter().position(|root| file.starts_with(root)))
        .unwrap_or(0)
}

/// What a result says, as events of the run.
pub(crate) fn events_of(outcome: &TestOutcome, root: &Path, reach: &Reach) -> Vec<Event> {
    let status = match outcome.status {
        TestStatus::Running => Status::Running,
        TestStatus::Passed => Status::Passed,
        TestStatus::Failed => Status::Failed,
        TestStatus::Skipped => Status::Skipped,
    };
    let failure = (outcome.status == TestStatus::Failed).then(|| Failure {
        message: outcome
            .message
            .clone()
            .unwrap_or_else(|| "The test failed.".to_owned()),
        place: outcome
            .file
            .as_deref()
            .and_then(|file| reach.file(root, file))
            .map(|path| Place {
                path: path.display().to_string(),
                line: outcome.line.unwrap_or(1).max(1),
                column: 1,
            }),
    });
    Event::ended(
        outcome.id.clone(),
        status,
        outcome.took_ms.map(Duration::from_millis),
        failure,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    /// The registry is shared, so the tests that change it take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn item() -> TestItem {
        TestItem {
            id: "math.add".to_owned(),
            name: "adds".to_owned(),
            groups: vec!["math".to_owned()],
            file: Some("tests/math.lua".to_owned()),
            line: Some(4),
        }
    }

    #[test]
    fn a_test_goes_to_the_folder_that_holds_its_file() {
        let base = std::env::temp_dir();
        let roots = [base.join("a"), base.join("b")];
        let at = |file: Option<String>| {
            let mut test = item();
            test.file = file;
            folder_of(&test, &roots)
        };
        let path = |root: usize, name: &str| Some(roots[root].join(name).display().to_string());
        assert_eq!(at(path(1, "lib.rs")), 1);
        assert_eq!(at(path(0, "x.rs")), 0);
        // No file, a relative one or one elsewhere is the first folder's.
        let elsewhere = Some(base.join("c").join("x.rs").display().to_string());
        assert_eq!(
            (at(None), at(Some("src/lib.rs".to_owned())), at(elsewhere)),
            (0, 0, 0)
        );
    }

    fn reach(anywhere: bool) -> Reach {
        Reach {
            roots: vec![PathBuf::from("/work")],
            anywhere,
        }
    }

    #[test]
    fn a_provider_is_known_by_its_id_until_the_list_changes() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        sync(&[("acme.t.checks".to_owned(), "Checks".to_owned(), true)]);
        assert!(is_provider("acme.t.checks"));
        assert!(debuggable("acme.t.checks"));
        assert_eq!(label_of("acme.t.checks"), Some("Checks"));
        assert!(!is_provider("cargo"));
        assert!(runner_of("acme.t.checks").is_some());
        sync(&[("acme.t.checks".to_owned(), "Checks".to_owned(), false)]);
        assert!(!debuggable("acme.t.checks"));
        sync(&[]);
        assert!(!is_provider("acme.t.checks"));
    }

    #[test]
    fn an_item_is_a_case_under_its_provider_and_groups() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        sync(&[("acme.t.case".to_owned(), "Checks".to_owned(), false)]);
        let runner = runner_of("acme.t.case").expect("known");
        let case = case_of(runner, &item(), Path::new("/work"), &reach(false));
        assert_eq!(case.filter, "math.add");
        assert_eq!(case.groups[0].label, "Checks");
        assert_eq!(case.groups[0].kind, GroupKind::Tool(runner));
        assert_eq!(case.groups[1].label, "math");
        let at = case.location.expect("declared");
        assert_eq!(
            (at.file, at.line),
            (PathBuf::from("/work/tests/math.lua"), 3)
        );
        // The same item makes the same case, so that results find it.
        assert_eq!(
            case_of(runner, &item(), Path::new("/work"), &reach(false)).id(),
            case_of(runner, &item(), Path::new("/work"), &reach(false)).id()
        );
    }

    #[test]
    fn a_failure_carries_its_message_and_place() {
        let outcome = TestOutcome {
            id: "math.add".to_owned(),
            status: TestStatus::Failed,
            took_ms: Some(12),
            message: Some("1 + 1 was 3".to_owned()),
            file: Some("tests/math.lua".to_owned()),
            line: Some(5),
        };
        let events = events_of(&outcome, Path::new("/work"), &reach(false));
        assert!(events.iter().all(|event| event.name == "math.add"));
        assert!(events
            .iter()
            .any(|event| matches!(&event.what, What::Failure(failure) if failure.message == "1 + 1 was 3")));
        assert!(events.iter().any(
            |event| matches!(event.what, What::Took(took) if took == Duration::from_millis(12))
        ));
        let passed = events_of(
            &TestOutcome {
                status: TestStatus::Passed,
                ..outcome
            },
            Path::new("/work"),
            &reach(false),
        );
        assert!(
            !passed
                .iter()
                .any(|event| matches!(event.what, What::Failure(_)))
        );
    }

    #[test]
    fn a_test_points_only_at_files_the_provider_may_name() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        sync(&[("acme.t.reach".to_owned(), "Checks".to_owned(), false)]);
        let runner = runner_of("acme.t.reach").expect("known");
        let at = |file: &str, anywhere: bool| {
            let mut test = item();
            test.file = Some(file.to_owned());
            case_of(runner, &test, Path::new("/work"), &reach(anywhere))
                .location
                .map(|location| location.file)
        };

        assert_eq!(
            at("/work/src/x.lua", false),
            Some(PathBuf::from("/work/src/x.lua"))
        );
        assert_eq!(
            at("tests/../lib/x.lua", false),
            Some(PathBuf::from("/work/lib/x.lua"))
        );
        assert_eq!(at("/elsewhere/x.lua", false), None);
        assert_eq!(at("../elsewhere/x.lua", false), None);
        assert_eq!(at("/work/../elsewhere/x.lua", false), None);
        // With the permission a file outside the folders is named.
        assert_eq!(
            at("/elsewhere/x.lua", true),
            Some(PathBuf::from("/elsewhere/x.lua"))
        );
        // Never a share of another machine, which a click would open.
        #[cfg(windows)]
        assert_eq!(at(r"\\host\share\x.lua", true), None);
    }

    #[test]
    fn a_failure_is_put_at_a_file_the_provider_may_name_only() {
        let outcome = |file: &str| TestOutcome {
            id: "math.add".to_owned(),
            status: TestStatus::Failed,
            took_ms: None,
            message: None,
            file: Some(file.to_owned()),
            line: Some(2),
        };
        let place = |file: &str| {
            events_of(&outcome(file), Path::new("/work"), &reach(false))
                .into_iter()
                .find_map(|event| match event.what {
                    What::Failure(failure) => failure.place.map(|place| place.path),
                    _ => None,
                })
        };

        assert_eq!(
            place("t/a.lua").map(PathBuf::from),
            Some(PathBuf::from("/work/t/a.lua"))
        );
        assert_eq!(place("/etc/passwd"), None);
        assert_eq!(place("../../etc/passwd"), None);
    }
}
