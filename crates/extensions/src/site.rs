//! Finding the line of a script in the message of an error it raised.

use std::path::PathBuf;

/// A line of a script of an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSite {
    /// The script, relative to the extension folder.
    pub file: PathBuf,
    /// 1-based line.
    pub line: usize,
}

/// The place a [`Request::ScriptError`](crate::Request::ScriptError) message
/// points at: scripts are loaded under the chunk name `<id>/<path>`, so an
/// error reads `<id>/init.luau:12: ...`. The first such place in `message`.
pub fn script_site(message: &str, extension_id: &str) -> Option<ScriptSite> {
    let prefix = format!("{extension_id}/");
    for (start, _) in message.match_indices(&prefix) {
        let after = &message[start + prefix.len()..];
        let Some(end) = after.find(".luau:") else {
            continue;
        };
        let file = &after[..end + ".luau".len()];
        if file.contains(char::is_whitespace) {
            continue;
        }
        let digits = &after[end + ".luau:".len()..];
        let length = digits.bytes().take_while(u8::is_ascii_digit).count();
        if let Ok(line) = digits[..length].parse() {
            return Some(ScriptSite {
                file: PathBuf::from(file),
                line,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_is_read_from_runtime_and_syntax_errors() {
        let site = script_site(
            "command `acme.count` failed: acme.words/lib/util.luau:12: attempt to index nil",
            "acme.words",
        );
        assert_eq!(
            site,
            Some(ScriptSite {
                file: PathBuf::from("lib/util.luau"),
                line: 12
            })
        );
        let site = script_site(
            "main script failed: syntax error: acme.words/init.luau:3: Expected identifier",
            "acme.words",
        );
        assert_eq!(site.map(|site| site.line), Some(3));
    }

    #[test]
    fn messages_without_a_place_have_none() {
        assert_eq!(script_site("out of memory", "acme.words"), None);
        assert_eq!(script_site("other.ext/init.luau:3: x", "acme.words"), None);
        assert_eq!(script_site("acme.words/init.luau: x", "acme.words"), None);
    }
}
