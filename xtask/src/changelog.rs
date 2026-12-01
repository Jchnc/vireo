//! `cargo xtask changelog <version>`: prints the section of `CHANGELOG.md`
//! that describes a release, which is the body of its GitHub release.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

/// Writes the section of `version` to the standard output.
pub fn run(root: &Path, version: Option<String>) -> Result<()> {
    let Some(version) = version else {
        bail!("usage: cargo xtask changelog <version>");
    };
    let path = root.join("CHANGELOG.md");
    let text =
        fs::read_to_string(&path).with_context(|| format!("could not read {}", path.display()))?;
    match section(&text, &version) {
        Some(body) => {
            println!("{body}");
            Ok(())
        }
        None => bail!("CHANGELOG.md has no section [{version}] with anything in it"),
    }
}

/// The text under the heading `## [version]`, up to the next release heading
/// or the link definitions at the end of the file; `None` when there is no such
/// heading or nothing below it.
fn section(changelog: &str, version: &str) -> Option<String> {
    let mut lines = changelog.lines();
    lines.find(|line| is_heading_of(line, version))?;
    let body: Vec<&str> = lines
        .take_while(|line| !line.starts_with("## ") && !is_link_definition(line))
        .collect();
    let body = body.join("\n").trim().to_owned();
    (!body.is_empty()).then_some(body)
}

/// `## [0.29.0]` or `## [0.29.0] - 2026-12-02`.
fn is_heading_of(line: &str, version: &str) -> bool {
    line.strip_prefix("## [")
        .and_then(|rest| rest.strip_prefix(version))
        .is_some_and(|rest| rest.starts_with(']'))
}

/// `[0.29.0]: https://...`, which Keep a Changelog puts after the last section.
fn is_link_definition(line: &str) -> bool {
    line.starts_with('[') && line.contains("]: ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "# Changelog\n\n## [Unreleased]\n\n## [0.2.0] - 2026-01-02\n\n### Added\n\n- Two.\n\n## [0.1.0] - 2026-01-01\n\n- One.\n\n[0.2.0]: https://example.org/0.2.0\n[0.1.0]: https://example.org/0.1.0\n";

    #[test]
    fn a_release_is_read_up_to_the_next_heading() {
        assert_eq!(
            section(LOG, "0.2.0").as_deref(),
            Some("### Added\n\n- Two.")
        );
    }

    #[test]
    fn the_oldest_release_stops_before_the_links() {
        assert_eq!(section(LOG, "0.1.0").as_deref(), Some("- One."));
    }

    #[test]
    fn a_missing_or_empty_section_is_none() {
        assert_eq!(section(LOG, "0.3.0"), None);
        assert_eq!(section(LOG, "Unreleased"), None);
        // `0.2` is not a prefix match for `0.2.0`.
        assert_eq!(section(LOG, "0.2"), None);
    }
}
