//! Fetching what registries serve: indexes, READMEs, icons and packages.
//!
//! Everything blocks, so callers run it away from the interface thread.
//! What comes from the web is kept on disk with the validators the server
//! gave (`ETag`, `Last-Modified`), so the next request only asks whether it
//! changed, and a registry that cannot be reached still shows the copy that
//! was fetched last.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, io_error};
use crate::index::Index;
use crate::location::Location;

/// Largest index that is read.
const MAX_INDEX_BYTES: u64 = 16 << 20;

/// Largest README, icon or other small file that is read.
pub const MAX_SMALL_BYTES: u64 = 2 << 20;

/// What a cached copy of a web file is accompanied by.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Validators {
    /// The address the copy is of. The name of the slot is a hash that anyone can make another
    /// address collide with, so a copy is used only for the address it says.
    #[serde(default)]
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    /// When the server was last asked, in seconds since 1970.
    checked: u64,
}

/// What a fetch gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// The file.
    pub bytes: Vec<u8>,
    /// When the server last confirmed it was current.
    pub checked: SystemTime,
    /// Whether the server could not be reached and this is the copy of an
    /// earlier fetch.
    pub offline: bool,
}

/// How far a download has come.
pub use vireo_update::Progress;

/// Fetches from registries and keeps a cache of what it fetched.
pub struct Client {
    agent: ureq::Agent,
    cache: PathBuf,
}

impl Client {
    /// A client that keeps its cache in `cache`.
    pub fn new(cache: impl Into<PathBuf>) -> Self {
        Self {
            agent: vireo_update::download::agent(),
            cache: cache.into(),
        }
    }

    /// The folder the cache is in.
    pub fn cache_dir(&self) -> &Path {
        &self.cache
    }

    /// Reads the index of the registry at `location`. A copy fetched less
    /// than `fresh_for` ago is used without asking the server.
    pub fn index(&self, location: &Location, fresh_for: Duration) -> Result<(Index, Fetched)> {
        let location = location.index_file();
        let fetched = self.get(&location, MAX_INDEX_BYTES, fresh_for)?;
        let text = std::str::from_utf8(&fetched.bytes)
            .map_err(|_| Error::Index("it is not text".to_owned()))?;
        Ok((Index::parse(text)?, fetched))
    }

    /// Fetches the small file at `location`: a README or an icon.
    pub fn small_file(&self, location: &Location, fresh_for: Duration) -> Result<Fetched> {
        self.get(location, MAX_SMALL_BYTES, fresh_for)
    }

    /// Fetches the file at `location` of at most `limit` bytes.
    pub fn get(&self, location: &Location, limit: u64, fresh_for: Duration) -> Result<Fetched> {
        match location {
            Location::Disk(path) => {
                let bytes = read_limited(path, limit)?;
                Ok(Fetched {
                    bytes,
                    checked: SystemTime::now(),
                    offline: false,
                })
            }
            Location::Web(url) => self.get_web(url, limit, fresh_for),
        }
    }

    fn get_web(&self, url: &url::Url, limit: u64, fresh_for: Duration) -> Result<Fetched> {
        vireo_update::download::check_url(url).map_err(Error::from)?;
        let slot = self.slot(url);
        let cached = read_cached(&slot, url);
        if let Some((bytes, validators)) = &cached {
            let age = now_seconds().saturating_sub(validators.checked);
            if age < fresh_for.as_secs() {
                return Ok(fetched(bytes.clone(), validators.checked, false));
            }
        }
        match self.ask(
            url,
            limit,
            cached.as_ref().map(|(_, validators)| validators),
        ) {
            Ok(Answer::Changed(bytes, mut validators)) => {
                validators.checked = now_seconds();
                write_cached(&slot, &bytes, &validators);
                Ok(fetched(bytes, validators.checked, false))
            }
            Ok(Answer::Unchanged) => {
                let (bytes, mut validators) = cached.ok_or_else(|| {
                    Error::Network(format!(
                        "{url} answered that nothing changed, which was not asked"
                    ))
                })?;
                validators.checked = now_seconds();
                write_cached(&slot, &bytes, &validators);
                Ok(fetched(bytes, validators.checked, false))
            }
            Err(error) => match cached {
                Some((bytes, validators)) => {
                    tracing::debug!("{url}: {error}; using the copy from the last visit");
                    Ok(fetched(bytes, validators.checked, true))
                }
                None => Err(error),
            },
        }
    }

