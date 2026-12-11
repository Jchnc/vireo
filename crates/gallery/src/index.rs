//! The index of a registry: one JSON file that lists extensions, each with
//! the versions that can be downloaded and what is needed to trust them.
//!
//! ```json
//! {
//!   "schema": 1,
//!   "name": "Acme extensions",
//!   "extensions": [
//!     {
//!       "id": "acme.word-count",
//!       "name": "Word Count",
//!       "publisher": { "name": "Acme", "key": "9f86d081…" },
//!       "description": "Counts words in the editor.",
//!       "categories": ["Tools"],
//!       "versions": [
//!         {
//!           "version": "1.2.0",
//!           "url": "packages/acme.word-count-1.2.0.vireoext",
//!           "sha256": "e3b0c442…",
//!           "size": 4096,
//!           "signature": "3045a1…",
//!           "permissions": ["network"]
//!         }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! A link without a scheme is relative to the index's own address, so an
//! index and its packages can be moved together. [`IndexFile`] is the
//! layout, which [`crate::schema`] describes; [`Index`] is what Vireo makes
//! of a file it reads: a listing that is not valid is left out with its
//! reason, so one mistake does not hide the rest of a registry.

use schemars::JsonSchema;
use semver::Version;
use serde::{Deserialize, Serialize};
use vireo_extensions::{API_VERSION, Permission};

use crate::error::{Error, Result};

/// The newest layout of the index this build reads.
pub const SCHEMA: u32 = 1;

/// Most listings read from one index; a registry beyond it is cut short.
const MAX_LISTINGS: usize = 5_000;

/// The largest package that is downloaded. An extension holds at most 64 MiB of files, so a
/// package that is larger is not one, and the size comes from the registry: without a limit it
/// could have the disk filled before the digest says the file is wrong.
pub const MAX_PACKAGE_BYTES: u64 = 128 << 20;

/// Most earlier keys one publisher can list.
const MAX_ROTATIONS: usize = 16;

/// The layout of an index file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(title = "Vireo extension registry index")]
pub struct IndexFile {
    /// The layout of the file, `1`.
    pub schema: u32,
    /// What the registry is called, shown in the gallery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The day the index was last changed, as `2026-11-24`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// The extensions, in any order.
    #[serde(default)]
    pub extensions: Vec<Listing>,
}

/// Who publishes an extension, and the key that checks what they sign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Publisher {
    /// The name shown with the extension.
    pub name: String,
    /// The Ed25519 public key, as 64 hexadecimal digits, that checks the
    /// signatures of the packages. Without it nothing can be verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The keys the publisher signed with before, oldest first, each with
    /// the statement that hands over to the next one (see
    /// [`crate::trust::rotated_from`]). Leave it out until the key changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_keys: Vec<KeyRotation>,
}

/// One step in the history of a publisher's key: an old key and its signed
/// statement that the next key in the chain is theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyRotation {
    /// The old Ed25519 public key, as 64 hexadecimal digits.
    pub key: String,
    /// The signature, in hexadecimal, that the old key made over the key
    /// that follows it: the next entry of `previous_keys`, or the
    /// publisher's current `key` for the last one.
    pub signature: String,
}

/// An extension of a registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Listing {
    /// The extension's id, as in its `extension.toml`.
    pub id: String,
    /// The name shown in the list.
    pub name: String,
    /// Who publishes it.
    pub publisher: Publisher,
    /// One line telling what it does.
    #[serde(default)]
    pub description: String,
    /// How it is filed, such as `Themes`, `Languages` or `Tools`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    /// Words a search finds it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Link to its icon, a PNG or SVG; relative to the index when it has no
    /// scheme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Link to its README, in Markdown; relative to the index when it has
    /// no scheme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readme: Option<String>,
    /// Link to its website.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Link to its source code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Its license, as an SPDX name such as `MIT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Whether the registry puts it in the featured row.
    #[serde(default, skip_serializing_if = "is_false")]
    pub featured: bool,
    /// The versions that can be downloaded, in any order. At least one.
    pub versions: Vec<Release>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !value
}

