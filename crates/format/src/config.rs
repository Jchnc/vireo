//! The formatting options a project already has in the files of the tools it uses: Prettier's
//! `.prettierrc` (JSON, YAML or TOML, and the `prettier` key of `package.json`), Biome's
//! `biome.json` and dprint's `dprint.json`.
//!
//! A project that has one of these is formatted as that tool would: what the file leaves out is
//! the tool's default, not what the editor is set to. Configurations that are programs,
//! `prettier.config.js` and the like, are run by Node when the user has allowed it, and are
//! otherwise found and left unread, so that the editor can say so.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{ArrowParens, Error, Indent, Options, Quotes, Semicolons, TrailingCommas, json};

mod program;

pub use program::find_node;

/// How far up from a file to look.
const MAX_LEVELS: usize = 24;

/// Whose configuration it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `.prettierrc` and its relatives.
    Prettier,
    /// `biome.json` or `biome.jsonc`.
    Biome,
    /// `dprint.json` or `.dprint.json`.
    Dprint,
}

/// The configuration found for a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Whose it is.
    pub tool: Tool,
    /// The file that holds it.
    pub path: PathBuf,
    /// Whether it is a program that was not run, so that none of its options are known.
    pub unread: bool,
    print_width: Option<usize>,
    indent: Option<Indent>,
    quotes: Option<Quotes>,
    semicolons: Option<Semicolons>,
    trailing_commas: Option<TrailingCommas>,
    bracket_spacing: Option<bool>,
    arrow_parens: Option<ArrowParens>,
}

impl Found {
    fn new(tool: Tool, path: PathBuf) -> Self {
        Self {
            tool,
            path,
            unread: false,
            print_width: None,
            indent: None,
            quotes: None,
            semicolons: None,
            trailing_commas: None,
            bracket_spacing: None,
            arrow_parens: None,
        }
    }

    /// Makes `options` what the tool would use: its defaults for what the file leaves out, and
    /// what the file says.
    pub fn apply(&self, options: &mut Options) {
        if self.unread {
            return;
        }
        options.quotes = self.quotes.unwrap_or_default();
        options.semicolons = self.semicolons.unwrap_or_default();
        options.trailing_commas = self.trailing_commas.unwrap_or(TrailingCommas::All);
        options.bracket_spacing = self.bracket_spacing.unwrap_or(true);
        options.arrow_parens = self.arrow_parens.unwrap_or_default();
        match self.tool {
            // Prettier follows `.editorconfig`, which the editor's own settings include.
            Tool::Prettier => {}
            Tool::Biome => {
                options.indent = Indent::Tabs;
                options.print_width = 80;
            }
            Tool::Dprint => {
                options.indent = Indent::Spaces(2);
                options.print_width = 120;
            }
        }
        if let Some(indent) = self.indent {
            options.indent = indent;
            if let Indent::Spaces(width) = indent {
                options.tab_width = usize::from(width);
            }
        }
        if let Some(width) = self.print_width {
            options.print_width = width;
        }
    }
}

/// What is done with a configuration that is a program.
#[derive(Debug, Clone, Copy)]
pub enum Programs<'a> {
    /// Nothing: it is found and not read.
    Skip,
    /// It is run by the Node at this path.
    Node(&'a Path),
}

/// The configuration of the nearest folder above `file` that has one; one that is a program is
/// found and not read.
pub fn discover(file: &Path) -> Option<Found> {
    discover_with(file, Programs::Skip).ok().flatten()
}

/// Like [`discover`], running the configurations that are programs as `programs` says, which
/// can fail where nothing else does.
pub fn discover_with(file: &Path, programs: Programs<'_>) -> Result<Option<Found>, Error> {
    let Some(mut dir) = file.parent() else {
        return Ok(None);
    };
    for _ in 0..MAX_LEVELS {
        if let Some(found) = in_folder(dir, file, programs)? {
            return Ok(Some(found));
        }
        let Some(parent) = dir.parent() else {
            break;
        };
        dir = parent;
    }
    Ok(None)
}

