//! Environments: the named sets of variables of `http-client.env.json`, and the private ones
//! of `http-client.private.env.json`, which a project keeps out of version control.
//!
//! ```json
//! { "$shared": { "version": "v1" },
//!   "dev":  { "host": "http://localhost:3000" },
//!   "prod": { "host": "https://api.example.com", "auth": { "token": "..." } } }
//! ```
//!
//! `$shared` is in every environment, below it. A value that is an object adds its members as
//! `auth.token`; numbers and booleans are written as text.
//!
//! A variable that holds a secret is kept in a keychain, and its value in the file is a
//! placeholder (see [`crate::secrets`]) that [`Environments::reveal`] puts the secret back for.
//! Which variables those are is a matter of their names, see [`looks_secret`], or of what a
//! person chose.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::secrets::{ids_in, placeholder_id, reveal_text};

/// The file of the environments a project shares.
pub const PUBLIC_FILE: &str = "http-client.env.json";
/// The file of the environments that are private to a machine.
pub const PRIVATE_FILE: &str = "http-client.private.env.json";
/// The set whose variables every environment has.
pub const SHARED: &str = "$shared";

/// The most an environments file may hold: more is not a file of variables.
pub const FILE_LIMIT: u64 = 4 << 20;

/// The words that make a variable a secret, in lower case.
const SECRET_WORDS: [&str; 10] = [
    "token",
    "password",
    "passwd",
    "passphrase",
    "secret",
    "secrets",
    "apikey",
    "key",
    "credential",
    "credentials",
];

/// Whether a variable of this name holds a secret: some word of its name says so, whether the
/// name is written `api_key`, `api-key`, `auth.token` or `clientSecret`. Words are what is
/// between the separators and the capitals, so that `keyboard` and `monkey` are not keys.
pub fn looks_secret(name: &str) -> bool {
    words(name)
        .iter()
        .any(|word| SECRET_WORDS.contains(&word.as_str()))
}

/// The lower-case words of `name`.
fn words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for letter in name.chars() {
        if !letter.is_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            previous_lower = false;
            continue;
        }
        if letter.is_uppercase() && previous_lower && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        previous_lower = letter.is_lowercase();
        word.extend(letter.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Which of the two files of a folder holds a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// The file the project shares.
    Public,
    /// The file that stays on this machine.
    Private,
}

impl Origin {
    /// The name of the file.
    pub fn file(self) -> &'static str {
        match self {
            Self::Public => PUBLIC_FILE,
            Self::Private => PRIVATE_FILE,
        }
    }
}

/// Where a variable is defined: in which file, and in which set of it, which is `None` for the
/// shared one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub origin: Origin,
    pub set: Option<String>,
}

/// The texts of the two files of one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    /// The folder they are in.
    pub folder: PathBuf,
    pub public: Option<String>,
    pub private: Option<String>,
}

impl Files {
    /// The text of the file `origin` names.
    pub fn text(&self, origin: Origin) -> Option<&str> {
        match origin {
            Origin::Public => self.public.as_deref(),
            Origin::Private => self.private.as_deref(),
        }
    }
}

/// A variable by the set that has it (`None` is the shared set) and its name.
type Key = (Option<String>, String);

/// The environments a file can be sent in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environments {
    shared: BTreeMap<String, String>,
    named: BTreeMap<String, BTreeMap<String, String>>,
    /// The folder the files were read from, when they were read from one.
    folder: Option<PathBuf>,
    /// Which file each variable comes from; the private one wins.
    origins: BTreeMap<Key, Origin>,
    /// The variables whose value is kept in a keychain.
    secret: BTreeSet<Key>,
}

impl Environments {
    /// Reads the environments of one pair of files' texts; the private one wins.
    ///
    /// # Errors
    /// A message naming the file when a text is not a JSON object.
    pub fn parse(public: Option<&str>, private: Option<&str>) -> Result<Self, String> {
        let mut environments = Self::default();
        for (text, origin) in [(public, Origin::Public), (private, Origin::Private)] {
            if let Some(text) = text {
                environments
                    .merge(text, origin)
                    .map_err(|message| format!("{}: {message}", origin.file()))?;
            }
        }
        Ok(environments)
    }

