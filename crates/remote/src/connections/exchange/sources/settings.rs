//! What programs that keep their sessions in the registry or in an `.ini` file have in common:
//! a session is a name and a list of named values, each text or a number.

use std::collections::BTreeMap;

/// A value of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Value {
    Text(String),
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "only the registry of Windows holds numbers")
    )]
    Number(u32),
}

/// The values of one session, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Settings(BTreeMap<String, Value>);

impl Settings {
    pub(super) fn insert(&mut self, name: &str, value: Value) {
        self.0.insert(name.to_owned(), value);
    }

    /// The text of `name`, unless it is empty.
    pub(super) fn text(&self, name: &str) -> Option<&str> {
        match self.0.get(name)? {
            Value::Text(text) => Some(text.trim()).filter(|text| !text.is_empty()),
            Value::Number(_) => None,
        }
    }

    /// The number of `name`, which an `.ini` file has as text.
    pub(super) fn number(&self, name: &str) -> Option<u32> {
        match self.0.get(name)? {
            Value::Number(number) => Some(*number),
            Value::Text(text) => text.trim().parse().ok(),
        }
    }

    /// Whether `name` has a value that is not empty.
    pub(super) fn has(&self, name: &str) -> bool {
        self.text(name).is_some() || matches!(self.0.get(name), Some(Value::Number(_)))
    }
}

/// A name as these programs write it, where a character that does not belong in a key is
/// `%` and its code in hexadecimal: `Web%20server`.
pub(super) fn unmangle(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| name.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = code {
            raw.push(byte);
            at += 3;
        } else {
            raw.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_read_back_from_its_escapes() {
        assert_eq!(unmangle("Web%20server"), "Web server");
        assert_eq!(unmangle("a%2Fb%25c"), "a/b%c");
        assert_eq!(unmangle("100%"), "100%");
        assert_eq!(unmangle("%zz%4"), "%zz%4");
        assert_eq!(unmangle("caf%C3%A9"), "café");
    }

    #[test]
    fn values_are_text_or_numbers_and_empty_text_is_nothing() {
        let mut settings = Settings::default();
        settings.insert("HostName", Value::Text("  box  ".into()));
        settings.insert("Empty", Value::Text("  ".into()));
        settings.insert("Port", Value::Number(2200));
        settings.insert("PortText", Value::Text("2201".into()));
        assert_eq!(settings.text("HostName"), Some("box"));
        assert_eq!(settings.text("Empty"), None);
        assert_eq!(settings.text("Port"), None);
        assert_eq!(settings.number("Port"), Some(2200));
        assert_eq!(settings.number("PortText"), Some(2201));
        assert!(settings.has("Port") && settings.has("HostName"));
        assert!(!settings.has("Empty") && !settings.has("Missing"));
    }
}
