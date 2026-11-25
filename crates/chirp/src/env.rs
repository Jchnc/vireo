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

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// The file of the environments a project shares.
pub const PUBLIC_FILE: &str = "http-client.env.json";
/// The file of the environments that are private to a machine.
pub const PRIVATE_FILE: &str = "http-client.private.env.json";
/// The set whose variables every environment has.
const SHARED: &str = "$shared";

/// The environments a file can be sent in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environments {
    shared: BTreeMap<String, String>,
    named: BTreeMap<String, BTreeMap<String, String>>,
}

impl Environments {
    /// Reads the environments of one pair of files' texts; the private one wins.
    ///
    /// # Errors
    /// A message naming the file when a text is not a JSON object.
    pub fn parse(public: Option<&str>, private: Option<&str>) -> Result<Self, String> {
        let mut environments = Self::default();
        for (text, file) in [(public, PUBLIC_FILE), (private, PRIVATE_FILE)] {
            if let Some(text) = text {
                environments
                    .merge(text)
                    .map_err(|message| format!("{file}: {message}"))?;
            }
        }
        Ok(environments)
    }

    fn merge(&mut self, text: &str) -> Result<(), String> {
        let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let Value::Object(sets) = value else {
            return Err("expected an object of environments".to_owned());
        };
        for (name, set) in sets {
            let mut flat = BTreeMap::new();
            flatten("", &set, &mut flat);
            if name == SHARED {
                self.shared.extend(flat);
            } else {
                self.named.entry(name).or_default().extend(flat);
            }
        }
        Ok(())
    }

    /// Looks for the two files in `directory`, then in each folder above it up to `root`, and
    /// reads the first that has either. A file that cannot be read or parsed is left out.
    pub fn find(directory: &Path, root: Option<&Path>) -> Self {
        let mut at = Some(directory);
        while let Some(folder) = at {
            let read = |file: &str| std::fs::read_to_string(folder.join(file)).ok();
            let (public, private) = (read(PUBLIC_FILE), read(PRIVATE_FILE));
            if public.is_some() || private.is_some() {
                return Self::parse(public.as_deref(), private.as_deref()).unwrap_or_else(
                    |error| {
                        tracing::warn!(%error, "the environment files could not be read");
                        Self::default()
                    },
                );
            }
            at = if root.is_some_and(|root| root == folder) {
                None
            } else {
                folder.parent()
            };
        }
        Self::default()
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
        // A root below the files stops the search.
        let none = Environments::find(&nested, Some(&dir.path().join("api")));
        assert!(none.is_empty());
    }
}