    fn merge(&mut self, text: &str, origin: Origin) -> Result<(), String> {
        let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let Value::Object(sets) = value else {
            return Err("expected an object of environments".to_owned());
        };
        for (name, set) in sets {
            let mut flat = BTreeMap::new();
            flatten("", &set, &mut flat);
            let set_name = (name != SHARED).then_some(name);
            for variable in flat.keys() {
                self.origins
                    .insert((set_name.clone(), variable.clone()), origin);
            }
            match set_name {
                None => self.shared.extend(flat),
                Some(name) => self.named.entry(name).or_default().extend(flat),
            }
        }
        Ok(())
    }

    /// Looks for the two files in `directory`, then in each folder above it up to `root`, and
    /// returns what the first that has either holds.
    ///
    /// Only a file that is a regular file is read, not a link: a project can commit a link under
    /// either name to a file of the person's that is not the project's. The search climbs only
    /// inside the folder `root`: a file that is outside it, or with no folder open, has its own
    /// folder alone, because what is above is shared, such as `/tmp`, and other users write there.
    pub fn find_files(directory: &Path, root: Option<&Path>) -> Option<Files> {
        let ceiling = root.filter(|root| directory.starts_with(root));
        let mut at = Some(directory);
        while let Some(folder) = at {
            let read =
                |file: &str| vireo_fs::read_plain_string(&folder.join(file), FILE_LIMIT).ok();
            // A folder of the project that is a link to another place is not the project's.
            let ours = ceiling.is_none_or(|root| vireo_fs::is_inside(folder, root));
            let (public, private) = if ours {
                (read(PUBLIC_FILE), read(PRIVATE_FILE))
            } else {
                (None, None)
            };
            if public.is_some() || private.is_some() {
                return Some(Files {
                    folder: folder.to_path_buf(),
                    public,
                    private,
                });
            }
            at = match ceiling {
                Some(ceiling) if ceiling != folder => folder.parent(),
                _ => None,
            };
        }
        None
    }

    /// The environments of `files`; none when a file cannot be parsed.
    pub fn from_files(files: &Files) -> Self {
        let mut environments = Self::parse(files.public.as_deref(), files.private.as_deref())
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the environment files could not be read");
                Self::default()
            });
        environments.folder = Some(files.folder.clone());
        environments
    }

    /// Looks for the two files in `directory`, then in each folder above it up to `root`, and
    /// reads the first that has either. A file that cannot be read or parsed is left out.
    pub fn find(directory: &Path, root: Option<&Path>) -> Self {
        Self::find_files(directory, root)
            .map_or_else(Self::default, |files| Self::from_files(&files))
    }

    /// The folder the files were read from.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The names of the environments, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.named.keys().map(String::as_str)
    }

    /// Whether there is any environment.
    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.shared.is_empty()
    }

    /// The variables of the environment `name`, with the shared ones below them; only the
    /// shared ones when it is `None` or unknown.
    pub fn variables(&self, name: Option<&str>) -> BTreeMap<String, String> {
        let mut all = self.shared.clone();
        if let Some(set) = name.and_then(|name| self.named.get(name)) {
            all.extend(set.iter().map(|(key, value)| (key.clone(), value.clone())));
        }
        all
    }

    /// Where the variable `variable` of the environment `environment` is defined: in its own set
    /// when it has one, else in the shared set.
    pub fn definition(&self, environment: Option<&str>, variable: &str) -> Option<Definition> {
        let own = environment
            .filter(|name| {
                self.named
                    .get(*name)
                    .is_some_and(|set| set.contains_key(variable))
            })
            .map(str::to_owned);
        let set = if own.is_some() {
            own
        } else if self.shared.contains_key(variable) {
            None
        } else {
            return None;
        };
        let origin = *self.origins.get(&(set.clone(), variable.to_owned()))?;
        Some(Definition { origin, set })
    }

    /// Whether the variable `variable` of the environment `environment` holds a secret that is
    /// kept in a keychain.
    pub fn is_secret(&self, environment: Option<&str>, variable: &str) -> bool {
        self.definition(environment, variable)
            .is_some_and(|found| self.secret.contains(&(found.set, variable.to_owned())))
    }

    /// The ids of the secrets the values are placeholders for.
    pub fn secret_ids(&self) -> BTreeSet<String> {
        self.values().flat_map(|value| ids_in(value)).collect()
    }

    fn values(&self) -> impl Iterator<Item = &String> {
        self.shared
            .values()
            .chain(self.named.values().flat_map(BTreeMap::values))
    }

    /// Puts back the secrets of the values that are placeholders, as `lookup` knows them by id,
    /// and notes which variables hold one. A placeholder `lookup` does not know stays: a request
    /// that needs it fails to be sent, rather than being sent without it.
    pub fn reveal(&mut self, mut lookup: impl FnMut(&str) -> Option<String>) {
        let mut secret = BTreeSet::new();
        for (set, variables) in std::iter::once((None, &mut self.shared)).chain(
            self.named
                .iter_mut()
                .map(|(name, variables)| (Some(name.clone()), variables)),
        ) {
            for (name, value) in variables {
                if placeholder_id(value).is_some() {
                    secret.insert((set.clone(), name.clone()));
                    *value = reveal_text(value, &mut lookup);
                }
            }
        }
        self.secret = secret;
    }
}

