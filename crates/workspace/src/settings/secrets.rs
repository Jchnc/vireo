//! Where the passwords that settings carry are kept. A setting that holds an address, such as the
//! proxy of the HTTP client, may name the user and the password in it
//! (`http://me:secret@proxy:8080`); a file of settings is shared, synced and backed up, so the
//! password is kept in the keychain of the system instead, and the file keeps the address
//! without it (`http://me@proxy:8080`), which still tells which proxy and for whom.
//!
//! What an older version wrote with the password in it is moved the first time the file is read,
//! and the file is written again without it. Reading a setting that names a user gives the
//! password back from the keychain; see [`reveal`].
//!
//! A password stays in the keychain as long as a setting names its address. The keychain cannot
//! be listed, so the accounts that were made are written down in a file of their own (which holds
//! addresses, never passwords), and when Vireo starts the ones no setting names any more, because
//! it was deleted or given another address or user, are forgotten; see [`forget_orphans`]. It is
//! left for the next start rather than done as the file is edited, since an address that is being
//! typed names other accounts on the way.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;
use vireo_remote::{CredentialStore, KeyringStore};
use zeroize::Zeroizing;

use super::edit;
use super::layers::{self, Origin};

/// The service the passwords are kept under in the keychain, the address without the password
/// being the account.
const SERVICE: &str = "vireo-settings";

/// The settings that hold an address a password may be part of.
pub(crate) const ADDRESS_KEYS: [&str; 2] = ["requests.proxy", "update.feed_url"];

/// The file that lists the accounts the settings made in the keychain.
const INDEX_FILE: &str = "settings-secrets.json";

/// An address cut into the part before the password, the password, and the part after it.
struct Cut<'a> {
    /// The scheme and the user, up to where the password starts.
    before: &'a str,
    password: &'a str,
    /// From the `@` on.
    after: &'a str,
}

/// Cuts the password out of `address`, when its user information has one.
fn cut(address: &str) -> Option<Cut<'_>> {
    let start = address.find("://")? + 3;
    let rest = &address[start..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let at = rest[..authority_end].rfind('@')?;
    let colon = rest[..at].find(':')?;
    let (before, after) = (&address[..start + colon], &address[start + at..]);
    let password = &rest[colon + 1..at];
    (!password.is_empty()).then_some(Cut {
        before,
        password,
        after,
    })
}

/// The address without its password, and the password, when it had one.
fn split(address: &str) -> Option<(String, Zeroizing<String>)> {
    let cut = cut(address)?;
    let bare = format!("{}{}", cut.before, cut.after);
    Some((bare, Zeroizing::new(cut.password.to_owned())))
}

/// Whether `address` names a user, which may have a password kept for it.
fn names_user(address: &str) -> bool {
    address.find("://").is_some_and(|start| {
        let rest = &address[start + 3..];
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        rest[..authority_end].contains('@')
    })
}

/// `address` with `password` put back after its user.
fn join(address: &str, password: &str) -> String {
    let Some(start) = address.find("://").map(|at| at + 3) else {
        return address.to_owned();
    };
    let rest = &address[start..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let Some(at) = rest[..authority_end].rfind('@') else {
        return address.to_owned();
    };
    format!(
        "{}:{password}{}",
        &address[..start + at],
        &address[start + at..]
    )
}

/// `address` as the network layer needs it: with the password the keychain keeps for it, when
/// it names a user and has none of its own. Blocks on the keychain.
pub(crate) fn reveal(address: &str) -> String {
    reveal_in(address, &KeyringStore)
}

fn reveal_in(address: &str, store: &dyn CredentialStore) -> String {
    let address = address.trim();
    if !names_user(address) || cut(address).is_some() {
        return address.to_owned();
    }
    store
        .get(SERVICE, address)
        .map_or_else(|| address.to_owned(), |password| join(address, &password))
}

/// The accounts that were made in the keychain, as `index` lists them.
fn read_index(index: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(index)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Writes down the accounts that exist in the keychain.
fn write_index(index: &Path, accounts: &BTreeSet<String>) {
    let written = serde_json::to_string_pretty(accounts)
        .map_err(std::io::Error::other)
        .and_then(|text| {
            if let Some(folder) = index.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(index, text)
        });
    if let Err(error) = written {
        tracing::warn!(%error, "the list of the passwords of the settings was not written");
    }
}

/// Where the list of the accounts is kept.
fn index_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(INDEX_FILE))
}

