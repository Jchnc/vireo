//! What an extension's page says about it besides its README: what it adds to Vireo, what it
//! asks to be allowed, and what it costs.

use std::time::Duration;

use vireo_extensions::{
    LanguageContribution, Manifest, MenuPlace, ProviderKind, SettingKind, ViewLocation,
    builtin_command,
};

/// A kind of thing an extension adds, with one line for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub title: &'static str,
    pub lines: Vec<String>,
}

/// What the manifest binds to commands and puts in the interface: key bindings, menu items,
/// status bar items and settings.
fn bound_groups(manifest: &Manifest) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut add = |title: &'static str, lines: Vec<String>| {
        if !lines.is_empty() {
            groups.push(Group { title, lines });
        }
    };
    let title_of = |command: &str| {
        manifest
            .commands
            .iter()
            .find(|declared| declared.id == command)
            .map(|declared| manifest.palette_title(declared))
            .or_else(|| builtin_command(command).map(|builtin| builtin.title.to_owned()))
            .unwrap_or_else(|| command.to_owned())
    };
    add(
        "Key bindings",
        manifest
            .keybindings
            .iter()
            .map(|binding| format!("{}: {}", binding.key, title_of(&binding.command)))
            .collect(),
    );
    add(
        "Menu items",
        manifest
            .menus
            .iter()
            .map(|menu| format!("{}: {}", menu_name(menu.place), title_of(&menu.command)))
            .collect(),
    );
    add(
        "Status bar items",
        manifest
            .status_items
            .iter()
            .map(|item| {
                if item.text.is_empty() {
                    item.id.clone()
                } else {
                    item.text.clone()
                }
            })
            .collect(),
    );
    add(
        "Settings",
        manifest
            .settings
            .iter()
            .map(|setting| format!("{} ({})", setting.title, kind_name(&setting.kind)))
            .collect(),
    );
    add(
        "Tasks",
        manifest
            .tasks
            .iter()
            .map(|task| format!("{}: {}", manifest.name, task.name))
            .collect(),
    );
    add(
        "Test providers",
        manifest
            .test_providers
            .iter()
            .map(|provider| provider.name.clone())
            .collect(),
    );
    add(
        "Debuggers",
        manifest
            .debuggers
            .iter()
            .map(|debugger| {
                if debugger.languages.is_empty() {
                    debugger.label.clone()
                } else {
                    format!("{} ({})", debugger.label, debugger.languages.join(", "))
                }
            })
            .collect(),
    );
    add("Depends on", manifest.dependencies.clone());
    groups
}

/// What an extension adds to Vireo, kind by kind, in the order the manifest lists them. Kinds it
/// adds nothing of are left out.
pub(crate) fn contributions(manifest: &Manifest) -> Vec<Group> {
    let commands = manifest
        .commands
        .iter()
        .map(|command| manifest.palette_title(command))
        .collect();
    let mut groups = vec![Group {
        title: "Commands",
        lines: commands,
    }];
    groups.retain(|group| !group.lines.is_empty());
    if !manifest.views.is_empty() {
        groups.push(Group {
            title: "Views",
            lines: manifest
                .views
                .iter()
                .map(|view| match view.location {
                    ViewLocation::Sidebar => view.title.clone(),
                    ViewLocation::Panel => format!("{} (bottom panel)", view.title),
                })
                .collect(),
        });
    }
    let tools: Vec<String> = manifest
        .views
        .iter()
        .flat_map(|view| {
            view.tools
                .iter()
                .map(|tool| format!("{}: {}", view.title, tool.tooltip))
        })
        .collect();
    if !tools.is_empty() {
        groups.push(Group {
            title: "View tools",
            lines: tools,
        });
    }
    groups.extend(bound_groups(manifest));
    let mut add = |title: &'static str, lines: Vec<String>| {
        if !lines.is_empty() {
            groups.push(Group { title, lines });
        }
    };
    add(
        "Color themes",
        manifest
            .themes
            .iter()
            .map(|theme| theme.path.clone())
            .collect(),
    );
    add(
        "Icon themes",
        manifest
            .icon_themes
            .iter()
            .map(|theme| theme.path.clone())
            .collect(),
    );
    add(
        "Languages",
        manifest.languages.iter().map(language_summary).collect(),
    );
    add(
        "Language servers",
        manifest
            .language_servers
            .iter()
            .map(|server| format!("{} for {}", server.name, server.language))
            .collect(),
    );
    add(
        "Snippets",
        manifest
            .snippets
            .iter()
            .map(|snippets| format!("{}: {}", snippets.language, snippets.path))
            .collect(),
    );
    groups
}

