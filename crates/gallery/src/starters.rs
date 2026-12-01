//! The starters: the example extensions of `examples/extensions`, built
//! into the program as a registry of their own, so that browsing is never
//! empty, not even offline.
//!
//! They are installed from the folders embedded here rather than from a
//! download, and the program vouches for them (see [`crate::Trust::Bundled`]).

use std::fs;
use std::path::{Path, PathBuf};

use vireo_extensions::Manifest;

use crate::error::{Error, Result, io_error};
use crate::index::{Index, Listing, Publisher, Release};

/// The name of the registry of starters.
pub const NAME: &str = "Starters";

/// The publisher the starters are listed under.
const PUBLISHER: &str = "Vireo";

/// The starters the featured row shows.
const FEATURED: [&str; 3] = ["vireo.project-pulse", "vireo.kanban", "vireo.env-guard"];

/// An example extension that is part of the program.
pub struct Starter {
    /// The folder it has in `examples/extensions`.
    pub folder: &'static str,
    /// Its files, by path inside the folder.
    pub files: &'static [(&'static str, &'static [u8])],
}

/// Every starter, as embedded when the program was built.
pub static STARTERS: &[Starter] = include!(concat!(env!("OUT_DIR"), "/starters.rs"));

impl Starter {
    /// The bytes of a file of the starter.
    pub fn file(&self, path: &str) -> Option<&'static [u8]> {
        self.files
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| *bytes)
    }

    fn manifest(&self) -> Option<Manifest> {
        let bytes = self.file("extension.toml")?;
        let text = std::str::from_utf8(bytes).ok()?;
        Manifest::parse(text, Path::new(self.folder)).ok()
    }

    /// Writes the starter's files into `dir`, which is made if needed, ready
    /// to be installed like any extension folder.
    pub fn write_to(&self, dir: &Path) -> Result<()> {
        for (name, bytes) in self.files {
            let target = dir.join(name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(io_error(parent))?;
            }
            fs::write(&target, bytes).map_err(io_error(&target))?;
        }
        Ok(())
    }
}

/// The link a starter's package has in the index: not a download.
pub fn link(folder: &str) -> String {
    format!("starter:{folder}")
}

/// The starter a link of the index stands for.
pub fn starter_for(link: &str) -> Option<&'static Starter> {
    let folder = link.strip_prefix("starter:")?;
    STARTERS.iter().find(|starter| starter.folder == folder)
}

/// Unpacks the starter of `link` into a new folder of `scratch` and returns
/// it.
pub fn unpack(link: &str, scratch: &Path) -> Result<PathBuf> {
    let starter = starter_for(link)
        .ok_or_else(|| Error::NotListed(format!("Vireo has no starter named `{link}`")))?;
    let dir = scratch.join(starter.folder);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(io_error(&dir))?;
    }
    starter.write_to(&dir)?;
    Ok(dir)
}

/// The registry of starters, made from the manifests of the embedded
/// folders. Reading them costs a few parses, so this is done when the
/// gallery is first opened, not at startup.
pub fn index() -> Index {
    let listings = STARTERS
        .iter()
        .filter_map(|starter| {
            let manifest = starter.manifest()?;
            Some(listing(starter, &manifest))
        })
        .collect();
    Index {
        name: NAME.to_owned(),
        updated: None,
        listings,
        skipped: Vec::new(),
    }
}

fn listing(starter: &Starter, manifest: &Manifest) -> Listing {
    let size = starter
        .files
        .iter()
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    Listing {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        publisher: Publisher {
            name: PUBLISHER.to_owned(),
            key: None,
            previous_keys: Vec::new(),
        },
        description: manifest.description.clone().unwrap_or_default(),
        categories: manifest.categories.clone(),
        tags: manifest.keywords.clone(),
        icon: None,
        readme: starter.file("README.md").map(|_| "README.md".to_owned()),
        homepage: manifest.homepage.clone(),
        repository: manifest.repository.clone(),
        license: None,
        featured: FEATURED.contains(&manifest.id.as_str()),
        versions: vec![Release {
            version: manifest.version.clone(),
            url: link(starter.folder),
            // A starter is not downloaded, so there is no digest to check.
            sha256: "0".repeat(64),
            size,
            signature: None,
            api: manifest.api_version().parse().unwrap_or(1),
            min_vireo: None,
            permissions: manifest
                .permissions
                .iter()
                .map(|permission| permission.name().to_owned())
                .collect(),
            date: None,
            notes: None,
            yanked: false,
            yank_reason: None,
        }],
    }
}

/// The README of a starter listed as `readme`.
pub fn readme(listing: &Listing) -> Option<String> {
    let link = &listing.versions.first()?.url;
    let bytes = starter_for(link)?.file(listing.readme.as_deref()?)?;
    String::from_utf8(bytes.to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_is_a_starter_with_a_valid_listing() {
        let index = index();
        assert!(index.listings.len() >= 8, "{}", index.listings.len());
        for listing in &index.listings {
            assert_eq!(listing.validate(), Ok(()), "{}", listing.id);
            assert!(!listing.description.is_empty(), "{}", listing.id);
            assert!(
                !listing.categories.is_empty(),
                "{} has no category",
                listing.id
            );
            assert!(readme(listing).is_some(), "{} has no README", listing.id);
        }
        assert!(index.listings.iter().any(|listing| listing.featured));
    }

    #[test]
    fn every_example_extension_of_the_repository_is_a_starter() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("extensions");
        let mut folders: Vec<String> = fs::read_dir(&examples)
            .expect("the examples folder")
            .flatten()
            .filter(|entry| entry.path().join("extension.toml").is_file())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        folders.sort();
        let mut embedded: Vec<&str> = STARTERS.iter().map(|starter| starter.folder).collect();
        embedded.sort_unstable();
        assert_eq!(embedded, folders);
        assert_eq!(
            index().listings.len(),
            folders.len(),
            "an example's manifest does not parse"
        );
    }

    #[test]
    fn a_starter_unpacks_into_an_extension_that_checks() {
        let scratch = tempfile::tempdir().expect("temp dir");
        let dir = unpack("starter:word-count", scratch.path()).expect("unpacks");
        let report = vireo_extensions::check(&dir);
        assert!(report.is_ok(), "{:?}", report.findings);
        assert!(unpack("starter:nope", scratch.path()).is_err());
    }
}
