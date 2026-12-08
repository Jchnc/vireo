//! A connection as JSON text for a person to read and edit, and back.
//!
//! The text holds what the form holds: every field of a [`Draft`], written as the saved file
//! writes it. It never holds a secret. Where a password or a key passphrase belongs it says
//! [`KEPT_IN_KEYCHAIN`], and a real one written there is not kept as text: [`Draft::from_json`]
//! hands it over apart, in memory that is zeroed when it is dropped, for the caller to put in
//! the keychain. The text is only ever shown, never written anywhere by this crate.

use std::fmt;

use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::draft::{AuthChoice, Draft};
use super::model::{ConnectionKind, Tint};

/// What stands in the text where a password or a passphrase is kept in the keychain.
pub const KEPT_IN_KEYCHAIN: &str = "<stored in keychain>";

/// The fields the text may have, in the order it writes them.
const FIELDS: [&str; 12] = [
    "name",
    "kind",
    "host",
    "port",
    "user",
    "auth",
    "jump_hosts",
    "folder",
    "group",
    "tint",
    "favorite",
    "notes",
];

/// What is wrong with the text, and where when that is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonProblem {
    /// The line, counting from one.
    pub line: Option<usize>,
    /// The column, counting from one.
    pub column: Option<usize>,
    /// What is wrong, in words for the person editing.
    pub message: String,
}

impl JsonProblem {
    fn of(message: impl Into<String>) -> Self {
        Self {
            line: None,
            column: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for JsonProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(column)) => {
                write!(formatter, "Line {line}, column {column}: {}", self.message)
            }
            _ => formatter.write_str(&self.message),
        }
    }
}

/// The secrets the text carried, which are to go to the keychain and nowhere else.
#[derive(Default)]
pub struct JsonSecrets {
    /// A password written in the text.
    pub password: Option<Zeroizing<String>>,
    /// A key passphrase written in the text.
    pub passphrase: Option<Zeroizing<String>>,
}

impl fmt::Debug for JsonSecrets {
    /// Says which secrets there are, never what they are, so that they cannot reach a log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JsonSecrets")
            .field("password", &self.password.as_ref().map(|_| "…"))
            .field("passphrase", &self.passphrase.as_ref().map(|_| "…"))
            .finish()
    }
}

impl JsonSecrets {
    /// Whether the text carried one.
    pub fn any(&self) -> bool {
        self.password.is_some() || self.passphrase.is_some()
    }
}

/// What reading the text gave.
#[derive(Debug)]
pub struct JsonRead {
    /// The form the text describes.
    pub draft: Draft,
    /// The secrets the text had.
    pub secrets: JsonSecrets,
}

impl Draft {
    /// The form as JSON text. A secret is never in it: a password or a passphrase is told to be
    /// in the keychain.
    pub fn to_json(&self) -> String {
        let port = self
            .port
            .trim()
            .parse::<u16>()
            .map_or_else(|_| Value::String(self.port.clone()), Value::from);
        let auth = match self.auth {
            AuthChoice::Agent => json!({ "method": "agent" }),
            AuthChoice::KeyFile => json!({
                "method": "key_file",
                "path": self.key_file,
                "passphrase": KEPT_IN_KEYCHAIN,
            }),
            AuthChoice::Password => json!({
                "method": "password",
                "password": KEPT_IN_KEYCHAIN,
            }),
        };
        let jumps: Vec<&str> = self
            .jump_hosts
            .split([',', '\n'])
            .map(str::trim)
            .filter(|hop| !hop.is_empty())
            .collect();
        let tint = self.tint.map_or(Value::Null, |tint| {
            Value::String(tint.label().to_lowercase())
        });
        let mut text = serde_json::to_string_pretty(&json!({
            "name": self.name,
            "kind": kind_text(self.kind),
            "host": self.host,
            "port": port,
            "user": self.user,
            "auth": auth,
            "jump_hosts": jumps,
            "folder": self.folder,
            "group": self.group,
            "tint": tint,
            "favorite": self.favorite,
            "notes": self.notes,
        }))
        .unwrap_or_default();
        text.push('\n');
        text
    }

