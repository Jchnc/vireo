//! Which tasks a list offers, in which order, and what the build and test
//! keys do.

use std::path::Path;

use super::{Group, Task};

/// The tasks in the order a list shows them: those run lately first, the
/// latest on top, then the rest grouped by source as they were found.
pub(crate) fn ordered(tasks: &[Task], recent: &[String]) -> Vec<Task> {
    let mut ordered: Vec<Task> = tasks.to_vec();
    // Stable, so tasks of one source keep the order of their manifest.
    ordered.sort_by_key(|task| {
        let key = task.key();
        (
            recent
                .iter()
                .position(|recent| *recent == key)
                .unwrap_or(usize::MAX),
            task.source,
        )
    });
    ordered
}

/// A task of a list, with why it cannot be chosen when it cannot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Offer {
    pub task: Task,
    /// Why it cannot run, which the list tells in its row.
    pub blocked: Option<String>,
}

/// `tasks` as a list offers them: those that cannot run, `blocked` saying why, come after those
/// that can, and each kind keeps its order.
pub(crate) fn offered(tasks: Vec<Task>, blocked: impl Fn(&Task) -> Option<String>) -> Vec<Offer> {
    let (mut runnable, blocked): (Vec<Offer>, Vec<Offer>) = tasks
        .into_iter()
        .map(|task| Offer {
            blocked: blocked(&task),
            task,
        })
        .partition(|offer| offer.blocked.is_none());
    runnable.extend(blocked);
    runnable
}

/// The tasks the keys of a group choose among in a window of several folders:
/// those of `root` when it has a task of the group, else all of them.
pub(crate) fn narrowed_to(tasks: &[Task], root: &Path, group: Group) -> Vec<Task> {
    let own: Vec<Task> = tasks
        .iter()
        .filter(|task| task.scope.as_ref().is_none_or(|scope| scope.root == root))
        .cloned()
        .collect();
    if own.iter().any(|task| task.group == Some(group)) {
        own
    } else {
        tasks.to_vec()
    }
}

/// What the key of a group does.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Run this one.
    Run(Task),
    /// Ask which, among these.
    Pick(Vec<Task>),
}

/// The task the group's key runs: the one default of the group. With none,
/// or with several, the choice is among the group's tasks, or among all of
/// them when the group has none.
pub(crate) fn for_group(tasks: &[Task], group: Group) -> Choice {
    let mut defaults = tasks
        .iter()
        .filter(|task| task.group == Some(group) && task.default);
    if let (Some(only), None) = (defaults.next(), defaults.next()) {
        return Choice::Run(only.clone());
    }
    let members: Vec<Task> = tasks
        .iter()
        .filter(|task| task.group == Some(group))
        .cloned()
        .collect();
    Choice::Pick(if members.is_empty() {
        tasks.to_vec()
    } else {
        members
    })
}

#[cfg(test)]
mod tests {
    use super::super::{MatcherKind, Source};
    use super::*;