    /// One request, conditional on what the cached copy was served with.
    fn ask(&self, url: &url::Url, limit: u64, have: Option<&Validators>) -> Result<Answer> {
        let mut headers = Vec::new();
        if let Some(have) = have {
            if let Some(etag) = &have.etag {
                headers.push(("If-None-Match", etag.as_str()));
            }
            if let Some(modified) = &have.last_modified {
                headers.push(("If-Modified-Since", modified.as_str()));
            }
        }
        let mut response = vireo_update::download::get(&self.agent, url, &headers)
            .map_err(|err| Error::Network(format!("{url} could not be reached: {err}")))?;
        let status = response.status();
        if status.as_u16() == 304 {
            return Ok(Answer::Unchanged);
        }
        if !status.is_success() {
            return Err(Error::Network(format!("{url} answered {status}")));
        }
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let validators = Validators {
            url: url.to_string(),
            etag: header("etag"),
            last_modified: header("last-modified"),
            checked: 0,
        };
        let bytes = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|err| Error::Network(format!("{url} could not be read: {err}")))?;
        Ok(Answer::Changed(bytes, validators))
    }

    /// Downloads the package at `location` into `part`, which has `size`
    /// bytes when it is whole, and goes on from what an earlier try left.
    pub fn download(
        &self,
        location: &Location,
        part: &Path,
        size: u64,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        match location {
            Location::Web(url) => vireo_update::download::fetch_file(
                &self.agent,
                url,
                part,
                size,
                cancel,
                on_progress,
            )
            .map_err(Error::from),
            Location::Disk(path) => copy_with_progress(path, part, size, cancel, on_progress),
        }
    }

    /// Where the copy of a web file is kept.
    fn slot(&self, url: &url::Url) -> PathBuf {
        let name: String = Location::Web(url.clone())
            .file_name()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .take(40)
            .collect();
        self.cache
            .join("web")
            .join(format!("{name}-{:016x}", fnv1a(url.as_str())))
    }
}

enum Answer {
    Changed(Vec<u8>, Validators),
    Unchanged,
}

fn fetched(bytes: Vec<u8>, checked: u64, offline: bool) -> Fetched {
    Fetched {
        bytes,
        checked: UNIX_EPOCH + Duration::from_secs(checked),
        offline,
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// A hash that names cache files; it only has to spread addresses.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn meta_path(slot: &Path) -> PathBuf {
    let mut name = slot.as_os_str().to_owned();
    name.push(".json");
    PathBuf::from(name)
}

fn read_cached(slot: &Path, url: &url::Url) -> Option<(Vec<u8>, Validators)> {
    let bytes = fs::read(slot).ok()?;
    let validators: Validators = fs::read_to_string(meta_path(slot))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())?;
    (validators.url == url.as_str()).then_some((bytes, validators))
}

fn write_cached(slot: &Path, bytes: &[u8], validators: &Validators) {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = slot.parent() {
            fs::create_dir_all(dir)?;
        }
        vireo_fs::write_atomic(slot, bytes)?;
        let text = serde_json::to_string(validators).map_err(std::io::Error::other)?;
        vireo_fs::write_atomic(&meta_path(slot), text.as_bytes())
    };
    if let Err(error) = write() {
        tracing::warn!("{}: {error}", slot.display());
    }
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = fs::File::open(path).map_err(io_error(path))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error(path))?;
    if bytes.len() as u64 > limit {
        return Err(Error::Network(format!(
            "{} is larger than {} MiB",
            path.display(),
            limit >> 20
        )));
    }
    Ok(bytes)
}

