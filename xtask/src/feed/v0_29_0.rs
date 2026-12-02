//! The feed reader of Vireo 0.29.0, frozen: a copy of its types as they were released, which
//! copies in the wild still use. It is never edited. A change to the feed that this module no
//! longer reads would keep those copies from ever hearing of a release, and they cannot be
//! changed to read it: see "Never break an older copy's feed" in CONTRIBUTING.md.
//!
//! (`git show v0.29.0:crates/update/src/feed.rs` is the original.)

use serde::{Deserialize, Serialize};
use vireo_update::Version;

/// The newest layout 0.29.0 reads.
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Installer,
    Portable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub platform: String,
    pub kind: AssetKind,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_url: Option<String>,
    /// Unlike the reader of later versions, this one refuses a file of a kind it does not know.
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    pub schema: u32,
    #[serde(default)]
    pub releases: Vec<Release>,
}

impl Feed {
    /// What `Feed::parse` of 0.29.0 did.
    pub fn parse(text: &str) -> Result<Self, String> {
        let feed: Self = serde_json::from_str(text).map_err(|err| err.to_string())?;
        if feed.schema != SCHEMA {
            return Err(format!("its layout is version {}", feed.schema));
        }
        Ok(feed)
    }
}