    fn task(source: Source, name: &str, group: Option<Group>, default: bool) -> Task {
        Task {
            source,
            name: name.to_owned(),
            command: "x".to_owned(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            group,
            default,
            matcher: MatcherKind::Auto,
            scope: None,
        }
    }

    fn labels(tasks: &[Task]) -> Vec<String> {
        tasks.iter().map(Task::label).collect()
    }

    #[test]
    fn recent_tasks_lead_and_the_rest_keep_their_sources_together() {
        let tasks = [
            task(Source::Project, "docs", None, false),
            task(Source::Cargo, "build", None, false),
            task(Source::Cargo, "test", None, false),
            task(Source::Npm, "lint", None, false),
        ];
        let recent = ["npm:lint".to_owned(), "cargo:test".to_owned()];

        assert_eq!(
            labels(&ordered(&tasks, &recent)),
            ["npm: lint", "cargo: test", "project: docs", "cargo: build"]
        );
        assert_eq!(
            labels(&ordered(&tasks, &[])),
            ["project: docs", "cargo: build", "cargo: test", "npm: lint"]
        );
    }

    #[test]
    fn tasks_that_cannot_run_come_last_each_kind_in_its_order() {
        let tasks = vec![
            task(Source::Cargo, "build", None, false),
            task(Source::Npm, "lint", None, false),
            task(Source::Cargo, "test", None, false),
            task(Source::Make, "docs", None, false),
        ];
        let offers = offered(tasks, |task| {
            (task.source == Source::Cargo).then(|| "no shell".to_owned())
        });
        let shown: Vec<_> = offers
            .iter()
            .map(|offer| (offer.task.label(), offer.blocked.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                ("npm: lint".to_owned(), false),
                ("make: docs".to_owned(), false),
                ("cargo: build".to_owned(), true),
                ("cargo: test".to_owned(), true),
            ]
        );
    }

    fn scoped(mut task: Task, name: &str, root: &str) -> Task {
        task.scope = Some(crate::tasks::Scope {
            name: name.to_owned(),
            root: std::path::PathBuf::from(root),
        });
        task
    }

    #[test]
    fn the_keys_of_a_group_prefer_the_tasks_of_the_folder_worked_in() {
        let api = scoped(
            task(Source::Cargo, "build", Some(Group::Build), true),
            "api",
            "/w/api",
        );
        let web = scoped(
            task(Source::Npm, "build", Some(Group::Build), true),
            "web",
            "/w/web",
        );
        let tasks = [api.clone(), web.clone()];

        let narrowed = narrowed_to(&tasks, Path::new("/w/web"), Group::Build);

        assert_eq!(narrowed, std::slice::from_ref(&web));
        assert_eq!(for_group(&narrowed, Group::Build), Choice::Run(web));
        // Without both defaults in one list, the two would have to be asked about.
        assert!(matches!(for_group(&tasks, Group::Build), Choice::Pick(_)));
    }

    #[test]
    fn a_folder_without_a_task_of_the_group_leaves_the_choice_to_all() {
        let api = scoped(
            task(Source::Cargo, "build", Some(Group::Build), true),
            "api",
            "/w/api",
        );
        let docs = scoped(task(Source::Make, "serve", None, false), "docs", "/w/docs");
        let tasks = [api, docs];

        let narrowed = narrowed_to(&tasks, Path::new("/w/docs"), Group::Build);

        assert_eq!(narrowed, tasks);
    }

    #[test]
    fn a_lone_default_is_run_without_asking() {
        let tasks = [
            task(Source::Cargo, "check", Some(Group::Build), false),
            task(Source::Cargo, "build", Some(Group::Build), true),
            task(Source::Cargo, "test", Some(Group::Test), true),
        ];

        assert_eq!(
            for_group(&tasks, Group::Build),
            Choice::Run(tasks[1].clone())
        );
        assert_eq!(
            for_group(&tasks, Group::Test),
            Choice::Run(tasks[2].clone())
        );
    }

    #[test]
    fn several_defaults_or_none_ask_among_the_group() {
        let tasks = [
            task(Source::Cargo, "build", Some(Group::Build), true),
            task(Source::Npm, "build", Some(Group::Build), true),
            task(Source::Npm, "lint", None, false),
            task(Source::Make, "bundle", Some(Group::Build), false),
        ];

        let Choice::Pick(several) = for_group(&tasks, Group::Build) else {
            panic!("two defaults should ask");
        };
        assert_eq!(
            labels(&several),
            ["cargo: build", "npm: build", "make: bundle"]
        );

        let without = [
            task(Source::Cargo, "check", Some(Group::Build), false),
            task(Source::Npm, "lint", None, false),
        ];
        let Choice::Pick(none) = for_group(&without, Group::Build) else {
            panic!("no default should ask");
        };
        assert_eq!(labels(&none), ["cargo: check"]);
    }

    #[test]
    fn a_group_nobody_has_asks_among_every_task() {
        let tasks = [
            task(Source::Npm, "lint", None, false),
            task(Source::Npm, "dev", None, false),
        ];

        let Choice::Pick(all) = for_group(&tasks, Group::Test) else {
            panic!("no test task should ask");
        };
        assert_eq!(labels(&all), ["npm: lint", "npm: dev"]);
        assert_eq!(for_group(&[], Group::Test), Choice::Pick(Vec::new()));
    }
}
