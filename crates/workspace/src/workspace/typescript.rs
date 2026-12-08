//! What the user is told when a TypeScript or JavaScript file has no language server to open it.
//!
//! The usual cause is TypeScript 7: it has no `tsserver.js`, so `typescript-language-server`
//! cannot drive it, and the server of TypeScript 7 is the one it brings with it.

use vireo_lsp::typescript::Shortfall;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::ClipboardItem;
use vireo_ui::toast::Toast;

/// The languages the servers of TypeScript serve, as the registry of languages has them.
const LANGUAGES: [&str; 3] = ["TypeScript", "TSX", "JavaScript"];

/// The name the notice is turned off by.
pub(super) const MISSING_SERVER_HINT: &str = "typescript-server-missing";

/// What installs the server of TypeScript 7.
const INSTALL: &str = "npm install -g typescript";

/// Whether `language` is one the servers of TypeScript serve.
pub(super) fn serves(language: &str) -> bool {
    LANGUAGES.contains(&language)
}

/// The notice for `shortfall`: what is missing, and how to get a server, once a run unless the
/// user turned it off for good.
pub(super) fn missing_server(shortfall: Shortfall) -> Toast {
    let (title, message) = match shortfall {
        Shortfall::NoServer => (
            "No TypeScript language server",
            format!(
                "TypeScript 7 has its own language server. Install it with `{INSTALL}`, \
                 then run Language Servers: Restart."
            ),
        ),
        Shortfall::NoTypeScript => (
            "No TypeScript for typescript-language-server",
            format!(
                "typescript-language-server drives a TypeScript with a tsserver, which \
                 TypeScript 7 does not have, and none was found. Install the language \
                 server of TypeScript 7 with `{INSTALL}`, or a TypeScript 6 or older beside \
                 typescript-language-server, then run Language Servers: Restart."
            ),
        ),
    };
    Toast::info(message)
        .title(title)
        .action("Copy Command", ButtonKind::Ghost, |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(INSTALL.to_owned()));
        })
        .action("Don't Show Again", ButtonKind::Ghost, |_, cx| {
            // The window is being updated while its button is pressed.
            cx.defer(|cx| {
                if let Some(target) = crate::windows::last_used(cx) {
                    target.update(cx, |this, _, cx| this.dismiss_hint(MISSING_SERVER_HINT, cx));
                }
            });
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_of_typescript_serve_its_three_languages() {
        for language in ["TypeScript", "TSX", "JavaScript"] {
            assert!(serves(language), "{language}");
        }
        assert!(!serves("Python"));
    }
}
