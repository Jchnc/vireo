//! Installing from a registry: downloading a package, checking it against
//! the index, unpacking it beside the extensions folder, and, once the
//! caller has asked the user, putting it in place or taking an update back.
//!
//! Nothing is trusted before it has passed every check, in this order: the
//! version can run here, the digest matches the index, the signature
//! matches the publisher's key, the package holds the extension the index
//! lists, the publisher's key is the one the extension was installed with,
//! and the extension itself passes the same checks as any other install.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use semver::Version;
use vireo_extensions::{API_VERSION, Extension, Finding, Manifest, Permission, Prepared, prepare};

use crate::client::{Client, Progress};
use crate::error::{Error, Result, io_error};
use crate::index::{Listing, MAX_PACKAGE_BYTES, Release};
use crate::ledger::{Ledger, Record, Store, Vouched, version_in};
use crate::location::Location;
use crate::starters;
use crate::trust::{self, Trust};

/// How long a README or an icon fetched before is used without asking
/// the server again.
const FRESH_SMALL: Duration = Duration::from_hours(1);

/// A registry of the gallery.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// The registry built into Vireo.
    Starters,
    /// A registry the user added, by the location of its index.
    Registry(Location),
}

impl Source {
    /// How the registry is written in the settings; empty for the starters.
    pub fn address(&self) -> String {
        match self {
            Self::Starters => String::new(),
            Self::Registry(location) => location.to_string(),
        }
    }
}

/// What the gallery needs to fetch and install: where its files are, and which
/// Vireo it installs for.
pub struct Gallery {
    /// Fetches and caches.
    pub client: Client,
    /// Keeps the record of installs and the versions they replaced.
    pub store: Store,
    /// The folder extensions are installed into.
    pub extensions_dir: PathBuf,
    /// The version of this Vireo.
    pub vireo: Version,
}

impl Gallery {
    /// A gallery that keeps its files in `store_root` and installs into
    /// `extensions_dir`.
    pub fn new(store_root: impl Into<PathBuf>, extensions_dir: impl Into<PathBuf>) -> Self {
        let store = Store::new(store_root);
        Self {
            client: Client::new(store.cache_dir()),
            store,
            extensions_dir: extensions_dir.into(),
            vireo: vireo_update::current_version(),
        }
    }

    /// The README of `listing`, if the registry has one.
    pub fn readme(&self, source: &Source, listing: &Listing) -> Option<String> {
        match source {
            Source::Starters => starters::readme(listing),
            Source::Registry(index) => {
                let location = index.index_file().join(listing.readme.as_deref()?).ok()?;
                let fetched = self.client.small_file(&location, FRESH_SMALL).ok()?;
                String::from_utf8(fetched.bytes).ok()
            }
        }
    }

