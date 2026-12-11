//! The file paths written in the text of an editor, which Ctrl+click opens: where such a path
//! is looked for, and how the editor is told whether a file is there.

use std::path::{Path, PathBuf};

use vireo_editor_view::{EditorEvent, EditorView};
use vireo_links::PathLink;
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;

/// The files that the path of `link`, written in the document at `document`, can mean, the one
/// to prefer first: an absolute path is itself; a relative one is looked for from the folder
/// that holds the document, from the other folders that are open, and from the document's own.
fn candidates(link: &PathLink, roots: &[PathBuf], document: Option<&Path>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let home = document.and_then(Path::parent);
    let mut push = |path: PathBuf| {
        // Asking whether a file of another machine is there connects to it, and offers Windows
        // credentials to whoever wrote its name in the text. Only the folders that are open, and
        // the one the document is in, are allowed to be on one.
        let abroad = vireo_fs::is_network_path(&path)
            && !roots
                .iter()
                .map(PathBuf::as_path)
                .chain(home)
                .any(|root| path.starts_with(root));
        if !abroad && !found.contains(&path) {
            found.push(path);
        }
    };
    if Path::new(&link.path).is_absolute() {
        push(link.resolve(Path::new("")));
        return found;
    }
    let holding =
        document.and_then(|document| roots.iter().find(|root| document.starts_with(root)));
    for root in holding.into_iter().chain(roots) {
        push(link.resolve(root));
    }
    if let Some(folder) = document.and_then(Path::parent) {
        push(link.resolve(folder));
    }
    found
}

impl Workspace {
    /// The file that `link`, written in the text of `editor`, names, when there is one. A
    /// document on another computer has its paths there, which are not looked for.
    fn path_link_file(
        &self,
        editor: &Entity<EditorView>,
        link: &PathLink,
        cx: &Context<Self>,
    ) -> Option<PathBuf> {
        let document = editor.read(cx).path().map(Path::to_path_buf);
        if document.as_deref().is_some_and(Self::is_remote_file) {
            return None;
        }
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .filter(|root| !Self::is_remote_file(root))
            .collect();
        candidates(link, &roots, document.as_deref())
            .into_iter()
            .find(|path| path.is_file())
    }

    /// What the editor asks of a link in its text: to open an address, to say whether a path
    /// is a file, so that it is a link, and to open the file at the line and column that follow
    /// a path.
    pub(super) fn link_event(
        &mut self,
        editor: &Entity<EditorView>,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorEvent::LinkClicked { target } => {
                self.open_editor_link(editor, &target, window, cx);
            }
            EditorEvent::PathLinkProbe { link } => {
                let exists = self.path_link_file(editor, &link, cx).is_some();
                editor.update(cx, |view, cx| {
                    view.set_path_link(&link.path, exists, window, cx);
                });
            }
            EditorEvent::PathLinkClicked { link } => {
                if let Some(path) = self.path_link_file(editor, &link, cx) {
                    self.open_file_at(&path, link.line, link.column, window, cx);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(path: &str) -> PathLink {
        PathLink {
            path: path.to_owned(),
            line: Some(3),
            column: None,
        }
    }

    fn roots() -> Vec<PathBuf> {
        vec![PathBuf::from("/work/a"), PathBuf::from("/work/b")]
    }

    #[test]
    fn a_relative_path_is_tried_from_the_folder_of_the_document_first() {
        let document = Path::new("/work/b/src/lib.rs");
        let tried = candidates(&link("src/main.rs"), &roots(), Some(document));
        assert_eq!(
            tried,
            [
                PathBuf::from("/work/b/src/main.rs"),
                PathBuf::from("/work/a/src/main.rs"),
                PathBuf::from("/work/b/src/src/main.rs"),
            ]
        );
    }

    #[test]
    fn a_path_climbing_out_of_the_document_is_tidied() {
        let document = Path::new("/work/a/docs/guide.md");
        let tried = candidates(
            &link("../src/main.rs"),
            &[PathBuf::from("/work/a")],
            Some(document),
        );
        assert!(tried.contains(&PathBuf::from("/work/src/main.rs")));
        assert!(tried.contains(&PathBuf::from("/work/a/src/main.rs")));
    }

    #[test]
    fn an_absolute_path_is_only_itself() {
        let absolute = if cfg!(windows) {
            "C:/x/y.rs"
        } else {
            "/x/y.rs"
        };
        let tried = candidates(&link(absolute), &roots(), Some(Path::new("/work/a/m.rs")));
        assert_eq!(tried.len(), 1);
        assert!(tried[0].ends_with("y.rs"));
    }

    #[cfg(windows)]
    #[test]
    fn a_path_on_another_machine_is_not_looked_for_unless_the_folder_is_there() {
        for share in [
            r"\\host\share\x.rs",
            r"//host/share/x.rs",
            r"\\.\UNC\host\share\x.rs",
        ] {
            let tried = candidates(&link(share), &roots(), Some(Path::new("C:/work/a/m.rs")));
            assert!(tried.is_empty(), "{share}: {tried:?}");
        }
        let roots = [PathBuf::from(r"\\host\share\proj")];
        let tried = candidates(&link("x.rs"), &roots, None);
        assert_eq!(tried, [PathBuf::from(r"\\host\share\proj\x.rs")]);
    }

    #[test]
    fn a_document_with_no_file_is_looked_for_in_the_folders_alone() {
        assert_eq!(
            candidates(&link("a.rs"), &[PathBuf::from("/work/a")], None),
            [PathBuf::from("/work/a/a.rs")]
        );
        assert_eq!(candidates(&link("a.rs"), &[], None), Vec::<PathBuf>::new());
    }
}
