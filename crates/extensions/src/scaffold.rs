//! Creating a new extension from a template.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::manifest::MANIFEST_FILE;
use crate::scaffold_language as language;
use crate::schema::{SCHEMA_FILE, json_schema};
use crate::types::{API_TYPES, TYPES_FILE};

/// Prefix of the id given to an extension named without one.
const DEFAULT_NAMESPACE: &str = "local";

/// What a new extension starts as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Template {
    /// A script with one palette command.
    #[default]
    Command,
    /// A color theme.
    Theme,
    /// A view in the sidebar.
    View,
    /// A language: file types, comments and brackets, and room for a grammar.
    Language,
    /// A page in a tab of the editor area.
    Page,
}

impl Template {
    /// Every template, in the order they are offered.
    pub const ALL: [Self; 5] = [
        Self::Command,
        Self::Theme,
        Self::View,
        Self::Page,
        Self::Language,
    ];

    /// The name used on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Theme => "theme",
            Self::View => "view",
            Self::Language => "language",
            Self::Page => "page",
        }
    }

    /// What the template makes, in a few words.
    pub fn description(self) -> &'static str {
        match self {
            Self::Command => "A script with one command in the palette",
            Self::Theme => "A color theme that extends Vireo Dark",
            Self::View => "A view in the sidebar, drawn from a Luau description",
            Self::Language => "A language with a tree-sitter grammar built to WebAssembly",
            Self::Page => "A page in a tab of the editor area, with tabs, a table and a chart",
        }
    }
}

impl FromStr for Template {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|template| template.name() == text)
            .ok_or_else(|| {
                let names: Vec<&str> = Self::ALL.iter().map(|t| t.name()).collect();
                format!("unknown template `{text}`; use {}", names.join(", "))
            })
    }
}

impl fmt::Display for Template {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Why an extension could not be created.
#[derive(Debug, thiserror::Error)]
pub enum ScaffoldError {
    /// The name has no letters or digits to make an id from.
    #[error("`{0}` cannot be turned into an extension id; use letters, digits and `-`")]
    Name(String),
    /// The folder is already in use.
    #[error("{} already exists and is not empty", .0.display())]
    Exists(PathBuf),
    /// A file could not be written.
    #[error("{}: {source}", .path.display())]
    Io {
        /// What failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
}

/// What was created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scaffolded {
    /// The new extension's folder.
    pub dir: PathBuf,
    /// Its id.
    pub id: String,
    /// The file to start editing.
    pub entry: PathBuf,
}

/// Turns a name into an extension id: lowercase letters, digits and `-`,
/// with `.` kept between segments. A name without a `.` gets the prefix
/// `local.`, so `Word Count` becomes `local.word-count`.
pub fn id_for(name: &str) -> Result<String, ScaffoldError> {
    let segments: Vec<String> = name
        .split('.')
        .map(slug)
        .filter(|segment| !segment.is_empty())
        .collect();
    match segments.as_slice() {
        [] => Err(ScaffoldError::Name(name.to_owned())),
        [only] => Ok(format!("{DEFAULT_NAMESPACE}.{only}")),
        _ => Ok(segments.join(".")),
    }
}

/// Lowercase letters and digits of `text`, joined by single `-`.
fn slug(text: &str) -> String {
    let mut slug = String::new();
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_owned()
}

/// The display name for an id: its last segment in title case.
fn title_of(id: &str) -> String {
    let last = id.rsplit('.').next().unwrap_or(id);
    last.split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut characters = word.chars();
            characters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Creates the extension `name` in a new folder of `parent` and writes its
/// files. The folder is named after the last segment of the id.
pub fn scaffold(
    parent: &Path,
    name: &str,
    template: Template,
) -> Result<Scaffolded, ScaffoldError> {
    let id = id_for(name)?;
    let folder = id.rsplit('.').next().unwrap_or(&id).to_owned();
    let dir = parent.join(&folder);
    if fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(ScaffoldError::Exists(dir));
    }
    let title = title_of(&id);
    let fill = |text: &str| {
        text.replace("{id}", &id)
            .replace("{title}", &title)
            .replace("{folder}", &folder)
    };
    let (manifest, entry, files): (&str, &str, &[(&str, &str)]) = match template {
        Template::Command => (
            COMMAND_MANIFEST,
            "init.luau",
            &[("init.luau", COMMAND_SCRIPT), ("README.md", COMMAND_README)],
        ),
        Template::View => (
            VIEW_MANIFEST,
            "init.luau",
            &[("init.luau", VIEW_SCRIPT), ("README.md", VIEW_README)],
        ),
        Template::Language => (
            language::MANIFEST,
            MANIFEST_FILE,
            &[
                ("README.md", language::README),
                ("queries/highlights.scm", language::HIGHLIGHTS),
                ("queries/folds.scm", language::FOLDS),
                ("queries/outline.scm", language::OUTLINE),
            ],
        ),
        Template::Page => (
            PAGE_MANIFEST,
            "init.luau",
            &[("init.luau", PAGE_SCRIPT), ("README.md", PAGE_README)],
        ),
        Template::Theme => (
            THEME_MANIFEST,
            "themes/{folder}.toml",
            &[
                ("themes/{folder}.toml", THEME_FILE),
                ("README.md", THEME_README),
            ],
        ),
    };
    let write = |relative: &str, text: &str| -> Result<(), ScaffoldError> {
        let path = dir.join(fill(relative));
        let result = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, fill(text)));
        result.map_err(|source| ScaffoldError::Io { path, source })
    };
    write(
        MANIFEST_FILE,
        &format!("#:schema ./{SCHEMA_FILE}\n{manifest}"),
    )?;
    for (relative, text) in files {
        write(relative, text)?;
    }
    write(TYPES_FILE, API_TYPES)?;
    write(SCHEMA_FILE, &json_schema())?;
    Ok(Scaffolded {
        entry: dir.join(fill(entry)),
        dir,
        id,
    })
}

