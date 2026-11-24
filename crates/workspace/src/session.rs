//! The folder and files open when Vireo last closed, reopened at startup.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::group::Shape;
use crate::persist;

const SESSION_FILE: &str = "session.json";

/// What a window had open.
///
/// `files` and `active` list the files as one group, as older versions
/// wrote them and still read them; `groups` says how they were split.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    pub folder: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub active: usize,
    pub groups: Option<Shape<PathBuf>>,
}

fn session_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(SESSION_FILE))
}

impl Session {
    /// A session of `folder` and the files in `groups`.
    pub(crate) fn new(folder: Option<PathBuf>, groups: Option<Shape<PathBuf>>) -> Self {
        let files: Vec<PathBuf> = groups
            .iter()
            .flat_map(Shape::groups)
            .flat_map(|(tabs, _)| tabs.iter().cloned())
            .collect();
        let active = groups
            .as_ref()
            .and_then(Shape::showing)
            .and_then(|showing| files.iter().position(|file| file == showing))
            .unwrap_or(0);
        Self {
            folder,
            files,
            active,
            groups,
        }
    }

    /// How the files are split in groups: as written, or all in one.
    pub(crate) fn shape(&self) -> Shape<PathBuf> {
        self.groups
            .clone()
            .unwrap_or_else(|| Shape::single(self.files.clone(), self.active))
    }

    /// The last session, keeping only what still exists on this machine.
    pub(crate) fn load() -> Option<Self> {
        let text = std::fs::read_to_string(session_path()?).ok()?;
        Self::parse(&text)?.existing(Path::is_dir, Path::is_file)
    }

    fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// The session without the folder or files `is_dir` and `is_file` do
    /// not accept; `None` when nothing is left.
    fn existing(
        self,
        is_dir: impl Fn(&Path) -> bool,
        is_file: impl Fn(&Path) -> bool,
    ) -> Option<Self> {
        let groups = self
            .shape()
            .filter_map(&mut |file: PathBuf| is_file(&file).then_some(file));
        let folder = self.folder.filter(|folder| is_dir(folder));
        (folder.is_some() || groups.is_some()).then(|| Self::new(folder, groups))
    }

    /// Writes the session in the background; remote files are left out
    /// since their host may not be reachable at the next start.
    pub(crate) fn save(&self) {
        let Some(path) = session_path() else {
            return;
        };
        let session = self.local();
        persist::write(path, move || {
            serde_json::to_vec_pretty(&session).map_err(std::io::Error::other)
        });
    }

