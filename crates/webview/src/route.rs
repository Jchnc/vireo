//! Where a link opens: in Vireo's browser, in the system's, or after asking.
//!
//! Every way of opening a link in the interface, from a click in the
//! Markdown preview to a Ctrl+click in the terminal, asks [`decide`] with the
//! address and the two settings, and the workspace carries out the answer.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::address::is_local;

/// What to do with a link, as the `workbench.open_links` setting has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkPolicy {
    /// Ask each time, with a chance to remember the answer.
    #[default]
    Ask,
    /// Open it in a tab of Vireo.
    Vireo,
    /// Open it in the system's browser.
    System,
}

/// What to do with a link to this computer, as the
/// `workbench.open_local_links` setting has it: the rule for `localhost` and
/// the like, which a developer opens far more often than any other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalPolicy {
    /// Whatever `workbench.open_links` says.
    #[default]
    Same,
    /// Ask each time.
    Ask,
    /// Open it in a tab of Vireo.
    Vireo,
    /// Open it in the system's browser.
    System,
}

impl LocalPolicy {
    /// The policy for local links when links in general follow `general`.
    pub fn or(self, general: LinkPolicy) -> LinkPolicy {
        match self {
            Self::Same => general,
            Self::Ask => LinkPolicy::Ask,
            Self::Vireo => LinkPolicy::Vireo,
            Self::System => LinkPolicy::System,
        }
    }
}

impl From<Place> for LinkPolicy {
    fn from(place: Place) -> Self {
        match place {
            Place::Vireo => Self::Vireo,
            Place::System => Self::System,
        }
    }
}

impl From<Place> for LocalPolicy {
    fn from(place: Place) -> Self {
        match place {
            Place::Vireo => Self::Vireo,
            Place::System => Self::System,
        }
    }
}

/// A browser a link opens in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A tab of Vireo.
    Vireo,
    /// The system's default browser, or whatever program handles the scheme.
    System,
}

/// What to do about one link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Open it here, without asking.
    Open(Place),
    /// Ask where; `local` tells which setting a remembered answer is kept in.
    Ask {
        /// Whether the link is to this computer.
        local: bool,
    },
    /// Do not open it: it names a file that the system would run, or one on another computer.
    Refuse,
}

/// Whether a link is a page Vireo's browser can show.
pub fn is_page(url: &Url) -> bool {
    match url.scheme() {
        "http" | "https" => url.host().is_some(),
        "file" => url.path().rsplit_once('.').is_some_and(|(_, extension)| {
            ["html", "htm", "xhtml", "svg"]
                .iter()
                .any(|page| extension.eq_ignore_ascii_case(page))
        }),
        _ => false,
    }
}

/// Whether `url` is a `file:` address that is not safe to open: a program or a document for the
/// system to run, or a file on another computer, which Windows connects to and offers the
/// user's credentials.
fn is_unsafe_file(url: &Url) -> bool {
    url.scheme() == "file"
        && (!is_page(url)
            || url
                .host_str()
                .is_some_and(|host| !host.eq_ignore_ascii_case("localhost")))
}