/// The accounts the settings of `text` name now: the addresses with a user, without a password.
fn named_accounts(text: &str) -> BTreeSet<String> {
    let layer = layers::analyze(text, Origin::User).layer;
    ADDRESS_KEYS
        .iter()
        .filter_map(|key| match layer.get(key) {
            Some(Value::String(address)) => Some(address.trim().to_owned()),
            _ => None,
        })
        .filter(|address| names_user(address))
        .map(|address| split(&address).map_or(address, |(bare, _)| bare))
        .collect()
}

/// Forgets the passwords that were kept for addresses that the settings of `text`, the file of
/// the user, do not name any more, and the accounts of them in `index`. Nothing is forgotten when
/// the file has a mistake, for what it names is not known then. The accounts forgotten.
fn forget_orphans_in(text: &str, store: &dyn CredentialStore, index: &Path) -> Vec<String> {
    let analysis = layers::analyze(text, Origin::User);
    if analysis
        .problems
        .iter()
        .any(|problem| problem.severity == layers::Severity::Error)
    {
        return Vec::new();
    }
    let named = named_accounts(text);
    let (mut kept, orphans): (BTreeSet<String>, BTreeSet<String>) = read_index(index)
        .into_iter()
        .partition(|account| named.contains(account));
    let mut forgotten = Vec::new();
    for account in orphans {
        match store.delete(SERVICE, &account) {
            Ok(()) => forgotten.push(account),
            Err(error) => {
                tracing::warn!(%error, "the password of a setting was not forgotten");
                // It is tried again the next time.
                kept.insert(account);
            }
        }
    }
    if !forgotten.is_empty() {
        write_index(index, &kept);
    }
    forgotten
}

/// Forgets the passwords of the settings that the file of the user, `text`, which is `None` when
/// there is none, no longer names. Blocks on the keychain.
pub(crate) fn forget_orphans(text: Option<&str>) {
    if let Some(index) = index_path() {
        forget_orphans_in(text.unwrap_or("{}"), &KeyringStore, &index);
    }
}

/// `text`, a settings file, with the passwords of its addresses moved to `store`, and the
/// accounts they were kept under, or `None` when it holds none. A password the keychain refuses
/// stays where it is.
fn conceal(text: &str, store: &dyn CredentialStore) -> Option<(String, Vec<String>)> {
    let layer = layers::analyze(text, Origin::User).layer;
    let mut text = text.to_owned();
    let mut accounts = Vec::new();
    for key in ADDRESS_KEYS {
        let Some(Value::String(address)) = layer.get(key) else {
            continue;
        };
        let Some((bare, password)) = split(address) else {
            continue;
        };
        if let Err(error) = store.set(SERVICE, &bare, &password) {
            tracing::warn!(%error, "the password of a setting was not kept in the keychain");
            continue;
        }
        text = edit::set(&text, key, &Value::String(bare.clone()));
        accounts.push(bare);
    }
    (!accounts.is_empty()).then_some((text, accounts))
}

/// Moves the passwords of the user's settings file `text` to the keychain and writes the file
/// `path` again without them, when `path` still holds `text`. Gives the text as it is then, or
/// `None` when nothing was moved or the file could not be written, in which case the passwords
/// stay where they were.
pub(crate) fn keep_off_disk(text: &str, path: &Path) -> Option<String> {
    keep_off_disk_in(text, path, &KeyringStore, index_path().as_deref())
}

