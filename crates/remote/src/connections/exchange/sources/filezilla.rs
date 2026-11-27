//! The sites of FileZilla's Site Manager, `sitemanager.xml`.
//!
//! Only SFTP sites are machines Vireo can use. FileZilla keeps passwords in the file as base64,
//! which anyone can read and is no protection; they are imported only when the caller asks, and
//! then go to the keychain like any other secret. Sites are file transfers, so they come as the
//! kind of connection that only transfers files, which the form can change.

use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use roxmltree::{Document, Node};

use super::{Candidate, Found, app_data, candidate};
use crate::connections::draft::MAX_LABEL;
use crate::connections::model::{Auth, Connection, ConnectionKind, DEFAULT_PORT};
use crate::connections::secrets::Secret;

/// The `Protocol` FileZilla gives SFTP sites.
const SFTP: &str = "1";

/// The usual place of the file.
pub fn filezilla_path() -> Option<PathBuf> {
    app_data().map(|dir| dir.join("FileZilla").join("sitemanager.xml"))
}

/// The SFTP sites of a `sitemanager.xml` written as `text`; their passwords come along when
/// `passwords` is set.
pub fn filezilla(text: &str, passwords: bool) -> Found {
    let mut found = Found::default();
    let document = match Document::parse(text.trim_start_matches('\u{feff}')) {
        Ok(document) => document,
        Err(error) => {
            found
                .skipped
                .push(format!("the file is not valid XML: {error}"));
            return found;
        }
    };
    let servers = document
        .descendants()
        .find(|node| node.has_tag_name("Servers"));
    if let Some(servers) = servers {
        walk(servers, &mut Vec::new(), passwords, &mut found);
    }
    found
}

/// Goes through what `parent` holds: the sites, and the folders, which are the groups.
fn walk(parent: Node<'_, '_>, folders: &mut Vec<String>, passwords: bool, found: &mut Found) {
    for node in parent.children().filter(Node::is_element) {
        if node.has_tag_name("Folder") {
            folders.push(folder_name(node));
            walk(node, folders, passwords, found);
            folders.pop();
        } else if node.has_tag_name("Server") {
            let name =
                child(node, "Name").unwrap_or_else(|| child(node, "Host").unwrap_or_default());
            found.add(&name, site(node, &name, &folders.join(" / "), passwords));
        }
    }
}

/// The name of a folder, which is the text beside what is in it.
fn folder_name(folder: Node<'_, '_>) -> String {
    folder
        .children()
        .filter(Node::is_text)
        .filter_map(|text| text.text())
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or_default()
        .chars()
        .take(MAX_LABEL)
        .collect()
}

