//! The two settings files the tab edits and what it knows of each.

use std::path::{Path, PathBuf};

use crate::settings::document::Document;
use crate::settings::layers::{LINKED, folder_settings_path, is_linked, read_folder_file};
use crate::settings::settings_path;

/// Which of the two settings files a view edits: the user's, or the open
/// folder's, which overrides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// `settings.json` in the configuration folder.
    User,
    /// `.vireo/settings.json` in the open folder.
    Folder,
}

impl Target {
    /// Both, the user's first.
    pub(super) const ALL: [Self; 2] = [Self::User, Self::Folder];

    /// The file as the tab names it.
    pub(crate) fn file_name(self) -> &'static str {
        match self {
            Self::User => "settings.json",
            Self::Folder => ".vireo/settings.json",
        }
    }

    /// Where the file is, given the folder that is open.
    pub(super) fn path(self, folder: Option<&Path>) -> Option<PathBuf> {
        match self {
            Self::User => settings_path(),
            Self::Folder => folder.map(folder_settings_path),
        }
    }

    /// The file's text, when there is a file.
    pub(super) fn read(self, folder: Option<&Path>) -> Option<String> {
        let path = self.path(folder)?;
        match self {
            Self::User => std::fs::read_to_string(path).ok(),
            Self::Folder => read_folder_file(&path),
        }
    }
}

/// Why the controls cannot be used.
pub(super) enum Notice {
    /// The file does not parse.
    Broken(String),
    /// An editor tab holds changes to the file that are not saved.
    Unsaved,
    /// Writing the file failed.
    WriteFailed(String),
}

impl Notice {
    /// Whether changes would be lost or refused.
    pub(super) fn locks(&self) -> bool {
        !matches!(self, Self::WriteFailed(_))
    }
}

/// What the tab knows of one settings file.
pub(super) struct FileState {
    pub(super) document: Document,
    /// The file as last read or written; `None` while there is none.
    pub(super) known: Option<String>,
    pub(super) problem: Option<String>,
    pub(super) write_failure: Option<String>,
    /// An editor tab holds unsaved changes to the file.
    pub(super) unsaved: bool,
}

impl FileState {
    pub(super) fn new(target: Target) -> Self {
        Self {
            document: Self::empty(target),
            known: None,
            problem: None,
            write_failure: None,
            unsaved: false,
        }
    }

    fn empty(target: Target) -> Document {
        match target {
            Target::User => Document::default(),
            Target::Folder => Document::parse_folder("").unwrap_or_default(),
        }
    }

    /// Takes `text`, the file as it is now, in. A file that does not parse
    /// is left as it is and reported by [`notice`](Self::notice).
    pub(super) fn load(&mut self, target: Target, text: Option<String>) {
        let parsed = match target {
            Target::User => Document::parse(text.as_deref().unwrap_or_default()),
            Target::Folder => Document::parse_folder(text.as_deref().unwrap_or_default()),
        };
        match parsed {
            Ok(document) => {
                self.document = document;
                self.problem = None;
            }
            Err(err) => self.problem = Some(err),
        }
        self.known = text;
    }

    /// What keeps the controls from being used on this file, if anything.
    pub(super) fn notice(&self) -> Option<Notice> {
        if let Some(problem) = &self.problem {
            return Some(Notice::Broken(problem.clone()));
        }
        if self.unsaved {
            return Some(Notice::Unsaved);
        }
        self.write_failure.clone().map(Notice::WriteFailed)
    }

    /// Whether the document holds nothing, as a file that is not there.
    fn is_blank(&self, target: Target) -> bool {
        self.document.to_text() == Self::empty(target).to_text()
    }

    /// Writes the document to `path`, which is made when there is none;
    /// returns the text written, unless nothing differs from the file.
    pub(super) fn write(&mut self, target: Target, path: &Path) -> Option<String> {
        let text = self.document.to_text();
        let unchanged = match &self.known {
            Some(known) => *known == text,
            None => self.is_blank(target),
        };
        if unchanged {
            return None;
        }
        let result = if target == Target::Folder && is_linked(path) {
            Err(LINKED.to_owned())
        } else {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, &text))
                .map_err(|err| err.to_string())
        };
        match result {
            Ok(()) => {
                self.write_failure = None;
                self.known = Some(text.clone());
                Some(text)
            }
            Err(err) => {
                self.write_failure = Some(err);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_blank_and_is_not_made_by_a_change_that_leaves_it_so() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join(".vireo").join("settings.json");
        let mut state = FileState::new(Target::Folder);
        assert_eq!(state.write(Target::Folder, &path), None);
        assert!(!path.exists());
    }

    #[test]
    fn writing_makes_the_folder_and_the_file_and_remembers_the_text() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join(".vireo").join("settings.json");
        let mut state = FileState::new(Target::Folder);
        state.load(Target::Folder, None);
        let spec = crate::settings::catalogue::spec("editor.tab_size").expect("listed");
        state.document.set(spec, &serde_json::json!(4));
        let text = state.write(Target::Folder, &path).expect("written");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), text);
        assert_eq!(state.known.as_deref(), Some(text.as_str()));
        // Nothing differs now.
        assert_eq!(state.write(Target::Folder, &path), None);
    }

    #[test]
    fn a_file_that_does_not_parse_keeps_the_document_and_locks_the_controls() {
        let mut state = FileState::new(Target::User);
        state.load(Target::User, Some("{ \"editor\": ".to_owned()));
        assert!(state.notice().is_some_and(|notice| notice.locks()));
        state.load(Target::User, Some("{}".to_owned()));
        assert!(state.notice().is_none());
        state.unsaved = true;
        assert!(matches!(state.notice(), Some(Notice::Unsaved)));
    }

    #[test]
    fn the_folders_file_lives_in_the_vireo_folder() {
        let root = Path::new("project");
        assert_eq!(
            Target::Folder.path(Some(root)),
            Some(root.join(".vireo").join("settings.json"))
        );
        assert_eq!(Target::Folder.path(None), None);
        assert_eq!(Target::Folder.file_name(), ".vireo/settings.json");
    }
}