    /// The form that JSON `text` describes, on top of this one, which supplies what the text
    /// does not hold (the connection being edited, the notes). Only the shape of the text is
    /// checked here; what the values are worth is for [`Draft::build`].
    ///
    /// # Errors
    /// Every way the text is not a connection.
    pub fn from_json(&self, text: &str) -> Result<JsonRead, Vec<JsonProblem>> {
        let value: Value = serde_json::from_str(text).map_err(|error| {
            vec![JsonProblem {
                line: Some(error.line()),
                column: Some(error.column()),
                message: syntax_message(&error),
            }]
        })?;
        let Value::Object(mut fields) = value else {
            return Err(vec![JsonProblem::of(
                "A connection is a JSON object: { \"name\": …, \"host\": … }.",
            )]);
        };
        let mut problems = Vec::new();
        let mut draft = self.clone();
        let mut secrets = JsonSecrets::default();
        for key in fields.keys() {
            if !FIELDS.contains(&key.as_str()) {
                problems.push(JsonProblem::of(format!(
                    "“{key}” is not a field of a connection. The fields are {}.",
                    FIELDS.join(", ")
                )));
            }
        }
        text_of(&mut fields, "name", &mut draft.name, &mut problems);
        text_of(&mut fields, "host", &mut draft.host, &mut problems);
        text_of(&mut fields, "user", &mut draft.user, &mut problems);
        text_of(&mut fields, "folder", &mut draft.folder, &mut problems);
        text_of(&mut fields, "group", &mut draft.group, &mut problems);
        text_of(&mut fields, "notes", &mut draft.notes, &mut problems);
        read_kind(&mut fields, &mut draft, &mut problems);
        read_port(&mut fields, &mut draft, &mut problems);
        read_jumps(&mut fields, &mut draft, &mut problems);
        read_tint(&mut fields, &mut draft, &mut problems);
        match fields.remove("favorite") {
            None => {}
            Some(Value::Bool(favorite)) => draft.favorite = favorite,
            Some(_) => problems.push(JsonProblem::of("“favorite” is true or false.")),
        }
        match fields.remove("auth") {
            None => {}
            Some(auth) => read_auth(auth, &mut draft, &mut secrets, &mut problems),
        }
        if problems.is_empty() {
            Ok(JsonRead { draft, secrets })
        } else {
            Err(problems)
        }
    }
}

fn kind_text(kind: ConnectionKind) -> &'static str {
    match kind {
        ConnectionKind::Ssh => "ssh",
        ConnectionKind::Sftp => "sftp",
    }
}

/// Says what is wrong with the syntax the way a person reads it, not the way the parser does.
fn syntax_message(error: &serde_json::Error) -> String {
    let text = error.to_string();
    // The position is shown on its own, so it is cut from the parser's sentence.
    let reason = text
        .rsplit_once(" at line ")
        .map_or(text.as_str(), |(reason, _)| reason);
    let mut message = reason.to_owned();
    if let Some(first) = message.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    message.push('.');
    message
}

/// Reads the text field `key` into `target`.
fn text_of(
    fields: &mut Map<String, Value>,
    key: &str,
    target: &mut String,
    problems: &mut Vec<JsonProblem>,
) {
    match fields.remove(key) {
        None => {}
        Some(Value::String(text)) => *target = text,
        Some(_) => problems.push(JsonProblem::of(format!("“{key}” is text, in quotes."))),
    }
}

fn read_kind(fields: &mut Map<String, Value>, draft: &mut Draft, problems: &mut Vec<JsonProblem>) {
    match fields.remove("kind") {
        None => {}
        Some(Value::String(kind)) => match kind.trim().to_lowercase().as_str() {
            "ssh" => draft.kind = ConnectionKind::Ssh,
            "sftp" => draft.kind = ConnectionKind::Sftp,
            _ => problems.push(JsonProblem::of("“kind” is \"ssh\" or \"sftp\".")),
        },
        Some(_) => problems.push(JsonProblem::of("“kind” is \"ssh\" or \"sftp\".")),
    }
}

fn read_port(fields: &mut Map<String, Value>, draft: &mut Draft, problems: &mut Vec<JsonProblem>) {
    match fields.remove("port") {
        None => {}
        Some(Value::Number(number)) => draft.port = number.to_string(),
        // Text is kept as typed, for the form to say what is wrong with it.
        Some(Value::String(text)) => draft.port = text,
        Some(_) => problems.push(JsonProblem::of("“port” is a number from 1 to 65535.")),
    }
}

fn read_jumps(fields: &mut Map<String, Value>, draft: &mut Draft, problems: &mut Vec<JsonProblem>) {
    match fields.remove("jump_hosts") {
        None => {}
        Some(Value::String(text)) => draft.jump_hosts = text,
        Some(Value::Array(hops)) => {
            let mut names = Vec::new();
            for hop in hops {
                if let Value::String(name) = hop {
                    names.push(name);
                } else {
                    problems.push(JsonProblem::of(
                        "“jump_hosts” is a list of text: [\"bastion\", \"me@gate:2222\"].",
                    ));
                    return;
                }
            }
            draft.jump_hosts = names.join(", ");
        }
        Some(_) => problems.push(JsonProblem::of(
            "“jump_hosts” is a list of text: [\"bastion\", \"me@gate:2222\"].",
        )),
    }
}

