//! What a project says about how its scripts name each other: the aliases of
//! `paths`, `baseUrl` and the module resolution of the nearest `tsconfig.json`
//! or `jsconfig.json`.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::{Part, join, parts};
use crate::jsonc::lenient_json;

/// How far an `extends` chain is followed.
const MAX_EXTENDS: usize = 4;

/// The compiler options of a project that name modules.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct TsConfig {
    /// `node16` or `nodenext`: imports name the file as it is written out,
    /// with `.js` for a TypeScript one.
    pub(super) strict_esm: bool,
    /// The folder that bare module names count from.
    base: Option<PathBuf>,
    aliases: Vec<Alias>,
}

/// A pattern of `paths` such as `"@/*": ["./src/*"]`: names that start with
/// `prefix` are files in `folder`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Alias {
    prefix: String,
    folder: PathBuf,
}

/// The `paths` of a configuration: each pattern with the places it names.
type Patterns = Vec<(String, Vec<String>)>;

/// What one file of the `extends` chain sets.
#[derive(Default)]
struct Options {
    resolution: Option<String>,
    base: Option<PathBuf>,
    /// The patterns of `paths` and the folder they are relative to.
    paths: Option<(Patterns, PathBuf)>,
}

impl TsConfig {
    /// The configuration that governs `file`: the nearest `tsconfig.json` or
    /// `jsconfig.json` above it, not above the folder `roots` that holds it.
    /// `None` when there is none.
    pub(crate) fn near(file: &Path, roots: &[PathBuf]) -> Option<Self> {
        let limit = roots
            .iter()
            .filter(|root| file.starts_with(root))
            .max_by_key(|root| root.components().count());
        let found = file.ancestors().skip(1).find_map(|dir| {
            ["tsconfig.json", "jsconfig.json"]
                .iter()
                .map(|name| dir.join(name))
                .find(|config| config.is_file())
        });
        let found = found.filter(|config| limit.is_none_or(|root| config.starts_with(root)))?;
        Some(Self::from_options(read_options(&found, 0)))
    }

    fn from_options(options: Options) -> Self {
        let aliases = options
            .paths
            .iter()
            .flat_map(|(patterns, dir)| {
                let base = options.base.as_ref().unwrap_or(dir);
                patterns.iter().filter_map(|(pattern, targets)| {
                    let prefix = pattern.strip_suffix('*')?;
                    let target = targets.first()?.strip_suffix('*')?;
                    Some(Alias {
                        prefix: prefix.to_owned(),
                        folder: normalize(&base.join(target)),
                    })
                })
            })
            .collect();
        Self {
            strict_esm: options.resolution.is_some_and(|name| {
                matches!(name.to_ascii_lowercase().as_str(), "node16" | "nodenext")
            }),
            base: options.base,
            aliases,
        }
    }

    /// The name the project gives the module at `target`, by the alias or
    /// the base folder that holds it most closely; `None` without one.
    pub(super) fn alias_for(&self, target: &Path) -> Option<String> {
        let target = parts(target);
        let alias = self.aliases.iter().filter_map(|alias| {
            let rest = rest_under(&target, &alias.folder)?;
            Some((
                alias.folder.components().count(),
                format!("{}{rest}", alias.prefix),
            ))
        });
        let base = self
            .base
            .iter()
            .filter_map(|base| Some((base.components().count(), rest_under(&target, base)?)));
        alias
            .chain(base)
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, name)| name)
    }
}

/// The path of `target` below `folder`, with `/`; `None` when it is not
/// below it.
fn rest_under(target: &[Part], folder: &Path) -> Option<String> {
    let rest = target.strip_prefix(parts(folder).as_slice())?;
    (!rest.is_empty()).then(|| join(rest))
}

