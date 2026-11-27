//! WinSCP's saved sessions, from `WinSCP.ini` or, when it keeps them there, the registry.
//!
//! The passwords WinSCP saves are scrambled with a fixed scheme, which hides them from a glance
//! and from nothing else. They are not imported: a saved password of another program is not a
//! thing to carry over quietly, and the person is asked once, as for any new connection. A
//! session says as much in its note. Sessions are file transfers, so they come as the kind of
//! connection that only transfers files, which the form can change.

use std::path::PathBuf;

use super::registry;
use super::settings::{Settings, Value, unmangle};
use super::{Candidate, Found, app_data, candidate};
use crate::connections::model::{Auth, Connection, ConnectionKind, DEFAULT_PORT};

/// Where the registry keeps them, below the current user's key.
const SESSIONS: &str = r"Software\Martin Prikryl\WinSCP 2\Sessions";

/// The prefix of the section of a session in the `.ini` file.
const SECTION: &str = "Sessions\\";

/// The settings WinSCP starts new sessions from, which are not a machine.
const DEFAULTS: &str = "Default%20Settings";

/// The usual place of the `.ini` file.
pub fn winscp_path() -> Option<PathBuf> {
    app_data().map(|dir| dir.join("WinSCP.ini"))
}

/// The sessions of the `.ini` file in its usual place, and those in the registry.
pub fn winscp() -> Found {
    let mut found = winscp_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| winscp_ini(&text))
        .unwrap_or_default();
    let from_registry = from_sessions(registry::sessions(SESSIONS));
    // The same session in both is the one of the file, which WinSCP reads first.
    for candidate in from_registry.candidates {
        let known = found
            .candidates
            .iter()
            .any(|own| own.connection.name == candidate.connection.name);
        if !known {
            found.candidates.push(candidate);
        }
    }
    found.skipped.extend(from_registry.skipped);
    found
}

/// The sessions of an `.ini` file written as `text`.
pub fn winscp_ini(text: &str) -> Found {
    from_sessions(sessions_in(text))
}

/// The sections of `text` that are sessions, with the values each has.
fn sessions_in(text: &str) -> Vec<(String, Settings)> {
    let mut sessions: Vec<(String, Settings)> = Vec::new();
    let mut current = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            current = section.starts_with(SECTION);
            if current {
                sessions.push((section[SECTION.len()..].to_owned(), Settings::default()));
            }
        } else if current
            && !line.starts_with([';', '#'])
            && let Some((name, value)) = line.split_once('=')
            && let Some((_, settings)) = sessions.last_mut()
        {
            settings.insert(name.trim(), Value::Text(value.trim().to_owned()));
        }
    }
    sessions
}

fn from_sessions(sessions: Vec<(String, Settings)>) -> Found {
    let mut found = Found::default();
    for (key, settings) in sessions {
        if key == DEFAULTS {
            continue;
        }
        let name = unmangle(&key);
        found.add(&name, session(&name, &settings));
    }
    found
}

/// The session `name` with `settings`. A name with slashes in it is in folders, which are the
/// group.
fn session(name: &str, settings: &Settings) -> Result<Candidate, String> {
    // 0 and 1 and 2 are SCP and SFTP; 5 and above are FTP, WebDAV and S3.
    if let Some(protocol) = settings.number("FSProtocol")
        && protocol > 2
    {
        return Err("it is not an SSH session (FTP, WebDAV or S3)".to_owned());
    }
    let (group, label) = name.rsplit_once('/').unwrap_or(("", name));
    let mut notes = Vec::new();
    if settings.number("FSProtocol") == Some(0) {
        notes.push("WinSCP used SCP for it; Vireo uses SFTP.");
    }
    if settings.has("Password") {
        notes.push("Its saved password is not imported; you are asked once.");
    }
    if settings.number("Tunnel").is_some_and(|tunnel| tunnel != 0) {
        notes.push("It went through an SSH tunnel, which is not kept.");
    }
    candidate(
        Connection {
            name: label.to_owned(),
            kind: ConnectionKind::Sftp,
            host: settings.text("HostName").unwrap_or_default().to_owned(),
            port: settings
                .number("PortNumber")
                .and_then(|port| u16::try_from(port).ok())
                .unwrap_or(DEFAULT_PORT),
            user: settings.text("UserName").unwrap_or_default().to_owned(),
            auth: match settings.text("PublicKeyFile") {
                Some(path) => Auth::KeyFile {
                    path: path.to_owned(),
                },
                None if settings.has("Password") => Auth::Password,
                None => Auth::Agent,
            },
            folder: settings
                .text("RemoteDirectory")
                .unwrap_or_default()
                .to_owned(),
            group: group.replace('/', " / "),
            ..Connection::default()
        },
        (!notes.is_empty()).then(|| notes.join(" ")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "\u{feff}[Configuration\\Interface]
Theme=1

[Sessions\\Default%20Settings]
HostName=ignored

[Sessions\\Web%20box]
HostName=web.example.com
PortNumber=2200
UserName=ana
PublicKeyFile=C:\\Keys\\id_ed25519
RemoteDirectory=/var/www

[Sessions\\Prod/Api]
HostName=api.example.com
UserName=deploy
Password=A35C4A5BB
FSProtocol=0

[Sessions\\Files]
HostName=ftp.example.com
FSProtocol=5

[Sessions\\Nameless]
UserName=nobody
";

    #[test]
    fn the_sessions_of_an_ini_file_become_connections_that_only_transfer_files() {
        let found = winscp_ini(INI);
        let names: Vec<_> = found
            .candidates
            .iter()
            .map(|candidate| candidate.connection.name.as_str())
            .collect();
        assert_eq!(names, ["Web box", "Api"]);
        let web = &found.candidates[0].connection;
        assert_eq!(web.address(), "ana@web.example.com:2200");
        assert_eq!(web.kind, ConnectionKind::Sftp);
        assert_eq!(web.folder, "/var/www");
        assert_eq!(
            web.auth,
            Auth::KeyFile {
                path: r"C:\Keys\id_ed25519".into()
            }
        );
    }

    #[test]
    fn a_folder_in_the_name_is_the_group_and_a_saved_password_is_never_imported() {
        let found = winscp_ini(INI);
        let api = &found.candidates[1];
        assert_eq!(api.connection.group, "Prod");
        assert_eq!(api.connection.auth, Auth::Password);
        assert!(api.kept.is_empty());
        let note = api.note.as_deref().expect("a note");
        assert!(
            note.contains("password is not imported") && note.contains("SCP"),
            "{note}"
        );
        assert!(!format!("{:?}", api.connection).contains("A35C4A5BB"));
    }

    #[test]
    fn what_is_not_ssh_or_has_no_host_is_left_out_with_the_reason() {
        let found = winscp_ini(INI);
        assert_eq!(found.skipped.len(), 2, "{:?}", found.skipped);
        assert!(found.skipped[0].starts_with("Files: it is not an SSH session"));
        assert!(found.skipped[1].starts_with("Nameless: it has no host"));
    }

    #[test]
    fn text_that_is_no_ini_file_has_no_sessions() {
        let found = winscp_ini("Host box\n  HostName x\n");
        assert!(found.candidates.is_empty() && found.skipped.is_empty());
    }
}
