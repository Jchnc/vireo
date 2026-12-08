//! The windows open when Vireo last closed, reopened at startup: each
//! with its folder, files, how they were split and how the window was laid
//! out.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vireo_scratchpad::ItemRef;

use crate::chirp::{Owner, Snapshot, Vault};
use crate::group::Shape;
use crate::persist;
use crate::view_state::Layout;

const SESSION_FILE: &str = "session.json";

/// A tab that shows no file, which the next start opens again where it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "page", rename_all = "snake_case")]
pub(crate) enum Page {
    /// A web page, by its address.
    Browser { url: String },
    /// A todo list or a drawing of the scratchpad.
    Scratch(ItemRef),
    /// A request tab, with the request as it stood and where it is saved.
    Request(Box<Snapshot>),
    /// A page an extension fills.
    Surface(SurfaceSnapshot),
}

/// What a page of an extension keeps for the next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SurfaceSnapshot {
    /// The extension the page is of.
    pub extension: String,
    /// The id of the page. Not named `page`, which the tag of [`Page`] is.
    pub id: String,
    /// The instance, which is the path of the file for a page that edits one.
    pub instance: Option<String>,
    /// What the tab was called.
    pub title: String,
    /// Whether the instance is a file the page edits.
    pub document: bool,
    /// Whether the tab shows a web page, which a script may have written.
    #[serde(default)]
    pub web: bool,
}

/// What starts the name a page has among the files of the groups.
const PAGE_PREFIX: &str = "vireo-page:";

/// The name that stands for the page number `index` of a session among the files of its groups,
/// so that the groups keep the place of the tab, and an empty group is not lost.
pub(crate) fn page_marker(index: usize) -> PathBuf {
    PathBuf::from(format!("{PAGE_PREFIX}{index}"))
}

/// Which page `path` stands for, when it is the name of one.
pub(crate) fn page_index(path: &Path) -> Option<usize> {
    path.to_str()?.strip_prefix(PAGE_PREFIX)?.parse().ok()
}

