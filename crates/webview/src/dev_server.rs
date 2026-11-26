//! Finding the address of a local development server in what a terminal
//! printed, as Vite, Next.js, Django, `python -m http.server` and the like
//! announce it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use url::{Host, Url};

use crate::address::is_local_host;

/// The ports development servers usually listen on, which a new tab looks at for one
/// that no terminal of Vireo started.
pub const USUAL_PORTS: &[u16] = &[3000, 3001, 4200, 4321, 5000, 5173, 5174, 8000, 8080, 8888];

/// How long to wait for a port that is not refusing: on this computer an answer is quick, so
/// what has not answered by then is not a server.
const PATIENCE: Duration = Duration::from_millis(150);

/// A server found in a line of output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevServer {
    /// Where to open it: `localhost` stands for any address that means this
    /// computer, which a server may print as `0.0.0.0` or `[::]` while
    /// listening on all of them.
    pub url: Url,
    /// The port it listens on.
    pub port: u16,
}

/// The local servers `line` announces, without a repeat of one.
pub fn find(line: &str) -> Vec<DevServer> {
    let text = strip_escapes(line);
    let mut found: Vec<DevServer> = Vec::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find("http") {
        rest = &rest[start..];
        let candidate = rest
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .next()
            .unwrap_or_default();
        // The parenthesis that closes `(http://[::]:8000/)` is not the address's.
        let candidate = candidate.trim_end_matches([')', ']', ',', ';', '.', '\u{1b}']);
        let candidate = if candidate.contains('[') && !candidate.contains(']') {
            // `[::1]` lost its bracket to the trim above.
            format!("{candidate}]")
        } else {
            candidate.to_owned()
        };
        if let Some(server) = server(&candidate)
            && !found.iter().any(|known| known.port == server.port)
        {
            found.push(server);
        }
        rest = &rest["http".len()..];
    }
    found
}

/// `candidate` as a local server's address, when it is one.
fn server(candidate: &str) -> Option<DevServer> {
    let url = Url::parse(candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let port = url.port()?;
    let host = url.host()?;
    if !is_local_host(&host) {
        return None;
    }
    let all = is_unspecified(&host);
    let mut url = url;
    // Every address a server may print for "all of them" means this computer.
    if all {
        url.set_host(Some("localhost")).ok()?;
    }
    Some(DevServer { url, port })
}

/// Whether something on this computer accepts connections at `port`, on either of its loopback
/// addresses. It waits a moment, so it is not for the interface's thread.
pub fn is_listening(port: u16) -> bool {
    [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ]
    .into_iter()
    .any(|ip| TcpStream::connect_timeout(&SocketAddr::new(ip, port), PATIENCE).is_ok())
}

/// The servers of `announced` that still answer, then those of the [`USUAL_PORTS`] that do,
/// each port once. It waits on the network, so it is not for the interface's thread.
pub fn live(announced: &[DevServer]) -> Vec<DevServer> {
    let usual = USUAL_PORTS
        .iter()
        .filter(|port| announced.iter().all(|server| server.port != **port))
        .filter_map(|port| Url::parse(&format!("http://localhost:{port}/")).ok())
        .map(|url| DevServer {
            port: url.port().unwrap_or_default(),
            url,
        });
    announced
        .iter()
        .cloned()
        .chain(usual)
        .filter(|server| is_listening(server.port))
        .collect()
}

fn is_unspecified(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => ip.is_unspecified(),
        Host::Ipv6(ip) => ip.is_unspecified(),
        Host::Domain(_) => false,
    }
}

/// `text` without the color and cursor sequences terminals are sent.
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // A control sequence ends at a letter or `~`.
            Some('[') => {
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() || next == '~' {
                        break;
                    }
                }
            }
            // An operating system command ends at the bell or at ESC `\`.
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [&str; 0] = [];

    fn urls(line: &str) -> Vec<String> {
        find(line).into_iter().map(|s| s.url.to_string()).collect()
    }

    #[test]
    fn vite_prints_its_address_in_color() {
        assert_eq!(
            urls(
                "  \u{1b}[32m\u{2192}\u{1b}[39m  \u{1b}[1mLocal\u{1b}[22m:   \u{1b}[36mhttp://localhost:\u{1b}[1m5173\u{1b}[22m/\u{1b}[39m"
            ),
            ["http://localhost:5173/"]
        );
    }

    #[test]
    fn next_and_create_react_app_lines() {
        assert_eq!(
            urls("- Local:        http://localhost:3000"),
            ["http://localhost:3000/"]
        );
        assert_eq!(
            urls("  Local:            http://localhost:3000"),
            ["http://localhost:3000/"]
        );
    }

    #[test]
    fn python_and_flask_and_django() {
        assert_eq!(
            urls("Serving HTTP on :: port 8000 (http://[::]:8000/) ..."),
            ["http://localhost:8000/"]
        );
        assert_eq!(
            urls("Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ..."),
            ["http://localhost:8000/"]
        );
        assert_eq!(
            urls(" * Running on http://127.0.0.1:5000"),
            ["http://127.0.0.1:5000/"]
        );
        assert_eq!(
            urls("Starting development server at http://127.0.0.1:8000/"),
            ["http://127.0.0.1:8000/"]
        );
    }

    #[test]
    fn the_address_ends_before_punctuation() {
        assert_eq!(
            urls("listening on http://localhost:4000."),
            ["http://localhost:4000/"]
        );
        assert_eq!(
            urls("open \"http://localhost:4000/app\", then"),
            ["http://localhost:4000/app"]
        );
        assert_eq!(urls("see <http://[::1]:9000/>"), ["http://[::1]:9000/"]);
    }

    #[test]
    fn a_line_with_two_addresses_of_one_server_gives_one() {
        assert_eq!(
            urls("Local: http://localhost:5173/  Network: http://192.168.1.5:5173/"),
            ["http://localhost:5173/"]
        );
        assert_eq!(
            urls("http://localhost:3000 and http://127.0.0.1:3000 and http://localhost:3001"),
            ["http://localhost:3000/", "http://localhost:3001/"]
        );
    }

    #[test]
    fn only_local_servers_with_a_port_count() {
        assert_eq!(urls("see https://example.com:8080/docs"), NONE);
        assert_eq!(urls("see http://localhost/docs"), NONE);
        assert_eq!(urls("Network: http://192.168.1.5:5173/"), NONE);
        assert_eq!(urls("curl http://localhost.example.com:3000"), NONE);
        assert_eq!(urls("nothing to see here"), NONE);
        assert_eq!(urls("httpd started, http: no"), NONE);
    }

    #[test]
    fn a_port_is_listening_while_something_holds_it() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("binds");
        let port = listener.local_addr().expect("has an address").port();
        assert!(is_listening(port));
        let announced = [DevServer {
            url: Url::parse(&format!("http://localhost:{port}/")).expect("parses"),
            port,
        }];
        // Whatever else listens on a usual port comes after the server that was announced.
        assert_eq!(live(&announced).first(), announced.first());
        drop(listener);
        assert!(!is_listening(port));
        assert!(live(&announced).iter().all(|server| server.port != port));
    }

    #[test]
    fn escape_sequences_are_dropped_whole() {
        assert_eq!(strip_escapes("\u{1b}[1;32mok\u{1b}[0m"), "ok");
        assert_eq!(strip_escapes("\u{1b}]0;title\u{7}after"), "after");
        assert_eq!(
            strip_escapes("\u{1b}]8;;http://a\u{1b}\\text\u{1b}]8;;\u{1b}\\"),
            "text"
        );
    }
}