fn in_folder(dir: &Path, file: &Path, programs: Programs<'_>) -> Result<Option<Found>, Error> {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    for name in [
        ".prettierrc",
        ".prettierrc.json",
        ".prettierrc.json5",
        ".prettierrc.yaml",
        ".prettierrc.yml",
        ".prettierrc.toml",
    ] {
        if let Some(text) = read(name) {
            let value = if Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
            {
                toml::from_str::<Value>(&text).ok()
            } else {
                json::to_value(&text).ok().or_else(|| flat_yaml(&text))
            };
            if let Some(value) = value {
                return Ok(Some(prettier(&value, dir.join(name), dir, file)));
            }
        }
    }
    if let Some(Ok(package)) = read("package.json").map(|text| json::to_value(&text))
        && package.get("prettier").is_some_and(Value::is_object)
    {
        return Ok(Some(prettier(
            &package["prettier"],
            dir.join("package.json"),
            dir,
            file,
        )));
    }
    if let Some(name) = program::NAMES.iter().find(|name| dir.join(name).is_file()) {
        let path = dir.join(name);
        return Ok(Some(match programs {
            Programs::Skip => {
                let mut found = Found::new(Tool::Prettier, path);
                found.unread = true;
                found
            }
            Programs::Node(node) => {
                let value = program::evaluate(node, &path)?;
                prettier(&value, path, dir, file)
            }
        }));
    }
    for name in ["biome.json", "biome.jsonc"] {
        if let Some(Ok(value)) = read(name).map(|text| json::to_value(&text)) {
            return Ok(Some(biome(&value, dir.join(name))));
        }
    }
    for name in [
        "dprint.json",
        ".dprint.json",
        "dprint.jsonc",
        ".dprint.jsonc",
    ] {
        if let Some(Ok(value)) = read(name).map(|text| json::to_value(&text)) {
            return Ok(Some(dprint(&value, dir.join(name))));
        }
    }
    Ok(None)
}

/// The top-level `key: value` lines of a YAML file, which is all `.prettierrc` has as a rule.
fn flat_yaml(text: &str) -> Option<Value> {
    let mut map = serde_json::Map::new();
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with(['#', ' ', '\t', '-']) {
            continue;
        }
        let (key, value) = line.split_once(':')?;
        let value = value.split(" #").next().unwrap_or_default().trim();
        let value = match value {
            "" => continue,
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            other => other.parse::<u64>().map_or_else(
                |_| Value::String(other.trim_matches(['"', '\'']).to_owned()),
                Value::from,
            ),
        };
        map.insert(key.trim().trim_matches(['"', '\'']).to_owned(), value);
    }
    (!map.is_empty()).then_some(Value::Object(map))
}

fn number(value: &Value, key: &str) -> Option<usize> {
    usize::try_from(value.get(key)?.as_u64()?).ok()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

fn flag(value: &Value, key: &str) -> Option<bool> {
    value.get(key)?.as_bool()
}

fn spaces(width: usize) -> Indent {
    Indent::Spaces(u8::try_from(width.clamp(1, 16)).unwrap_or(2))
}

fn prettier(value: &Value, path: PathBuf, dir: &Path, file: &Path) -> Found {
    let mut found = Found::new(Tool::Prettier, path);
    let mut width = None;
    let mut tabs = None;
    let mut read = |options: &Value, found: &mut Found| {
        found.print_width = number(options, "printWidth").or(found.print_width);
        width = number(options, "tabWidth").or(width);
        tabs = flag(options, "useTabs").or(tabs);
        found.quotes = flag(options, "singleQuote")
            .map(|single| {
                if single {
                    Quotes::Single
                } else {
                    Quotes::Double
                }
            })
            .or(found.quotes);
        found.semicolons = flag(options, "semi")
            .map(|semi| {
                if semi {
                    Semicolons::Always
                } else {
                    Semicolons::AsNeeded
                }
            })
            .or(found.semicolons);
        found.trailing_commas = text(options, "trailingComma")
            .and_then(|commas| match commas {
                "all" => Some(TrailingCommas::All),
                "es5" => Some(TrailingCommas::Es5),
                "none" => Some(TrailingCommas::None),
                _ => None,
            })
            .or(found.trailing_commas);
        found.bracket_spacing = flag(options, "bracketSpacing").or(found.bracket_spacing);
        found.arrow_parens = text(options, "arrowParens")
            .and_then(|parens| match parens {
                "always" => Some(ArrowParens::Always),
                "avoid" => Some(ArrowParens::AsNeeded),
                _ => None,
            })
            .or(found.arrow_parens);
    };
    read(value, &mut found);
    for entry in value
        .get("overrides")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let patterns = |key: &str| -> Vec<String> {
            match entry.get(key) {
                Some(Value::String(one)) => vec![one.clone()],
                Some(Value::Array(many)) => many
                    .iter()
                    .filter_map(|pattern| pattern.as_str().map(str::to_owned))
                    .collect(),
                _ => Vec::new(),
            }
        };
        if matches_any(&patterns("files"), dir, file)
            && !matches_any(&patterns("excludeFiles"), dir, file)
            && let Some(options) = entry.get("options")
        {
            read(options, &mut found);
        }
    }
    found.indent = match (tabs, width) {
        (Some(true), _) => Some(Indent::Tabs),
        (Some(false), width) => Some(spaces(width.unwrap_or(2))),
        (None, Some(width)) => Some(spaces(width)),
        (None, None) => None,
    };
    found
}

