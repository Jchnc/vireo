//! Preparing a release for a registry: packing the extension, hashing and
//! signing the package, and adding it to the registry's index.
//!
//! A registry is a folder of static files, so it can be served from a git
//! repository, a release page or any web server:
//!
//! ```text
//! registry/
//!   index.json
//!   packages/acme.word-count-1.2.0.vireoext
//!   readmes/acme.word-count.md
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use vireo_extensions::{API_VERSION, Manifest, pack, package_name};
use vireo_update::KeyPair;

use crate::error::{Error, Result, io_error};
use crate::index::{IndexFile, Listing, Publisher, Release, SCHEMA};
use crate::location::INDEX_FILE;
use crate::trust;

/// Folder of a registry that holds the packages.
const PACKAGES_DIR: &str = "packages";

/// Folder of a registry that holds the READMEs.
const READMES_DIR: &str = "readmes";

/// Folder of a registry that holds the icons.
const ICONS_DIR: &str = "icons";

/// What to publish and where.
pub struct PublishOptions {
    /// The extension's folder.
    pub folder: PathBuf,
    /// The registry's folder.
    pub registry: PathBuf,
    /// The publisher's key; without it the release is listed unsigned.
    pub key: Option<KeyPair>,
    /// The publisher's name; read from the index, or else from the first
    /// author of the manifest, when left out.
    pub publisher: Option<String>,
    /// The address the registry is served from. Links in the index are
    /// relative without it, which keeps the registry movable.
    pub base_url: Option<String>,
    /// The oldest Vireo that runs the release.
    pub min_vireo: Option<String>,
    /// What changed in this release, in a sentence or two.
    pub notes: Option<String>,
    /// A PNG or SVG file that is copied into the registry as the extension's icon.
    pub icon: Option<PathBuf>,
}

/// What was published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    /// The extension's id.
    pub id: String,
    /// The version.
    pub version: String,
    /// The package in the registry's folder.
    pub package: PathBuf,
    /// Its SHA-256 digest.
    pub sha256: String,
    /// Its size in bytes.
    pub size: u64,
    /// Whether the release is signed.
    pub signed: bool,
    /// The index that now lists it.
    pub index: PathBuf,
    /// Findings of the check that did not stop the release.
    pub warnings: Vec<String>,
}

/// Packs the extension, signs the package and adds it to the registry's
/// index, creating the registry when the folder has none.
///
/// A published version never changes: publishing a version again is only
/// accepted when the package is byte for byte the same.
pub fn publish(options: &PublishOptions) -> Result<Published> {
    let packages = options.registry.join(PACKAGES_DIR);
    fs::create_dir_all(&packages).map_err(io_error(&packages))?;
    let index_path = options.registry.join(INDEX_FILE);
    let mut index = read_index(&index_path)?;

    // Packed beside the registry first, so a failed check leaves nothing in it.
    let staging = options.registry.join(".publishing.vireoext");
    let (extension, warnings) = pack(&options.folder, &staging)?;
    let manifest = &extension.manifest;
    let name = package_name(manifest);
    let package = packages.join(&name);
    let sha256 = vireo_update::sha256_file(&staging)?;
    let size = fs::metadata(&staging).map_err(io_error(&staging))?.len();

    let at = match listing_position(&index, options, manifest, &sha256) {
        Ok(at) => at,
        Err(error) => {
            let _ = fs::remove_file(&staging);
            return Err(error);
        }
    };
    fs::rename(&staging, &package).map_err(io_error(&package))?;

    let signature = options
        .key
        .as_ref()
        .map(|keys| trust::sign(keys, &manifest.id, &manifest.version, &sha256));
    let link = |folder: &str, file: &str| match options.base_url.as_deref() {
        Some(base) => format!("{}/{folder}/{file}", base.trim_end_matches('/')),
        None => format!("{folder}/{file}"),
    };
    let release = Release {
        version: manifest.version.clone(),
        url: link(PACKAGES_DIR, &name),
        sha256: sha256.clone(),
        size,
        signature: signature.clone(),
        api: manifest.api_version().parse().unwrap_or(API_VERSION),
        min_vireo: options.min_vireo.clone(),
        permissions: manifest
            .permissions
            .iter()
            .map(|permission| permission.name().to_owned())
            .collect(),
        date: Some(today()),
        notes: options.notes.clone(),
        yanked: false,
        yank_reason: None,
    };
    let readme =
        copy_readme(options, &extension.dir, &manifest.id)?.map(|file| link(READMES_DIR, &file));
    let icon = copy_icon(options, &manifest.id)?.map(|file| link(ICONS_DIR, &file));

    let at = if let Some(at) = at {
        at
    } else {
        index.extensions.push(new_listing(options, manifest)?);
        index.extensions.len() - 1
    };
    describe(
        &mut index.extensions[at],
        options,
        manifest,
        (readme, icon),
        release,
    );
    index.extensions.sort_by(|a, b| a.id.cmp(&b.id));
    index.updated = Some(today());
    write_index(&index_path, &index)?;

    Ok(Published {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        package,
        sha256,
        size,
        signed: signature.is_some(),
        index: index_path,
        warnings: warnings.iter().map(ToString::to_string).collect(),
    })
}