fn read_tint(fields: &mut Map<String, Value>, draft: &mut Draft, problems: &mut Vec<JsonProblem>) {
    match fields.remove("tint") {
        None => {}
        Some(Value::Null) => draft.tint = None,
        Some(Value::String(name)) => {
            let found = Tint::ALL
                .into_iter()
                .find(|tint| tint.label().eq_ignore_ascii_case(name.trim()));
            match found {
                Some(tint) => draft.tint = Some(tint),
                None => problems.push(JsonProblem::of(format!(
                    "“tint” is null or one of {}.",
                    Tint::ALL
                        .map(|tint| format!("\"{}\"", tint.label().to_lowercase()))
                        .join(", ")
                ))),
            }
        }
        Some(_) => problems.push(JsonProblem::of("“tint” is null or the name of a color.")),
    }
}

fn read_auth(
    auth: Value,
    draft: &mut Draft,
    secrets: &mut JsonSecrets,
    problems: &mut Vec<JsonProblem>,
) {
    let Value::Object(mut fields) = auth else {
        problems.push(JsonProblem::of(
            "“auth” is an object: { \"method\": \"agent\" }.",
        ));
        return;
    };
    let Some(Value::String(method)) = fields.remove("method") else {
        problems.push(JsonProblem::of(
            "“auth” needs a “method”: \"agent\", \"key_file\" or \"password\".",
        ));
        return;
    };
    let method = method.trim().to_lowercase();
    let (choice, allowed): (_, &[&str]) = match method.as_str() {
        "agent" => (AuthChoice::Agent, &[]),
        "key_file" => (AuthChoice::KeyFile, &["path", "passphrase"]),
        "password" => (AuthChoice::Password, &["password"]),
        _ => {
            problems.push(JsonProblem::of(
                "The “method” of “auth” is \"agent\", \"key_file\" or \"password\".",
            ));
            return;
        }
    };
    for key in fields.keys() {
        if !allowed.contains(&key.as_str()) {
            problems.push(JsonProblem::of(format!(
                "“{key}” does not go with the \"{method}\" method of “auth”."
            )));
        }
    }
    draft.auth = choice;
    match choice {
        AuthChoice::Agent => {}
        AuthChoice::KeyFile => {
            match fields.remove("path") {
                None => draft.key_file.clear(),
                Some(Value::String(path)) => draft.key_file = path,
                Some(_) => problems.push(JsonProblem::of("The “path” of “auth” is text.")),
            }
            secrets.passphrase = secret_of(&mut fields, "passphrase", problems);
        }
        AuthChoice::Password => {
            secrets.password = secret_of(&mut fields, "password", problems);
        }
    }
}

