//! Reading sessions out of the registry of the current user, where PuTTY and WinSCP keep them.
//! Only Windows has one; elsewhere there is nothing to read.

use super::settings::Settings;

/// The sessions below `path` of the current user's registry: the name of each (still as it is
/// written there) and its values.
#[cfg(windows)]
pub(super) fn sessions(path: &str) -> Vec<(String, Settings)> {
    read(
        &winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER),
        path,
    )
}

#[cfg(not(windows))]
pub(super) fn sessions(_path: &str) -> Vec<(String, Settings)> {
    Vec::new()
}

#[cfg(windows)]
fn read(root: &winreg::RegKey, path: &str) -> Vec<(String, Settings)> {
    use super::settings::Value;
    use winreg::enums::{REG_DWORD, REG_EXPAND_SZ, REG_SZ};
    use winreg::types::FromRegValue as _;

    let Ok(parent) = root.open_subkey(path) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for name in parent.enum_keys().flatten() {
        let Ok(key) = parent.open_subkey(&name) else {
            continue;
        };
        let mut settings = Settings::default();
        for (value_name, value) in key.enum_values().flatten() {
            let value = match value.vtype {
                REG_SZ | REG_EXPAND_SZ => String::from_reg_value(&value).ok().map(Value::Text),
                REG_DWORD => u32::from_reg_value(&value).ok().map(Value::Number),
                _ => None,
            };
            if let Some(value) = value {
                settings.insert(&value_name, value);
            }
        }
        found.push((name, settings));
    }
    found
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// A key of its own that is deleted afterwards, so that nothing of the user's is touched.
    struct Scratch(winreg::RegKey, String);

    impl Scratch {
        fn new() -> Self {
            let mut bytes = [0_u8; 6];
            getrandom::fill(&mut bytes).expect("random numbers");
            let name = format!(
                r"Software\vireo-remote-test-{}",
                bytes.iter().fold(String::new(), |mut hex, byte| {
                    use std::fmt::Write as _;
                    let _ = write!(hex, "{byte:02x}");
                    hex
                })
            );
            Self(
                winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER),
                name,
            )
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = self.0.delete_subkey_all(&self.1);
        }
    }

    #[test]
    fn sessions_are_read_with_their_text_and_numbers() {
        let scratch = Scratch::new();
        let (sessions, _) = scratch
            .0
            .create_subkey(format!(r"{}\Sessions\Web%20box", scratch.1))
            .expect("creates a key");
        sessions
            .set_value("HostName", &"web.example.com")
            .expect("sets");
        sessions.set_value("PortNumber", &2200_u32).expect("sets");

        let found = read(&scratch.0, &format!(r"{}\Sessions", scratch.1));
        assert_eq!(found.len(), 1);
        let (name, settings) = &found[0];
        assert_eq!(name, "Web%20box");
        assert_eq!(settings.text("HostName"), Some("web.example.com"));
        assert_eq!(settings.number("PortNumber"), Some(2200));
        assert_eq!(
            read(&scratch.0, r"Software\vireo-remote-test-missing").len(),
            0
        );
    }
}
