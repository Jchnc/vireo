//! The folders of a window, as plain data: which of them holds a path, what
//! each is called, what the window's title says of them and where a new one
//! may go.
//!
//! A window shows one folder or several. With one, everything is as it
//! always was; with several, each is a root of the explorer, of searches,
//! of source control and of tasks, and a path belongs to the innermost root
//! around it.

use std::path::{Component, Path, PathBuf};

/// The index of the innermost of `roots` that holds `path`, which is the
/// first of them when two are the same folder.
pub(crate) fn innermost<'a>(
    roots: impl IntoIterator<Item = &'a Path>,
    path: &Path,
) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (index, root) in roots.into_iter().enumerate() {
        if !path.starts_with(root) {
            continue;
        }
        let depth = root.components().count();
        if best.is_none_or(|(_, deepest)| depth > deepest) {
            best = Some((index, depth));
        }
    }
    best.map(|(index, _)| index)
}

/// How a list names the file `path`: its name, and the folder it is in, relative to the
/// innermost of `roots` that holds it.
pub(crate) fn describe_file(roots: &[PathBuf], path: &Path) -> (String, String) {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let root = innermost(roots.iter().map(PathBuf::as_path), path).and_then(|at| roots.get(at));
    let dir = path
        .parent()
        .map(|parent| match root {
            Some(root) => parent.strip_prefix(root).map_or_else(
                |_| parent.display().to_string(),
                |dir| dir.display().to_string(),
            ),
            None => parent.display().to_string(),
        })
        .unwrap_or_default();
    (name, dir)
}

