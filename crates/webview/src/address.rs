//! What the address bar makes of the text typed into it, and how an
//! address is shown back.

use url::{Host, Url};

/// Where a search goes when the text is not an address.
const SEARCH: &str = "https://duckduckgo.com/";

/// What typed text asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// Go to this address.
    Address(Url),
    /// Search the web for this text.
    Search(Url),
}

impl Resolved {
    /// The address to load, whichever way it was found.
    pub fn url(&self) -> &Url {
        match self {
            Self::Address(url) | Self::Search(url) => url,
        }
    }
}

/// Reads `typed` the way a browser's address bar does: an address with a
/// scheme as it is, `localhost:3000` or `192.168.0.2:8080` as a local server
/// over `http`, a name with a dot as a site over `https`, and anything else
/// as a search. `None` when there is nothing to go to.
pub fn resolve(typed: &str) -> Option<Resolved> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    if let Some(url) = with_scheme(typed) {
        return Some(Resolved::Address(url));
    }
    if !typed.contains(char::is_whitespace)
        && let Some(url) = bare_host(typed)
    {
        return Some(Resolved::Address(url));
    }
    let mut search = Url::parse(SEARCH).ok()?;
    search.query_pairs_mut().append_pair("q", typed);
    Some(Resolved::Search(search))
}

/// The schemes a page may be opened with from the address bar.
fn page_scheme(scheme: &str) -> bool {
    matches!(
        scheme,
        "http" | "https" | "file" | "about" | "data" | "blob"
    )
}

/// `typed` as an address when it starts with a scheme the browser opens.
fn with_scheme(typed: &str) -> Option<Url> {
    let (scheme, rest) = typed.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    // `localhost:3000` and `[::1]:8080` have a colon too, but no scheme.
    if !page_scheme(&scheme) || rest.is_empty() {
        return None;
    }
    // `file://` and `http://` need the slashes; `about:blank` and `data:` do not.
    if matches!(scheme.as_str(), "http" | "https") && !rest.starts_with("//") {
        return None;
    }
    Url::parse(typed).ok()
}

/// `typed` as a site or a local server given without its scheme.
fn bare_host(typed: &str) -> Option<Url> {
    let authority = typed.split(['/', '?', '#']).next().unwrap_or(typed);
    let probe = Url::parse(&format!("http://{authority}")).ok()?;
    let host = probe.host()?;
    let local = is_local_host(&host);
    let names_a_site = match &host {
        Host::Domain(domain) => domain.contains('.') || local,
        Host::Ipv4(_) | Host::Ipv6(_) => true,
    };
    // A bare word such as `build` is far more likely a search than a host.
    if !names_a_site {
        return None;
    }
    let scheme = if local || probe.port().is_some() && is_private_address(&host) {
        "http"
    } else {
        "https"
    };
    Url::parse(&format!("{scheme}://{typed}")).ok()
}

/// Whether a host is the computer itself: `localhost`, a name below it,
/// or a loopback address.
pub fn is_local_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost")
        }
        Host::Ipv4(ip) => ip.is_loopback() || ip.is_unspecified(),
        Host::Ipv6(ip) => ip.is_loopback() || ip.is_unspecified(),
    }
}

/// Whether a host is an address on a private network, where servers are
/// reached over `http`.
fn is_private_address(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => ip.is_private() || ip.is_link_local(),
        Host::Ipv6(_) | Host::Domain(_) => false,
    }
}

/// Whether the address is one of this computer's, whatever port or path it has.
pub fn is_local(url: &Url) -> bool {
    url.host().is_some_and(|host| is_local_host(&host))
}

/// What tells a site from another: its host and port.
pub fn origin(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

/// The address as the address bar shows it when it is not being edited: no
/// scheme for `http` and `https`, and no lone trailing slash.
pub fn display(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return url.to_owned();
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return url.to_owned();
    }
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    rest.to_owned()
}

/// How far the page behind an address can be trusted, which the address bar's lock shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// Over `https`.
    Secure,
    /// A server of this computer, which needs no encryption.
    Local,
    /// Over `http` from another computer.
    Open,
    /// A file of this computer.
    File,
    /// Anything else: a blank page, data in the address.
    Other,
}