/// What the file at `config` sets, with what it `extends` filling the gaps.
fn read_options(config: &Path, depth: usize) -> Options {
    let Some(Value::Object(root)) = std::fs::read_to_string(config)
        .ok()
        .and_then(|text| serde_json::from_str(&lenient_json(&text)).ok())
    else {
        return Options::default();
    };
    let dir = config.parent().unwrap_or(Path::new(""));
    let compiler = root.get("compilerOptions").and_then(Value::as_object);
    let text = |name: &str| compiler?.get(name)?.as_str().map(str::to_owned);
    let paths = compiler
        .and_then(|options| options.get("paths")?.as_object())
        .map(|paths| {
            let patterns = paths
                .iter()
                .map(|(pattern, targets)| {
                    let targets = targets
                        .as_array()
                        .map(|targets| {
                            targets
                                .iter()
                                .filter_map(|target| target.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    (pattern.clone(), targets)
                })
                .collect();
            (patterns, dir.to_path_buf())
        });
    let own = Options {
        resolution: text("moduleResolution"),
        base: text("baseUrl").map(|base| normalize(&dir.join(base))),
        paths,
    };
    let parent = root
        .get("extends")
        .and_then(Value::as_str)
        .filter(|name| name.starts_with('.') && depth < MAX_EXTENDS)
        .map(|name| {
            let mut next = dir.join(name);
            if next.extension().is_none() {
                next.set_extension("json");
            }
            read_options(&next, depth + 1)
        });
    match parent {
        Some(parent) => Options {
            resolution: own.resolution.or(parent.resolution),
            base: own.base.or(parent.base),
            paths: own.paths.or(parent.paths),
        },
        None => own,
    }
}

/// `path` with `.` and `..` worked out, without looking at the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary folder");
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
            std::fs::write(path, text).expect("a file");
        }
        dir
    }

    #[test]
    fn paths_and_base_url_name_modules() {
        let dir = project(&[
            ("src/a.ts", ""),
            (
                "tsconfig.json",
                r#"{
                    // comments and trailing commas are fine
                    "compilerOptions": {
                        "baseUrl": ".",
                        "paths": { "@/*": ["./src/*"], "@ui/*": ["src/ui/*"], },
                    },
                }"#,
            ),
        ]);
        let root = dir.path();
        let config = TsConfig::near(&root.join("src/a.ts"), &[root.to_path_buf()]).expect("config");
        assert!(!config.strict_esm);
        assert_eq!(
            config.alias_for(&root.join("src/ui/button")),
            Some("@ui/button".into())
        );
        assert_eq!(
            config.alias_for(&root.join("src/lib/x")),
            Some("@/lib/x".into())
        );
        assert_eq!(
            config.alias_for(&root.join("other/x")),
            Some("other/x".into())
        );
        assert_eq!(
            config.alias_for(&root.parent().expect("parent").join("x")),
            None
        );
    }

    #[test]
    fn extends_fills_in_what_is_missing() {
        let dir = project(&[
            (
                "base.json",
                r#"{ "compilerOptions": { "moduleResolution": "NodeNext" } }"#,
            ),
            ("a/tsconfig.json", r#"{ "extends": "../base" }"#),
            ("a/b.ts", ""),
        ]);
        let root = dir.path();
        let config = TsConfig::near(&root.join("a/b.ts"), &[root.to_path_buf()]).expect("config");
        assert!(config.strict_esm);
    }

    #[test]
    fn a_config_above_the_workspace_is_not_the_project() {
        let dir = project(&[("tsconfig.json", "{}"), ("work/src/a.ts", "")]);
        let work = dir.path().join("work");
        assert!(TsConfig::near(&work.join("src/a.ts"), &[work]).is_none());
        assert!(TsConfig::near(&dir.path().join("work/src/a.ts"), &[]).is_some());
    }

    #[test]
    fn a_broken_config_names_nothing() {
        let dir = project(&[("tsconfig.json", "{ nope"), ("a.ts", "")]);
        let root = dir.path();
        let config = TsConfig::near(&root.join("a.ts"), &[root.to_path_buf()]).expect("config");
        assert_eq!(config, TsConfig::default());
    }
}