/// What each of `roots` is called: the name it was given, else the name of
/// its folder, with the folder around it added when two would read the same.
/// `roots` pairs each folder with the name it was given, if any.
pub(crate) fn display_names(roots: &[(PathBuf, Option<String>)]) -> Vec<String> {
    let own = |path: &Path| {
        path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    let names: Vec<String> = roots
        .iter()
        .map(|(path, given)| given.clone().unwrap_or_else(|| own(path)))
        .collect();
    names
        .iter()
        .zip(roots)
        .map(|(name, (path, given))| {
            let clash = names.iter().filter(|other| *other == name).count() > 1;
            let parent = path.parent().filter(|parent| parent.file_name().is_some());
            match (clash, given, parent) {
                (true, None, Some(parent)) => format!("{name} ({})", own(parent)),
                _ => name.clone(),
            }
        })
        .collect()
}

/// What the title of a window says of its folders: the name of the workspace
/// when it has one, else the first folder, with how many others there are,
/// as `api +2`. `None` for a window with no folder.
pub(crate) fn title_of(workspace: Option<&str>, names: &[String]) -> Option<String> {
    if let Some(workspace) = workspace.filter(|name| !name.is_empty()) {
        return Some(workspace.to_owned());
    }
    let (first, others) = names.split_first()?;
    Some(if others.is_empty() {
        first.clone()
    } else {
        format!("{first} +{}", others.len())
    })
}

/// Why a folder cannot join the folders of a window, in a sentence for the
/// user.
pub(crate) fn refusal(roots: &[&Path], candidate: &Path) -> Option<String> {
    let remote = |path: &Path| vireo_remote::is_remote_path(path);
    if roots.contains(&candidate) {
        return Some("That folder is in the workspace already.".to_owned());
    }
    if remote(candidate) || roots.iter().any(|root| remote(root)) {
        return Some(
            "A folder on another computer cannot share a window with other folders. \
             Open it in a window of its own."
                .to_owned(),
        );
    }
    None
}

/// Moves the item at `from` to the place `to`, the others making way.
pub(crate) fn move_item<T>(items: &mut [T], from: usize, to: usize) {
    if from >= items.len() || to >= items.len() || from == to {
        return;
    }
    if from < to {
        items[from..=to].rotate_left(1);
    } else {
        items[to..=from].rotate_right(1);
    }
}

/// `path` without its `.` and `..` parts, which are resolved by name and not on disk, as a
/// path cannot be trusted to stay in a folder while it still has them: `root/../x` starts with
/// `root`. For an absolute path: a `..` above the top is dropped, as there.
pub(crate) fn lexical(path: &Path) -> PathBuf {
    let mut resolved = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn holder(roots: &[PathBuf], path: &str) -> Option<usize> {
        innermost(roots.iter().map(PathBuf::as_path), Path::new(path))
    }

    #[test]
    fn a_path_belongs_to_the_root_around_it() {
        let roots = paths(&["/work/api", "/work/web"]);

        assert_eq!(holder(&roots, "/work/api/src/main.rs"), Some(0));
        assert_eq!(holder(&roots, "/work/web/index.html"), Some(1));
        assert_eq!(holder(&roots, "/work/api"), Some(0));
        assert_eq!(holder(&roots, "/elsewhere/a.rs"), None);
        // Another folder with a similar name does not hold it.
        assert_eq!(holder(&roots, "/work/apiary/a.rs"), None);
    }

    #[test]
    fn a_file_is_named_with_the_folder_it_is_in_relative_to_its_root() {
        let roots = paths(&["/work/api", "/work/web"]);
        let describe = |path: &str| describe_file(&roots, Path::new(path));
        assert_eq!(
            describe("/work/api/src/main.rs"),
            ("main.rs".to_owned(), Path::new("src").display().to_string())
        );
        assert_eq!(
            describe("/work/web/index.html"),
            ("index.html".to_owned(), String::new())
        );
        // A file outside every root is placed by its whole folder.
        let outside = describe("/elsewhere/a.rs");
        assert_eq!(outside.0, "a.rs");
        assert_eq!(Path::new(&outside.1), Path::new("/elsewhere"));
    }

    #[test]
    fn the_innermost_of_nested_roots_holds_a_path() {
        let roots = paths(&["/work", "/work/api", "/work/api/docs"]);

        assert_eq!(holder(&roots, "/work/api/docs/a.md"), Some(2));
        assert_eq!(holder(&roots, "/work/api/src/a.rs"), Some(1));
        assert_eq!(holder(&roots, "/work/other.txt"), Some(0));
    }

    #[test]
    fn the_first_of_two_equal_roots_holds_a_path() {
        let roots = paths(&["/work/api", "/work/api"]);

        assert_eq!(holder(&roots, "/work/api/a.rs"), Some(0));
    }

    fn given(entries: &[(&str, Option<&str>)]) -> Vec<(PathBuf, Option<String>)> {
        entries
            .iter()
            .map(|(path, name)| (PathBuf::from(path), name.map(str::to_owned)))
            .collect()
    }

    #[test]
    fn roots_are_called_by_their_folders_unless_named() {
        let names = display_names(&given(&[("/work/api", None), ("/work/web", Some("Site"))]));

        assert_eq!(names, ["api", "Site"]);
    }

    #[test]
    fn roots_that_read_the_same_are_told_apart_by_the_folder_around_them() {
        let names = display_names(&given(&[
            ("/work/app", None),
            ("/play/app", None),
            ("/work/lib", None),
        ]));

        assert_eq!(names, ["app (work)", "app (play)", "lib"]);
    }

    #[test]
    fn a_name_that_was_given_is_kept_even_when_it_clashes() {
        let names = display_names(&given(&[("/a/x", Some("Same")), ("/b/y", Some("Same"))]));

        assert_eq!(names, ["Same", "Same"]);
    }

    #[test]
    fn the_title_names_the_workspace_or_the_first_folder() {
        let names = ["api".to_owned(), "web".to_owned(), "docs".to_owned()];

        assert_eq!(title_of(Some("Shop"), &names).as_deref(), Some("Shop"));
        assert_eq!(title_of(None, &names).as_deref(), Some("api +2"));
        assert_eq!(title_of(None, &names[..2]).as_deref(), Some("api +1"));
        assert_eq!(title_of(None, &names[..1]).as_deref(), Some("api"));
        assert_eq!(title_of(None, &[]), None);
        assert_eq!(title_of(Some(""), &names[..1]).as_deref(), Some("api"));
    }

    #[test]
    fn a_folder_already_there_is_refused() {
        let roots = [Path::new("/work/api")];

        assert!(refusal(&roots, Path::new("/work/api")).is_some());
        assert!(refusal(&roots, Path::new("/work/web")).is_none());
        // Inside another root is allowed: its files then belong to the inner one.
        assert!(refusal(&roots, Path::new("/work/api/docs")).is_none());
    }

    #[test]
    fn items_move_to_the_place_asked_for() {
        let mut items = vec!['a', 'b', 'c', 'd'];

        move_item(&mut items, 0, 2);
        assert_eq!(items, ['b', 'c', 'a', 'd']);
        move_item(&mut items, 3, 1);
        assert_eq!(items, ['b', 'd', 'c', 'a']);
        // Out of range or in place changes nothing.
        move_item(&mut items, 1, 9);
        move_item(&mut items, 2, 2);
        assert_eq!(items, ['b', 'd', 'c', 'a']);
    }

    #[test]
    fn a_path_is_resolved_by_name_and_never_climbs_above_its_top() {
        let top = if cfg!(windows) { "C:\\" } else { "/" };
        let at = |rest: &str| Path::new(top).join(rest);
        assert_eq!(lexical(&at("work/app/./src/../lib")), at("work/app/lib"));
        assert_eq!(lexical(&at("work/../../..")), PathBuf::from(top));
        assert_eq!(lexical(Path::new("a/../../b")), PathBuf::from("b"));
    }
}