fn keep_off_disk_in(
    text: &str,
    path: &Path,
    store: &dyn CredentialStore,
    index: Option<&Path>,
) -> Option<String> {
    let (concealed, accounts) = conceal(text, store)?;
    // Whatever was written since, by an editor or another program, is not overwritten.
    if std::fs::read_to_string(path).ok().as_deref() != Some(text) {
        return None;
    }
    match std::fs::write(path, &concealed) {
        Ok(()) => {
            if let Some(index) = index {
                let mut known = read_index(index);
                known.extend(accounts);
                write_index(index, &known);
            }
            Some(concealed)
        }
        Err(error) => {
            tracing::warn!(%error, "the settings file was not written without its passwords");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use vireo_remote::MemoryStore;

    use super::*;

    #[test]
    fn the_password_is_cut_out_of_an_address() {
        let (bare, password) = split("http://me:secret@proxy.example:8080").unwrap();
        assert_eq!(bare, "http://me@proxy.example:8080");
        assert_eq!(password.as_str(), "secret");
        // A path or a query after it stays.
        let (bare, _) = split("https://me:p%40ss@host/feed.json?x=1").unwrap();
        assert_eq!(bare, "https://me@host/feed.json?x=1");
        // An '@' in the path is not a user.
        assert!(split("http://host/a:b@c").is_none());
        // Nothing to cut.
        assert!(split("http://me@proxy:8080").is_none());
        assert!(split("http://proxy:8080").is_none());
        assert!(split("system").is_none());
        assert!(split("http://me:@proxy").is_none());
    }

    #[test]
    fn the_password_goes_back_where_it_was() {
        let address = "http://me:secret@proxy.example:8080/x";
        let (bare, password) = split(address).unwrap();
        assert_eq!(join(&bare, &password), address);
        // A colon in the password stays in the password.
        let (bare, password) = split("http://me:a:b@proxy").unwrap();
        assert_eq!(password.as_str(), "a:b");
        assert_eq!(join(&bare, &password), "http://me:a:b@proxy");
    }

    #[test]
    fn a_setting_is_revealed_only_for_a_user_without_a_password() {
        let store = MemoryStore::new();
        store
            .set(SERVICE, "http://me@proxy:8080", "secret")
            .unwrap();
        assert_eq!(
            reveal_in("http://me@proxy:8080", &store),
            "http://me:secret@proxy:8080"
        );
        // Another user, another proxy, a word, or an address with its own password.
        assert_eq!(
            reveal_in("http://you@proxy:8080", &store),
            "http://you@proxy:8080"
        );
        assert_eq!(reveal_in("system", &store), "system");
        assert_eq!(reveal_in("http://proxy:8080", &store), "http://proxy:8080");
        assert_eq!(
            reveal_in("http://me:mine@proxy:8080", &store),
            "http://me:mine@proxy:8080"
        );
    }

    #[test]
    fn the_file_keeps_the_address_and_the_keychain_the_password() {
        let store = MemoryStore::new();
        let text = "{\n  // how requests go out\n  \"requests\": { \"proxy\": \"http://me:secret@proxy:8080\", \"verify_tls\": false },\n  \"update.feed_url\": \"https://u:p@feeds.example/feed.json\"\n}\n";
        let (written, accounts) = conceal(text, &store).unwrap();
        assert_eq!(
            accounts,
            ["http://me@proxy:8080", "https://u@feeds.example/feed.json"]
        );
        assert!(
            !written.contains("secret") && !written.contains("u:p@"),
            "{written}"
        );
        assert!(written.contains("// how requests go out"), "{written}");
        assert!(written.contains("\"verify_tls\": false"), "{written}");
        let settings = crate::settings::Settings::parse(&written).unwrap();
        assert_eq!(settings.requests.proxy, "http://me@proxy:8080");
        assert_eq!(
            settings.update.feed_url,
            "https://u@feeds.example/feed.json"
        );
        assert_eq!(
            store.get(SERVICE, "http://me@proxy:8080").unwrap().as_str(),
            "secret"
        );
        // The second time there is nothing to move.
        assert_eq!(conceal(&written, &store), None);
    }

    /// A keychain that refuses everything.
    struct Locked;

    impl CredentialStore for Locked {
        fn get(&self, _: &str, _: &str) -> Option<Zeroizing<String>> {
            None
        }

        fn set(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
            Err("locked".to_owned())
        }

        fn delete(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn a_password_the_keychain_refuses_stays_in_the_file() {
        let text = r#"{ "requests.proxy": "http://me:secret@proxy:8080" }"#;
        assert_eq!(conceal(text, &Locked), None);
    }

    /// A settings file in a folder of its own, with the passwords of its two addresses moved to
    /// a keychain, and the list of the accounts made.
    struct Kept {
        dir: tempfile::TempDir,
        store: Arc<MemoryStore>,
    }

    impl Kept {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            let text = r#"{ "requests.proxy": "http://me:one@proxy:8080", "update.feed_url": "https://u:two@feeds.example/feed.json" }"#;
            std::fs::write(&path, text).unwrap();
            let store = Arc::new(MemoryStore::new());
            keep_off_disk_in(text, &path, &*store, Some(&dir.path().join("index.json"))).unwrap();
            Self { dir, store }
        }

        fn forget_orphans(&self, text: &str) -> Vec<String> {
            forget_orphans_in(text, &*self.store, &self.dir.path().join("index.json"))
        }

        fn has(&self, account: &str) -> bool {
            self.store.get(SERVICE, account).is_some()
        }
    }

    #[test]
    fn a_password_is_forgotten_when_no_setting_names_its_address_any_more() {
        let kept = Kept::new();
        assert!(kept.has("http://me@proxy:8080") && kept.has("https://u@feeds.example/feed.json"));

        // Both are still named: nothing is forgotten.
        let same = r#"{ "requests.proxy": "http://me@proxy:8080", "update.feed_url": "https://u@feeds.example/feed.json" }"#;
        assert_eq!(kept.forget_orphans(same), Vec::<String>::new());

        // The proxy was deleted, the feed was given another user: neither password is wanted.
        let changed = r#"{ "update.feed_url": "https://v@feeds.example/feed.json" }"#;
        let mut forgotten = kept.forget_orphans(changed);
        forgotten.sort();
        assert_eq!(
            forgotten,
            ["http://me@proxy:8080", "https://u@feeds.example/feed.json"]
        );
        assert!(
            !kept.has("http://me@proxy:8080") && !kept.has("https://u@feeds.example/feed.json")
        );
        // They are not asked about again.
        assert_eq!(kept.forget_orphans(changed), Vec::<String>::new());
    }

    #[test]
    fn nothing_is_forgotten_while_the_file_has_a_mistake_or_for_what_was_never_listed() {
        let kept = Kept::new();
        assert_eq!(
            kept.forget_orphans("{ \"requests.proxy\": "),
            Vec::<String>::new()
        );
        assert!(kept.has("http://me@proxy:8080"));
        // A password this list does not know, such as one an older version made, stays.
        kept.store.set(SERVICE, "http://old@proxy", "x").unwrap();
        assert_eq!(kept.forget_orphans("{}").len(), 2);
        assert!(kept.has("http://old@proxy"));
        // An address that still names a password of its own is not an account.
        let own = r#"{ "requests.proxy": "http://me:pw@proxy:8080" }"#;
        assert!(named_accounts(own).contains("http://me@proxy:8080"));
    }

    #[test]
    fn the_file_is_written_again_unless_it_changed_meanwhile() {
        let dir = std::env::temp_dir().join(format!("vireo-secrets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let text = r#"{ "requests.proxy": "http://me:secret@proxy:8080" }"#;
        let store = Arc::new(MemoryStore::new());

        std::fs::write(&path, "{ \"editor.tab_size\": 2 }").unwrap();
        assert_eq!(keep_off_disk_in(text, &path, &*store, None), None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ \"editor.tab_size\": 2 }"
        );

        std::fs::write(&path, text).unwrap();
        let kept = keep_off_disk_in(text, &path, &*store, None).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), kept);
        assert!(!kept.contains("secret"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