/// Where the link at `address` opens, given the two settings.
///
/// Anything that is not a web page, such as a `mailto:` or a `vscode:` link,
/// is for the system to hand to the program that handles it; it is never
/// asked about. Text that is no address at all is left to the system too. A `file:` address
/// is the exception: it opens only when it is a page on this computer, since the system would
/// run whatever else it names.
pub fn decide(address: &str, general: LinkPolicy, local: LocalPolicy) -> Decision {
    let Ok(url) = Url::parse(address.trim()) else {
        return Decision::Open(Place::System);
    };
    if is_unsafe_file(&url) {
        return Decision::Refuse;
    }
    if !is_page(&url) {
        return Decision::Open(Place::System);
    }
    let on_this_computer = is_local(&url) || url.scheme() == "file";
    let policy = if on_this_computer {
        local.or(general)
    } else {
        general
    };
    match policy {
        LinkPolicy::Vireo => Decision::Open(Place::Vireo),
        LinkPolicy::System => Decision::Open(Place::System),
        LinkPolicy::Ask => Decision::Ask {
            local: on_this_computer,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASK: LinkPolicy = LinkPolicy::Ask;

    #[test]
    fn asking_is_the_default_for_web_pages() {
        let ask = Decision::Ask { local: false };
        assert_eq!(decide("https://example.com", ASK, LocalPolicy::Same), ask);
        assert_eq!(
            decide("http://localhost:3000/", ASK, LocalPolicy::Same),
            Decision::Ask { local: true }
        );
    }

    #[test]
    fn one_policy_covers_every_page() {
        for (policy, place) in [
            (LinkPolicy::Vireo, Place::Vireo),
            (LinkPolicy::System, Place::System),
        ] {
            for address in [
                "https://example.com/x",
                "http://localhost:8080",
                "file:///c:/a.html",
            ] {
                assert_eq!(
                    decide(address, policy, LocalPolicy::Same),
                    Decision::Open(place),
                    "{address}"
                );
            }
        }
    }

    #[test]
    fn local_links_follow_their_own_rule() {
        // Local goes to Vireo, everything else to the system browser.
        let general = LinkPolicy::System;
        let local = LocalPolicy::Vireo;
        assert_eq!(
            decide("http://127.0.0.1:5173", general, local),
            Decision::Open(Place::Vireo)
        );
        assert_eq!(
            decide("http://[::1]:5173", general, local),
            Decision::Open(Place::Vireo)
        );
        assert_eq!(
            decide("https://example.com", general, local),
            Decision::Open(Place::System)
        );
        // And the other way round: ask about the web, never about localhost.
        assert_eq!(
            decide("http://localhost", ASK, LocalPolicy::System),
            Decision::Open(Place::System)
        );
        assert_eq!(
            decide("https://example.com", ASK, LocalPolicy::System),
            Decision::Ask { local: false }
        );
    }

    #[test]
    fn a_local_rule_of_ask_asks_even_when_links_are_decided() {
        assert_eq!(
            decide("http://localhost:1", LinkPolicy::Vireo, LocalPolicy::Ask),
            Decision::Ask { local: true }
        );
    }

    #[test]
    fn only_html_files_are_pages() {
        assert_eq!(
            decide(
                "file:///c:/site/index.html",
                LinkPolicy::Vireo,
                LocalPolicy::Same
            ),
            Decision::Open(Place::Vireo)
        );
        assert_eq!(
            decide(
                "file:///c:/site/PAGE.HTM",
                LinkPolicy::Vireo,
                LocalPolicy::Same
            ),
            Decision::Open(Place::Vireo)
        );
    }

    #[test]
    fn a_file_that_is_not_a_page_is_not_opened() {
        for address in [
            "file:///c:/site/setup.exe",
            "FILE:///c:/site/setup.exe",
            "file:///c:/site/",
            "file:///home/me/run.sh",
            "file://attacker.example/share/index.html",
            "file://attacker.example/share/run.exe",
        ] {
            for policy in [LinkPolicy::Ask, LinkPolicy::Vireo, LinkPolicy::System] {
                assert_eq!(
                    decide(address, policy, LocalPolicy::Same),
                    Decision::Refuse,
                    "{address}"
                );
            }
        }
        assert_eq!(
            decide(
                "file://localhost/c:/site/index.html",
                ASK,
                LocalPolicy::Same
            ),
            Decision::Ask { local: true }
        );
    }

    #[test]
    fn other_schemes_go_to_the_system_without_asking() {
        for address in [
            "mailto:me@example.com",
            "vscode://file/c:/a.rs",
            "ftp://example.com/a",
            "tel:123",
            "ms-settings:network",
        ] {
            assert_eq!(
                decide(address, ASK, LocalPolicy::Same),
                Decision::Open(Place::System),
                "{address}"
            );
        }
    }

    #[test]
    fn text_that_is_no_address_is_left_to_the_system() {
        assert_eq!(
            decide("not a link", ASK, LocalPolicy::Same),
            Decision::Open(Place::System)
        );
        assert_eq!(
            decide("", ASK, LocalPolicy::Same),
            Decision::Open(Place::System)
        );
    }

    #[test]
    fn a_remembered_answer_becomes_the_policy() {
        assert_eq!(LinkPolicy::from(Place::Vireo), LinkPolicy::Vireo);
        assert_eq!(LocalPolicy::from(Place::System), LocalPolicy::System);
        assert_eq!(LocalPolicy::Same.or(LinkPolicy::System), LinkPolicy::System);
        assert_eq!(LocalPolicy::Vireo.or(LinkPolicy::System), LinkPolicy::Vireo);
    }

    #[test]
    fn the_policies_read_from_settings() {
        let policy: LinkPolicy = serde_json::from_str("\"vireo\"").expect("policy");
        assert_eq!(policy, LinkPolicy::Vireo);
        let local: LocalPolicy = serde_json::from_str("\"same\"").expect("policy");
        assert_eq!(local, LocalPolicy::Same);
        assert!(serde_json::from_str::<LinkPolicy>("\"always\"").is_err());
    }
}