/// An address cut into what the address bar writes in different weights: the host, which is
/// what tells a site from another, in full, and the rest, which only says where in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    /// How far it can be trusted.
    pub security: Security,
    /// What comes before the host or the file's name: a folder.
    pub lead: String,
    /// The host and port of a site, or the name of a file.
    pub name: String,
    /// The path, query and fragment of a site, which are no part of what it is.
    pub rest: String,
}

/// `url` cut into [`Parts`]; `None` for what is not an address, which is shown as it is.
pub fn parts(url: &str) -> Option<Parts> {
    let parsed = Url::parse(url).ok()?;
    match parsed.scheme() {
        "http" | "https" => {
            let host = parsed.host_str()?;
            let name = match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            };
            let mut rest = parsed.path().to_owned();
            if let Some(query) = parsed.query() {
                rest.push('?');
                rest.push_str(query);
            }
            if let Some(fragment) = parsed.fragment() {
                rest.push('#');
                rest.push_str(fragment);
            }
            if rest == "/" {
                rest.clear();
            }
            let security = if parsed.scheme() == "https" {
                Security::Secure
            } else if is_local(&parsed) {
                Security::Local
            } else {
                Security::Open
            };
            Some(Parts {
                security,
                lead: String::new(),
                name,
                rest,
            })
        }
        "file" => {
            let path = parsed.to_file_path().ok()?;
            let name = path.file_name()?.to_string_lossy().into_owned();
            let folder = path.parent().map(|folder| folder.display().to_string());
            let lead = folder.map_or_else(String::new, |folder| {
                let slash = if folder.ends_with(['/', '\\']) {
                    ""
                } else {
                    "\\"
                };
                format!("{folder}{slash}")
            });
            Some(Parts {
                security: Security::File,
                lead,
                name,
                rest: String::new(),
            })
        }
        _ => None,
    }
}

/// The name a tab shows before the page has a title: the host, or the file.
pub fn fallback_title(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return url.to_owned();
    };
    match parsed.scheme() {
        "file" => parsed
            .path_segments()
            .and_then(|mut segments| segments.next_back().map(str::to_owned))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "File".to_owned()),
        "about" | "data" | "blob" => "New Tab".to_owned(),
        _ => parsed.host_str().map_or_else(
            || url.to_owned(),
            |host| match parsed.port() {
                Some(port) if is_local(&parsed) => format!("{host}:{port}"),
                _ => host.to_owned(),
            },
        ),
    }
}