/// Adds the leaves of `value` to `out`, named by their path.
fn flatten(prefix: &str, value: &Value, out: &mut BTreeMap<String, String>) {
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, member, out);
            }
        }
        Value::String(text) => {
            out.insert(prefix.to_owned(), text.clone());
        }
        Value::Null | Value::Array(_) => {}
        other => {
            out.insert(prefix.to_owned(), other.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLIC: &str = r#"{
        "$shared": { "version": "v1", "host": "shared" },
        "dev": { "host": "http://localhost", "port": 3000, "debug": true, "auth": { "user": "ada" } },
        "prod": { "host": "https://api.test" }
    }"#;

    #[test]
    fn environments_have_their_own_variables_over_the_shared_ones() {
        let environments = Environments::parse(Some(PUBLIC), None).unwrap();
        assert_eq!(environments.names().collect::<Vec<_>>(), ["dev", "prod"]);
        let dev = environments.variables(Some("dev"));
        assert_eq!(dev["host"], "http://localhost");
        assert_eq!(dev["version"], "v1");
        assert_eq!(dev["port"], "3000");
        assert_eq!(dev["debug"], "true");
        assert_eq!(dev["auth.user"], "ada");
        assert_eq!(environments.variables(None)["host"], "shared");
        assert_eq!(environments.variables(Some("staging"))["host"], "shared");
    }

    #[test]
    fn the_private_file_wins_and_may_add() {
        let private = r#"{ "dev": { "host": "http://secret", "token": "t" } }"#;
        let environments = Environments::parse(Some(PUBLIC), Some(private)).unwrap();
        let dev = environments.variables(Some("dev"));
        assert_eq!(dev["host"], "http://secret");
        assert_eq!(dev["token"], "t");
        assert_eq!(dev["port"], "3000");
    }

    #[test]
    fn bad_files_are_reported_by_name() {
        let error = Environments::parse(Some("[1]"), None).unwrap_err();
        assert!(error.starts_with(PUBLIC_FILE), "{error}");
        let error = Environments::parse(None, Some("{")).unwrap_err();
        assert!(error.starts_with(PRIVATE_FILE), "{error}");
    }

    #[test]
    fn files_are_found_in_the_folder_or_above_it() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("api").join("v1");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(dir.path().join(PUBLIC_FILE), PUBLIC).unwrap();
        let found = Environments::find(&nested, Some(dir.path()));
        assert_eq!(found.names().count(), 2);
        assert_eq!(found.folder(), Some(dir.path()));
        // A root below the files stops the search.
        let none = Environments::find(&nested, Some(&dir.path().join("api")));
        assert!(none.is_empty());
    }

    #[test]
    fn a_file_outside_the_folder_has_its_own_folder_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (project, nested) = (
            dir.path().join("project"),
            dir.path().join("project").join("a"),
        );
        std::fs::create_dir_all(&nested).unwrap();
        // What is shared above a folder, as `/tmp` is, is not looked in.
        std::fs::write(dir.path().join(PUBLIC_FILE), PUBLIC).unwrap();
        assert!(Environments::find(&nested, Some(&project)).is_empty());
        assert!(Environments::find(&nested, None).is_empty());
        let outside = dir.path().join("elsewhere");
        std::fs::create_dir_all(&outside).unwrap();
        assert!(Environments::find(&outside, Some(&project)).is_empty());
        std::fs::write(outside.join(PUBLIC_FILE), PUBLIC).unwrap();
        assert_eq!(
            Environments::find(&outside, Some(&project)).folder(),
            Some(outside.as_path())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_is_a_link_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let elsewhere = dir.path().join("settings.json");
        std::fs::write(&elsewhere, r#"{ "dev": { "token": "abc" } }"#).unwrap();
        std::os::unix::fs::symlink(&elsewhere, project.join(PUBLIC_FILE)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, project.join(PRIVATE_FILE)).unwrap();
        assert!(Environments::find_files(&project, Some(&project)).is_none());

        // A folder of the project that is a link to another folder is not the project's.
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join(PUBLIC_FILE), PUBLIC).unwrap();
        std::os::unix::fs::symlink(&outside, project.join("linked")).unwrap();
        assert!(Environments::find_files(&project.join("linked"), Some(&project)).is_none());
    }

    #[test]
    fn a_name_that_says_secret_is_one_and_a_name_that_merely_contains_a_word_is_not() {
        for name in [
            "token",
            "auth.token",
            "api_key",
            "api-key",
            "apiKey",
            "clientSecret",
            "DB_PASSWORD",
            "private key",
            "credentials.user",
        ] {
            assert!(looks_secret(name), "{name}");
        }
        for name in [
            "host",
            "keyboard",
            "monkey",
            "tokenizer",
            "user",
            "port",
            "",
        ] {
            assert!(!looks_secret(name), "{name}");
        }
    }

    #[test]
    fn each_variable_knows_the_file_and_the_set_that_define_it() {
        let private = r#"{ "dev": { "host": "http://secret" }, "$shared": { "version": "v2" } }"#;
        let environments = Environments::parse(Some(PUBLIC), Some(private)).unwrap();
        let found = |environment, name| environments.definition(environment, name).unwrap();
        // The private file wins over the public one, and a set's own variable over the shared.
        assert_eq!(found(Some("dev"), "host").origin, Origin::Private);
        assert_eq!(found(Some("dev"), "host").set.as_deref(), Some("dev"));
        assert_eq!(found(Some("prod"), "host").set.as_deref(), Some("prod"));
        assert_eq!(found(Some("dev"), "version").set, None);
        assert_eq!(found(Some("dev"), "version").origin, Origin::Private);
        assert_eq!(found(Some("dev"), "port").origin, Origin::Public);
        assert!(environments.definition(Some("prod"), "port").is_none());
    }

    #[test]
    fn placeholders_are_revealed_and_the_variables_that_held_them_are_secret() {
        let text = r#"{
            "$shared": { "token": "{{vireo-secret:a1}}" },
            "dev": { "auth": { "password": "{{vireo-secret:b2}}" }, "host": "h", "lost": "{{vireo-secret:c3}}" }
        }"#;
        let mut environments = Environments::parse(Some(text), None).unwrap();
        assert_eq!(
            environments.secret_ids().into_iter().collect::<Vec<_>>(),
            ["a1", "b2", "c3"]
        );
        environments.reveal(|id| match id {
            "a1" => Some("tok".to_owned()),
            "b2" => Some("pw".to_owned()),
            _ => None,
        });
        let dev = environments.variables(Some("dev"));
        assert_eq!(dev["token"], "tok");
        assert_eq!(dev["auth.password"], "pw");
        assert_eq!(dev["host"], "h");
        // What the keychain lost stays a placeholder, which no request can be sent with.
        assert_eq!(dev["lost"], "{{vireo-secret:c3}}");
        assert!(environments.is_secret(Some("dev"), "token"));
        assert!(environments.is_secret(Some("dev"), "auth.password"));
        assert!(!environments.is_secret(Some("dev"), "host"));
        assert!(!environments.is_secret(None, "auth.password"));
    }
}