/// A language in a line: its name, the files it takes and what it brings besides.
fn language_summary(language: &LanguageContribution) -> String {
    let files = language
        .extensions
        .iter()
        .map(|extension| format!(".{extension}"))
        .chain(language.file_names.iter().cloned())
        .collect::<Vec<_>>()
        .join(", ");
    let queries = language.queries.as_ref();
    let brings: Vec<&str> = [
        (language.grammar.is_some(), "grammar"),
        (queries.is_some_and(|q| q.highlights.is_some()), "colors"),
        (
            queries.is_some_and(|q| q.injections.is_some()),
            "injections",
        ),
        (queries.is_some_and(|q| q.folds.is_some()), "folds"),
        (queries.is_some_and(|q| q.indents.is_some()), "indents"),
        (queries.is_some_and(|q| q.outline.is_some()), "outline"),
    ]
    .into_iter()
    .filter_map(|(has, name)| has.then_some(name))
    .collect();
    match (files.is_empty(), brings.is_empty()) {
        (true, true) => language.name.clone(),
        (false, true) => format!("{}: {files}", language.name),
        (true, false) => format!("{}: {}", language.name, brings.join(", ")),
        (false, false) => format!("{}: {files}; {}", language.name, brings.join(", ")),
    }
}

/// What a running extension provides for editing, one line for each kind and what it is for:
/// `Hover: Markdown`. Kinds it provides nothing of are left out. It is known once the script
/// has run, so an extension that has not started has none.
pub(crate) fn language_features(provided: &[(ProviderKind, String)]) -> Option<Group> {
    let lines: Vec<String> = provided
        .iter()
        .map(|(kind, scope)| format!("{}: {scope}", feature_name(*kind)))
        .collect();
    (!lines.is_empty()).then_some(Group {
        title: "Language features",
        lines,
    })
}

/// What a provider of `kind` is called on the page.
fn feature_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Completion => "Completion",
        ProviderKind::Hover => "Hover",
        ProviderKind::Definition => "Go to definition",
        ProviderKind::References => "References",
        ProviderKind::Symbols => "Symbols",
        ProviderKind::CodeActions => "Code actions",
        ProviderKind::Format => "Formatting",
        ProviderKind::FormatRange => "Range formatting",
        ProviderKind::InlayHints => "Inlay hints",
        ProviderKind::CodeLens => "Code lens",
        ProviderKind::SignatureHelp => "Signature help",
        ProviderKind::InlineCompletion => "Inline suggestions",
        ProviderKind::Folding => "Folding",
    }
}

/// The menu a menu item joins, in words.
fn menu_name(place: MenuPlace) -> &'static str {
    match place {
        MenuPlace::Editor => "Editor menu",
        MenuPlace::ExplorerFile => "Explorer file menu",
        MenuPlace::ExplorerFolder => "Explorer folder menu",
        MenuPlace::Tab => "Tab menu",
    }
}

/// The kind of value a setting holds, in a word.
fn kind_name(kind: &SettingKind) -> &'static str {
    match kind {
        SettingKind::Bool { .. } => "on or off",
        SettingKind::Number { .. } => "number",
        SettingKind::Text { .. } => "text",
        SettingKind::Choice { .. } => "choice",
    }
}

/// What the extension asks to be allowed, each as its name and what it allows in a sentence.
pub(crate) fn permissions(manifest: &Manifest) -> Vec<(String, String)> {
    manifest
        .permissions
        .iter()
        .map(|permission| {
            (
                permission.name().to_owned(),
                permission.describe().to_owned(),
            )
        })
        .collect()
}