/// The text of the element `name` of `node`, unless it is empty.
fn child(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .find(|child| child.has_tag_name(name))
        .and_then(|child| child.text())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn site(node: Node<'_, '_>, name: &str, group: &str, passwords: bool) -> Result<Candidate, String> {
    let protocol = child(node, "Protocol").unwrap_or_default();
    if protocol != SFTP {
        return Err("it is not an SFTP site".to_owned());
    }
    let logon = child(node, "Logontype").unwrap_or_default();
    let anonymous = logon == "0";
    let auth = match child(node, "Keyfile") {
        Some(path) => Auth::KeyFile { path },
        None if matches!(logon.as_str(), "1" | "2") => Auth::Password,
        None => Auth::Agent,
    };
    let mut notes = Vec::new();
    let (mut candidate, secret) = {
        let connection = Connection {
            name: name.to_owned(),
            kind: ConnectionKind::Sftp,
            host: child(node, "Host").unwrap_or_default(),
            port: child(node, "Port")
                .and_then(|port| port.parse().ok())
                .unwrap_or(DEFAULT_PORT),
            user: if anonymous {
                String::new()
            } else {
                child(node, "User").unwrap_or_default()
            },
            group: group.to_owned(),
            notes: child(node, "Comments").unwrap_or_default(),
            auth,
            ..Connection::default()
        };
        let secret = password(node);
        (candidate(connection, None)?, secret)
    };
    if let Some(secret) = secret {
        if !passwords {
            notes.push("It has a saved password, which was not imported.");
        } else if candidate.connection.auth == Auth::Password {
            candidate.kept.set(Secret::Password, secret);
        } else if matches!(candidate.connection.auth, Auth::KeyFile { .. }) {
            // A saved "password" next to a key is the key's passphrase.
            candidate.kept.set(Secret::Passphrase, secret);
        }
    }
    if anonymous {
        notes.push("It was anonymous; set the user it signs in as.");
    }
    candidate.note = (!notes.is_empty()).then(|| notes.join(" "));
    Ok(candidate)
}

/// The password saved with the site, decoded.
fn password(node: Node<'_, '_>) -> Option<String> {
    let element = node.children().find(|child| child.has_tag_name("Pass"))?;
    let text = element.text()?.trim();
    if text.is_empty() {
        return None;
    }
    if element.attribute("encoding") == Some("base64") {
        let bytes = STANDARD.decode(text).ok()?;
        String::from_utf8(bytes).ok()
    } else {
        Some(text.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<FileZilla3 version="3.66.5" platform="windows">
  <Servers>
    <Server>
      <Host>files.example.com</Host>
      <Port>22</Port>
      <Protocol>1</Protocol>
      <Type>0</Type>
      <User>ana</User>
      <Pass encoding="base64">aHVudGVyMg==</Pass>
      <Logontype>1</Logontype>
      <Name>Files</Name>
      <Comments>the shared drive</Comments>
    </Server>
    <Folder expanded="1">Work
      <Server>
        <Host>deploy.example.com</Host>
        <Port>2222</Port>
        <Protocol>1</Protocol>
        <User>deploy</User>
        <Keyfile>C:\Keys\deploy</Keyfile>
        <Pass encoding="base64">cGhyYXNl</Pass>
        <Logontype>5</Logontype>
        <Name>Deploy</Name>
      </Server>
      <Folder>Plain
        <Server>
          <Host>old.example.com</Host>
          <Protocol>0</Protocol>
          <User>x</User>
          <Name>Old FTP</Name>
        </Server>
        <Server>
          <Host>anon.example.com</Host>
          <Protocol>1</Protocol>
          <Logontype>0</Logontype>
          <Name>Public</Name>
        </Server>
      </Folder>
    </Folder>
  </Servers>
</FileZilla3>"#;

    #[test]
    fn sftp_sites_become_connections_and_other_protocols_are_left_out() {
        let found = filezilla(XML, false);
        let names: Vec<_> = found
            .candidates
            .iter()
            .map(|candidate| candidate.connection.name.as_str())
            .collect();
        assert_eq!(names, ["Files", "Deploy", "Public"]);
        assert_eq!(found.skipped, ["Old FTP: it is not an SFTP site"]);
        let files = &found.candidates[0].connection;
        assert_eq!(files.address(), "ana@files.example.com");
        assert_eq!(files.kind, ConnectionKind::Sftp);
        assert_eq!(files.auth, Auth::Password);
        assert_eq!(files.notes, "the shared drive");
    }

    #[test]
    fn folders_are_groups_and_a_key_is_a_key_file() {
        let found = filezilla(XML, false);
        let deploy = &found.candidates[1].connection;
        assert_eq!(deploy.group, "Work");
        assert_eq!(deploy.address(), "deploy@deploy.example.com:2222");
        assert_eq!(
            deploy.auth,
            Auth::KeyFile {
                path: r"C:\Keys\deploy".into()
            }
        );
        assert_eq!(found.candidates[2].connection.group, "Work / Plain");
    }

    #[test]
    fn passwords_are_left_behind_unless_asked_for() {
        let without = filezilla(XML, false);
        assert!(without.candidates.iter().all(|c| c.kept.is_empty()));
        let note = without.candidates[0].note.as_deref().expect("a note");
        assert!(note.contains("not imported"), "{note}");
    }

    #[test]
    fn passwords_come_along_when_asked_for_as_what_they_are_for() {
        let with = filezilla(XML, true);
        assert_eq!(
            with.candidates[0].kept.get(Secret::Password),
            Some("hunter2")
        );
        assert_eq!(with.candidates[0].kept.get(Secret::Passphrase), None);
        assert_eq!(
            with.candidates[1].kept.get(Secret::Passphrase),
            Some("phrase")
        );
        assert!(with.candidates[0].note.is_none());
    }

    #[test]
    fn an_anonymous_site_says_it_needs_a_user_and_damaged_xml_is_reported() {
        let found = filezilla(XML, false);
        let public = &found.candidates[2];
        assert!(
            public
                .note
                .as_deref()
                .is_some_and(|note| note.contains("anonymous"))
        );
        let broken = filezilla("<FileZilla3><Servers>", false);
        assert!(broken.candidates.is_empty());
        assert!(broken.skipped[0].starts_with("the file is not valid XML"));
        assert!(filezilla("<other/>", false).candidates.is_empty());
    }
}