/// The place of the extension's listing in the index, if it has one, after
/// checking that this release may be added to it: a published version has
/// not changed, and the publisher's key has not been dropped or swapped.
fn listing_position(
    index: &IndexFile,
    options: &PublishOptions,
    manifest: &Manifest,
    sha256: &str,
) -> Result<Option<usize>> {
    let Some(at) = index
        .extensions
        .iter()
        .position(|listing| listing.id == manifest.id)
    else {
        return Ok(None);
    };
    let listing = &index.extensions[at];
    if let Some(release) = listing.release(&manifest.version)
        && release.sha256 != sha256
    {
        return Err(Error::Publish(format!(
            "{} {} is already published with other contents. A published version never \
             changes; raise `version` in extension.toml.",
            manifest.id, manifest.version
        )));
    }
    let key = options.key.as_ref().map(|keys| keys.public().to_hex());
    match (&listing.publisher.key, &key) {
        (Some(listed), Some(new)) if listed != new => Err(Error::Publish(format!(
            "{} is listed with the key {listed}, and this key is {new}. To change the key, hand \
             the registry over to it with `vireo ext rotate-key`.",
            manifest.id
        ))),
        (Some(_), None) => Err(Error::Publish(format!(
            "{} is listed with a publisher key, so a release without a signature would be \
             refused by everyone who installed it. Sign it with --key.",
            manifest.id
        ))),
        _ => Ok(Some(at)),
    }
}

/// An empty listing for an extension the registry has not listed before.
fn new_listing(options: &PublishOptions, manifest: &Manifest) -> Result<Listing> {
    let publisher = options
        .publisher
        .clone()
        .or_else(|| manifest.authors.first().cloned())
        .ok_or_else(|| {
            Error::Publish(
                "name the publisher with --publisher, or list an author in extension.toml"
                    .to_owned(),
            )
        })?;
    Ok(Listing {
        id: manifest.id.clone(),
        name: String::new(),
        publisher: Publisher {
            name: publisher,
            key: None,
            previous_keys: Vec::new(),
        },
        description: String::new(),
        categories: Vec::new(),
        tags: Vec::new(),
        icon: None,
        readme: None,
        homepage: None,
        repository: None,
        license: None,
        featured: false,
        versions: Vec::new(),
    })
}

/// Brings the listing up to date with the manifest and adds the release,
/// replacing the one of the same version.
fn describe(
    listing: &mut Listing,
    options: &PublishOptions,
    manifest: &Manifest,
    (readme, icon): (Option<String>, Option<String>),
    release: Release,
) {
    listing.name.clone_from(&manifest.name);
    listing.description = manifest.description.clone().unwrap_or_default();
    listing.categories.clone_from(&manifest.categories);
    listing.tags.clone_from(&manifest.keywords);
    listing.homepage.clone_from(&manifest.homepage);
    listing.repository.clone_from(&manifest.repository);
    if let Some(name) = &options.publisher {
        listing.publisher.name.clone_from(name);
    }
    if let Some(keys) = &options.key {
        listing.publisher.key = Some(keys.public().to_hex());
    }
    if readme.is_some() {
        listing.readme = readme;
    }
    if icon.is_some() {
        listing.icon = icon;
    }
    listing
        .versions
        .retain(|old| old.version != release.version);
    listing.versions.push(release);
    listing
        .versions
        .sort_by(|a, b| match (b.semver(), a.semver()) {
            (Some(b), Some(a)) => b.cmp(&a),
            _ => std::cmp::Ordering::Equal,
        });
}

