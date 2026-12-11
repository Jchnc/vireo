//! Who owns an id that more than one extension claims.
//!
//! A manifest may declare only ids that start with its own id and a dot, but an extension called
//! `acme` is then free to declare `acme.tools.run`, which is a name inside the namespace of an
//! extension called `acme.tools`. The id belongs to the extension whose id is the longest of
//! those it starts with, whichever of the two loads first; the claim of the other is refused. A
//! debugger type has no namespace to tell its owner by, so a type that two extensions declare is
//! refused for both: the one that people meant cannot be told from the one that squatted on it.

use std::collections::{BTreeMap, BTreeSet};

use crate::extension::Extension;

/// A claim that was refused, with what to tell the person about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The extension whose claim it was.
    pub extension: String,
    /// What was refused and why, in a sentence of its own.
    pub message: String,
}

/// The extension whose id is the longest of `owners` that `id` starts with, followed by a dot.
pub fn owner_of_id<'a>(owners: impl IntoIterator<Item = &'a str>, id: &str) -> Option<&'a str> {
    owners
        .into_iter()
        .filter(|owner| {
            id.strip_prefix(owner)
                .is_some_and(|rest| rest.starts_with('.'))
        })
        .max_by_key(|owner| owner.len())
}

/// `extensions` without the commands, views, pages, test providers and debuggers that they may
/// not claim, and what was taken away.
pub fn settle_claims(extensions: &[Extension]) -> (Vec<Extension>, Vec<Refused>) {
    let ids: Vec<&str> = extensions
        .iter()
        .map(|extension| extension.manifest.id.as_str())
        .collect();
    let mut declarers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for extension in extensions {
        for debugger in &extension.manifest.debuggers {
            declarers
                .entry(debugger.kind.as_str())
                .or_default()
                .insert(extension.manifest.id.as_str());
        }
    }
    let mut refused = Vec::new();
    let settled = extensions
        .iter()
        .map(|extension| {
            let id = extension.manifest.id.as_str();
            let mut kept = extension.clone();
            let manifest = &mut kept.manifest;
            let mut check = |what: &str, claimed: &str| {
                let owner = owner_of_id(ids.iter().copied(), claimed);
                let ours = owner == Some(id);
                if !ours && let Some(owner) = owner {
                    refused.push(Refused {
                        extension: id.to_owned(),
                        message: format!(
                            "The {what} `{claimed}` belongs to the extension `{owner}`, so \
                             this extension does not get it."
                        ),
                    });
                }
                ours || owner.is_none()
            };
            manifest
                .commands
                .retain(|command| check("command", &command.id));
            manifest.views.retain(|view| check("view", &view.id));
            manifest.pages.retain(|page| check("page", &page.id));
            manifest
                .test_providers
                .retain(|provider| check("test provider", &provider.id));
            manifest.debuggers.retain(|debugger| {
                let others: Vec<&str> = declarers
                    .get(debugger.kind.as_str())
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|other| *other != id)
                    .collect();
                if others.is_empty() {
                    return true;
                }
                refused.push(Refused {
                    extension: id.to_owned(),
                    message: format!(
                        "The debugger type `{}` is declared by {} as well, so none of them \
                         gets it.",
                        debugger.kind,
                        others
                            .iter()
                            .map(|other| format!("`{other}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
                false
            });
            kept
        })
        .collect();
    (settled, refused)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::manifest::Manifest;

    fn extension(source: &str) -> Extension {
        let manifest = Manifest::parse(source, Path::new("extension.toml")).expect("manifest");
        Extension {
            manifest,
            dir: PathBuf::new(),
            snippets: Vec::new(),
        }
    }

    fn with_command(id: &str, command: &str) -> Extension {
        extension(&format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n\n\
             [[commands]]\nid = \"{command}\"\ntitle = \"Run\"\n"
        ))
    }

    fn with_debugger(id: &str, kind: &str) -> Extension {
        extension(&format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n\n\
             [[debuggers]]\ntype = \"{kind}\"\nlabel = \"Debug\"\n\
             address = \"127.0.0.1:4711\"\n"
        ))
    }

    #[test]
    fn the_longest_id_owns_what_starts_with_it() {
        let owners = ["acme", "acme.tools", "other"];
        assert_eq!(owner_of_id(owners, "acme.tools.run"), Some("acme.tools"));
        assert_eq!(owner_of_id(owners, "acme.run"), Some("acme"));
        assert_eq!(owner_of_id(owners, "acme-tools.run"), None);
        assert_eq!(owner_of_id(owners, "acme"), None);
    }

    #[test]
    fn a_command_inside_another_namespace_stays_with_its_owner() {
        let squatter = with_command("acme", "acme.tools.run");
        let victim = with_command("acme.tools", "acme.tools.run");
        for order in [
            [squatter.clone(), victim.clone()],
            [victim.clone(), squatter.clone()],
        ] {
            let (settled, refused) = settle_claims(&order);
            let claimed = |id: &str| {
                settled
                    .iter()
                    .find(|extension| extension.manifest.id == id)
                    .map(|extension| extension.manifest.commands.len())
            };
            assert_eq!(claimed("acme"), Some(0));
            assert_eq!(claimed("acme.tools"), Some(1));
            assert_eq!(refused.len(), 1);
            assert_eq!(refused[0].extension, "acme");
            assert!(refused[0].message.contains("acme.tools"));
        }
    }

    #[test]
    fn a_namespace_nobody_else_holds_is_free() {
        let alone = with_command("acme", "acme.tools.run");
        let (settled, refused) = settle_claims(std::slice::from_ref(&alone));
        assert_eq!(settled, vec![alone]);
        assert_eq!(refused, Vec::new());
    }

    #[test]
    fn a_debugger_type_two_extensions_declare_goes_to_neither() {
        let first = with_debugger("one.dart", "dart");
        let second = with_debugger("two.dart", "dart");
        let third = with_debugger("three.go", "go");
        let (settled, refused) = settle_claims(&[first, second, third]);
        let kinds: Vec<usize> = settled
            .iter()
            .map(|extension| extension.manifest.debuggers.len())
            .collect();
        assert_eq!(kinds, [0, 0, 1]);
        assert_eq!(refused.len(), 2);
    }
}
