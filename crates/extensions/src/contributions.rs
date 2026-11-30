//! The contributions of API version 1 an extension declares in its manifest:
//! permissions, key bindings, menu items, status bar items and settings.
//! Vireo reads them without running any script.

use std::fmt;

use serde::Deserialize;

/// Something an extension must ask for before the API behind it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub enum Permission {
    /// `vireo.http`: requests to servers on the network.
    Network,
    /// Reading files outside the open folders with `vireo.workspace`.
    FilesOutsideProject,
    /// `vireo.process`: starting programs.
    Process,
}

impl Permission {
    /// Every permission, in the order they are listed to people.
    pub const ALL: [Self; 3] = [Self::Network, Self::FilesOutsideProject, Self::Process];

    /// The name used in `extension.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::FilesOutsideProject => "files:outside-project",
            Self::Process => "process",
        }
    }

    /// What granting it allows, as one sentence for an install prompt.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Network => "Send and receive data over the network.",
            Self::FilesOutsideProject => "Read files outside the folders you have open.",
            Self::Process => "Run programs on this computer.",
        }
    }
}

impl TryFrom<String> for Permission {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|permission| permission.name() == value)
            .ok_or_else(|| {
                let known: Vec<&str> = Self::ALL.iter().map(|p| p.name()).collect();
                format!(
                    "unknown permission `{value}`; expected one of `{}`",
                    known.join("`, `")
                )
            })
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
