//! The key bindings extensions declare in their manifests.

use std::rc::Rc;

use vireo_editor_view::language_key;
use vireo_extensions::{Condition, Extension, When};
use vireo_ui::gpui::{App, KeyBinding, KeyBindingContextPredicate};

use crate::extensions::RunExtensionCommand;
use crate::workspace::builtin_action;

/// The key context a binding applies in: the editor's when the condition
/// names it or a language, which only an editor has.
fn context_of(when: &When) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    for condition in &when.0 {
        match condition {
            Condition::Editor => terms.push("Editor".to_owned()),
            Condition::Language(name) => {
                if !terms.iter().any(|term| term == "Editor") {
                    terms.push("Editor".to_owned());
                }
                terms.push(format!("language == {}", language_key(name)));
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(" && "))
}

/// The bindings of `extension`. Ones Vireo cannot read are left out and
/// logged, as the manifest cannot know every key.
pub(crate) fn bindings(extension: &Extension, cx: &App) -> Vec<KeyBinding> {
    extension
        .manifest
        .keybindings
        .iter()
        .filter_map(|binding| {
            let predicate = match binding.when.as_ref().and_then(context_of) {
                Some(context) => match KeyBindingContextPredicate::parse(&context) {
                    Ok(predicate) => Some(Rc::new(predicate)),
                    Err(error) => {
                        tracing::warn!(extension = %extension.manifest.id, "{error}");
                        return None;
                    }
                },
                None => None,
            };
            // A key bound to a command of Vireo's is that command's own binding, so the user's
            // key file treats it as it treats any other.
            let action = builtin_action(&binding.command).unwrap_or_else(|| {
                Box::new(RunExtensionCommand {
                    id: binding.command.clone(),
                    path: None,
                })
            });
            KeyBinding::load(&binding.key, action, predicate, false, None, cx)
                .map_err(|error| {
                    tracing::warn!(
                        extension = %extension.manifest.id,
                        "key binding `{}`: {error}",
                        binding.key
                    );
                })
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn when(text: &str) -> When {
        When::try_from(text.to_owned()).expect("a valid condition")
    }

    #[test]
    fn conditions_become_key_contexts() {
        assert_eq!(context_of(&when("editor")).as_deref(), Some("Editor"));
        assert_eq!(
            context_of(&when("language:Rust")).as_deref(),
            Some("Editor && language == rust")
        );
        assert_eq!(
            context_of(&when("editor && language:C++")).as_deref(),
            Some("Editor && language == c")
        );
    }
}