pub(crate) fn read_index(path: &Path) -> Result<IndexFile> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let file: IndexFile = serde_json::from_str(&text).map_err(|error| {
                Error::Publish(format!("{} is not an index: {error}", path.display()))
            })?;
            if file.schema != SCHEMA {
                return Err(Error::Publish(format!(
                    "{} has layout version {}, and this Vireo writes version {SCHEMA}",
                    path.display(),
                    file.schema
                )));
            }
            Ok(file)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(IndexFile {
            schema: SCHEMA,
            name: None,
            updated: None,
            extensions: Vec::new(),
        }),
        Err(error) => Err(io_error(path)(error)),
    }
}

pub(crate) fn write_index(path: &Path, index: &IndexFile) -> Result<()> {
    let mut text = serde_json::to_string_pretty(index)
        .map_err(std::io::Error::other)
        .map_err(io_error(path))?;
    text.push('\n');
    vireo_fs::write_atomic(path, text.as_bytes()).map_err(io_error(path))
}

/// Copies the icon into the registry; the file name it has there, if an icon was given.
fn copy_icon(options: &PublishOptions, id: &str) -> Result<Option<String>> {
    let Some(source) = &options.icon else {
        return Ok(None);
    };
    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| matches!(extension.as_str(), "png" | "svg"))
        .ok_or_else(|| Error::Publish("the icon has to be a .png or .svg file".to_owned()))?;
    let folder = options.registry.join(ICONS_DIR);
    fs::create_dir_all(&folder).map_err(io_error(&folder))?;
    let file = format!("{id}.{extension}");
    let target = folder.join(&file);
    fs::copy(source, &target).map_err(io_error(&target))?;
    Ok(Some(file))
}

/// Copies the extension's README into the registry; the file name it has
/// there, if the extension has a README.
fn copy_readme(options: &PublishOptions, dir: &Path, id: &str) -> Result<Option<String>> {
    let source = dir.join(vireo_extensions::README_FILE);
    if !source.is_file() {
        return Ok(None);
    }
    let folder = options.registry.join(READMES_DIR);
    fs::create_dir_all(&folder).map_err(io_error(&folder))?;
    let file = format!("{id}.md");
    let target = folder.join(&file);
    fs::copy(&source, &target).map_err(io_error(&target))?;
    Ok(Some(file))
}

/// Today, as `2026-11-24`, in UTC.
pub(crate) fn today() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
    civil(i64::try_from(days).unwrap_or(0))
}