fn copy_with_progress(
    from: &Path,
    to: &Path,
    size: u64,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(io_error(dir))?;
    }
    let mut source = fs::File::open(from).map_err(io_error(from))?;
    let mut target = fs::File::create(to).map_err(io_error(to))?;
    let mut chunk = vec![0_u8; 64 * 1024];
    let mut received = 0_u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let read = source.read(&mut chunk).map_err(io_error(from))?;
        if read == 0 {
            break;
        }
        target.write_all(&chunk[..read]).map_err(io_error(to))?;
        received += read as u64;
        on_progress(Progress {
            received,
            total: size.max(received),
        });
    }
    target.flush().map_err(io_error(to))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vireo_update::testing::{Served, Server};

    fn client(dir: &Path) -> Client {
        Client::new(dir.join("cache"))
    }

    fn index_text(name: &str) -> String {
        format!(r#"{{ "schema": 1, "name": "{name}", "extensions": [] }}"#)
    }

    #[test]
    fn a_disk_registry_is_read_from_its_folder() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("index.json"), index_text("Local")).expect("writes");
        let (index, fetched) = client(dir.path())
            .index(&Location::Disk(dir.path().to_owned()), Duration::ZERO)
            .expect("reads");
        assert_eq!(index.name, "Local");
        assert!(!fetched.offline);
    }

    #[test]
    fn a_web_registry_is_cached_and_survives_going_offline() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start();
        server.serve("/index.json", Served::new(index_text("Web")));
        let location = Location::parse(&server.url("/index.json")).expect("a location");
        let client = client(dir.path());

        let (index, fetched) = client.index(&location, Duration::ZERO).expect("fetches");
        assert_eq!(index.name, "Web");
        assert!(!fetched.offline);
        assert_eq!(server.requests().len(), 1);

        // Fresh enough: no request at all.
        client
            .index(&location, Duration::from_secs(60))
            .expect("cached");
        assert_eq!(server.requests().len(), 1);

        drop(server);
        let (index, fetched) = client.index(&location, Duration::ZERO).expect("cached");
        assert_eq!(index.name, "Web");
        assert!(fetched.offline);
    }

    #[test]
    fn a_copy_that_is_of_another_address_is_not_used() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start();
        server.serve("/index.json", Served::new(index_text("Trusted")));
        let location = Location::parse(&server.url("/index.json")).expect("a location");
        let client = client(dir.path());
        client.index(&location, Duration::ZERO).expect("fetches");

        // Another address that hashed to the same slot, as a registry could arrange, wrote its
        // own file there.
        let Location::Web(url) = location.index_file() else {
            panic!("a web address");
        };
        let slot = client.slot(&url);
        fs::write(&slot, index_text("Planted")).expect("plants");
        let meta = fs::read_to_string(meta_path(&slot)).expect("reads");
        let planted = meta.replace(url.as_str(), "https://elsewhere.example/readme.md");
        assert_ne!(meta, planted);
        fs::write(meta_path(&slot), planted).expect("plants");

        let (index, _) = client
            .index(&location, Duration::from_secs(3600))
            .expect("asks again");
        assert_eq!(index.name, "Trusted");
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn a_registry_that_has_not_changed_is_asked_with_its_etag() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start();
        server.serve(
            "/index.json",
            Served::new(index_text("Web")).with_etag("\"v1\""),
        );
        let location = Location::parse(&server.url("/index.json")).expect("a location");
        let client = client(dir.path());
        client.index(&location, Duration::ZERO).expect("fetches");
        let (index, fetched) = client.index(&location, Duration::ZERO).expect("asks again");
        assert_eq!(index.name, "Web");
        assert!(!fetched.offline);
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].if_none_match, None);
        assert_eq!(requests[1].if_none_match.as_deref(), Some("\"v1\""));

        // A changed file is fetched whole.
        server.serve(
            "/index.json",
            Served::new(index_text("Newer")).with_etag("\"v2\""),
        );
        let (index, _) = client.index(&location, Duration::ZERO).expect("fetches");
        assert_eq!(index.name, "Newer");
    }

    #[test]
    fn an_unreachable_registry_without_a_copy_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = Server::start();
        let location = Location::parse(&server.url("/index.json")).expect("a location");
        let error = client(dir.path())
            .index(&location, Duration::ZERO)
            .expect_err("missing");
        assert!(matches!(error, Error::Network(_)));
    }

    #[test]
    fn a_registry_that_is_not_an_index_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("index.json"), "<html>").expect("writes");
        let error = client(dir.path())
            .index(&Location::Disk(dir.path().to_owned()), Duration::ZERO)
            .expect_err("refused");
        assert!(matches!(error, Error::Index(_)));
    }

    #[test]
    fn a_package_is_copied_with_progress() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("a.vireoext");
        fs::write(&source, vec![7_u8; 100_000]).expect("writes");
        let part = dir.path().join("out").join("a.part");
        let mut last = 0;
        client(dir.path())
            .download(
                &Location::Disk(source),
                &part,
                100_000,
                &AtomicBool::new(false),
                &mut |progress| last = progress.received,
            )
            .expect("copies");
        assert_eq!(last, 100_000);
        assert_eq!(fs::metadata(&part).expect("exists").len(), 100_000);
    }
}