/// Whether one of the glob `patterns` of a Prettier override, which are relative to `dir` and
/// match the name alone when they have no slash, matches `file`.
fn matches_any(patterns: &[String], dir: &Path, file: &Path) -> bool {
    let relative = file
        .strip_prefix(dir)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/");
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    patterns.iter().any(|pattern| {
        let pattern = pattern.trim_start_matches("./");
        globset::Glob::new(pattern).is_ok_and(|glob| {
            let matcher = glob.compile_matcher();
            if pattern.contains('/') {
                matcher.is_match(&relative)
            } else {
                matcher.is_match(&name)
            }
        })
    })
}

fn biome(value: &Value, path: PathBuf) -> Found {
    let mut found = Found::new(Tool::Biome, path);
    let formatter = value.get("formatter").unwrap_or(&Value::Null);
    let javascript = value
        .get("javascript")
        .and_then(|javascript| javascript.get("formatter"))
        .unwrap_or(&Value::Null);
    found.print_width = number(formatter, "lineWidth");
    let width = number(formatter, "indentWidth");
    found.indent = match text(formatter, "indentStyle") {
        Some("space") => Some(spaces(width.unwrap_or(2))),
        Some("tab") => Some(Indent::Tabs),
        _ => None,
    };
    found.quotes = text(javascript, "quoteStyle").and_then(|style| match style {
        "single" => Some(Quotes::Single),
        "double" => Some(Quotes::Double),
        _ => None,
    });
    found.semicolons = text(javascript, "semicolons").and_then(|semicolons| match semicolons {
        "asNeeded" => Some(Semicolons::AsNeeded),
        "always" => Some(Semicolons::Always),
        _ => None,
    });
    found.trailing_commas = text(javascript, "trailingCommas").and_then(|commas| match commas {
        "all" => Some(TrailingCommas::All),
        "es5" => Some(TrailingCommas::Es5),
        "none" => Some(TrailingCommas::None),
        _ => None,
    });
    found.arrow_parens = text(javascript, "arrowParentheses").and_then(|parens| match parens {
        "asNeeded" => Some(ArrowParens::AsNeeded),
        "always" => Some(ArrowParens::Always),
        _ => None,
    });
    found.bracket_spacing =
        flag(javascript, "bracketSpacing").or(flag(formatter, "bracketSpacing"));
    found
}

fn dprint(value: &Value, path: PathBuf) -> Found {
    let mut found = Found::new(Tool::Dprint, path);
    found.print_width = number(value, "lineWidth");
    found.indent = match (flag(value, "useTabs"), number(value, "indentWidth")) {
        (Some(true), _) => Some(Indent::Tabs),
        (_, Some(width)) => Some(spaces(width)),
        _ => None,
    };
    let typescript = value.get("typescript").unwrap_or(&Value::Null);
    let setting = |key: &str| text(typescript, key).or_else(|| text(value, key));
    found.quotes = setting("quoteStyle").map(|style| {
        if style.contains("Single") {
            Quotes::Single
        } else {
            Quotes::Double
        }
    });
    found.semicolons = setting("semiColons").and_then(|semicolons| match semicolons {
        "asi" => Some(Semicolons::AsNeeded),
        "always" | "prefer" => Some(Semicolons::Always),
        _ => None,
    });
    found.trailing_commas = setting("trailingCommas").and_then(|commas| match commas {
        "never" => Some(TrailingCommas::None),
        "always" | "onlyMultiLine" => Some(TrailingCommas::All),
        _ => None,
    });
    found
}

#[cfg(test)]
mod tests;
