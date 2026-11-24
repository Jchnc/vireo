//! Building commands for the host's POSIX shell.

/// `text` as one shell word that stands for exactly itself, whatever it
/// contains.
pub(crate) fn quote(text: &str) -> String {
    if !text.is_empty()
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '-' | '.' | '/' | ',' | '+' | '=' | ':' | '@')
        })
    {
        return text.to_owned();
    }
    let mut word = String::with_capacity(text.len() + 2);
    word.push('\'');
    for c in text.chars() {
        if c == '\'' {
            // Close the quote, add an escaped quote, reopen.
            word.push_str("'\\''");
        } else {
            word.push(c);
        }
    }
    word.push('\'');
    word
}

/// A command line that runs `script` with `sh`, whatever the user's login
/// shell is (fish and csh parse quotes differently from POSIX shells).
pub(crate) fn posix(script: &str) -> String {
    format!("sh -c {}", quote(script))
}

/// Where a program is looked for beside the directories the host's own `PATH` names: a
/// non-interactive connection does not read the files that add the places users install tools
/// to, such as `~/.cargo/bin`.
const USUAL_PLACES: &str = "$HOME/.cargo/bin:$HOME/.local/bin:$HOME/go/bin:/usr/local/bin:\
                            /usr/local/go/bin:/opt/homebrew/bin";

/// A script for the host's shell that finds programs where users usually install them.
pub(crate) fn with_usual_places(script: &str) -> String {
    format!("PATH=\"$PATH:{USUAL_PLACES}\"; export PATH; {script}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_stay_as_they_are() {
        assert_eq!(quote("src/main.rs"), "src/main.rs");
        assert_eq!(quote("a-b_c.d"), "a-b_c.d");
    }

    #[test]
    fn everything_else_is_single_quoted() {
        assert_eq!(quote(""), "''");
        assert_eq!(quote("two words"), "'two words'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(
            quote("$HOME `id` \"x\" ; rm -rf /"),
            "'$HOME `id` \"x\" ; rm -rf /'"
        );
        assert_eq!(quote("tab\there\nnewline"), "'tab\there\nnewline'");
        assert_eq!(quote("*.rs"), "'*.rs'");
    }

    #[test]
    fn posix_wraps_the_whole_script() {
        assert_eq!(posix("cd /a b"), "sh -c 'cd /a b'");
        assert_eq!(posix("echo 'x'"), r"sh -c 'echo '\''x'\'''");
    }
}
