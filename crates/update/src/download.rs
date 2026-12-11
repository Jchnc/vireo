//! Fetching over HTTP: the feed, and files that are resumed when a download
//! stops half way.
//!
//! Only `https` links are followed, apart from those to the machine itself,
//! which tests and local mirrors use.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use url::{Host, Url};

use crate::error::{Context as _, Error, Result};

/// Largest feed that is read.
const MAX_FEED_BYTES: u64 = 4 << 20;
/// How long the server may take to answer, and to send the next piece.
const TIMEOUT: Duration = Duration::from_secs(20);
use crate::digest::CHUNK;

/// How far a download has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Bytes in the file so far, those of an earlier try included.
    pub received: u64,
    /// Bytes the whole file has.
    pub total: u64,
}

/// How many times a request is passed on to another address before it is
/// given up.
const MAX_REDIRECTS: usize = 5;

/// Makes a client that sends no cookies or identity, only what it asks for.
/// It does not follow a redirect by itself: [`get`] does, and looks at where
/// each one leads.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(false)
        .max_redirects(0)
        .user_agent(concat!("Vireo-Updater/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(TIMEOUT))
        .timeout_per_read(Some(TIMEOUT))
        .build()
        .into()
}

/// Whether `url` is to this machine.
pub fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Whether Vireo may fetch `url`: a secure link, or one to this machine.
pub fn check_url(url: &Url) -> Result<()> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(url) => Ok(()),
        _ => Err(Error::Url(format!(
            "{} is not a secure link; updates are only fetched over https",
            shown(url)
        ))),
    }
}

/// `url` as it is told in an error or a log: without the name and password
/// it may hold, which belong to the server and not to anyone who reads these.
fn shown(url: &Url) -> Url {
    let mut shown = url.clone();
    let _ = shown.set_username("");
    let _ = shown.set_password(None);
    shown
}

/// Asks for `url` with `headers`, and goes where the answer sends it as long
/// as that is a link [`check_url`] allows: a secure link does not hand the
/// request on to one that is not.
pub fn get(
    agent: &ureq::Agent,
    url: &Url,
    headers: &[(&str, &str)],
) -> Result<ureq::http::Response<ureq::Body>> {
    let mut url = url.clone();
    for _ in 0..=MAX_REDIRECTS {
        check_url(&url)?;
        let mut request = agent.get(url.as_str());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request
            .call()
            .map_err(|err| Error::Network(err.to_string()))?;
        // Not 304, which says that what the reader holds is still current.
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        url = response
            .headers()
            .get("location")
            .and_then(|location| location.to_str().ok())
            .and_then(|location| url.join(location).ok())
            .ok_or_else(|| {
                Error::Network(format!(
                    "{} sends the request on to an address that cannot be read",
                    shown(&url)
                ))
            })?;
    }
    Err(Error::Network(format!(
        "{} sends the request on too many times",
        shown(&url)
    )))
}

/// Fetches and reads the feed at `url`.
pub fn fetch_text(agent: &ureq::Agent, url: &Url) -> Result<String> {
    let mut response = get(agent, url, &[])?;
    if !response.status().is_success() {
        return Err(Error::Network(format!(
            "{} answered {}",
            shown(url),
            response.status()
        )));
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_FEED_BYTES)
        .read_to_string()
        .map_err(|err| Error::Network(err.to_string()))
}

/// Downloads `url` into `part`, continuing what an earlier try left there,
/// until the file has `total` bytes.
///
/// The server is asked only for the bytes the file lacks; one that answers
/// with the whole file instead has it start over. Setting `cancel` stops the
/// download between two pieces and keeps what arrived, and so does a server
/// that closes the connection early.
pub fn fetch_file(
    agent: &ureq::Agent,
    url: &Url,
    part: &Path,
    total: u64,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<()> {
    check_url(url)?;
    let mut have = fs::metadata(part).map_or(0, |metadata| metadata.len());
    if have > total {
        have = 0;
    }
    if have < total {
        // A server that cannot continue the file has it begin again once.
        have = match transfer(agent, url, part, have, total, cancel, on_progress)? {
            Some(have) => have,
            None => transfer(agent, url, part, 0, total, cancel, on_progress)?.unwrap_or(0),
        };
    }
    if have == total {
        on_progress(Progress {
            received: total,
            total,
        });
        return Ok(());
    }
    Err(Error::Incomplete {
        received: have,
        expected: total,
    })
}

/// One request for the bytes from `from` on; the size the file has after it,
/// or `None` when the server cannot continue the file and it was emptied.
fn transfer(
    agent: &ureq::Agent,
    url: &Url,
    part: &Path,
    from: u64,
    total: u64,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Option<u64>> {
    let range = format!("bytes={from}-");
    let headers: &[(&str, &str)] = if from > 0 {
        &[("Range", range.as_str())]
    } else {
        &[]
    };
    let mut response = get(agent, url, headers)?;
    let status = response.status().as_u16();
    // The server holds the file a different size than the feed says, or
    // cannot give the range: begin again rather than guess.
    let resumed = match status {
        206 => starts_at(&response, from),
        200 => false,
        416 if from > 0 => return restart(part),
        _ => {
            return Err(Error::Network(format!("{} answered {status}", shown(url))));
        }
    };
    if from > 0 && !resumed {
        return restart(part);
    }
    let mut file = open(part, resumed)?;
    let mut have = if resumed { from } else { 0 };
    let mut reader = response.body_mut().as_reader();
    let mut chunk = vec![0_u8; CHUNK];
    while have < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let read = match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let take = usize::try_from(total - have).map_or(read, |left| left.min(read));
        file.write_all(&chunk[..take])
            .context(|| format!("could not write {}", part.display()))?;
        have += take as u64;
        on_progress(Progress {
            received: have,
            total,
        });
    }
    file.flush()
        .context(|| format!("could not write {}", part.display()))?;
    Ok(Some(have))
}

/// Whether the partial answer begins where the file stopped.
fn starts_at(response: &ureq::http::Response<ureq::Body>, from: u64) -> bool {
    response
        .headers()
        .get("content-range")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes "))
        .and_then(|range| range.split(['-', '/']).next())
        .and_then(|start| start.parse::<u64>().ok())
        == Some(from)
}

/// Throws away what was kept, so the next try fetches all of the file.
fn restart(part: &Path) -> Result<Option<u64>> {
    open(part, false)?;
    Ok(None)
}

fn open(part: &Path, append: bool) -> Result<File> {
    if let Some(dir) = part.parent() {
        fs::create_dir_all(dir).context(|| format!("could not create {}", dir.display()))?;
    }
    let mut options = OpenOptions::new();
    options.create(true);
    if append {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    options
        .open(part)
        .context(|| format!("could not write {}", part.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("a url")
    }

    #[test]
    fn only_secure_or_local_links_are_fetched() {
        assert!(check_url(&url("https://updates.example.org/feed.json")).is_ok());
        assert!(check_url(&url("http://127.0.0.1:8080/feed.json")).is_ok());
        assert!(check_url(&url("http://localhost/feed.json")).is_ok());
        assert!(check_url(&url("http://[::1]/feed.json")).is_ok());
        assert!(check_url(&url("http://updates.example.org/feed.json")).is_err());
        assert!(check_url(&url("http://127.0.0.1.example.org/feed.json")).is_err());
        assert!(check_url(&url("ftp://updates.example.org/feed.json")).is_err());
        assert!(check_url(&url("file:///feed.json")).is_err());
    }
}
