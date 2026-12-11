//! What the request tabs of a window share: the cookies of the session, the history of what was
//! sent, the environment chosen, the options of the engine, the collections of the folder, the
//! way the tabs are split, and the answers of the requests that were named.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_chirp::collection::{self, Collection};
use vireo_chirp::history::{History, Item};
use vireo_chirp::{Answer, Environments, Options, Request, Session};
use vireo_ui::gpui::{AppContext as _, Context, Task};

use super::environments;
use super::save::SavedAs;
use super::vault::{Owner, Vault};

/// How wide the request may be, as the share of the tab it and the answer divide.
pub(crate) const SHARE: std::ops::RangeInclusive<f32> = 0.15..=0.85;

/// The share the request starts with and returns to when the handle is double-clicked.
pub(crate) const SHARE_DEFAULT: f32 = 0.42;

/// How the request and its answer are laid out in a tab.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Split {
    /// The share of the tab the request takes, see [`SHARE`].
    pub share: f32,
    /// Whether the answer sits beside the request instead of under it. A tab that is too narrow
    /// keeps them stacked whatever this says.
    pub side_by_side: bool,
}

impl Default for Split {
    fn default() -> Self {
        Self {
            share: SHARE_DEFAULT,
            side_by_side: false,
        }
    }
}

impl Split {
    /// The split with its share brought into range, as for a file edited by hand.
    pub(crate) fn sanitized(self) -> Self {
        Self {
            share: if self.share.is_finite() {
                self.share.clamp(*SHARE.start(), *SHARE.end())
            } else {
                SHARE_DEFAULT
            },
            ..self
        }
    }
}

/// Where a request is saved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// A collection of the folder's own, by name; it is made when there is none.
    Collection(String),
    /// A `.http` file anywhere.
    File(PathBuf),
}

/// What the tabs share.
pub(crate) struct Hub {
    /// The cookies.
    pub session: Arc<Session>,
    /// What was sent, newest first.
    pub history: History,
    history_path: PathBuf,
    /// Where the secrets of the history are kept: the file has none.
    vault: Arc<Vault>,
    /// How the engine goes about a request.
    pub options: Options,
    /// The environment chosen, by name.
    pub environment: Option<String>,
    /// The environments of the folder's files.
    pub environments: Environments,
    /// The environments of the folder itself, which the files of the project that have none of
    /// their own are sent in.
    project: Environments,
    /// The folder the window works in, when it is on this computer.
    pub root: Option<PathBuf>,
    /// The collections of the folder: the saved ones, then the `.http` files it holds.
    pub collections: Vec<Collection>,
    /// Whether the folder was read at least once, so that "nothing here" is not shown before
    /// it is known.
    pub loaded: bool,
    /// How the tabs are split.
    pub split: Split,
    /// The answers of the requests that were named, by the file that names them and their name,
    /// for `{{name.response.body.$.id}}`: a file reads the answers of its own requests only.
    pub answers: HashMap<(PathBuf, String), Answer>,
    writing: Option<Task<()>>,
    /// The shared files of environments that were said to hold secrets, so that it is said once.
    told: HashSet<PathBuf>,
}

/// What the hub tells.
pub(crate) enum HubEvent {
    /// The history, the collections or the environments changed.
    Changed,
    /// The shared file of environments holds secrets in plain text, which are left where they
    /// are: the variables are named, as `set.name`. Said once for each file.
    SharedSecrets(Vec<String>),
}

impl vireo_ui::gpui::EventEmitter<HubEvent> for Hub {}

/// Where the history of every window is kept.
pub(crate) fn history_file() -> PathBuf {
    vireo_platform::config_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("vireo"))
        .join("chirp")
        .join("history.json")
}

impl Hub {
    pub(crate) fn new() -> Self {
        let history_path = history_file();
        Self {
            session: Arc::new(Session::default()),
            history: History::load(&history_path),
            history_path,
            vault: Vault::system(),
            options: Options::default(),
            environment: None,
            environments: Environments::default(),
            project: Environments::default(),
            root: None,
            collections: Vec::new(),
            loaded: false,
            split: Split::default(),
            answers: HashMap::new(),
            writing: None,
            told: HashSet::new(),
        }
    }

    /// Looks at the folder the window works in: its collections and its environments.
    pub(crate) fn set_root(&mut self, root: Option<&Path>, cx: &mut Context<Self>) {
        if self.root.as_deref() == root {
            return;
        }
        self.root = root.map(Path::to_path_buf);
        self.environment = None;
        self.loaded = false;
        self.reload(cx);
    }