/// What a window had open.
///
/// `files` and `active` list the files as one group, as older versions
/// wrote them and still read them; `groups` says how they were split, with
/// the tabs that are not files named by [`page_marker`] and listed in `pages`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    /// The folder of the window, or the first of its folders.
    pub folder: Option<PathBuf>,
    /// The folders after the first, for a window of several.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more_folders: Vec<PathBuf>,
    /// The workspace file the folders came from or were saved to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub active: usize,
    pub groups: Option<Shape<PathBuf>>,
    /// The tabs that are not files, as the markers in `groups` number them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Page>,
    /// How the window was laid out, when it was recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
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
            .flat_map(|(tabs, _)| tabs.iter().filter(|tab| page_index(tab).is_none()).cloned())
            .collect();
        let active = groups
            .as_ref()
            .and_then(Shape::showing)
            .and_then(|showing| files.iter().position(|file| file == showing))
            .unwrap_or(0);
        Self {
            folder,
            more_folders: Vec::new(),
            workspace: None,
            files,
            active,
            groups,
            pages: Vec::new(),
            layout: None,
        }
    }

    /// The session with `folders` after its first folder.
    pub(crate) fn with_more_folders(self, folders: Vec<PathBuf>) -> Self {
        Self {
            more_folders: folders,
            ..self
        }
    }

    /// The session with the workspace file its folders are kept in.
    pub(crate) fn with_workspace(self, workspace: Option<PathBuf>) -> Self {
        Self { workspace, ..self }
    }

    /// Every folder of the window, in order.
    pub(crate) fn folders(&self) -> impl Iterator<Item = &Path> {
        self.folder
            .iter()
            .chain(&self.more_folders)
            .map(PathBuf::as_path)
    }

    /// Whether the window shows `folder` and nothing else of the kind: one
    /// folder, not kept in a workspace file.
    pub(crate) fn is_only(&self, folder: &Path) -> bool {
        self.folder.as_deref() == Some(folder)
            && self.more_folders.is_empty()
            && self.workspace.is_none()
    }

    /// The session with the tabs that are not files, which the markers in its groups number.
    pub(crate) fn with_pages(self, pages: Vec<Page>) -> Self {
        Self { pages, ..self }
    }

    /// The session with the window laid out as `layout`.
    pub(crate) fn with_layout(self, layout: Layout) -> Self {
        Self {
            layout: Some(layout),
            ..self
        }
    }

    /// Whether the window had nothing open, so there is nothing to bring back.
    pub(crate) fn is_empty(&self) -> bool {
        self.folder.is_none()
            && self.workspace.is_none()
            && self.files.is_empty()
            && self.pages.is_empty()
    }

    /// How the files are split in groups: as written, or all in one.
    pub(crate) fn shape(&self) -> Shape<PathBuf> {
        self.groups
            .clone()
            .unwrap_or_else(|| Shape::single(self.files.clone(), self.active))
    }

    /// The session without the folder or files `is_dir` and `is_file` do
    /// not accept; `None` when nothing is left.
    fn existing(
        self,
        is_dir: impl Fn(&Path) -> bool,
        is_file: impl Fn(&Path) -> bool,
    ) -> Option<Self> {
        let groups = self.shape().filter_map(&mut |file: PathBuf| {
            (page_index(&file).is_some() || is_file(&file)).then_some(file)
        });
        let mut folders = self.folder.into_iter().chain(self.more_folders);
        let first = folders.by_ref().find(|folder| is_dir(folder));
        let more_folders: Vec<PathBuf> = folders.filter(|folder| is_dir(folder)).collect();
        let workspace = self.workspace.filter(|file| is_file(file));
        (first.is_some() || workspace.is_some() || groups.is_some()).then(|| Self {
            layout: self.layout,
            pages: self.pages,
            more_folders,
            workspace,
            ..Self::new(first, groups)
        })
    }

    /// The session without the folders of remote hosts, which a connection has to come before.
    /// The tabs of their files stay: they come back as pages that wait for their host.
    fn local(&self) -> Self {
        let local = |path: &Path| !vireo_remote::is_remote_path(path);
        // A page that edits a file of a host is no more there than the file is: it would be read
        // from a disk that has no such path, before anything is connected.
        let on_host = |index: usize| match self.pages.get(index) {
            Some(Page::Surface(page)) => {
                page.document
                    && page
                        .instance
                        .as_deref()
                        .is_some_and(|file| !local(Path::new(file)))
            }
            _ => false,
        };
        let groups = self
            .shape()
            .filter_map(&mut |file: PathBuf| match page_index(&file) {
                Some(index) => (!on_host(index)).then_some(file),
                None => Some(file),
            });
        Self {
            layout: self.layout.clone().map(Layout::without_remote_folders),
            more_folders: self
                .more_folders
                .iter()
                .filter(|folder| local(folder))
                .cloned()
                .collect(),
            workspace: self.workspace.clone().filter(|file| local(file)),
            pages: self.pages.clone(),
            ..Self::new(self.folder.clone().filter(|folder| local(folder)), groups)
        }
    }
}

/// The sessions of all the windows, in the order they were opened.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Sessions {
    pub windows: Vec<Session>,
}

/// The two shapes of the file: one list of windows, or the single session
/// older versions wrote for their one window.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Windows { windows: Vec<Session> },
    One(Box<Session>),
}

impl Sessions {
    /// The windows of the last run, keeping only what still exists on
    /// this machine.
    pub(crate) fn load() -> Self {
        let text = session_path().and_then(|path| std::fs::read_to_string(path).ok());
        let Some(mut sessions) = text.and_then(|text| Self::parse(&text)) else {
            return Self::default();
        };
        // The secrets of the request tabs are in the keychain, with placeholders in the file;
        // those an older version left in it are moved there.
        let vault = Vault::system();
        let moved = sessions.reveal(&vault);
        // A path of a host is never asked of the disk: the system would look for a server.
        let sessions = sessions.existing(
            |dir| !vireo_remote::is_remote_path(dir) && dir.is_dir(),
            |file| vireo_remote::is_remote_path(file) || file.is_file(),
        );
        if moved {
            sessions.save();
        }
        sessions
    }