    /// The icon of `listing` as a file of the cache, if the registry has one.
    pub fn icon(&self, source: &Source, listing: &Listing) -> Option<PathBuf> {
        let Source::Registry(index) = source else {
            return None;
        };
        let location = index.index_file().join(listing.icon.as_deref()?).ok()?;
        let extension = Path::new(&location.file_name())
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|extension| {
                matches!(extension.as_str(), "png" | "svg" | "jpg" | "jpeg" | "webp")
            })?;
        let fetched = self.client.small_file(&location, FRESH_SMALL).ok()?;
        let path = self
            .store
            .cache_dir()
            .join("icons")
            .join(format!("{}.{extension}", listing.id));
        let kept = fs::read(&path).is_ok_and(|have| have == fetched.bytes);
        if !kept {
            fs::create_dir_all(path.parent()?).ok()?;
            vireo_fs::write_atomic(&path, &fetched.bytes).ok()?;
        }
        Some(path)
    }

    /// Downloads and checks `release` of `listing` and unpacks it beside the
    /// extensions folder. The caller asks the user and then calls
    /// [`Candidate::commit`]; dropping the candidate discards it.
    pub fn prepare(
        &self,
        source: &Source,
        listing: &Listing,
        release: &Release,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<Candidate> {
        self.check_runs(listing, release)?;
        let (folder, trust, cleanup) = match source {
            Source::Starters => {
                let folder = starters::unpack(&release.url, &self.store.scratch_dir())?;
                (folder.clone(), Trust::Bundled, folder)
            }
            Source::Registry(index) => {
                let package = self.download(index, listing, release, cancel, on_progress)?;
                let trust = match trust::verify(listing, release) {
                    Ok(trust) => trust,
                    Err(error) => {
                        let _ = fs::remove_file(&package);
                        return Err(error);
                    }
                };
                (package.clone(), trust, package)
            }
        };
        let prepared = prepare(&folder, &self.extensions_dir);
        // The package or the unpacked starter has done its job.
        remove(&cleanup);
        let prepared = prepared?;
        confirm_manifest(listing, release, prepared.manifest())?;
        self.store
            .read_ledger()?
            .check_continuity(&listing.id, &trust, &listing.publisher)?;
        Ok(Candidate {
            prepared,
            trust,
            registry: source.address(),
            store: self.store.clone(),
        })
    }

    /// Why Vireo cannot run `release`, if it cannot.
    fn check_runs(&self, listing: &Listing, release: &Release) -> Result<()> {
        if release.yanked {
            return Err(Error::Withdrawn {
                name: listing.name.clone(),
                version: release.version.clone(),
                reason: release.yank_reason.clone(),
            });
        }
        if release.api > API_VERSION {
            return Err(Error::Incompatible(format!(
                "{} {} is written for extension API {}, and this Vireo implements {API_VERSION}. \
                 Update Vireo to install it.",
                listing.name, release.version, release.api
            )));
        }
        if !release.runs_on(&self.vireo) {
            let minimum = release.min_vireo.as_deref().unwrap_or_default();
            return Err(Error::Incompatible(format!(
                "{} {} needs Vireo {minimum} or newer, and this is Vireo {}.",
                listing.name, release.version, self.vireo
            )));
        }
        Ok(())
    }

    /// Fetches the package into the scratch folder and checks its digest.
    fn download(
        &self,
        index: &Location,
        listing: &Listing,
        release: &Release,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<PathBuf> {
        if release.size > MAX_PACKAGE_BYTES {
            return Err(Error::Index(format!(
                "version {} of {} is larger than {} MiB",
                release.version,
                listing.id,
                MAX_PACKAGE_BYTES >> 20
            )));
        }
        let location = index.index_file().join(&release.url)?;
        let scratch = self.store.scratch_dir();
        let stem = format!("{}-{}", listing.id, release.version);
        let part = scratch.join(format!("{stem}.vireoext.part"));
        let package = scratch.join(format!("{stem}.vireoext"));
        self.client
            .download(&location, &part, release.size, cancel, on_progress)?;
        let actual = vireo_update::sha256_file(&part)?;
        if !actual.eq_ignore_ascii_case(release.sha256.trim()) {
            // Fetching a file that is wrong would only be wrong again.
            let _ = fs::remove_file(&part);
            return Err(Error::Digest {
                expected: release.sha256.clone(),
                actual,
            });
        }
        fs::rename(&part, &package).map_err(io_error(&package))?;
        Ok(package)
    }

    /// Puts back the version of `extension` that its last update replaced,
    /// and keeps the version that is replaced now, so that rolling back
    /// twice returns to where it started.
    pub fn rollback(&self, extension: &Extension) -> Result<Extension> {
        let id = &extension.manifest.id;
        let previous = self.store.previous_dir(id);
        let record = self.store.read_ledger()?.get(id).cloned();
        let Some(previous_version) = version_in(&previous) else {
            return Err(Error::NotListed(format!(
                "there is no earlier version of {} to go back to",
                extension.manifest.name
            )));
        };
        let current = &extension.dir;
        // The two folders trade places through a third name.
        let aside = previous.with_extension("swap");
        let _ = fs::remove_dir_all(&aside);
        fs::rename(current, &aside).map_err(io_error(current))?;
        if let Err(error) = fs::rename(&previous, current) {
            let _ = fs::rename(&aside, current);
            return Err(io_error(&previous)(error));
        }
        fs::rename(&aside, &previous).map_err(io_error(&aside))?;
        let restored = Extension::load(current)
            .map_err(|error| vireo_extensions::PackageError::Source(error.to_string()))?;
        self.store.update_ledger(|ledger| {
            ledger.set(
                id,
                Record {
                    version: previous_version,
                    registry: record
                        .as_ref()
                        .map(|r| r.registry.clone())
                        .unwrap_or_default(),
                    // The version that comes back is vouched for as it was when it was installed.
                    vouched: record.as_ref().map_or(Vouched::Unsigned, |record| {
                        record
                            .previous_vouched
                            .clone()
                            .unwrap_or_else(|| record.vouched.clone())
                    }),
                    previous: Some(extension.manifest.version.clone()),
                    previous_vouched: record.map(|record| record.vouched),
                },
            );
        })?;
        Ok(restored)
    }

    /// The version a rollback of `id` would go back to.
    pub fn previous_version(&self, id: &str) -> Option<String> {
        version_in(&self.store.previous_dir(id))
    }
}

fn remove(path: &Path) {
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

/// The package must be the extension the index lists, not another one under
/// its name.
fn confirm_manifest(listing: &Listing, release: &Release, manifest: &Manifest) -> Result<()> {
    if manifest.id == listing.id && manifest.version == release.version {
        return Ok(());
    }
    Err(Error::Mismatch {
        expected: format!("{} {}", listing.id, release.version),
        found: format!("{} {}", manifest.id, manifest.version),
    })
}

/// An extension that was downloaded, checked and unpacked, waiting for the
/// user to agree to install it.
///
/// Dropping it discards what was unpacked.
#[derive(Debug)]
pub struct Candidate {
    prepared: Prepared,
    trust: Trust,
    registry: String,
    store: Store,
}

impl Candidate {
    /// The manifest of what is about to be installed.
    pub fn manifest(&self) -> &Manifest {
        self.prepared.manifest()
    }

    /// How the package is vouched for.
    pub fn trust(&self) -> &Trust {
        &self.trust
    }

    /// The installed extension with the same id that this one replaces.
    pub fn replaces(&self) -> Option<&Extension> {
        self.prepared.replaces()
    }

    /// Findings of the check that do not stop the install.
    pub fn warnings(&self) -> &[Finding] {
        self.prepared.warnings()
    }

    /// What the extension asks for that the user has not allowed yet: all
    /// of its permissions for a new install, those the installed version
    /// did not ask for for an update.
    pub fn new_permissions(&self) -> Vec<Permission> {
        let asked = &self.manifest().permissions;
        match self.replaces() {
            Some(old) => asked
                .iter()
                .copied()
                .filter(|permission| !old.manifest.permissions.contains(permission))
                .collect(),
            None => asked.clone(),
        }
    }

    /// Installs the extension, keeps the version it replaces for a
    /// rollback, and records where it came from.
    pub fn commit(self) -> Result<Extension> {
        let Self {
            prepared,
            trust,
            registry,
            store,
        } = self;
        let id = prepared.manifest().id.clone();
        let before = prepared.replaces().map(|old| old.manifest.version.clone());
        let extension = if before.is_some() {
            prepared.commit_keeping(&store.previous_dir(&id))?
        } else {
            let _ = fs::remove_dir_all(store.previous_dir(&id));
            prepared.commit()?
        };
        // A record that was not saved is told of: without it the key of the publisher is not
        // remembered, and the next update could be signed with another.
        let recorded = store.update_ledger(|ledger| {
            let previous_vouched = ledger
                .get(&id)
                .filter(|record| Some(&record.version) == before.as_ref())
                .map(|record| record.vouched.clone());
            ledger.set(
                &id,
                Record {
                    version: extension.manifest.version.clone(),
                    registry,
                    vouched: Vouched::from(&trust),
                    previous: before,
                    previous_vouched,
                },
            );
        });
        if let Err(error) = recorded {
            tracing::warn!("the record of {id} was not saved: {error}");
            return Err(error);
        }
        Ok(extension)
    }
}

/// The ledger's view for callers that only read it.
pub fn record_of(ledger: &Ledger, id: &str) -> Option<Record> {
    ledger.get(id).cloned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::publish::{PublishOptions, publish};
    use vireo_update::KeyPair;

    pub(crate) fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("creates");
        fs::write(path, text).expect("writes");
    }

    /// A folder of an extension `acme.words` of `version` asking for `permissions`.
    pub(crate) fn extension(dir: &Path, version: &str, permissions: &str) {
        write(
            dir,
            "extension.toml",
            &format!(
                "id = \"acme.words\"\nname = \"Words\"\nversion = \"{version}\"\n\
                 description = \"Counts words.\"\nmain = \"init.luau\"\n\
                 permissions = [{permissions}]\ncategories = [\"Tools\"]\n"
            ),
        );
        write(dir, "init.luau", "print('hi')\n");
        write(dir, "README.md", "# Words\n");
    }

    pub(crate) struct Fixture {
        pub root: tempfile::TempDir,
        pub registry: PathBuf,
        pub gallery: Gallery,
        pub keys: KeyPair,
    }

    impl Fixture {
        pub(crate) fn new() -> Self {
            let root = tempfile::tempdir().expect("temp dir");
            let registry = root.path().join("registry");
            let gallery = Gallery::new(root.path().join("store"), root.path().join("extensions"));
            Self {
                root,
                registry,
                gallery,
                keys: KeyPair::generate().expect("a key"),
            }
        }

        /// Publishes `version` of the extension to the registry folder, signed unless
        /// `sign` is false.
        pub(crate) fn publish(&self, version: &str, permissions: &str, sign: bool) {
            self.publish_in(&self.registry, &self.keys, version, permissions, sign);
        }

        /// Publishes into another registry, with another key.
        pub(crate) fn publish_in(
            &self,
            registry: &Path,
            keys: &KeyPair,
            version: &str,
            permissions: &str,
            sign: bool,
        ) {
            let source = self.root.path().join(format!("source-{version}"));
            extension(&source, version, permissions);
            publish(&PublishOptions {
                folder: source,
                registry: registry.to_owned(),
                key: sign.then(|| KeyPair::from_seed_hex(&keys.seed_hex()).expect("a key")),
                publisher: Some("Acme".to_owned()),
                base_url: None,
                min_vireo: None,
                notes: None,
                icon: None,
            })
            .expect("publishes");
        }

        pub(crate) fn source(&self) -> Source {
            Source::Registry(Location::Disk(self.registry.clone()))
        }

        pub(crate) fn listing(&self) -> Listing {
            self.listing_in(&self.registry)
        }

        pub(crate) fn listing_in(&self, registry: &Path) -> Listing {
            let (index, _) = self
                .gallery
                .client
                .index(&Location::Disk(registry.to_owned()), Duration::ZERO)
                .expect("reads");
            index.get("acme.words").expect("listed").clone()
        }

        pub(crate) fn prepare(&self, version: &str) -> Result<Candidate> {
            self.prepare_in(&self.registry, version)
        }

        pub(crate) fn prepare_in(&self, registry: &Path, version: &str) -> Result<Candidate> {
            let listing = self.listing_in(registry);
            let release = listing.release(version).expect("a release").clone();
            let source = Source::Registry(Location::Disk(registry.to_owned()));
            self.gallery.prepare(
                &source,
                &listing,
                &release,
                &AtomicBool::new(false),
                &mut |_| {},
            )
        }
    }

    #[test]
    fn nothing_is_installed_while_the_record_of_keys_cannot_be_read() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        // Another publisher's package, under the same id, as it would be accepted by a ledger
        // that read as empty.
        let other = fixture.root.path().join("other");
        fixture.publish_in(
            &other,
            &KeyPair::generate().expect("a key"),
            "1.1.0",
            "",
            true,
        );
        let ledger = fixture.gallery.store.root().join("installed.json");
        fs::write(&ledger, "{ \"entries\": ").expect("damages");

        assert!(matches!(
            fixture.prepare_in(&other, "1.1.0"),
            Err(Error::Ledger { .. })
        ));
        // The damaged file is left as it was, for the person to look at.
        assert_eq!(
            fs::read_to_string(&ledger).expect("reads"),
            "{ \"entries\": "
        );
    }

    #[test]
    fn a_signed_package_installs_verified_and_is_recorded() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let candidate = fixture.prepare("1.0.0").expect("prepares");
        assert!(matches!(candidate.trust(), Trust::Verified { .. }));
        assert!(candidate.replaces().is_none());
        let installed = candidate.commit().expect("commits");
        assert_eq!(installed.manifest.version, "1.0.0");
        let record = fixture
            .gallery
            .store
            .ledger()
            .get("acme.words")
            .cloned()
            .expect("recorded");
        assert_eq!(record.version, "1.0.0");
        assert!(matches!(record.vouched, Vouched::Verified { .. }));
        // The package that was downloaded is not kept.
        assert_eq!(
            fs::read_dir(fixture.gallery.store.scratch_dir()).map_or(0, Iterator::count),
            0
        );
    }

    #[test]
    fn an_unsigned_package_installs_as_unsigned() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", false);
        let candidate = fixture.prepare("1.0.0").expect("prepares");
        assert_eq!(candidate.trust(), &Trust::Unsigned);
    }

    #[test]
    fn a_tampered_package_is_refused_before_it_is_unpacked() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let package = fixture
            .registry
            .join("packages")
            .join("acme.words-1.0.0.vireoext");
        let mut bytes = fs::read(&package).expect("reads");
        let last = bytes.len() / 2;
        bytes[last] ^= 0xff;
        fs::write(&package, bytes).expect("writes");
        let error = fixture.prepare("1.0.0").expect_err("refused");
        assert!(matches!(error, Error::Digest { .. }), "{error}");
        assert!(!fixture.gallery.extensions_dir.join("acme.words").exists());
        assert_eq!(
            fs::read_dir(fixture.gallery.store.scratch_dir()).map_or(0, Iterator::count),
            0
        );
    }

    #[test]
    fn a_package_with_a_forged_signature_is_refused() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let index_path = fixture.registry.join("index.json");
        let mut index: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&index_path).expect("reads")).expect("json");
        let stranger = KeyPair::generate().expect("a key");
        let release = &index["extensions"][0]["versions"][0];
        let forged = trust::sign(
            &stranger,
            "acme.words",
            "1.0.0",
            release["sha256"].as_str().expect("a digest"),
        );
        index["extensions"][0]["versions"][0]["signature"] = forged.into();
        fs::write(&index_path, index.to_string()).expect("writes");
        let error = fixture.prepare("1.0.0").expect_err("refused");
        assert!(matches!(error, Error::Signature), "{error}");
    }

    #[test]
    fn a_package_that_is_another_extension_is_refused() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", false);
        let index_path = fixture.registry.join("index.json");
        let text = fs::read_to_string(&index_path).expect("reads");
        // The index claims it is version 1.0.1, the package says 1.0.0.
        fs::write(
            &index_path,
            text.replace("\"version\": \"1.0.0\"", "\"version\": \"1.0.1\""),
        )
        .expect("writes");
        let error = fixture.prepare("1.0.1").expect_err("refused");
        assert!(matches!(error, Error::Mismatch { .. }), "{error}");
    }

    #[test]
    fn an_update_shows_only_the_permissions_it_adds() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "\"network\"", true);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        fixture.publish("1.1.0", "\"network\", \"process\"", true);
        let update = fixture.prepare("1.1.0").expect("prepares");
        assert_eq!(
            update.replaces().map(|old| old.manifest.version.as_str()),
            Some("1.0.0")
        );
        assert_eq!(update.new_permissions(), [Permission::Process]);
        assert_eq!(update.manifest().permissions.len(), 2);
    }

    #[test]
    fn an_update_keeps_the_old_version_for_a_rollback_and_back() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        fixture.publish("1.1.0", "", true);
        let updated = fixture
            .prepare("1.1.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        assert_eq!(updated.manifest.version, "1.1.0");
        assert_eq!(
            fixture.gallery.previous_version("acme.words").as_deref(),
            Some("1.0.0")
        );

        let rolled = fixture.gallery.rollback(&updated).expect("rolls back");
        assert_eq!(rolled.manifest.version, "1.0.0");
        assert_eq!(rolled.dir, updated.dir);
        assert_eq!(
            fixture.gallery.previous_version("acme.words").as_deref(),
            Some("1.1.0")
        );
        let record = fixture
            .gallery
            .store
            .ledger()
            .get("acme.words")
            .cloned()
            .expect("recorded");
        assert_eq!(
            (record.version.as_str(), record.previous.as_deref()),
            ("1.0.0", Some("1.1.0"))
        );

        let forward = fixture.gallery.rollback(&rolled).expect("rolls forward");
        assert_eq!(forward.manifest.version, "1.1.0");
    }

    #[test]
    fn a_rollback_puts_back_how_the_old_version_was_vouched_for() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", false);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        fixture.publish("1.1.0", "", true);
        let updated = fixture
            .prepare("1.1.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        let vouched = || {
            let record = fixture.gallery.store.ledger().get("acme.words").cloned();
            let record = record.expect("recorded");
            (record.vouched, record.previous_vouched)
        };
        assert!(matches!(
            vouched(),
            (Vouched::Verified { .. }, Some(Vouched::Unsigned))
        ));

        let rolled = fixture.gallery.rollback(&updated).expect("rolls back");
        assert!(matches!(
            vouched(),
            (Vouched::Unsigned, Some(Vouched::Verified { .. }))
        ));
        fixture.gallery.rollback(&rolled).expect("rolls forward");
        assert!(matches!(
            vouched(),
            (Vouched::Verified { .. }, Some(Vouched::Unsigned))
        ));
    }

    #[test]
    fn a_rollback_without_an_earlier_version_says_so() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let installed = fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        let error = fixture
            .gallery
            .rollback(&installed)
            .expect_err("nothing to go back to");
        assert!(error.to_string().contains("no earlier version"));
        assert!(installed.dir.is_dir());
    }

    #[test]
    fn an_update_signed_with_another_key_is_refused() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        // The same extension, published again by someone holding another key.
        let elsewhere = fixture.root.path().join("elsewhere");
        let stranger = KeyPair::generate().expect("a key");
        fixture.publish_in(&elsewhere, &stranger, "1.1.0", "", true);
        let error = fixture
            .prepare_in(&elsewhere, "1.1.0")
            .expect_err("refused");
        assert!(matches!(error, Error::KeyChanged { .. }), "{error}");
        // Unsigned is no better than a stranger's key.
        let unsigned = fixture.root.path().join("unsigned");
        fixture.publish_in(&unsigned, &stranger, "1.2.0", "", false);
        assert!(matches!(
            fixture.prepare_in(&unsigned, "1.2.0").expect_err("refused"),
            Error::KeyChanged { .. }
        ));
    }

    #[test]
    fn an_update_after_a_key_handover_is_accepted() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        let new = KeyPair::generate().expect("a key");
        crate::maintain::rotate_key(&fixture.registry, &fixture.keys, &new).expect("rotates");
        fixture.publish_in(&fixture.registry, &new, "1.1.0", "", true);
        let candidate = fixture.prepare("1.1.0").expect("the chain checks");
        let installed = candidate.commit().expect("commits");
        assert_eq!(installed.manifest.version, "1.1.0");
        // The new key is the one kept now, so a break of the chain later is caught.
        let record = fixture.gallery.store.ledger().get("acme.words").cloned();
        assert!(matches!(
            record.map(|record| record.vouched),
            Some(Vouched::Verified { key, .. }) if key == new.public().to_hex()
        ));
    }

    #[test]
    fn a_key_handover_without_the_old_keys_statement_is_refused() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture
            .prepare("1.0.0")
            .expect("prepares")
            .commit()
            .expect("commits");
        let new = KeyPair::generate().expect("a key");
        crate::maintain::rotate_key(&fixture.registry, &fixture.keys, &new).expect("rotates");
        // Someone who edited the statement out of the index.
        let path = fixture.registry.join("index.json");
        let mut index: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("reads")).expect("json");
        index["extensions"][0]["publisher"]["previous_keys"] = serde_json::json!([]);
        fs::write(&path, index.to_string()).expect("writes");
        assert!(matches!(
            fixture.prepare("1.0.0").expect_err("refused"),
            Error::KeyChanged { .. }
        ));
    }

    #[test]
    fn a_withdrawn_version_is_never_installed() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        crate::maintain::yank(
            &fixture.registry,
            "acme.words",
            "1.0.0",
            Some("Deletes files"),
            false,
        )
        .expect("yanks");
        let error = fixture.prepare("1.0.0").expect_err("refused");
        assert!(matches!(error, Error::Withdrawn { .. }), "{error}");
        assert_eq!(
            error.to_string(),
            "Words 1.0.0 was withdrawn by its publisher: Deletes files."
        );
        assert!(!fixture.gallery.extensions_dir.join("acme.words").exists());
    }

    #[test]
    fn a_release_that_needs_a_newer_vireo_is_not_installed() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let mut listing = fixture.listing();
        listing.versions[0].min_vireo = Some("99.0.0".to_owned());
        let release = listing.versions[0].clone();
        let error = fixture
            .gallery
            .prepare(
                &fixture.source(),
                &listing,
                &release,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .expect_err("refused");
        assert!(matches!(error, Error::Incompatible(_)));
        assert!(error.to_string().contains("99.0.0"));
        listing.versions[0].min_vireo = None;
        listing.versions[0].api = 2;
        let release = listing.versions[0].clone();
        let error = fixture
            .gallery
            .prepare(
                &fixture.source(),
                &listing,
                &release,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .expect_err("refused");
        assert!(error.to_string().contains("extension API 2"));
    }

    #[test]
    fn the_starters_install_without_a_download() {
        let root = tempfile::tempdir().expect("temp dir");
        let gallery = Gallery::new(root.path().join("store"), root.path().join("extensions"));
        let index = starters::index();
        let listing = index.get("vireo.word-count").expect("a starter");
        let release = listing.versions[0].clone();
        let candidate = gallery
            .prepare(
                &Source::Starters,
                listing,
                &release,
                &AtomicBool::new(false),
                &mut |_| {},
            )
            .expect("prepares");
        assert_eq!(candidate.trust(), &Trust::Bundled);
        let installed = candidate.commit().expect("commits");
        assert!(installed.dir.join("init.luau").is_file());
        assert!(gallery.readme(&Source::Starters, listing).is_some());
    }
}