/// One downloadable version of an extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Release {
    /// The version, as in the extension's `extension.toml`.
    pub version: String,
    /// Where the `.vireoext` package is; relative to the index when it has
    /// no scheme.
    pub url: String,
    /// The SHA-256 digest of the package, in hexadecimal.
    pub sha256: String,
    /// The size of the package in bytes.
    pub size: u64,
    /// The Ed25519 signature, in hexadecimal, of the package's id, version
    /// and digest (see [`crate::trust::message`]). Without it the package
    /// is shown as unsigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// The extension API the package is written for; `1` when left out.
    #[serde(default = "default_api")]
    pub api: u32,
    /// The oldest version of Vireo that runs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_vireo: Option<String>,
    /// What it asks to be allowed, as in its `extension.toml`. The package's
    /// own manifest is what counts when it is installed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    /// The day it was published, as `2026-11-24`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// What changed, in a sentence or two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Withdrawn by its publisher: it is never offered or installed, and an
    /// installed copy is advised to update.
    #[serde(default, skip_serializing_if = "is_false")]
    pub yanked: bool,
    /// Why it was withdrawn, in a sentence, shown with the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yank_reason: Option<String>,
}

fn default_api() -> u32 {
    API_VERSION
}

impl Release {
    /// The version as a semantic version.
    pub fn semver(&self) -> Option<Version> {
        self.version.parse().ok()
    }

    /// Whether a Vireo of version `vireo` can run it: it is written for an
    /// extension API this build implements and it does not need a newer Vireo.
    pub fn runs_on(&self, vireo: &Version) -> bool {
        self.api <= API_VERSION
            && self
                .min_vireo
                .as_deref()
                .and_then(|text| text.parse::<Version>().ok())
                .is_none_or(|minimum| minimum <= *vireo)
    }

    /// The permissions it asks for that this build knows, in the order they
    /// are listed to people.
    pub fn known_permissions(&self) -> Vec<Permission> {
        Permission::ALL
            .into_iter()
            .filter(|known| self.permissions.iter().any(|name| name == known.name()))
            .collect()
    }

    /// The permissions it asks for that this build does not know.
    pub fn unknown_permissions(&self) -> Vec<&str> {
        self.permissions
            .iter()
            .map(String::as_str)
            .filter(|name| Permission::try_from((*name).to_owned()).is_err())
            .collect()
    }
}

impl Listing {
    /// The newest version `vireo` can run that is not withdrawn: a finished
    /// release when there is one, a pre-release otherwise.
    pub fn latest(&self, vireo: &Version) -> Option<&Release> {
        let offered = |release: &&Release| !release.yanked && release.runs_on(vireo);
        let newest = |stable: bool| {
            self.versions
                .iter()
                .filter(offered)
                .filter_map(|release| release.semver().map(|version| (version, release)))
                .filter(|(version, _)| version.pre.is_empty() == stable)
                .max_by(|a, b| a.0.cmp(&b.0))
                .map(|(_, release)| release)
        };
        newest(true).or_else(|| newest(false))
    }

    /// The release of exactly this version.
    pub fn release(&self, version: &str) -> Option<&Release> {
        self.versions
            .iter()
            .find(|release| release.version == version)
    }

    /// The versions in order, newest first.
    pub fn newest_first(&self) -> Vec<&Release> {
        let mut releases: Vec<(Version, &Release)> = self
            .versions
            .iter()
            .filter_map(|release| release.semver().map(|version| (version, release)))
            .collect();
        releases.sort_by(|a, b| b.0.cmp(&a.0));
        releases.into_iter().map(|(_, release)| release).collect()
    }

    /// Why the listing cannot be used, if it cannot.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if !valid_id(&self.id) {
            return Err(format!(
                "`{}` is not an extension id: lowercase [a-z0-9-] segments separated by `.`",
                self.id
            ));
        }
        if self.name.trim().is_empty() {
            return Err("it has no name".to_owned());
        }
        if let Some(key) = &self.publisher.key {
            vireo_update::PublicKey::from_hex(key)
                .map_err(|_| "the publisher's key is not 64 hexadecimal digits".to_owned())?;
        }
        if self.publisher.previous_keys.len() > MAX_ROTATIONS {
            return Err(format!(
                "the publisher lists more than {MAX_ROTATIONS} earlier keys"
            ));
        }
        for old in &self.publisher.previous_keys {
            vireo_update::PublicKey::from_hex(&old.key).map_err(|_| {
                "an earlier key of the publisher is not 64 hexadecimal digits".to_owned()
            })?;
        }
        if self.versions.is_empty() {
            return Err("it lists no versions".to_owned());
        }
        for release in &self.versions {
            release.validate()?;
        }
        Ok(())
    }
}