    /// The request tabs of the windows.
    fn snapshots_mut(&mut self) -> impl Iterator<Item = &mut Snapshot> {
        self.windows
            .iter_mut()
            .flat_map(|session| session.pages.iter_mut())
            .filter_map(|page| match page {
                Page::Request(snapshot) => Some(&mut **snapshot),
                _ => None,
            })
    }

    /// Puts back the secrets of the request tabs from the keychain, which the file holds
    /// placeholders for. Whether it held any in plain text, which are to be moved there.
    fn reveal(&mut self, vault: &Vault) -> bool {
        let ids: Vec<String> = self
            .snapshots_mut()
            .flat_map(|snapshot| snapshot.secret_ids())
            .collect();
        let mut lookup = vault.lookup(&Owner::Session, &ids);
        let mut plain = false;
        for snapshot in self.snapshots_mut() {
            plain |= snapshot.holds_secret();
            snapshot.reveal(&mut lookup);
        }
        plain
    }

    /// The sessions with the secrets of the request tabs kept in the keychain, and what stands
    /// for them in their place. A secret nobody needs any more is forgotten. A secret the
    /// keychain refuses is left out rather than written in plain text.
    fn sealed(mut self, vault: &Vault) -> Self {
        let mut ids = std::collections::HashSet::new();
        for snapshot in self.snapshots_mut() {
            snapshot.conceal(
                &mut |secret| vault.keep(&Owner::Session, secret),
                &mut |id| vault.get(id).map(|secret| secret.to_string()),
            );
            ids.extend(snapshot.secret_ids());
        }
        vault.needs(&Owner::Session, ids);
        self
    }

    fn parse(text: &str) -> Option<Self> {
        let windows = match serde_json::from_str(text).ok()? {
            Stored::Windows { windows } => windows,
            Stored::One(session) => vec![*session],
        };
        Some(Self { windows })
    }

    /// The sessions without the folders and files `is_dir` and `is_file`
    /// do not accept; a window with nothing left is dropped.
    fn existing(self, is_dir: impl Fn(&Path) -> bool, is_file: impl Fn(&Path) -> bool) -> Self {
        Self {
            windows: self
                .windows
                .into_iter()
                .filter_map(|session| session.existing(&is_dir, &is_file))
                .collect(),
        }
    }

    /// Writes the sessions in the background. Windows with nothing open
    /// are left out, and so are the folders on a remote host, since its
    /// host may not be reachable at the next start.
    pub(crate) fn save(&self) {
        let Some(path) = session_path() else {
            return;
        };
        let sessions = self.local();
        persist::write(path, move || {
            // The secrets go to the keychain on the thread that writes, which may wait for it.
            let sealed = sessions.sealed(&Vault::system());
            serde_json::to_vec_pretty(&sealed).map_err(std::io::Error::other)
        });
    }

