//! The Luau type definitions of the `vireo` API.

/// The definitions luau-lsp reads (`--definitions=vireo.d.luau`) to complete
/// and check scripts that use `vireo`.
pub const API_TYPES: &str = include_str!("../types/vireo.d.luau");

/// File name the definitions are written under, in the folder of a new
/// extension.
pub const TYPES_FILE: &str = "vireo.d.luau";

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    const README: &str = include_str!("../README.md");

    /// Paths such as `window.show_message` of the functions the definitions
    /// declare. Members are written one per line, indented by one tab per level.
    fn declared_functions() -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut path: Vec<&str> = Vec::new();
        let body = API_TYPES
            .split_once("declare vireo: {")
            .expect("the definitions declare `vireo`")
            .1;
        for line in body.lines() {
            let depth = line.bytes().take_while(|byte| *byte == b'\t').count();
            let text = line.trim();
            if text.is_empty() || text.starts_with("--") || text == "}" {
                continue;
            }
            if text.starts_with('}') && text.ends_with(',') {
                path.pop();
                continue;
            }
            path.truncate(depth.saturating_sub(1));
            let Some((name, rest)) = text.split_once(": ") else {
                continue;
            };
            if rest == "{" {
                path.push(name);
            } else if rest.starts_with('(') {
                found.insert(
                    path.iter()
                        .chain([&name])
                        .copied()
                        .collect::<Vec<_>>()
                        .join("."),
                );
            }
        }
        found
    }

    /// Paths of every `vireo.<path>(` call the README shows.
    fn documented_functions() -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        for (at, _) in README.match_indices("vireo.") {
            let rest = &README[at + "vireo.".len()..];
            let length = rest
                .bytes()
                .take_while(|byte| byte.is_ascii_lowercase() || matches!(byte, b'_' | b'.'))
                .count();
            if rest[length..].starts_with('(') {
                found.insert(rest[..length].to_owned());
            }
        }
        found
    }

    #[test]
    fn the_definitions_and_the_readme_describe_the_same_functions() {
        let declared = declared_functions();
        let documented = documented_functions();
        let missing_types: Vec<_> = documented.difference(&declared).collect();
        let missing_docs: Vec<_> = declared.difference(&documented).collect();
        assert!(
            missing_types.is_empty() && missing_docs.is_empty(),
            "types/vireo.d.luau lacks {missing_types:?}; README.md lacks {missing_docs:?}"
        );
        assert!(declared.len() >= 8, "found only {declared:?}");
    }
}