impl Release {
    fn validate(&self) -> std::result::Result<(), String> {
        let version = &self.version;
        if self.semver().is_none() {
            return Err(format!("`{version}` is not a version"));
        }
        if self.url.trim().is_empty() {
            return Err(format!("version {version} has no link"));
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "the digest of version {version} is not 64 hexadecimal digits"
            ));
        }
        if self.size == 0 {
            return Err(format!("version {version} has no size"));
        }
        if self.size > MAX_PACKAGE_BYTES {
            return Err(format!(
                "version {version} is larger than {} MiB",
                MAX_PACKAGE_BYTES >> 20
            ));
        }
        Ok(())
    }
}

/// Whether `id` is shaped like an extension id.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

/// An extension listing that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Its id, when it has one.
    pub id: String,
    /// What is wrong with it.
    pub reason: String,
}

/// What a registry offers, as read from its index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    /// What the registry is called.
    pub name: String,
    /// The day it was last changed.
    pub updated: Option<String>,
    /// The listings that are valid.
    pub listings: Vec<Listing>,
    /// The ones that were left out.
    pub skipped: Vec<Skipped>,
}

impl Index {
    /// Reads an index. A file of a layout this build does not know is
    /// refused; a listing that is not valid is left out and reported in
    /// [`Index::skipped`].
    pub fn parse(text: &str) -> Result<Self> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|err| Error::Index(err.to_string()))?;
        let schema = value.get("schema").and_then(serde_json::Value::as_u64);
        if schema != Some(u64::from(SCHEMA)) {
            return Err(Error::Index(match schema {
                Some(found) => {
                    format!("its layout is version {found}, and this Vireo reads version {SCHEMA}")
                }
                None => "it has no `schema` number".to_owned(),
            }));
        }
        let name = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_default();
        let updated = value
            .get("updated")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let mut index = Self {
            name,
            updated,
            listings: Vec::new(),
            skipped: Vec::new(),
        };
        let entries = value
            .get("extensions")
            .and_then(serde_json::Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for entry in entries.iter().take(MAX_LISTINGS) {
            let id = entry
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?")
                .to_owned();
            let listing = serde_json::from_value::<Listing>(entry.clone())
                .map_err(|err| err.to_string())
                .and_then(|listing| listing.validate().map(|()| listing));
            match listing {
                Ok(listing) if index.listings.iter().any(|seen| seen.id == listing.id) => {
                    index.skipped.push(Skipped {
                        id,
                        reason: "the id is listed twice".to_owned(),
                    });
                }
                Ok(listing) => index.listings.push(listing),
                Err(reason) => index.skipped.push(Skipped { id, reason }),
            }
        }
        Ok(index)
    }

    /// The listing with this id.
    pub fn get(&self, id: &str) -> Option<&Listing> {
        self.listings.iter().find(|listing| listing.id == id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn release(version: &str) -> Release {
        Release {
            version: version.to_owned(),
            url: format!("packages/x-{version}.vireoext"),
            sha256: "ab".repeat(32),
            size: 10,
            signature: None,
            api: 1,
            min_vireo: None,
            permissions: Vec::new(),
            date: None,
            notes: None,
            yanked: false,
            yank_reason: None,
        }
    }

    pub(crate) fn listing(id: &str, versions: &[&str]) -> Listing {
        Listing {
            id: id.to_owned(),
            name: id.to_owned(),
            publisher: Publisher {
                name: "Acme".to_owned(),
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
            versions: versions.iter().map(|version| release(version)).collect(),
        }
    }

    fn version(text: &str) -> Version {
        text.parse().expect("a version")
    }

    fn latest(entry: &Listing, vireo: &str) -> Option<String> {
        entry.latest(&version(vireo)).map(|r| r.version.clone())
    }

    #[test]
    fn a_documented_index_parses() {
        let text = r#"{
            "schema": 1,
            "name": "Acme",
            "extensions": [{
                "id": "acme.words", "name": "Words",
                "publisher": { "name": "Acme" },
                "versions": [{
                    "version": "1.0.0", "url": "words.vireoext",
                    "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                    "size": 12, "permissions": ["network", "teleport"]
                }]
            }]
        }"#;
        let index = Index::parse(text).expect("parses");
        assert_eq!(index.name, "Acme");
        assert_eq!(index.skipped, []);
        let release = &index.get("acme.words").expect("listed").versions[0];
        assert_eq!(release.api, API_VERSION);
        assert_eq!(release.known_permissions(), [Permission::Network]);
        assert_eq!(release.unknown_permissions(), ["teleport"]);
    }

    #[test]
    fn a_layout_this_build_does_not_know_is_refused() {
        assert!(matches!(
            Index::parse(r#"{ "schema": 2, "extensions": [] }"#),
            Err(Error::Index(reason)) if reason.contains("version 2")
        ));
        assert!(Index::parse(r#"{ "extensions": [] }"#).is_err());
        assert!(Index::parse("not json").is_err());
    }

    #[test]
    fn a_bad_listing_is_left_out_and_the_rest_stay() {
        let good = serde_json::to_value(listing("acme.good", &["1.0.0"])).expect("json");
        let mut no_digest = good.clone();
        no_digest["id"] = "acme.nodigest".into();
        no_digest["versions"][0]["sha256"] = "abc".into();
        let mut bad_id = good.clone();
        bad_id["id"] = "Not An Id".into();
        let mut no_versions = good.clone();
        no_versions["id"] = "acme.empty".into();
        no_versions["versions"] = serde_json::json!([]);
        let broken = serde_json::json!({ "id": "acme.broken", "name": 3 });
        let text = serde_json::json!({
            "schema": 1,
            "extensions": [good, no_digest, bad_id, no_versions, broken, good]
        })
        .to_string();
        let index = Index::parse(&text).expect("parses");
        let kept: Vec<_> = index.listings.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(kept, ["acme.good"]);
        let reasons: Vec<_> = index
            .skipped
            .iter()
            .map(|skipped| (skipped.id.as_str(), skipped.reason.as_str()))
            .collect();
        assert_eq!(reasons.len(), 5);
        assert_eq!(reasons[0].0, "acme.nodigest");
        assert!(reasons[0].1.contains("64 hexadecimal digits"));
        assert!(reasons[1].1.contains("not an extension id"));
        assert!(reasons[2].1.contains("lists no versions"));
        assert_eq!(reasons[3].0, "acme.broken");
        assert!(reasons[4].1.contains("listed twice"));
    }

    #[test]
    fn a_package_larger_than_an_extension_can_be_is_a_bad_listing() {
        let mut entry = listing("acme.words", &["1.0.0"]);
        entry.versions[0].size = MAX_PACKAGE_BYTES;
        assert!(entry.validate().is_ok());
        entry.versions[0].size = MAX_PACKAGE_BYTES + 1;
        assert!(entry.validate().expect_err("refused").contains("larger"));
    }

    #[test]
    fn a_bad_publisher_key_is_a_bad_listing() {
        let mut entry = listing("acme.words", &["1.0.0"]);
        entry.publisher.key = Some("1234".to_owned());
        assert!(entry.validate().expect_err("refused").contains("key"));
    }

    #[test]
    fn the_latest_is_the_newest_that_runs_and_is_not_withdrawn() {
        let mut entry = listing("acme.words", &["1.0.0", "1.2.0", "1.10.0", "2.0.0-beta.1"]);
        entry.versions[2].yanked = true;
        // A finished release is preferred over a pre-release, and 1.10 is newer than 1.2.
        assert_eq!(latest(&entry, "0.30.0").as_deref(), Some("1.2.0"));
        entry.versions[2].yanked = false;
        assert_eq!(latest(&entry, "0.30.0").as_deref(), Some("1.10.0"));
        entry.versions[2].min_vireo = Some("0.40.0".to_owned());
        assert_eq!(latest(&entry, "0.30.0").as_deref(), Some("1.2.0"));
        assert_eq!(latest(&entry, "0.40.0").as_deref(), Some("1.10.0"));
        entry.versions[1].api = 2;
        entry.versions[2].api = 2;
        assert_eq!(latest(&entry, "0.40.0").as_deref(), Some("1.0.0"));
        let only_pre = listing("acme.beta", &["0.1.0-beta.1", "0.1.0-beta.2"]);
        assert_eq!(
            only_pre
                .latest(&version("1.0.0"))
                .map(|r| r.version.as_str()),
            Some("0.1.0-beta.2")
        );
        let newest: Vec<_> = entry
            .newest_first()
            .iter()
            .map(|r| r.version.clone())
            .collect();
        assert_eq!(newest, ["2.0.0-beta.1", "1.10.0", "1.2.0", "1.0.0"]);
    }

    #[test]
    fn ids_have_the_shape_extensions_use() {
        assert!(valid_id("acme.word-count"));
        assert!(valid_id("a"));
        assert!(!valid_id(""));
        assert!(!valid_id("Acme.words"));
        assert!(!valid_id("acme..words"));
        assert!(!valid_id("acme words"));
    }
}
