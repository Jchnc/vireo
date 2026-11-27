//! PuTTY's saved sessions, which it keeps in the registry of the user.
//!
//! PuTTY saves no passwords, so there is nothing secret to import; the key a session names is
//! kept as a path. A session that is not an SSH one (telnet, serial, raw) is left out.

use super::registry;
use super::settings::{Settings, unmangle};
use super::{Candidate, Found, candidate};
use crate::connections::model::{Auth, Connection, ConnectionKind, DEFAULT_PORT};

/// Where the sessions are, below the current user's key.
const SESSIONS: &str = r"Software\SimonTatham\PuTTY\Sessions";

/// The name PuTTY gives the settings new sessions start from, which is not a machine.
const DEFAULTS: &str = "Default Settings";

/// The sessions PuTTY has saved for this user; none off Windows.
pub fn putty() -> Found {
    from_sessions(registry::sessions(SESSIONS))
}

pub(super) fn from_sessions(sessions: Vec<(String, Settings)>) -> Found {
    let mut found = Found::default();
    for (key, settings) in sessions {
        let name = unmangle(&key);
        if name == DEFAULTS {
            continue;
        }
        found.add(&name, session(&name, &settings));
    }
    found
}

/// The session `name` with `settings`.
fn session(name: &str, settings: &Settings) -> Result<Candidate, String> {
    let protocol = settings.text("Protocol").unwrap_or("ssh");
    if !protocol.eq_ignore_ascii_case("ssh") {
        return Err(format!("it uses {protocol}, not SSH"));
    }
    let host = settings.text("HostName").unwrap_or_default();
    // A host may be written with the user, as `user@host`.
    let (written_user, host) = host.split_once('@').unwrap_or(("", host));
    let user = settings.text("UserName").unwrap_or(written_user);
    let mut notes = Vec::new();
    let auth = match settings.text("PublicKeyFile") {
        Some(path) => {
            if std::path::Path::new(path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("ppk"))
            {
                notes.push(
                    "The key is a PuTTY .ppk file; convert it to OpenSSH format with PuTTYgen \
                     to use it here.",
                );
            }
            Auth::KeyFile {
                path: path.to_owned(),
            }
        }
        None => Auth::Agent,
    };
    if settings
        .number("ProxyMethod")
        .is_some_and(|method| method != 0)
    {
        notes.push("It went through a proxy, which is not kept.");
    }
    candidate(
        Connection {
            name: name.to_owned(),
            kind: ConnectionKind::Ssh,
            host: host.to_owned(),
            port: settings
                .number("PortNumber")
                .and_then(|port| u16::try_from(port).ok())
                .unwrap_or(DEFAULT_PORT),
            user: user.to_owned(),
            auth,
            ..Connection::default()
        },
        (!notes.is_empty()).then(|| notes.join(" ")),
    )
}

#[cfg(test)]
mod tests {
    use super::super::settings::Value;
    use super::*;

    fn settings(values: &[(&str, Value)]) -> Settings {
        let mut settings = Settings::default();
        for (name, value) in values {
            settings.insert(name, value.clone());
        }
        settings
    }

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn a_session_becomes_a_connection_with_its_user_port_and_key() {
        let found = from_sessions(vec![(
            "Build%20server".to_owned(),
            settings(&[
                ("HostName", text("build.example.com")),
                ("PortNumber", Value::Number(2222)),
                ("Protocol", text("ssh")),
                ("UserName", text("ana")),
                ("PublicKeyFile", text(r"C:\Keys\id_ed25519")),
            ]),
        )]);
        assert!(found.skipped.is_empty(), "{:?}", found.skipped);
        let connection = &found.candidates[0].connection;
        assert_eq!(connection.name, "Build server");
        assert_eq!(connection.address(), "ana@build.example.com:2222");
        assert_eq!(
            connection.auth,
            Auth::KeyFile {
                path: r"C:\Keys\id_ed25519".into()
            }
        );
        assert!(found.candidates[0].note.is_none());
        assert!(found.candidates[0].kept.is_empty());
    }

    #[test]
    fn a_user_written_with_the_host_is_the_user_unless_one_is_set() {
        let found = from_sessions(vec![
            (
                "a".to_owned(),
                settings(&[("HostName", text("bo@a.example.com"))]),
            ),
            (
                "b".to_owned(),
                settings(&[
                    ("HostName", text("bo@b.example.com")),
                    ("UserName", text("cy")),
                ]),
            ),
        ]);
        assert_eq!(found.candidates[0].connection.address(), "bo@a.example.com");
        assert_eq!(found.candidates[1].connection.address(), "cy@b.example.com");
        assert_eq!(found.candidates[0].connection.auth, Auth::Agent);
    }

    #[test]
    fn what_is_not_ssh_or_has_no_host_and_the_defaults_are_left_out() {
        let found = from_sessions(vec![
            (
                "Default%20Settings".to_owned(),
                settings(&[("HostName", text(""))]),
            ),
            (
                "Router".to_owned(),
                settings(&[("Protocol", text("telnet")), ("HostName", text("10.0.0.1"))]),
            ),
            ("Blank".to_owned(), settings(&[("Protocol", text("ssh"))])),
            (
                "Fine".to_owned(),
                settings(&[("HostName", text("fine.test"))]),
            ),
        ]);
        assert_eq!(found.candidates.len(), 1);
        assert_eq!(found.candidates[0].connection.port, 22);
        assert_eq!(found.skipped.len(), 2, "{:?}", found.skipped);
        assert!(found.skipped[0].starts_with("Router: it uses telnet"));
        assert!(found.skipped[1].starts_with("Blank: "));
    }

    #[test]
    fn a_putty_key_and_a_proxy_are_noted_for_the_person_to_deal_with() {
        let found = from_sessions(vec![(
            "Jump".to_owned(),
            settings(&[
                ("HostName", text("jump.test")),
                ("PublicKeyFile", text(r"C:\Keys\old.PPK")),
                ("ProxyMethod", Value::Number(2)),
            ]),
        )]);
        let note = found.candidates[0].note.as_deref().expect("a note");
        assert!(
            note.contains("PuTTYgen") && note.contains("proxy"),
            "{note}"
        );
    }
}
