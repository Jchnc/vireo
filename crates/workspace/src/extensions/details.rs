//! What an extension's page says about it besides its README: what it adds to Vireo, what it
//! asks to be allowed, and what it costs.

use std::time::Duration;

use vireo_extensions::Manifest;

/// A kind of thing an extension adds, with one line for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub title: &'static str,
    pub lines: Vec<String>,
}

/// What an extension adds to Vireo, kind by kind, in the order the manifest lists them. Kinds it
/// adds nothing of are left out.
pub(crate) fn contributions(manifest: &Manifest) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut add = |title: &'static str, lines: Vec<String>| {
        if !lines.is_empty() {
            groups.push(Group { title, lines });
        }
    };
    add(
        "Commands",
        manifest
            .commands
            .iter()
            .map(|command| manifest.palette_title(command))
            .collect(),
    );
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
        "File associations",
        manifest
            .languages
            .iter()
            .map(|language| {
                let names = language
                    .extensions
                    .iter()
                    .map(|extension| format!(".{extension}"))
                    .chain(language.file_names.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}: {names}", language.name)
            })
            .collect(),
    );
    add(
        "Language servers",
        manifest
            .language_servers
            .iter()
            .map(|server| format!("{} for {}", server.name, server.language))
            .collect(),
    );
    groups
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
                    title: "File associations",
                    lines: vec!["Rust: .rsx, Rustfile".to_owned()]
                },
            ]
        );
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
