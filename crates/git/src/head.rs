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