    /// The sessions as `save` writes them.
    fn local(&self) -> Self {
        Self {
            windows: self
                .windows
                .iter()
                .map(Session::local)
                .filter(|session| !session.is_empty())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::{Axis, Branch, GroupIcon, TabGroupColor, TabGroupShape};

    #[test]
    fn the_page_of_an_extension_is_saved_and_read_back_whole() {
        let page = Page::Surface(SurfaceSnapshot {
            extension: "acme.board".to_owned(),
            id: "acme.board.main".to_owned(),
            instance: Some("C:/work/a.board.json".to_owned()),
            title: "a".to_owned(),
            document: true,
            web: true,
        });
        let text = serde_json::to_string(&page).expect("serializes");
        // One `page` key: the tag. A field of the same name would be written twice.
        assert_eq!(text.matches("\"page\"").count(), 1, "{text}");
        assert_eq!(serde_json::from_str::<Page>(&text).expect("reads"), page);
    }

    #[test]
    fn a_page_saved_before_web_pages_were_kept_reads_as_not_web() {
        let old = r#"{"page":"surface","extension":"a","id":"a.b","instance":null,"title":"t","document":false}"#;
        let Ok(Page::Surface(surface)) = serde_json::from_str::<Page>(old) else {
            panic!("reads");
        };
        assert!(!surface.web);
    }

    fn parse_one(text: &str) -> Option<Session> {
        serde_json::from_str(text).ok()
    }

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn group(names: &[&str], active: usize, focused: bool) -> Shape<PathBuf> {
        Shape::Group {
            tabs: files(names),
            active,
            focused,
            tab_groups: Vec::new(),
            pinned: 0,
        }
    }

    fn folders_of(session: &Session) -> Vec<&Path> {
        session.folders().collect()
    }

    /// Windows of which the first has a request tab that signs in.
    fn signed_in_sessions() -> Sessions {
        let mut request = vireo_chirp::Request::get("https://api.test/x");
        request
            .headers
            .push(vireo_chirp::Header::new("Authorization", "Bearer tok-1"));
        let snapshot = Snapshot {
            baseline: request.clone(),
            request,
            saved_as: None,
            title: None,
            hidden: Vec::new(),
        };
        let session = Session::new(Some(PathBuf::from("/w/api")), None)
            .with_pages(vec![Page::Request(Box::new(snapshot))]);
        Sessions {
            windows: vec![session],
        }
    }

    #[test]
    fn the_request_tabs_are_written_without_their_secrets_and_read_with_them() {
        use vireo_remote::{CredentialStore, MemoryStore};

        let store = std::sync::Arc::new(MemoryStore::new());
        let vault = Vault::in_store(store.clone());
        let plain = signed_in_sessions();

        let written = serde_json::to_string(&plain.clone().sealed(&vault)).unwrap();
        assert!(!written.contains("tok-1"), "{written}");
        assert!(written.contains("vireo-secret:"), "{written}");

        // The next run reads the file, and the keychain gives the secrets back.
        let mut read = Sessions::parse(&written).unwrap();
        let next = Vault::in_store(store.clone());
        assert!(!read.reveal(&next), "nothing was left in plain text");
        assert_eq!(read, plain);

        // A file an older version wrote has the secret in it: it is to be moved.
        let mut old = plain.clone();
        assert!(old.reveal(&next));

        // With no tab needing it any more the secret is forgotten.
        let id = vireo_chirp::secrets::ids_in(&written).remove(0);
        assert!(store.get("vireo-chirp", &id).is_some());
        Sessions::default().sealed(&next);
        assert_eq!(store.get("vireo-chirp", &id), None);
    }

    #[test]
    fn a_value_marked_after_the_file_was_read_is_not_kept_in_the_baseline_either() {
        use vireo_remote::MemoryStore;

        let store = std::sync::Arc::new(MemoryStore::new());
        let vault = Vault::in_store(store);
        // The file has the value in plain text; the tab has marked it since.
        let mut file = vireo_chirp::Request::get("https://api.test/x");
        file.method = "POST".to_owned();
        file.body = "note=moonlight&n=1".to_owned();
        let id = vault.keep(&Owner::Session, "moonlight").unwrap();
        let mut request = file.clone();
        request.body = format!("note={}&n=1", vireo_chirp::secrets::placeholder(&id));
        let snapshot = Snapshot {
            request,
            baseline: file,
            saved_as: None,
            title: None,
            hidden: Vec::new(),
        };
        let plain = Sessions {
            windows: vec![
                Session::new(Some(PathBuf::from("/w/api")), None)
                    .with_pages(vec![Page::Request(Box::new(snapshot))]),
            ],
        };

        let written = serde_json::to_string(&plain.clone().sealed(&vault)).unwrap();
        assert!(!written.contains("moonlight"), "{written}");

        // The next start has the baseline as the file had it, so the tab still shows changed.
        let mut read = Sessions::parse(&written).unwrap();
        assert!(!read.reveal(&vault));
        assert_eq!(read, plain);
    }

    #[test]
    fn a_window_of_several_folders_keeps_them_in_order_with_its_workspace_file() {
        let session = Session::new(Some(PathBuf::from("/w/api")), None)
            .with_more_folders(files(&["/w/web", "/w/docs"]))
            .with_workspace(Some(PathBuf::from("/w/shop.vireo-workspace")));

        let text = serde_json::to_string(&session).expect("written");
        let read = parse_one(&text).expect("read");

        assert_eq!(read, session);
        assert_eq!(
            folders_of(&read),
            [
                Path::new("/w/api"),
                Path::new("/w/web"),
                Path::new("/w/docs")
            ]
        );
        assert_eq!(
            read.workspace.as_deref(),
            Some(Path::new("/w/shop.vireo-workspace"))
        );
    }

    #[test]
    fn a_session_of_one_folder_is_written_as_it_always_was() {
        let session = Session::new(Some(PathBuf::from("/w/api")), None);

        let text = serde_json::to_string(&session).expect("written");

        assert!(!text.contains("more_folders"), "{text}");
        assert!(!text.contains("workspace"), "{text}");
        // And a session an older version wrote has one folder and no workspace.
        let old = parse_one(r#"{ "folder": "/w/api", "files": [] }"#).expect("read");
        assert_eq!(folders_of(&old), [Path::new("/w/api")]);
        assert_eq!(old.workspace, None);
    }

    #[test]
    fn only_a_window_with_just_the_folder_is_showing_it() {
        let single = Session::new(Some(PathBuf::from("/w/api")), None);
        let several = single.clone().with_more_folders(files(&["/w/web"]));
        let saved = single
            .clone()
            .with_workspace(Some(PathBuf::from("/w/a.vireo-workspace")));

        assert!(single.is_only(Path::new("/w/api")));
        assert!(!single.is_only(Path::new("/w/web")));
        assert!(!several.is_only(Path::new("/w/api")));
        assert!(!saved.is_only(Path::new("/w/api")));
    }

    #[test]
    fn folders_and_workspace_files_that_are_gone_are_dropped_and_the_next_folder_leads() {
        let session = Session::new(Some(PathBuf::from("/gone")), None)
            .with_more_folders(files(&["/w/web", "/gone/too", "/w/docs"]))
            .with_workspace(Some(PathBuf::from("/gone/a.vireo-workspace")));

        let kept = session
            .clone()
            .existing(|dir| dir.starts_with("/w"), |file| file.starts_with("/w"))
            .expect("folders remain");

        assert_eq!(
            folders_of(&kept),
            [Path::new("/w/web"), Path::new("/w/docs")]
        );
        assert_eq!(kept.workspace, None);
        // With nothing left there is no window to bring back.
        assert!(session.existing(|_| false, |_| false).is_none());
    }

    #[test]
    fn a_workspace_file_alone_is_something_to_bring_back() {
        let session =
            Session::default().with_workspace(Some(PathBuf::from("/w/a.vireo-workspace")));

        assert!(!session.is_empty());
        assert!(session.clone().existing(|_| false, |_| true).is_some());
    }

    #[test]
    fn what_lives_on_a_remote_host_is_left_out_of_the_folders_too() {
        let remote = vireo_remote::root_for("box").join("srv");
        let session =
            Session::new(Some(PathBuf::from("/w/api")), None).with_more_folders(vec![remote]);

        let local = session.local();

        assert_eq!(folders_of(&local), [Path::new("/w/api")]);
    }

    #[test]
    fn a_page_that_edits_a_file_of_a_host_is_left_out_of_the_session() {
        let surface = |instance: PathBuf| {
            Page::Surface(SurfaceSnapshot {
                extension: "acme.board".to_owned(),
                id: "acme.board.main".to_owned(),
                instance: Some(instance.display().to_string()),
                title: "plan".to_owned(),
                document: true,
                web: false,
            })
        };
        let host = vireo_remote::root_for("box")
            .join("srv")
            .join("plan.board.json");
        let session = Session::new(
            None,
            Some(Shape::single(vec![page_marker(0), page_marker(1)], 0)),
        )
        .with_pages(vec![
            surface(PathBuf::from("/w/plan.board.json")),
            surface(host),
        ]);

        let local = session.local();

        assert_eq!(local.shape().groups()[0].0, [page_marker(0)].as_slice());
    }

    #[test]
    fn what_a_layout_keeps_of_folders_on_a_host_is_left_out_of_the_session() {
        use crate::view_state::FolderLayout;
        let record = |root: PathBuf| FolderLayout {
            root,
            open: vec![PathBuf::from("src")],
            ..FolderLayout::default()
        };
        let layout = Layout {
            folders: vec![
                record(PathBuf::from("/w/api")),
                record(vireo_remote::root_for("box").join("srv")),
            ],
            ..Layout::default()
        };
        let session = Session::new(Some(PathBuf::from("/w/api")), None).with_layout(layout);

        let kept = session.local().layout.expect("the layout stays").folders;

        assert_eq!(kept, [record(PathBuf::from("/w/api"))]);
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
            parse_one(r#"{ "folder": "/p", "files": ["a.rs", "b.rs", "c.rs"], "active": 1 }"#)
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
        let back = parse_one(&text).expect("parses");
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
            pinned: 0,
        }
    }

    #[test]
    fn tab_groups_are_written_with_the_session() {
        let session = Session::new(None, Some(grouped()));
        let text = serde_json::to_string(&session).expect("serializes");
        let back = parse_one(&text).expect("parses");
        assert_eq!(back.shape(), grouped());
    }

    #[test]
    fn tab_groups_written_before_icons_and_locks_load_without_them() {
        let session = parse_one(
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
        let session = parse_one(
            r#"{ "groups": { "kind": "group", "tabs": ["a.rs", "b.rs"], "active": 1, "focused": true } }"#,
        )
        .expect("an older session");
        assert_eq!(session.shape().tab_groups(), [&[][..]]);
    }

    /// A group of a file, a web page and a todo list, the page showing.
    fn with_pages() -> Session {
        let markers = [page_marker(0), page_marker(1)];
        let shape = Shape::Group {
            tabs: vec![
                PathBuf::from("a.rs"),
                markers[0].clone(),
                markers[1].clone(),
            ],
            active: 1,
            focused: true,
            tab_groups: Vec::new(),
            pinned: 0,
        };
        Session::new(Some(PathBuf::from("/p")), Some(shape)).with_pages(vec![
            Page::Browser {
                url: "https://example.com/".to_owned(),
            },
            Page::Scratch(ItemRef {
                scope: vireo_scratchpad::Scope::Global,
                kind: vireo_scratchpad::Kind::Todo,
                file: "groceries.json".to_owned(),
            }),
        ])
    }

    #[test]
    fn web_pages_and_scratchpad_tabs_are_written_with_the_session() {
        let session = with_pages();
        // The flat list that older versions read has the files only.
        assert_eq!(session.files, files(&["a.rs"]));
        let text = serde_json::to_string(&session).expect("serializes");
        assert!(text.contains(r#""page":"browser""#), "{text}");
        assert!(text.contains(r#""kind":"todo""#), "{text}");
        let back = parse_one(&text).expect("parses");
        assert_eq!(back, session);
        assert_eq!(back.pages.len(), 2);
    }

    #[test]
    fn a_session_written_before_pages_has_none() {
        let session = parse_one(r#"{ "folder": "/p", "files": ["a.rs"], "active": 0 }"#)
            .expect("an older session");
        assert_eq!(session.pages, []);
        let text = serde_json::to_string(&session).expect("serializes");
        assert!(!text.contains("pages"), "{text}");
    }

    #[test]
    fn a_marker_stands_for_a_page_and_a_file_for_itself() {
        assert_eq!(page_index(&page_marker(3)), Some(3));
        assert_eq!(page_index(Path::new("a.rs")), None);
        assert_eq!(page_index(Path::new("vireo-page:x")), None);
    }

    #[test]
    fn pages_stay_when_the_files_around_them_are_gone() {
        let kept = with_pages()
            .existing(|_| true, |_| false)
            .expect("the pages remain");
        assert_eq!(kept.pages.len(), 2);
        let shape = kept.shape();
        assert_eq!(
            shape.groups()[0].0,
            [page_marker(0), page_marker(1)].as_slice()
        );
        // The page that was showing still is.
        assert_eq!(shape.groups()[0].1, 0);
    }

    #[test]
    fn a_window_with_only_a_page_is_not_empty() {
        let only =
            Session::new(None, Some(Shape::single(vec![page_marker(0)], 0))).with_pages(vec![
                Page::Browser {
                    url: "https://example.com/".to_owned(),
                },
            ]);
        assert!(!only.is_empty());
        assert_eq!(only.local().pages.len(), 1);
        assert!(Session::default().is_empty());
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
        let back = parse_one(&text).expect("parses");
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
    fn the_tabs_of_files_on_a_host_stay_in_every_view_of_them() {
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
                        pinned: 0,
                    },
                },
                Branch {
                    weight: 1.0,
                    shape: Shape::Group {
                        tabs: vec![remote],
                        active: 0,
                        focused: false,
                        tab_groups: Vec::new(),
                        pinned: 0,
                    },
                },
            ],
        };
        let local = Session::new(None, Some(shape)).local();
        let remote = vireo_remote::root_for("box").join("a.rs");
        assert_eq!(
            local.files,
            [remote.clone(), PathBuf::from("b.rs"), remote.clone()]
        );
        let groups = local.shape();
        let tabs: Vec<&[PathBuf]> = groups.groups().into_iter().map(|(tabs, _)| tabs).collect();
        assert_eq!(
            tabs,
            [&[remote.clone(), PathBuf::from("b.rs")][..], &[remote][..]]
        );
    }

    #[test]
    fn a_window_of_a_host_comes_back_as_its_tabs_without_the_folder() {
        let box_root = vireo_remote::root_for("box");
        let file = box_root.join("srv").join("main.rs");
        let session = Session::new(
            Some(box_root.join("srv")),
            Some(Shape::single(
                vec![file.clone(), PathBuf::from("/w/b.rs")],
                0,
            )),
        )
        .with_more_folders(vec![box_root.join("etc")]);
        let sessions = Sessions {
            windows: vec![session],
        };

        // Written, read again and pruned as a start does: the folders are gone, the tab is not,
        // and the path of the host is never asked of the disk.
        let written = serde_json::to_string(&sessions.local()).expect("serializes");
        let read = Sessions::parse(&written).expect("parses");
        let kept = read.existing(
            |dir| !vireo_remote::is_remote_path(dir),
            |file| vireo_remote::is_remote_path(file) || file.starts_with("/w"),
        );

        assert_eq!(kept.windows.len(), 1);
        assert_eq!(kept.windows[0].folder, None);
        assert_eq!(kept.windows[0].more_folders, Vec::<PathBuf>::new());
        assert_eq!(kept.windows[0].files, [file, PathBuf::from("/w/b.rs")]);
    }

    #[test]
    fn a_window_with_only_the_tab_of_a_host_is_not_empty() {
        let file = vireo_remote::root_for("box").join("a.rs");
        let sessions = Sessions {
            windows: vec![Session::new(
                Some(vireo_remote::root_for("box")),
                Some(Shape::single(vec![file.clone()], 0)),
            )],
        };
        let local = sessions.local();
        assert_eq!(local.windows.len(), 1);
        assert_eq!(local.windows[0].files, [file]);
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
        let session = parse_one(r#"{ "files": ["a.rs", "b.rs"], "active": 1 }"#)
            .expect("an old session")
            .existing(|_| true, |file| file != Path::new("b.rs"))
            .expect("a file remains");
        assert_eq!(session.files, files(&["a.rs"]));
        assert_eq!(session.active, 0);
    }

    fn window(folder: &str, names: &[&str]) -> Session {
        Session::new(Some(PathBuf::from(folder)), Some(group(names, 0, true)))
    }

    fn three_windows() -> Sessions {
        Sessions {
            windows: vec![
                window("/work/api", &["a.rs"]),
                window("/work/web", &["b.rs", "c.rs"]),
                Session::new(None, None),
            ],
        }
    }

    #[test]
    fn the_windows_are_written_in_order_and_read_back() {
        let sessions = Sessions {
            windows: three_windows().windows.into_iter().take(2).collect(),
        };
        let text = serde_json::to_string(&sessions).expect("serializes");
        assert_eq!(Sessions::parse(&text), Some(sessions));
    }

    #[test]
    fn the_session_an_older_version_wrote_is_one_window() {
        let sessions =
            Sessions::parse(r#"{ "folder": "/p", "files": ["a.rs", "b.rs"], "active": 1 }"#)
                .expect("an old session");
        assert_eq!(sessions.windows.len(), 1);
        assert_eq!(sessions.windows[0].folder, Some(PathBuf::from("/p")));
        assert_eq!(sessions.windows[0].active, 1);
    }

    #[test]
    fn text_that_is_not_a_session_reads_as_none() {
        assert_eq!(Sessions::parse("not json"), None);
        // An empty object is a window with nothing open.
        assert_eq!(
            Sessions::parse("{}"),
            Some(Sessions {
                windows: vec![Session::default()]
            })
        );
    }

    #[test]
    fn a_window_with_nothing_open_is_not_written() {
        let local = three_windows().local();
        assert_eq!(local.windows.len(), 2);
        assert!(local.windows.iter().all(|session| !session.is_empty()));
    }

    #[test]
    fn a_window_that_loses_all_it_had_is_dropped_on_load() {
        let kept = three_windows().existing(
            |folder| folder == Path::new("/work/web"),
            |file| file == Path::new("c.rs"),
        );
        assert_eq!(kept.windows.len(), 1);
        assert_eq!(kept.windows[0].folder, Some(PathBuf::from("/work/web")));
        assert_eq!(kept.windows[0].files, files(&["c.rs"]));
    }

    #[test]
    fn what_lives_on_a_remote_host_is_left_out_of_every_window() {
        let remote = vireo_remote::root_for("box");
        let sessions = Sessions {
            windows: vec![
                Session::new(Some(remote.clone()), Some(group(&[], 0, true))),
                window("/work/api", &["a.rs"]),
            ],
        };
        let local = sessions.local();
        assert_eq!(local.windows.len(), 1);
        assert_eq!(local.windows[0].folder, Some(PathBuf::from("/work/api")));
    }

    #[test]
    fn the_layout_of_a_window_travels_with_its_session() {
        let layout = Layout {
            sidebar_width: 321.0,
            ..Layout::default()
        };
        let session = window("/work/api", &["a.rs"]).with_layout(layout.clone());
        let text = serde_json::to_string(&Sessions {
            windows: vec![session],
        })
        .expect("serializes");
        let back = Sessions::parse(&text).expect("parses");
        assert_eq!(back.windows[0].layout, Some(layout));
        // It survives pruning and the filtering of remote files.
        let kept = back.clone().existing(|_| true, |_| true);
        assert_eq!(kept.windows[0].layout, back.windows[0].layout);
        assert_eq!(back.local().windows[0].layout, back.windows[0].layout);
        // A window recorded without one has none.
        assert_eq!(three_windows().windows[0].layout, None);
    }
}