/// The secret written at `key`, taken out of the text as it is, or nothing when the key is
/// absent, empty, or says the secret is in the keychain.
fn secret_of(
    fields: &mut Map<String, Value>,
    key: &str,
    problems: &mut Vec<JsonProblem>,
) -> Option<Zeroizing<String>> {
    let Value::String(text) = fields.remove(key)? else {
        problems.push(JsonProblem::of(format!("The “{key}” of “auth” is text.")));
        return None;
    };
    // The string is moved, not copied, so that the only one is the one that is zeroed.
    let secret = Zeroizing::new(text);
    (!secret.is_empty() && secret.as_str() != KEPT_IN_KEYCHAIN).then_some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::model::Auth;

    fn draft() -> Draft {
        Draft {
            name: "Build box".into(),
            host: "build.example.com".into(),
            port: "2222".into(),
            user: "ana".into(),
            jump_hosts: "gate, me@inner:2022".into(),
            folder: "/srv/app".into(),
            group: "Work".into(),
            tint: Some(Tint::Blue),
            favorite: true,
            ..Draft::default()
        }
    }

    #[test]
    fn a_form_goes_to_text_and_comes_back_the_same() {
        let mut form = draft();
        form.auth = AuthChoice::KeyFile;
        form.key_file = "~/.ssh/id_ed25519".into();
        let read = form.from_json(&form.to_json()).expect("reads back");
        assert_eq!(read.draft, form);
        assert!(!read.secrets.any());
    }

    #[test]
    fn the_notes_travel_with_the_text() {
        let mut form = draft();
        form.notes = "ask Bo".into();
        assert!(form.to_json().contains("ask Bo"));
        assert_eq!(
            form.from_json(&form.to_json()).expect("reads").draft.notes,
            "ask Bo"
        );
    }

    #[test]
    fn text_never_holds_a_secret_and_says_where_it_is() {
        let mut form = draft();
        form.auth = AuthChoice::Password;
        let text = form.to_json();
        assert!(text.contains(&format!("\"password\": \"{KEPT_IN_KEYCHAIN}\"")));
        form.auth = AuthChoice::KeyFile;
        assert!(
            form.to_json()
                .contains(&format!("\"passphrase\": \"{KEPT_IN_KEYCHAIN}\""))
        );
    }

    #[test]
    fn a_password_written_in_the_text_is_handed_over_apart_from_the_form() {
        let text = r#"{ "host": "box", "auth": { "method": "password", "password": "hunter2" } }"#;
        let read = Draft::default().from_json(text).expect("reads");
        assert_eq!(read.draft.auth, AuthChoice::Password);
        assert_eq!(
            read.secrets.password.as_deref().map(String::as_str),
            Some("hunter2")
        );
        assert!(read.secrets.passphrase.is_none());
        // Nothing of it is left in the form, nor in the text the form makes.
        assert!(!read.draft.to_json().contains("hunter2"));
        assert!(!format!("{:?}", read.draft).contains("hunter2"));
    }

    #[test]
    fn a_passphrase_is_handed_over_for_a_key_file_only() {
        let text = r#"{ "auth": { "method": "key_file", "path": "k", "passphrase": "s3cret" } }"#;
        let read = Draft::default().from_json(text).expect("reads");
        assert_eq!(
            read.secrets.passphrase.as_deref().map(String::as_str),
            Some("s3cret")
        );
        let wrong = r#"{ "auth": { "method": "agent", "password": "x" } }"#;
        let problems = Draft::default()
            .from_json(wrong)
            .expect_err("not for the agent");
        assert!(problems[0].message.contains("does not go with"));
    }

    #[test]
    fn the_placeholder_and_an_empty_secret_leave_the_keychain_alone() {
        for secret in [KEPT_IN_KEYCHAIN, ""] {
            let text =
                format!(r#"{{ "auth": {{ "method": "password", "password": "{secret}" }} }}"#);
            let read = Draft::default().from_json(&text).expect("reads");
            assert!(!read.secrets.any(), "{secret:?}");
        }
    }

    #[test]
    fn a_syntax_error_says_where() {
        let problems = Draft::default()
            .from_json("{\n  \"host\": \"box\",\n  \"port\": \n}")
            .expect_err("broken");
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, Some(4));
        let shown = problems[0].to_string();
        assert!(shown.starts_with("Line 4, column "), "{shown}");
        assert!(!shown.contains(" at line "), "{shown}");
        assert!(shown.ends_with('.'), "{shown}");
    }

    #[test]
    fn a_value_of_the_wrong_kind_or_a_field_that_is_unknown_is_named() {
        let text = r#"{ "hots": "x", "port": [], "kind": "ftp", "favorite": "yes", "tint": "mauve",
                         "jump_hosts": [1], "name": 3, "auth": { "method": "magic" } }"#;
        let problems = Draft::default().from_json(text).expect_err("wrong");
        let said: Vec<String> = problems.iter().map(ToString::to_string).collect();
        for needle in [
            "“hots” is not a field",
            "“port”",
            "“kind”",
            "“favorite”",
            "“tint”",
            "“jump_hosts”",
            "“name”",
            "“method”",
        ] {
            assert!(
                said.iter().any(|line| line.contains(needle)),
                "{needle} in {said:?}"
            );
        }
        assert!(Draft::default().from_json("[]").is_err());
    }

    #[test]
    fn what_is_left_out_stays_as_the_form_has_it() {
        let mut form = draft();
        form.auth = AuthChoice::Password;
        let read = form
            .from_json(r#"{ "host": "other.example.com" }"#)
            .expect("reads");
        assert_eq!(read.draft.host, "other.example.com");
        assert_eq!(read.draft.name, "Build box");
        assert_eq!(read.draft.auth, AuthChoice::Password);
    }

    #[test]
    fn text_that_reads_is_checked_further_by_the_form() {
        let read = Draft::default()
            .from_json(r#"{ "name": "A", "host": "box", "user": "ana", "port": "99999" }"#)
            .expect("reads");
        let problems = read.draft.build(&[]).expect_err("the port is wrong");
        assert_eq!(problems[0].field, crate::connections::Field::Port);
        let good = Draft::default()
            .from_json(
                r#"{ "name": "A", "host": "box", "user": "ana", "port": 2200,
                            "tint": "Teal", "kind": "SFTP", "jump_hosts": "a, b" }"#,
            )
            .expect("reads");
        let connection = good.draft.build(&[]).expect("valid");
        assert_eq!(connection.port, 2200);
        assert_eq!(connection.tint, Some(Tint::Teal));
        assert_eq!(connection.kind, ConnectionKind::Sftp);
        assert_eq!(connection.jump_hosts, ["a", "b"]);
        assert_eq!(connection.auth, Auth::Agent);
    }
}
