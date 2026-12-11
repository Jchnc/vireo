//! Where a registry is, and where the things it links to are: an address on
//! the web or a place on this computer.

use std::fmt;
use std::path::{Path, PathBuf};

use url::Url;
use vireo_update::download::is_loopback;

use crate::error::{Error, Result};

/// File name an index has inside a registry folder.
pub const INDEX_FILE: &str = "index.json";

/// An address on the web, or a file or folder on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    /// A link. Only `https` is fetched, apart from links to this machine.
    Web(Url),
    /// A file or a folder of this computer.
    Disk(PathBuf),
}

/// Refuses a link of the registry at `base` to a server of this computer, unless the registry
/// is on this computer too. Such a link would have Vireo send requests to a service that expects
/// only its own user, on the word of a registry elsewhere.
fn keep_off_this_computer(base: &Url, target: &Url, link: &str) -> Result<()> {
    if is_loopback(target) && !is_loopback(base) {
        return Err(Error::Address(format!(
            "the link `{link}` of the registry is to this computer"
        )));
    }
    Ok(())
}

impl Location {
    /// Reads a registry address as a person writes it in the settings: a
    /// link, a `file:` link or a path.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::Address("the registry address is empty".to_owned()));
        }
        if let Some(scheme) = scheme_of(text) {
            let url = Url::parse(text)
                .map_err(|err| Error::Address(format!("`{text}` is not a valid address: {err}")))?;
            if scheme == "file" {
                return url.to_file_path().map(Self::Disk).map_err(|()| {
                    Error::Address(format!("`{text}` is not a path of this computer"))
                });
            }
            vireo_update::download::check_url(&url).map_err(Error::from)?;
            return Ok(Self::Web(url));
        }
        Ok(Self::Disk(PathBuf::from(text)))
    }

    /// The location a link of something at `self` points to: absolute links
    /// stand for themselves, others are relative to the folder `self` is in.
    /// A registry on the web cannot send anyone to a file of this computer.
    pub fn join(&self, link: &str) -> Result<Self> {
        let link = link.trim();
        if scheme_of(link).is_some() {
            return match (self, Self::parse(link)?) {
                (Self::Web(_), Self::Disk(_)) => Err(Error::Address(format!(
                    "the link `{link}` of the registry is a file of this computer"
                ))),
                (Self::Web(base), Self::Web(target)) => {
                    keep_off_this_computer(base, &target, link)?;
                    Ok(Self::Web(target))
                }
                (_, target) => Ok(target),
            };
        }
        match self {
            Self::Web(base) => {
                let url = base.join(link).map_err(|err| {
                    Error::Address(format!(
                        "the link `{link}` of the registry is not valid: {err}"
                    ))
                })?;
                vireo_update::download::check_url(&url).map_err(Error::from)?;
                keep_off_this_computer(base, &url, link)?;
                Ok(Self::Web(url))
            }
            Self::Disk(path) => {
                let folder = if path.is_dir() {
                    path.as_path()
                } else {
                    path.parent().unwrap_or(Path::new(""))
                };
                Ok(Self::Disk(folder.join(link)))
            }
        }
    }

    /// The index file of a registry at `self`: a folder holds an
    /// [`INDEX_FILE`].
    #[must_use]
    pub fn index_file(&self) -> Self {
        match self {
            Self::Disk(path) if path.is_dir() => Self::Disk(path.join(INDEX_FILE)),
            other => other.clone(),
        }
    }

    /// The last part of the address or path, which a cached copy is named by.
    pub fn file_name(&self) -> String {
        let name = match self {
            Self::Web(url) => url
                .path_segments()
                .and_then(|mut segments| segments.next_back())
                .unwrap_or_default()
                .to_owned(),
            Self::Disk(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        if name.is_empty() {
            "file".to_owned()
        } else {
            name
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Web(url) => write!(f, "{url}"),
            Self::Disk(path) => write!(f, "{}", path.display()),
        }
    }
}

/// The scheme of `text` when it is written as a link; a Windows path such as
/// `C:\registry` is not one.
fn scheme_of(text: &str) -> Option<&str> {
    let (scheme, rest) = text.split_once(':')?;
    let is_scheme = scheme.len() > 1
        && scheme.starts_with(|first: char| first.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'));
    (is_scheme && (rest.starts_with("//") || scheme.eq_ignore_ascii_case("mailto")))
        .then_some(scheme)
}

/// The registries a setting lists, separated by semicolons or new lines; the
/// ones that cannot be read come back as errors beside their text.
pub fn parse_list(text: &str) -> Vec<(String, Result<Location>)> {
    text.split([';', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| (part.to_owned(), Location::parse(part)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_paths_are_told_apart() {
        assert!(matches!(
            Location::parse("https://example.org/index.json"),
            Ok(Location::Web(_))
        ));
        assert!(matches!(
            Location::parse("http://127.0.0.1:8080/index.json"),
            Ok(Location::Web(_))
        ));
        assert!(matches!(
            Location::parse(r"C:\registries\acme"),
            Ok(Location::Disk(_))
        ));
        assert!(matches!(
            Location::parse("./registry/index.json"),
            Ok(Location::Disk(_))
        ));
    }

    #[test]
    fn a_registry_elsewhere_has_no_links_to_this_computer() {
        let remote = Location::parse("https://registry.example/index.json").expect("a location");
        for link in [
            "http://127.0.0.1:8080/a.png",
            "http://localhost/a.png",
            "https://[::1]/a.png",
            "//127.0.0.1:8443/a.png",
        ] {
            assert!(remote.join(link).is_err(), "{link}");
        }
        assert!(remote.join("packages/a.vireoext").is_ok());
        assert!(remote.join("https://cdn.example/a.png").is_ok());
        // A registry on this computer may link to it.
        let local = Location::parse("http://127.0.0.1:8080/index.json").expect("a location");
        assert!(local.join("http://127.0.0.1:9000/a.png").is_ok());
    }

    #[test]
    fn insecure_and_empty_addresses_are_refused() {
        assert!(Location::parse("http://example.org/index.json").is_err());
        assert!(Location::parse("ftp://example.org/index.json").is_err());
        assert!(Location::parse("  ").is_err());
    }

    #[test]
    fn links_are_relative_to_the_index() {
        let web = Location::parse("https://example.org/registry/index.json").expect("a location");
        assert_eq!(
            web.join("packages/a.vireoext").expect("joins").to_string(),
            "https://example.org/registry/packages/a.vireoext"
        );
        assert_eq!(
            web.join("https://cdn.example.org/a.vireoext")
                .expect("joins")
                .to_string(),
            "https://cdn.example.org/a.vireoext"
        );
        assert!(web.join("http://cdn.example.org/a.vireoext").is_err());
        assert!(web.join("file:///etc/passwd").is_err());
        let dir = tempfile::tempdir().expect("temp dir");
        let disk = Location::Disk(dir.path().join(INDEX_FILE));
        assert_eq!(
            disk.join("a.vireoext").expect("joins"),
            Location::Disk(dir.path().join("a.vireoext"))
        );
    }

    #[test]
    fn a_folder_stands_for_its_index() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = Location::Disk(dir.path().to_owned());
        assert_eq!(
            folder.index_file(),
            Location::Disk(dir.path().join(INDEX_FILE))
        );
        assert_eq!(
            folder.join("x.json").expect("joins"),
            Location::Disk(dir.path().join("x.json"))
        );
    }

    #[test]
    fn a_list_in_the_settings_is_split() {
        let list = parse_list("https://a.example/i.json; C:\\reg ;\n http://b.example/i.json");
        let ok: Vec<bool> = list.iter().map(|(_, result)| result.is_ok()).collect();
        assert_eq!(ok, [true, true, false]);
        assert!(parse_list("").is_empty());
    }
}