    /// The session without what lives on a remote host.
    fn local(&self) -> Self {
        let local = |path: &Path| !vireo_remote::is_remote_path(path);
        let groups = self
            .shape()
            .filter_map(&mut |file: PathBuf| local(&file).then_some(file));
        Self::new(self.folder.clone().filter(|folder| local(folder)), groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::{Axis, Branch, GroupIcon, TabGroupColor, TabGroupShape};

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn group(names: &[&str], active: usize, focused: bool) -> Shape<PathBuf> {
        Shape::Group {
            tabs: files(names),
            active,
            focused,
            tab_groups: Vec::new(),
        }
    }

    fn two_groups() -> Shape<PathBuf> {
        Shape::Split {
            axis: Axis::Horizontal,
            children: vec![
                Branch {
                    weight: 1.0,
                    shape: group(&["a.rs", "b.rs"], 0, false),
                },
                Branch {
                    weight: 3.0,
                    shape: group(&["c.rs"], 0, true),
                },
            ],
        }
    }

    #[test]
    fn a_session_without_groups_loads_as_one() {
        let session =
            Session::parse(r#"{ "folder": "/p", "files": ["a.rs", "b.rs", "c.rs"], "active": 1 }"#)
                .expect("an old session");
        assert_eq!(session.groups, None);
        assert_eq!(
            session.shape(),
            Shape::single(files(&["a.rs", "b.rs", "c.rs"]), 1)
        );
    }

    #[test]
    fn groups_are_written_with_the_flat_list_older_versions_read() {
        let session = Session::new(Some(PathBuf::from("/p")), Some(two_groups()));
        assert_eq!(session.files, files(&["a.rs", "b.rs", "c.rs"]));
        // The focused group's active file is the active one.
        assert_eq!(session.active, 2);
        let text = serde_json::to_string(&session).expect("serializes");
        let back = Session::parse(&text).expect("parses");
        assert_eq!(back, session);
        assert_eq!(back.shape(), two_groups());
    }

    fn grouped() -> Shape<PathBuf> {
        Shape::Group {
            tabs: files(&["a.rs", "b.rs", "c.rs"]),
            active: 0,
            focused: true,
            tab_groups: vec![TabGroupShape {
                name: "core".to_owned(),
                color: TabGroupColor::Orange,
                icon: Some(GroupIcon::Terminal),
                collapsed: true,
                locked: true,
                start: 1,
                len: 2,
            }],
        }
    }

    #[test]
    fn tab_groups_are_written_with_the_session() {
        let session = Session::new(None, Some(grouped()));
        let text = serde_json::to_string(&session).expect("serializes");
        let back = Session::parse(&text).expect("parses");
        assert_eq!(back.shape(), grouped());
    }

    #[test]
    fn tab_groups_written_before_icons_and_locks_load_without_them() {
        let session = Session::parse(
            r#"{ "groups": { "kind": "group", "tabs": ["a.rs", "b.rs"], "active": 0, "focused": true,
                "tab_groups": [{ "name": "core", "color": "red", "collapsed": true, "start": 0, "len": 2 }] } }"#,
        )
        .expect("an older session");
        let shape = session.shape();
        let group = &shape.tab_groups()[0][0];
        assert_eq!((group.icon, group.locked), (None, false));
        assert_eq!((group.name.as_str(), group.collapsed), ("core", true));
    }

    #[test]
    fn a_session_written_before_tab_groups_has_none() {
        let session = Session::parse(
            r#"{ "groups": { "kind": "group", "tabs": ["a.rs", "b.rs"], "active": 1, "focused": true } }"#,
        )
        .expect("an older session");
        assert_eq!(session.shape().tab_groups(), [&[][..]]);
    }

    #[test]
    fn a_tab_group_loses_the_files_that_are_gone() {
        let kept = Session::new(None, Some(grouped()))
            .existing(|_| true, |file| file != Path::new("b.rs"))
            .expect("files remain");
        let shape = kept.shape();
        let groups = shape.tab_groups();
        assert_eq!(groups[0].len(), 1);
        assert_eq!((groups[0][0].start, groups[0][0].len), (1, 1));
    }

    #[test]
    fn files_that_are_gone_leave_their_groups() {
        let session = Session::new(None, Some(two_groups()));
        let kept = session
            .existing(|_| true, |file| file != Path::new("c.rs"))
            .expect("files remain");
        let files = files(&["a.rs", "b.rs"]);
        assert_eq!(kept.shape().groups(), [(&files[..], 0)]);
        assert_eq!(kept.files, files);
    }

    /// The same file in two groups, as a split of one tab leaves them.
    fn shown_twice() -> Shape<PathBuf> {
        Shape::Split {
            axis: Axis::Horizontal,
            children: vec![
                Branch {
                    weight: 1.0,
                    shape: group(&["a.rs", "b.rs"], 0, true),
                },
                Branch {
                    weight: 1.0,
                    shape: group(&["a.rs"], 0, false),
                },
            ],
        }
    }

    #[test]
    fn a_file_shown_in_two_groups_is_written_and_read_back_in_both() {
        let session = Session::new(Some(PathBuf::from("/p")), Some(shown_twice()));
        let text = serde_json::to_string(&session).expect("serializes");
        let back = Session::parse(&text).expect("parses");
        assert_eq!(back, session);
        assert_eq!(back.shape(), shown_twice());
        // The flat list older versions read has the file once for each view.
        assert_eq!(back.files, files(&["a.rs", "b.rs", "a.rs"]));
        // The file the focused group shows is the active one.
        assert_eq!(back.active, 0);
    }

    #[test]
    fn a_file_that_is_gone_leaves_every_group_that_showed_it() {
        let session = Session::new(None, Some(shown_twice()));
        let kept = session
            .clone()
            .existing(|_| true, |file| file != Path::new("a.rs"))
            .expect("a file remains");
        let remaining = files(&["b.rs"]);
        assert_eq!(kept.shape().groups(), [(&remaining[..], 0)]);
        let both = session.existing(|_| true, |_| true).expect("files remain");
        assert_eq!(both.shape(), shown_twice());
    }

    #[test]
    fn remote_files_are_left_out_of_every_view_of_them() {
        let remote = vireo_remote::root_for("box").join("a.rs");
        let shape = Shape::Split {
            axis: Axis::Horizontal,
            children: vec![
                Branch {
                    weight: 1.0,
                    shape: Shape::Group {
                        tabs: vec![remote.clone(), PathBuf::from("b.rs")],
                        active: 0,
                        focused: true,
                        tab_groups: Vec::new(),
                    },
                },
                Branch {
                    weight: 1.0,
                    shape: Shape::Group {
                        tabs: vec![remote],
                        active: 0,
                        focused: false,
                        tab_groups: Vec::new(),
                    },
                },
            ],
        };
        let local = Session::new(None, Some(shape)).local();
        assert_eq!(local.files, files(&["b.rs"]));
    }
    #[test]
    fn a_session_with_nothing_left_is_not_one() {
        let session = Session::new(Some(PathBuf::from("/p")), Some(two_groups()));
        assert!(session.clone().existing(|_| false, |_| false).is_none());
        let folder_only = session.existing(|_| true, |_| false).expect("the folder");
        assert_eq!(folder_only.folder, Some(PathBuf::from("/p")));
        assert_eq!(folder_only.files, Vec::<PathBuf>::new());
    }

    #[test]
    fn an_old_session_prunes_like_a_new_one() {
        let session = Session::parse(r#"{ "files": ["a.rs", "b.rs"], "active": 1 }"#)
            .expect("an old session")
            .existing(|_| true, |file| file != Path::new("b.rs"))
            .expect("a file remains");
        assert_eq!(session.files, files(&["a.rs"]));
        assert_eq!(session.active, 0);
    }
}
