//! The branch a folder is on, read from the files git keeps, without opening the repository.

use std::path::{Path, PathBuf};

/// The branch the repository at `folder` has checked out, by reading `HEAD`.
///
/// It costs one or two small reads, so it suits lists of many folders. `None` when `folder` is
/// not the top of a repository, when `HEAD` is detached or when the files cannot be read.
#[must_use]
pub fn current_branch(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(git_dir(folder)?.join("HEAD")).ok()?;
    branch_of_head(&text)
}

/// The branch a `HEAD` file names; `None` for a detached one, which holds a commit id.
fn branch_of_head(text: &str) -> Option<String> {
    let reference = text.trim().strip_prefix("ref:")?.trim();
    let branch = reference.strip_prefix("refs/heads/")?;
    (!branch.is_empty()).then(|| branch.to_owned())
}

/// The address of the remote `folder`'s repository fetches from: the `url` of `origin`, or of the
/// first remote that has one.
///
/// Like [`current_branch`] it reads one small file, the configuration the repository shares with
/// its linked worktrees. `None` when `folder` is not the top of a repository, has no remote or its
/// files cannot be read.
#[must_use]
pub fn remote_url(folder: &Path) -> Option<String> {
    let dir = git_dir(folder)?;
    // A linked worktree keeps its own folder, and the configuration of the repository it belongs to.
    let shared = std::fs::read_to_string(dir.join("commondir"))
        .ok()
        .map_or_else(|| dir.clone(), |common| dir.join(common.trim()));
    url_in_config(&std::fs::read_to_string(shared.join("config")).ok()?)
}

/// The `url` of the remote a git configuration names `origin`, else of the first one that has it.
fn url_in_config(text: &str) -> Option<String> {
    let mut remote: Option<&str> = None;
    let mut first: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            remote = header
                .strip_prefix("remote \"")
                .and_then(|rest| rest.split_once("\"]"))
                .map(|(name, _)| name);
            continue;
        }
        let Some(name) = remote else { continue };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if key.trim().eq_ignore_ascii_case("url") && !value.is_empty() {
            if name == "origin" {
                return Some(value.to_owned());
            }
            first.get_or_insert_with(|| value.to_owned());
        }
    }
    first
}

/// The folder git keeps `folder`'s repository in: `.git`, or where the `.git` file of a worktree
/// or a submodule points.
fn git_dir(folder: &Path) -> Option<PathBuf> {
    let dot_git = folder.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let target = Path::new(text.trim().strip_prefix("gitdir:")?.trim());
    Some(folder.join(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_read_from_head() {
        assert_eq!(
            branch_of_head("ref: refs/heads/main\n").as_deref(),
            Some("main")
        );
        assert_eq!(
            branch_of_head("ref: refs/heads/feature/login").as_deref(),
            Some("feature/login")
        );
    }

    #[test]
    fn a_detached_head_has_no_branch() {
        assert_eq!(
            branch_of_head("3f786850e387550fdab836ed7e6dc881de23001b\n"),
            None
        );
        assert_eq!(branch_of_head("ref: refs/tags/v1"), None);
        assert_eq!(branch_of_head(""), None);
    }

    #[test]
    fn the_origin_is_the_remote_that_is_read() {
        let config = "[core]\n\turl = nope\n[remote \"fork\"]\n\turl = git@host:me/x.git\n[remote \"origin\"]\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\turl = https://host/team/x.git\n";
        assert_eq!(
            url_in_config(config).as_deref(),
            Some("https://host/team/x.git")
        );
    }

    #[test]
    fn without_an_origin_the_first_remote_is_read() {
        let config = "[remote \"fork\"]\n\turl = git@host:me/x.git\n[remote \"up\"]\n\turl = u\n";
        assert_eq!(url_in_config(config).as_deref(), Some("git@host:me/x.git"));
        assert_eq!(url_in_config("[core]\n\tbare = false\n"), None);
        assert_eq!(url_in_config(""), None);
    }

    #[test]
    fn a_remote_is_read_from_folders_and_worktrees() {
        let root = tempfile::tempdir().expect("a directory");
        assert_eq!(remote_url(root.path()), None);

        let plain = root.path().join("plain");
        std::fs::create_dir_all(plain.join(".git")).expect("created");
        assert_eq!(remote_url(&plain), None);
        std::fs::write(
            plain.join(".git").join("config"),
            "[remote \"origin\"]\n\turl = https://host/team/plain.git\n",
        )
        .expect("written");
        assert_eq!(
            remote_url(&plain).as_deref(),
            Some("https://host/team/plain.git")
        );

        // A linked worktree reads the configuration of the repository it was made from.
        let linked = root.path().join("linked");
        let admin = plain.join(".git").join("worktrees").join("linked");
        std::fs::create_dir_all(&linked).expect("created");
        std::fs::create_dir_all(&admin).expect("created");
        std::fs::write(admin.join("commondir"), "../..\n").expect("written");
        std::fs::write(
            linked.join(".git"),
            format!("gitdir: {}\n", admin.display()),
        )
        .expect("written");
        assert_eq!(
            remote_url(&linked).as_deref(),
            Some("https://host/team/plain.git")
        );
    }

    #[test]
    fn folders_and_worktrees_are_read() {
        let root = tempfile::tempdir().expect("a directory");
        assert_eq!(current_branch(root.path()), None);

        let plain = root.path().join("plain");
        std::fs::create_dir_all(plain.join(".git")).expect("created");
        std::fs::write(plain.join(".git").join("HEAD"), "ref: refs/heads/trunk\n")
            .expect("written");
        assert_eq!(current_branch(&plain).as_deref(), Some("trunk"));

        // A linked worktree has a `.git` file that points at its own folder.
        let linked = root.path().join("linked");
        let admin = root.path().join("admin");
        std::fs::create_dir_all(&linked).expect("created");
        std::fs::create_dir_all(&admin).expect("created");
        std::fs::write(admin.join("HEAD"), "ref: refs/heads/topic\n").expect("written");
        std::fs::write(
            linked.join(".git"),
            format!("gitdir: {}\n", admin.display()),
        )
        .expect("written");
        assert_eq!(current_branch(&linked).as_deref(), Some("topic"));
    }
}