    /// Reads the collections and the environment files again, away from the thread that draws.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.collections.clear();
            self.environments = Environments::default();
            self.project = Environments::default();
            self.loaded = true;
            cx.emit(HubEvent::Changed);
            cx.notify();
            return;
        };
        let reading = {
            let (root, vault) = (root.clone(), Arc::clone(&self.vault));
            cx.background_spawn(async move {
                let collections = collection::list_project(&root);
                let folder = root.join(collection::FOLDER);
                let environments = environments::load(&vault, &folder, Some(&root));
                (collections, environments)
            })
        };
        cx.spawn(async move |this, cx| {
            let (collections, loaded) = reading.await;
            let _ = this.update(cx, |this, cx| {
                if this.root.as_deref() != Some(root.as_path()) {
                    return;
                }
                this.collections = collections;
                this.tell_of_shared_secrets(&loaded, cx);
                this.project = loaded.environments.clone();
                this.environments = loaded.environments;
                this.loaded = true;
                if this
                    .environment
                    .as_deref()
                    .is_some_and(|name| !this.environments.names().any(|known| known == name))
                {
                    this.environment = None;
                }
                cx.emit(HubEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the environments that sit beside the `.http` file `file`, or above it up to the
    /// folder: they are the ones it is sent in. A file with none of its own is sent in those of
    /// the folder when it is in the folder, and in none when it is not: what was read for another
    /// file stays out, with the secrets it was given from the keychain.
    pub(crate) fn look_beside(&mut self, file: &Path, cx: &mut Context<Self>) {
        let Some(directory) = file.parent() else {
            return;
        };
        let loaded = environments::load(&self.vault, directory, self.root.as_deref());
        self.tell_of_shared_secrets(&loaded, cx);
        let in_project = self
            .root
            .as_deref()
            .is_some_and(|root| file.starts_with(root));
        let found = environments_of(loaded.environments, in_project, &self.project);
        if found == self.environments {
            return;
        }
        self.environments = found;
        if self
            .environment
            .as_deref()
            .is_some_and(|name| !self.environments.names().any(|known| known == name))
        {
            self.environment = None;
        }
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Says, the first time for each shared file, that it holds secrets in plain text.
    fn tell_of_shared_secrets(&mut self, loaded: &environments::Loaded, cx: &mut Context<Self>) {
        let Some(folder) = loaded.environments.folder() else {
            return;
        };
        let file = folder.join(vireo_chirp::env::PUBLIC_FILE);
        if !loaded.exposed.is_empty() && self.told.insert(file) {
            cx.emit(HubEvent::SharedSecrets(loaded.exposed.clone()));
        }
    }

    /// Keeps the value of the variable `name` of the environment `environment` in the keychain,
    /// as `secret` says, or in the file as it is. The environments are read again once the file
    /// is written.
    pub(crate) fn set_secret(
        &mut self,
        environment: Option<&str>,
        name: String,
        secret: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(defined) = self.environments.definition(environment, &name) else {
            return;
        };
        let Some(folder) = self.environments.folder().map(Path::to_path_buf) else {
            return;
        };
        let vault = Arc::clone(&self.vault);
        cx.spawn(async move |this, cx| {
            let changed = cx
                .background_spawn(async move {
                    environments::set_secret(&vault, &folder, &defined, &name, secret)
                })
                .await;
            if changed {
                let _ = this.update(cx, Self::reload);
            }
        })
        .detach();
    }

    /// Chooses the environment, or none.
    pub(crate) fn choose(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.environment = name;
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Where the secrets are kept, for the tabs to keep a value in and to send with.
    pub(crate) fn vault(&self) -> Arc<Vault> {
        Arc::clone(&self.vault)
    }

    /// Puts back the secrets of the history, which the file holds in the keychain, and moves to the
    /// keychain the ones that an older version left in the file. Runs off the thread that draws.
    pub(crate) fn reveal_history(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.history.secret_ids().into_iter().collect();
        let migrate = self.history.holds_secrets();
        if ids.is_empty() && !migrate {
            return;
        }
        let vault = Arc::clone(&self.vault);
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { vault.read(&Owner::History, &ids) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // What was sent meanwhile is in the history as well: the secrets go where their
                // placeholders are now.
                this.history.reveal(|id| {
                    found
                        .iter()
                        .find(|(known, _)| known == id)
                        .map(|(_, secret)| secret.to_string())
                });
                if migrate {
                    this.write_history(cx);
                }
                cx.emit(HubEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// Notes a request that was sent, and keeps the history on disk.
    pub(crate) fn record(&mut self, item: Item, cx: &mut Context<Self>) {
        self.history.push(item);
        self.write_history(cx);
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Forgets what was sent.
    pub(crate) fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.history.clear();
        self.write_history(cx);
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    /// Forgets one thing that was sent.
    pub(crate) fn forget(&mut self, index: usize, cx: &mut Context<Self>) {
        self.history.remove(index);
        self.write_history(cx);
        cx.emit(HubEvent::Changed);
        cx.notify();
    }

    fn write_history(&mut self, cx: &mut Context<Self>) {
        let (history, path) = (self.history.clone(), self.history_path.clone());
        let vault = Arc::clone(&self.vault);
        // Writes come in order: the next one waits for this one.
        let previous = self.writing.take();
        self.writing = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            // The secrets go to the keychain, and the file keeps what stands for them.
            if let Err(error) = vault.seal(&history).save(&path) {
                tracing::warn!(%error, "the request history was not saved");
            }
        }));
    }

    /// Changes the files of the collections with `work`, away from the thread that draws, and
    /// reads them again once it is done. The task brings what `work` brings.
    pub(crate) fn edit<T: Send + 'static>(
        work: impl FnOnce() -> io::Result<T> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<T>> {
        let working = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = working.await;
            let _ = this.update(cx, Self::reload);
            result
        })
    }

    /// Saves `request` as `title` in `target`. The task brings the file it was saved in.
    pub(crate) fn save(
        &mut self,
        target: Target,
        title: String,
        request: Request,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<PathBuf>> {
        let root = self.root.clone();
        Self::edit(
            move || match target {
                Target::Collection(name) => {
                    let root = root.ok_or_else(no_folder)?;
                    collection::save(&root, &name, &title, &request)
                }
                Target::File(path) => collection::save_in(&path, &title, &request).map(|()| path),
            },
            cx,
        )
    }

    /// Writes `request` over the one `to` names, as the tab that holds it saves it again. A
    /// request that is not in its file any more is written to the end of it instead, under
    /// its name. The task brings the file.
    pub(crate) fn save_over(
        to: SavedAs,
        request: Request,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<PathBuf>> {
        Self::edit(
            move || {
                match collection::replace(&to.path, to.at(), to.name(), &request) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        let title = to.title.clone().unwrap_or_else(|| title_of(&request));
                        collection::save_in(&to.path, &title, &request)
                    }
                    done => done,
                }
                .map(|()| to.path)
            },
            cx,
        )
    }

    /// Makes an empty collection called `name`. The task brings its file.
    pub(crate) fn create_collection(
        &mut self,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<PathBuf>> {
        let root = self.root.clone();
        Self::edit(
            move || collection::create(&root.ok_or_else(no_folder)?, &name),
            cx,
        )
    }

    /// The file of the environments, made with an example when the folder has none. The task
    /// brings it.
    pub(crate) fn create_environment_file(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<PathBuf>> {
        let root = self.root.clone();
        Self::edit(
            move || write_environments_example(&root.ok_or_else(no_folder)?),
            cx,
        )
    }

    /// Where the collection `name` is, or would be made.
    pub(crate) fn path_of(&self, name: &str) -> Option<PathBuf> {
        self.root
            .as_deref()
            .map(|root| collection::path_of(root, name))
    }
}

/// The answers of the named requests of `file`, by name.
pub(crate) fn answers_of<'a>(
    answers: &'a HashMap<(PathBuf, String), Answer>,
    file: &'a Path,
) -> impl Iterator<Item = (&'a String, &'a Answer)> {
    answers
        .iter()
        .filter(move |((owner, _), _)| owner == file)
        .map(|((_, name), answer)| (name, answer))
}

/// The environments a `.http` file is sent in, given what was found beside it: those, or, when
/// it has none of its own, those of the folder if the file is in it, else none.
fn environments_of(found: Environments, in_project: bool, project: &Environments) -> Environments {
    if !found.is_empty() {
        found
    } else if in_project {
        project.clone()
    } else {
        Environments::default()
    }
}

/// Makes the file of environments of the project at `root`, with an example, unless the project
/// has one. Returns the file.
fn write_environments_example(root: &Path) -> io::Result<PathBuf> {
    let folder = root.join(collection::FOLDER);
    let candidates = [
        folder.join(vireo_chirp::env::PUBLIC_FILE),
        root.join(vireo_chirp::env::PUBLIC_FILE),
    ];
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return Ok(found.clone());
    }
    // A folder of the project that is a link to another place is not made into or written to.
    let mut at = root.to_path_buf();
    for part in collection::FOLDER.split('/') {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok() && !vireo_fs::is_plain_dir(&at) {
            return Err(io::Error::other(
                "the folder of the requests is not a folder of the project",
            ));
        }
    }
    std::fs::create_dir_all(&folder)?;
    let [path, _] = candidates;
    // A new file only: a link left at its place, which leads nowhere yet, is not followed to
    // make what it names.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?
        .write_all(ENVIRONMENTS_EXAMPLE.as_bytes())?;
    Ok(path)
}

/// What a file of environments starts with.
const ENVIRONMENTS_EXAMPLE: &str = "{\n  \"dev\": {\n    \"host\": \"http://localhost:3000\"\n  },\n  \"prod\": {\n    \"host\": \"https://api.example.com\"\n  }\n}\n";

/// What a request that was never named is called: its method and the path of its address.
pub(crate) fn title_of(request: &Request) -> String {
    let url = request.url.trim();
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.split_once('/').map_or("", |(_, path)| path);
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if path.is_empty() {
        format!(
            "{} {}",
            request.method,
            rest.split(['/', '?']).next().unwrap_or_default()
        )
    } else {
        format!("{} /{path}", request.method)
    }
}

/// What is said of an action that needs a folder, when none is open.
pub(crate) fn no_folder() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "Open a folder first: collections are kept in it, as .http files.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_named_by_its_method_and_the_path_of_its_address() {
        let mut request = Request::get("https://api.test/users/7?x=1");
        assert_eq!(title_of(&request), "GET /users/7");
        request.method = "POST".to_owned();
        request.url = "http://localhost:3000/".to_owned();
        assert_eq!(title_of(&request), "POST localhost:3000");
        request.url = "{{host}}/orders/".to_owned();
        assert_eq!(title_of(&request), "POST /orders");
    }

    #[test]
    fn the_example_environments_are_environments() {
        let parsed = Environments::parse(Some(ENVIRONMENTS_EXAMPLE), None).unwrap();
        assert_eq!(parsed.names().collect::<Vec<_>>(), ["dev", "prod"]);
    }

    #[test]
    fn a_file_reads_the_answers_of_its_own_named_requests_only() {
        let answer = |status| Answer {
            status,
            ..Answer::default()
        };
        let mut answers = HashMap::new();
        answers.insert((PathBuf::from("a.http"), "login".to_owned()), answer(200));
        answers.insert((PathBuf::from("b.http"), "login".to_owned()), answer(201));
        answers.insert((PathBuf::from("b.http"), "other".to_owned()), answer(202));

        let own: Vec<_> = answers_of(&answers, Path::new("a.http")).collect();
        assert_eq!(own.len(), 1);
        assert_eq!((own[0].0.as_str(), own[0].1.status), ("login", 200));
        assert_eq!(answers_of(&answers, Path::new("b.http")).count(), 2);
        assert_eq!(answers_of(&answers, Path::new("c.http")).count(), 0);
    }

    #[test]
    fn a_file_with_no_environments_of_its_own_is_sent_in_those_of_the_folder_or_in_none() {
        let own = Environments::parse(Some(r#"{ "dev": { "host": "own" } }"#), None).unwrap();
        let project = Environments::parse(Some(ENVIRONMENTS_EXAMPLE), None).unwrap();
        assert_eq!(environments_of(own.clone(), true, &project), own);
        assert_eq!(environments_of(own.clone(), false, &project), own);
        assert_eq!(
            environments_of(Environments::default(), true, &project),
            project
        );
        // What was read for another folder is not carried over to a file outside the project.
        assert!(environments_of(Environments::default(), false, &project).is_empty());
    }

    #[test]
    fn the_example_environments_are_written_once_and_where_the_project_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_environments_example(dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            ENVIRONMENTS_EXAMPLE
        );
        std::fs::write(&path, "{}").unwrap();
        assert_eq!(write_environments_example(dir.path()).unwrap(), path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
    }

    #[cfg(unix)]
    #[test]
    fn the_example_is_not_written_through_a_link_that_leads_nowhere_yet() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let requests = project.join(collection::FOLDER);
        std::fs::create_dir_all(&requests).unwrap();
        let target = dir.path().join("created-by-the-link");
        std::os::unix::fs::symlink(&target, requests.join(vireo_chirp::env::PUBLIC_FILE)).unwrap();
        assert!(write_environments_example(&project).is_err());
        assert!(!target.exists());

        // A folder of the requests that is a link to another place is not written into.
        let other = tempfile::tempdir().unwrap();
        let linked = dir.path().join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(other.path(), linked.join(".vireo")).unwrap();
        assert!(write_environments_example(&linked).is_err());
        assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_split_from_a_file_is_brought_into_range() {
        let wild = |share| Split {
            share,
            side_by_side: true,
        };
        assert!((wild(0.0).sanitized().share - *SHARE.start()).abs() < f32::EPSILON);
        assert!((wild(7.0).sanitized().share - *SHARE.end()).abs() < f32::EPSILON);
        assert!((wild(f32::NAN).sanitized().share - SHARE_DEFAULT).abs() < f32::EPSILON);
        assert!(wild(0.5).sanitized().side_by_side);
    }
}