/// The address of the page a file is, for opening a local HTML file.
pub fn file_url(path: &std::path::Path) -> Option<Url> {
    Url::from_file_path(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(typed: &str) -> String {
        match resolve(typed) {
            Some(Resolved::Address(url)) => url.to_string(),
            other => panic!("{typed:?} resolved to {other:?}"),
        }
    }

    fn search_query(typed: &str) -> String {
        match resolve(typed) {
            Some(Resolved::Search(url)) => url
                .query_pairs()
                .find(|(key, _)| key == "q")
                .map(|(_, value)| value.into_owned())
                .expect("a query"),
            other => panic!("{typed:?} resolved to {other:?}"),
        }
    }

    #[test]
    fn full_addresses_are_kept() {
        assert_eq!(
            address("https://example.com/a?b=1"),
            "https://example.com/a?b=1"
        );
        assert_eq!(
            address("  http://localhost:3000  "),
            "http://localhost:3000/"
        );
        assert_eq!(address("about:blank"), "about:blank");
    }

    #[test]
    fn local_servers_get_http() {
        assert_eq!(address("localhost:5173"), "http://localhost:5173/");
        assert_eq!(address("127.0.0.1:8000/docs"), "http://127.0.0.1:8000/docs");
        assert_eq!(address("[::1]:8080"), "http://[::1]:8080/");
        assert_eq!(address("app.localhost:3000"), "http://app.localhost:3000/");
        assert_eq!(address("192.168.1.20:8080"), "http://192.168.1.20:8080/");
    }

    #[test]
    fn sites_get_https() {
        assert_eq!(address("example.com"), "https://example.com/");
        assert_eq!(address("docs.rs/url/latest"), "https://docs.rs/url/latest");
        assert_eq!(address("8.8.8.8"), "https://8.8.8.8/");
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(search_query("rust gpui"), "rust gpui");
        assert_eq!(search_query("build"), "build");
        assert_eq!(
            search_query("what is localhost:3000"),
            "what is localhost:3000"
        );
        assert_eq!(resolve("   "), None);
    }

    #[test]
    fn schemes_the_browser_does_not_open_are_searches() {
        assert!(matches!(
            resolve("javascript:alert(1)"),
            Some(Resolved::Search(_))
        ));
        assert!(matches!(
            resolve("vscode://file/x"),
            Some(Resolved::Search(_))
        ));
        assert!(matches!(resolve("http:/broken"), Some(Resolved::Search(_))));
    }

    #[test]
    fn local_hosts() {
        let local = |text: &str| is_local(&Url::parse(text).expect("url"));
        assert!(local("http://localhost:3000/"));
        assert!(local("http://LOCALHOST/"));
        assert!(local("http://shop.localhost/"));
        assert!(local("http://127.0.0.1/"));
        assert!(local("http://127.1.2.3/"));
        assert!(local("http://[::1]:80/"));
        assert!(local("http://0.0.0.0:8000/"));
        assert!(!local("http://example.com/"));
        assert!(!local("http://localhost.example.com/"));
        assert!(!local("http://192.168.1.2/"));
    }

    #[test]
    fn origins_tell_sites_apart() {
        assert_eq!(
            origin("http://localhost:5173/a").as_deref(),
            Some("localhost:5173")
        );
        assert_eq!(origin("https://a.dev/x").as_deref(), Some("a.dev:443"));
        assert_ne!(
            origin("http://localhost:3000"),
            origin("http://localhost:3001")
        );
        assert_eq!(origin("file:///c:/a.html"), None);
        assert_eq!(origin("not a url"), None);
    }

    #[test]
    fn shown_addresses_lose_scheme_and_slash() {
        assert_eq!(display("https://example.com/"), "example.com");
        assert_eq!(display("http://localhost:5173/app/"), "localhost:5173/app");
        assert_eq!(display("https://a.dev/x?y=1"), "a.dev/x?y=1");
        assert_eq!(
            display("file:///c:/site/index.html"),
            "file:///c:/site/index.html"
        );
        assert_eq!(display("not a url"), "not a url");
    }

    #[test]
    fn an_address_is_cut_into_its_host_and_what_follows() {
        let cut = |url| parts(url).expect("an address");
        let site = cut("https://docs.rs/url/latest?x=1#top");
        assert_eq!(site.security, Security::Secure);
        assert_eq!(
            (site.name.as_str(), site.rest.as_str()),
            ("docs.rs", "/url/latest?x=1#top")
        );
        // A lone slash is nothing to show, and a port is part of what the host is.
        let local = cut("http://localhost:5173/");
        assert_eq!(local.security, Security::Local);
        assert_eq!(
            (local.name.as_str(), local.rest.as_str()),
            ("localhost:5173", "")
        );
        assert_eq!(cut("http://example.com/").security, Security::Open);
        assert_eq!(cut("http://192.168.1.2:8080/a").security, Security::Open);
    }

    #[test]
    fn a_file_is_named_by_its_name_and_led_by_its_folder() {
        let file = parts("file:///c:/site/index.html").expect("a file");
        assert_eq!(file.security, Security::File);
        assert_eq!(file.name, "index.html");
        assert!(file.lead.contains("site"), "{}", file.lead);
        assert_eq!(parts("about:blank"), None);
        assert_eq!(parts("not a url"), None);
    }

    #[test]
    fn tabs_are_named_before_the_page_is() {
        assert_eq!(fallback_title("https://docs.rs/url"), "docs.rs");
        assert_eq!(fallback_title("http://localhost:5173/"), "localhost:5173");
        assert_eq!(fallback_title("file:///c:/site/index.html"), "index.html");
        assert_eq!(fallback_title("about:blank"), "New Tab");
    }
}
