//! The tasks extensions declare in their manifests, as tasks of the project.

use std::path::Path;

use vireo_extensions::{TaskContribution, TaskGroup};

use super::{Group, MatcherKind, Source, Task};

/// The task `contribution` of the extension called `extension`, for the project at `root`. It is
/// listed as `<extension>: <name>`, and `${workspaceFolder}` stands for `root` in its command,
/// arguments, folder and environment, as in the project's own tasks.
pub(crate) fn task_of(extension: &str, contribution: &TaskContribution, root: &Path) -> Task {
    let folder = root.to_string_lossy();
    let expand = |text: &str| text.replace("${workspaceFolder}", &folder);
    let group = contribution.group.map(|group| match group {
        TaskGroup::Build => Group::Build,
        TaskGroup::Test => Group::Test,
    });
    Task {
        source: Source::Extension,
        name: format!("{extension}: {}", contribution.name.trim()),
        command: expand(&contribution.command),
        args: contribution.args.iter().map(|arg| expand(arg)).collect(),
        cwd: contribution
            .cwd
            .as_deref()
            .filter(|cwd| !cwd.trim().is_empty())
            .map(|cwd| root.join(expand(cwd))),
        env: contribution
            .env
            .iter()
            .map(|(name, value)| (name.clone(), expand(value)))
            .collect(),
        group,
        default: contribution.default && group.is_some(),
        matcher: contribution
            .problem_matcher
            .as_deref()
            .and_then(MatcherKind::from_name)
            .unwrap_or(MatcherKind::Auto),
        scope: None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use vireo_extensions::PROBLEM_MATCHERS;

    use super::*;

    fn contribution() -> TaskContribution {
        TaskContribution {
            name: "Check docs".to_owned(),
            command: "mdbook".to_owned(),
            args: vec!["test".to_owned(), "${workspaceFolder}/docs".to_owned()],
            cwd: Some("docs".to_owned()),
            env: BTreeMap::from([("BOOK".to_owned(), "${workspaceFolder}".to_owned())]),
            group: Some(TaskGroup::Test),
            default: true,
            problem_matcher: Some("generic".to_owned()),
        }
    }

    #[test]
    fn a_contribution_becomes_a_task_named_after_its_extension() {
        let root = PathBuf::from("/work/app");
        let task = task_of("Docs Helper", &contribution(), &root);
        assert_eq!(task.label(), "Docs Helper: Check docs");
        assert_eq!(task.key(), "extension:Docs Helper: Check docs");
        assert_eq!(task.args[1], "/work/app/docs");
        assert_eq!(task.cwd, Some(root.join("docs")));
        assert_eq!(task.env, [("BOOK".to_owned(), "/work/app".to_owned())]);
        assert_eq!(task.group, Some(Group::Test));
        assert!(task.default);
        assert_eq!(task.matcher, MatcherKind::Generic);
    }

    #[test]
    fn a_task_is_the_default_of_a_group_only_when_it_has_one() {
        let mut bare = contribution();
        bare.group = None;
        let task = task_of("Docs Helper", &bare, Path::new("/work/app"));
        assert!(!task.default);
        assert_eq!(task.matcher, MatcherKind::Generic);
        bare.problem_matcher = None;
        assert_eq!(
            task_of("x", &bare, Path::new("/")).matcher,
            MatcherKind::Auto
        );
    }

    #[test]
    fn every_matcher_a_manifest_may_name_is_one_the_tasks_know() {
        for name in PROBLEM_MATCHERS {
            assert!(MatcherKind::from_name(name).is_some(), "{name}");
        }
        assert_eq!(
            PROBLEM_MATCHERS.join(", "),
            MatcherKind::NAMES,
            "the lists are the same"
        );
    }
}