/// A duration as people read it: `0.4 ms`, `12 ms`, `1.3 s`.
pub(crate) fn duration_text(duration: Duration) -> String {
    let ms = duration.as_secs_f64() * 1000.0;
    if ms < 1.0 {
        format!("{ms:.1} ms")
    } else if ms < 100.0 {
        format!("{} ms", ms.round())
    } else if ms < 1000.0 {
        format!("{} ms", (ms / 10.0).round() * 10.0)
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

/// A size in bytes as people read it: `340 KiB`, `1.2 MiB`.
pub(crate) fn size_text(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    #[expect(clippy::cast_precision_loss, reason = "a size shown to a tenth")]
    let bytes = bytes as f64;
    if bytes < KIB {
        format!("{bytes} B")
    } else if bytes < KIB * KIB {
        format!("{} KiB", (bytes / KIB).round())
    } else {
        format!("{:.1} MiB", bytes / (KIB * KIB))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn manifest(text: &str) -> Manifest {
        Manifest::parse(text, Path::new("extension.toml")).expect("a valid manifest")
    }

    #[test]
    fn the_snippets_of_the_manifest_are_listed_by_language() {
        let manifest = manifest(
            "id = \"acme.x\"
name = \"X\"
version = \"1.0.0\"
             [[snippets]]
language = \"Markdown\"
path = \"snippets/markdown.toml\"
",
        );
        let groups = contributions(&manifest);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].title, "Snippets");
        assert_eq!(groups[0].lines, ["Markdown: snippets/markdown.toml"]);
    }

    #[test]
    fn language_features_say_what_each_provider_is_for_and_leave_out_none() {
        assert_eq!(language_features(&[]), None);
        let group = language_features(&[
            (ProviderKind::Hover, "Markdown".to_owned()),
            (ProviderKind::Format, "TOML, .env*".to_owned()),
        ])
        .expect("a group");
        assert_eq!(group.title, "Language features");
        assert_eq!(group.lines, ["Hover: Markdown", "Formatting: TOML, .env*"]);
    }

    #[test]
    fn contributions_list_what_the_manifest_adds_and_skip_the_rest() {
        let manifest = manifest(
            r#"id = "acme.x"
name = "X"
version = "1.0.0"
main = "init.luau"

[[languages]]
name = "Rust"
extensions = ["rsx"]
file_names = ["Rustfile"]

[[commands]]
id = "acme.x.go"
title = "Go"

[[views]]
id = "acme.x.log"
title = "Log"
location = "panel"
tools = [{ icon = "refresh-cw", tooltip = "Refresh", command = "acme.x.go" }]

[[keybindings]]
key = "alt-g"
command = "acme.x.go"

[[keybindings]]
key = "alt-s"
command = "vireo.file.save-all"

[[menus]]
place = "tab"
command = "acme.x.go"

[[status_items]]
id = "count"
text = "Words"

[[settings]]
key = "goal"
type = "number"
title = "Goal"
"#,
        );
        let groups = contributions(&manifest);
        assert_eq!(
            groups,
            [
                Group {
                    title: "Commands",
                    lines: vec!["X: Go".to_owned()]
                },
                Group {
                    title: "Views",
                    lines: vec!["Log (bottom panel)".to_owned()]
                },
                Group {
                    title: "View tools",
                    lines: vec!["Log: Refresh".to_owned()]
                },
                Group {
                    title: "Key bindings",
                    lines: vec![
                        "alt-g: X: Go".to_owned(),
                        "alt-s: File: Save All".to_owned()
                    ]
                },
                Group {
                    title: "Menu items",
                    lines: vec!["Tab menu: X: Go".to_owned()]
                },
                Group {
                    title: "Status bar items",
                    lines: vec!["Words".to_owned()]
                },
                Group {
                    title: "Settings",
                    lines: vec!["Goal (number)".to_owned()]
                },
                Group {
                    title: "Languages",
                    lines: vec!["Rust: .rsx, Rustfile".to_owned()]
                },
            ]
        );
    }

    #[test]
    fn a_debugger_is_listed_with_the_languages_it_debugs() {
        let manifest = manifest(
            r#"id = "acme.x"
name = "X"
version = "1.0.0"
permissions = ["process"]

[[debuggers]]
type = "dart"
label = "Dart"
languages = ["Dart"]
program = "dart"

[[debuggers]]
type = "any"
label = "Anything"
address = "127.0.0.1:9000"
"#,
        );
        let groups = contributions(&manifest);
        let group = groups
            .iter()
            .find(|group| group.title == "Debuggers")
            .expect("a group");
        assert_eq!(group.lines, ["Dart (Dart)", "Anything"]);
    }

    #[test]
    fn durations_and_sizes_read_naturally() {
        assert_eq!(duration_text(Duration::from_micros(400)), "0.4 ms");
        assert_eq!(duration_text(Duration::from_micros(12_400)), "12 ms");
        assert_eq!(duration_text(Duration::from_millis(234)), "230 ms");
        assert_eq!(duration_text(Duration::from_millis(1340)), "1.3 s");
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(340 * 1024), "340 KiB");
        assert_eq!(size_text(1_300_000), "1.2 MiB");
    }
}