const PAGE_MANIFEST: &str = r#"id = "{id}"
name = "{title}"
version = "0.1.0"
api = "1"
description = "Describe what {title} shows."
main = "init.luau"

[[pages]]
id = "{id}.main"
title = "{title}"
icon = "layout-dashboard"
"#;

const PAGE_SCRIPT: &str = r#"--!strict
-- A page is a tab of the editor area. Describe it with the elements of `vireo.ui`; Vireo draws
-- it with its own widgets and draws it again after anything done in it.

local ui = vireo.ui

local counts = { 4, 7, 5, 9, 8 }

vireo.pages.register("{id}.main", function(page)
	return ui.tabs{
		key = "tabs",
		tabs = {
			{ key = "summary", label = "Summary", content = ui.stack{
				padding = 16,
				ui.columns{
					ui.stat{ label = "Total", value = tostring(#counts) },
					ui.stat{ label = "Best", value = tostring(math.max(table.unpack(counts))), tone = "success" },
				},
				ui.chart{ type = "bar", values = counts },
			} },
			{ key = "details", label = "Details", content = ui.stack{
				padding = 16,
				ui.table{
					columns = { "step", { key = "count", title = "Count", align = "end", sortable = true } },
					rows = {
						{ key = "a", step = "First", count = counts[1] },
						{ key = "b", step = "Second", count = counts[2] },
					},
				},
			} },
		},
	}
end)
"#;

const PAGE_README: &str = r#"# {title}

Describe what {title} shows. This page is shown on the extension's details page in Vireo.

## Using it

Run **{title}: {title}** from the command palette: every page an extension declares is listed
there. `vireo.pages.open("{id}.main")` opens it from a command or a button.

## Developing

Open the command palette and run "Extensions: Develop Extension from Folder...", then choose this
folder. Saving any file reloads the extension, and the page is drawn again.
"#;

const COMMAND_MANIFEST: &str = r#"id = "{id}"
name = "{title}"
version = "0.1.0"
api = "1"
description = "Describe what {title} does."
main = "init.luau"

[[commands]]
id = "{id}.hello"
title = "Say Hello"
"#;

const COMMAND_SCRIPT: &str = r#"--!strict
-- Save this file and the extension reloads, when it is loaded with
-- "Extensions: Develop Extension from Folder...".

vireo.commands.register("{id}.hello", function(ctx)
	local file = ctx.file or "an unsaved file"
	vireo.window.show_message("Hello from " .. file .. ".")
end)
"#;

const COMMAND_README: &str = r#"# {title}

Describe what {title} does and how to use it. This page is shown on the
extension's details page in Vireo.

## Commands

- **{title}: Say Hello** shows a notification with the name of the active file.

## Developing

Open the command palette and run "Extensions: Develop Extension from Folder...",
then choose this folder. Saving any file of the extension reloads it, and a
mistake in a script is shown with its file and line.

From a terminal:

```sh
vireo ext check    # validates the manifest and every script
vireo ext pack     # builds {id}-0.1.0.vireoext
```

`vireo.d.luau` describes the `vireo` API. Point luau-lsp at it with
`--definitions=vireo.d.luau` for completion and type checking.
"#;

const VIEW_MANIFEST: &str = r#"id = "{id}"
name = "{title}"
version = "0.1.0"
api = "1"
description = "Describe what {title} shows."
main = "init.luau"

[[views]]
id = "{id}.main"
title = "{title}"
icon = "list-checks"
"#;

const VIEW_SCRIPT: &str = r#"--!strict
-- A view describes what it shows; Vireo draws it with its own widgets, so it
-- follows the theme and the zoom. The function runs when the view is shown and
-- again after anything done in it.

local ui = vireo.ui

local tasks: { { id: string, title: string, done: boolean } } = {
	{ id = "1", title = "Read the README", done = true },
	{ id = "2", title = "Change this list", done = false },
	{ id = "3", title = "Press a row", done = false },
}

local function toggle(id: string)
	for _, task in tasks do
		if task.id == id then
			task.done = not task.done
		end
	end
end

local function remaining(): number
	local count = 0
	for _, task in tasks do
		if not task.done then
			count += 1
		end
	end
	return count
end

vireo.views.register("{id}.main", function(view)
	view:set_badge(remaining())
	local rows = {}
	for _, task in tasks do
		table.insert(rows, ui.row({
			key = task.id,
			label = task.title,
			icon = if task.done then "circle-check" else "circle",
			tone = if task.done then "muted" else nil,
			on_click = toggle,
		}))
	end
	return {
		ui.section({
			title = "Tasks",
			count = #tasks,
			children = { ui.list({ key = "tasks", rows = rows }) },
		}),
	}
end)
"#;

const VIEW_README: &str = r#"# {title}

Describe what {title} shows. This page is shown on the extension's details
page in Vireo.

## The view

**{title}** adds a button to the view rail. It lists a few tasks; pressing a
row checks it, and the number of tasks left is the count on the button.

A script never draws: it returns a tree of elements (`vireo.ui.section`,
`list`, `row`, `text`, `button`, `input`, `toggle`, `select`, `progress`,
`empty`, `divider`) and Vireo draws it. Every element and field is described in
the "Views" section of the API reference, `crates/extensions/README.md` in the
Vireo repository.

## Developing

Open the command palette and run "Extensions: Develop Extension from Folder...",
then choose this folder. Saving any file of the extension reloads it, and a
mistake in a script is shown with its file and line.

From a terminal:

```sh
vireo ext check    # validates the manifest and every script
vireo ext pack     # builds {id}-0.1.0.vireoext
```
"#;

const THEME_MANIFEST: &str = r#"id = "{id}"
name = "{title}"
version = "0.1.0"
api = "1"
description = "A color theme."

[[themes]]
path = "themes/{folder}.toml"
"#;

const THEME_FILE: &str = r##"name = "{title}"
extends = "Vireo Dark"

[colors]
accent = "#6ea8fe"
accent_foreground = "#0b1220"
border_focused = "#6ea8fe"
selection = "#6ea8fe40"
"##;

const THEME_README: &str = r#"# {title}

A color theme for Vireo. It extends Vireo Dark and changes only the colors
listed in `themes/{folder}.toml`; everything else is inherited.

Pick it with Preferences: Color Theme. While the extension is loaded with
"Extensions: Develop Extension from Folder...", saving the theme file applies
it at once.

From a terminal:

```sh
vireo ext check
vireo ext pack     # builds {id}-0.1.0.vireoext
```
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::check;

    #[test]
    fn names_become_ids() {
        assert_eq!(id_for("Word Count").expect("id"), "local.word-count");
        assert_eq!(id_for("word-count").expect("id"), "local.word-count");
        assert_eq!(id_for("acme.Word Count").expect("id"), "acme.word-count");
        assert_eq!(id_for("  --  Ünï!x ").expect("id"), "local.n-x");
        assert!(matches!(id_for("   "), Err(ScaffoldError::Name(_))));
        assert!(matches!(id_for("..."), Err(ScaffoldError::Name(_))));
    }

    #[test]
    fn titles_follow_the_last_segment() {
        assert_eq!(title_of("acme.word-count"), "Word Count");
        assert_eq!(title_of("local.x"), "X");
    }

    #[test]
    fn every_template_passes_the_checks() {
        for template in Template::ALL {
            let dir = tempfile::tempdir().expect("temp dir");
            let made = scaffold(dir.path(), "acme.sample-ext", template).expect("scaffolds");
            assert_eq!(made.id, "acme.sample-ext");
            assert!(made.entry.is_file(), "{template}: {:?}", made.entry);
            assert!(made.dir.join(TYPES_FILE).is_file());
            let manifest_text = fs::read_to_string(made.dir.join(MANIFEST_FILE)).expect("manifest");
            assert!(
                manifest_text.starts_with("#:schema ./extension.schema.json\n"),
                "{template}"
            );
            let schema = fs::read_to_string(made.dir.join(SCHEMA_FILE)).expect("schema");
            assert_eq!(schema, json_schema(), "{template}");
            let report = check(&made.dir);
            assert_eq!(report.findings, [], "{template}");
            let manifest = report.extension.expect("valid").manifest;
            assert_eq!(manifest.name, "Sample Ext");
            assert_eq!(manifest.api.as_deref(), Some("1"), "{template}");
        }
    }

    #[test]
    fn an_existing_folder_is_never_overwritten() {
        let dir = tempfile::tempdir().expect("temp dir");
        scaffold(dir.path(), "demo", Template::Command).expect("scaffolds");
        assert!(matches!(
            scaffold(dir.path(), "demo", Template::Command),
            Err(ScaffoldError::Exists(_))
        ));
    }

    #[test]
    fn templates_are_named_on_the_command_line() {
        assert_eq!("theme".parse::<Template>(), Ok(Template::Theme));
        assert_eq!("view".parse::<Template>(), Ok(Template::View));
        assert_eq!("language".parse::<Template>(), Ok(Template::Language));
        assert!("panel".parse::<Template>().is_err());
    }
}