/// The date `days` after 1970-01-01, by the proleptic Gregorian calendar.
fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::Fixture;

    #[test]
    fn dates_come_out_as_the_calendar_has_them() {
        assert_eq!(civil(0), "1970-01-01");
        assert_eq!(civil(11_016), "2000-02-29");
        assert_eq!(civil(20_453), "2025-12-31");
        assert_eq!(civil(20_454), "2026-01-01");
        assert_eq!(today().len(), 10);
    }

    #[test]
    fn publishing_creates_a_registry_and_adds_versions() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "\"network\"", true);
        fixture.publish("1.1.0", "", true);
        let listing = fixture.listing();
        let versions: Vec<_> = listing
            .versions
            .iter()
            .map(|r| r.version.as_str())
            .collect();
        assert_eq!(versions, ["1.1.0", "1.0.0"]);
        assert_eq!(listing.publisher.name, "Acme");
        assert_eq!(listing.publisher.key, Some(fixture.keys.public().to_hex()));
        assert_eq!(listing.categories, ["Tools"]);
        assert_eq!(listing.readme.as_deref(), Some("readmes/acme.words.md"));
        assert_eq!(listing.versions[1].permissions, ["network"]);
        assert!(listing.versions[0].url.starts_with("packages/"));
        assert!(
            fixture
                .registry
                .join("readmes")
                .join("acme.words.md")
                .is_file()
        );
        assert!(!fixture.registry.join(".publishing.vireoext").exists());
    }

    #[test]
    fn a_published_version_never_changes() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        // The same version again with other contents.
        let source = fixture.root.path().join("again");
        crate::install::tests::extension(&source, "1.0.0", "\"process\"");
        let error = publish(&PublishOptions {
            folder: source,
            registry: fixture.registry.clone(),
            key: Some(KeyPair::from_seed_hex(&fixture.keys.seed_hex()).expect("a key")),
            publisher: None,
            base_url: None,
            min_vireo: None,
            notes: None,
            icon: None,
        })
        .expect_err("refused");
        assert!(error.to_string().contains("never changes"), "{error}");
        assert!(!fixture.registry.join(".publishing.vireoext").exists());
    }

    #[test]
    fn a_listed_key_cannot_be_dropped_or_swapped_by_accident() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let source = fixture.root.path().join("next");
        crate::install::tests::extension(&source, "1.1.0", "");
        let options = |key: Option<KeyPair>| PublishOptions {
            folder: source.clone(),
            registry: fixture.registry.clone(),
            key,
            publisher: None,
            base_url: None,
            min_vireo: None,
            notes: None,
            icon: None,
        };
        let error = publish(&options(None)).expect_err("refused");
        assert!(error.to_string().contains("Sign it with --key"), "{error}");
        let error =
            publish(&options(Some(KeyPair::generate().expect("a key")))).expect_err("refused");
        assert!(
            error.to_string().contains("vireo ext rotate-key"),
            "{error}"
        );
    }

    #[test]
    fn links_can_be_absolute() {
        let fixture = Fixture::new();
        let source = fixture.root.path().join("source");
        crate::install::tests::extension(&source, "1.0.0", "");
        publish(&PublishOptions {
            folder: source,
            registry: fixture.registry.clone(),
            key: None,
            publisher: Some("Acme".to_owned()),
            base_url: Some("https://example.org/registry/".to_owned()),
            min_vireo: Some("0.30.0".to_owned()),
            notes: Some("First.".to_owned()),
            icon: None,
        })
        .expect("publishes");
        let release = &fixture.listing().versions[0];
        assert_eq!(
            release.url,
            "https://example.org/registry/packages/acme.words-1.0.0.vireoext"
        );
        assert_eq!(release.min_vireo.as_deref(), Some("0.30.0"));
        assert_eq!(release.notes.as_deref(), Some("First."));
        assert!(release.signature.is_none());
    }

    #[test]
    fn an_icon_is_copied_into_the_registry_and_linked() {
        let fixture = Fixture::new();
        let source = fixture.root.path().join("source");
        crate::install::tests::extension(&source, "1.0.0", "");
        let icon = fixture.root.path().join("logo.PNG");
        fs::write(&icon, b"png").expect("writes");
        let options = |icon: &Path| PublishOptions {
            folder: source.clone(),
            registry: fixture.registry.clone(),
            key: None,
            publisher: Some("Acme".to_owned()),
            base_url: None,
            min_vireo: None,
            notes: None,
            icon: Some(icon.to_owned()),
        };
        publish(&options(&icon)).expect("publishes");
        let listing = fixture.listing();
        assert_eq!(listing.icon.as_deref(), Some("icons/acme.words.png"));
        assert!(
            fixture
                .registry
                .join("icons")
                .join("acme.words.png")
                .is_file()
        );
        let error = publish(&options(&fixture.root.path().join("logo.gif"))).expect_err("refused");
        assert!(error.to_string().contains(".png or .svg"), "{error}");
    }

    #[test]
    fn a_publisher_has_to_be_named() {
        let fixture = Fixture::new();
        let source = fixture.root.path().join("source");
        crate::install::tests::extension(&source, "1.0.0", "");
        let error = publish(&PublishOptions {
            folder: source,
            registry: fixture.registry.clone(),
            key: None,
            publisher: None,
            base_url: None,
            min_vireo: None,
            notes: None,
            icon: None,
        })
        .expect_err("refused");
        assert!(error.to_string().contains("--publisher"), "{error}");
    }
}
