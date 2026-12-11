use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

use crate::automation::{PROBLEM_MATCHERS, TaskContribution, TestProviderContribution};
use crate::builtin::builtin_command;
use crate::contributions::{
    API_VERSION, KeybindingContribution, MenuContribution, Permission, SettingContribution,
    StatusItemContribution, check_keystrokes,
};
use crate::debuggers::{DebuggerContribution, RESERVED_TYPES};
use crate::error::ExtensionError;
use crate::language::LanguageContribution;

/// File name of the manifest inside an extension folder.
pub const MANIFEST_FILE: &str = "extension.toml";

const MAX_ID_LEN: usize = 128;

/// The manifest of a Vireo extension: what it is and everything it contributes.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "Vireo extension manifest")]
pub struct Manifest {
    /// Major version of the extension API the extension is written for, such
    /// as `"1"`; a minor part is accepted and ignored. Unset means the
    /// current version.
    #[serde(default)]
    pub api: Option<String>,
    /// Unique id: lowercase `[a-z0-9-]` segments separated by `.`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// `major.minor.patch` with an optional `-pre` suffix.
    pub version: String,
    /// One-line description.
    #[serde(default)]
    pub description: Option<String>,
    /// Author names.
    #[serde(default)]
    pub authors: Vec<String>,
    /// What kind of extension it is, for browsing a registry: `Themes`,
    /// `Languages`, `Tools`... Free text; registries list the ones they have.
    #[serde(default)]
    pub categories: Vec<String>,
    /// Words a search of a registry finds the extension by.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Address of the extension's website.
    #[serde(default)]
    pub homepage: Option<String>,
    /// Address of the extension's source code.
    #[serde(default)]
    pub repository: Option<String>,
    /// Luau entry script, relative to the extension folder.
    #[serde(default)]
    pub main: Option<String>,
    /// Contributed theme files.
    #[serde(default)]
    pub themes: Vec<ThemeContribution>,
    /// Contributed icon theme files.
    #[serde(default)]
    pub icon_themes: Vec<IconThemeContribution>,
    /// Contributed languages: their file rules, editing rules, grammar and queries.
    #[serde(default)]
    pub languages: Vec<LanguageContribution>,
    /// Contributed language servers.
    #[serde(default)]
    pub language_servers: Vec<ServerContribution>,
    /// Snippet files, one for each language, offered in completion.
    #[serde(default)]
    pub snippets: Vec<SnippetContribution>,
    /// Commands the script may register.
    #[serde(default)]
    pub commands: Vec<CommandContribution>,
    /// Views the script may register.
    #[serde(default)]
    pub views: Vec<ViewContribution>,
    /// Pages the script may open in the editor area.
    #[serde(default)]
    pub pages: Vec<PageContribution>,
    /// File types the extension opens in one of its pages.
    #[serde(default)]
    pub editors: Vec<EditorContribution>,
    /// Key bindings for the extension's commands.
    #[serde(default)]
    pub keybindings: Vec<KeybindingContribution>,
    /// Commands added to context menus.
    #[serde(default)]
    pub menus: Vec<MenuContribution>,
    /// Items the extension adds to the status bar.
    #[serde(default)]
    pub status_items: Vec<StatusItemContribution>,
    /// Typed settings shown under the extension in Vireo's settings.
    #[serde(default)]
    pub settings: Vec<SettingContribution>,
    /// Tasks added to `Tasks: Run Task…`. They run programs, so the extension must list the
    /// `process` permission.
    #[serde(default)]
    pub tasks: Vec<TaskContribution>,
    /// Sources of tests for the Testing view that the script may register.
    #[serde(default)]
    pub test_providers: Vec<TestProviderContribution>,
    /// Debug adapters that launch.json can name, and the script hooks that fill their
    /// configurations in. Running an adapter's program needs the `process` permission.
    #[serde(default)]
    pub debuggers: Vec<DebuggerContribution>,
    /// Ids of extensions this one calls through `vireo.extensions.get`. They start before this
    /// one does and are the only ones it can call.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// What the extension asks to be allowed to do; the APIs behind a
    /// permission do not exist without it.
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Events that start the script. Unset or empty, the script starts when
    /// one of the declared commands runs, one of the declared views or pages is
    /// opened or the Testing view lists tests. After parsing it is never empty
    /// when the extension declares commands, views, pages or test providers.
    #[serde(default)]
    pub activation: Vec<Activation>,
}

/// A theme file shipped by an extension.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThemeContribution {
    /// Path of the `.toml` theme, relative to the extension folder.
    pub path: String,
}

/// An icon theme file shipped by an extension.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IconThemeContribution {
    /// Path of the `.json` icon theme, relative to the extension folder. The
    /// SVG files it names are read from beside it.
    pub path: String,
}

/// A language server the extension asks Vireo to run. It starts a program, so the extension needs
/// the `process` permission.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerContribution {
    /// Language the server handles.
    pub language: String,
    /// Display name of the server.
    pub name: String,
    /// Executable to start.
    pub command: String,
    /// Arguments passed to the executable.
    #[serde(default)]
    pub args: Vec<String>,
}

/// A file of snippets for one language.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SnippetContribution {
    /// Language the snippets are for, as Vireo names it, such as `Markdown`; compared ignoring
    /// case.
    pub language: String,
    /// Path of the `.toml` file that holds them, relative to the extension folder. Each
    /// `[[snippet]]` in it has a `name`, a `prefix` (one word or a list) and a `body` (text or
    /// a list of lines, with `$1`, `${1:default}` and `${1|a,b|}` placeholders), and may have a
    /// `description`.
    pub path: String,
}

/// A command shown in the palette and implemented by the script.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandContribution {
    /// Command id; starts with the extension id followed by `.`.
    pub id: String,
    /// Title shown after the extension name in the palette.
    pub title: String,
}

/// Where a view is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ViewLocation {
    /// In the sidebar, with a button on the view rail.
    #[default]
    Sidebar,
    /// As a tab of the bottom panel, beside the terminal and the problems.
    Panel,
}

/// A view the extension draws, shown in the sidebar or the bottom panel.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViewContribution {
    /// View id; starts with the extension id followed by `.`.
    pub id: String,
    /// Title of the view.
    pub title: String,
    /// Where the view is shown; the sidebar when left out.
    #[serde(default)]
    pub location: ViewLocation,
    /// Lucide icon name of the view's button on the rail, such as `notebook-pen`. A view in the
    /// panel is a tab with no icon.
    #[serde(default)]
    pub icon: Option<String>,
    /// Buttons in the header of the view. A script may set others in their place.
    #[serde(default)]
    pub tools: Vec<ToolContribution>,
}

/// A small icon button in the header of a view that runs a command.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolContribution {
    /// Lucide icon name, such as `refresh-cw`.
    pub icon: String,
    /// What the button does, as its tip says.
    pub tooltip: String,
    /// The command it runs: one the extension declares, or one of Vireo's.
    pub command: String,
}

/// A page the extension opens in a tab of the editor area. The script describes it like a
/// view, or the page is a web page of the extension's own.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageContribution {
    /// Page id; starts with the extension id followed by `.`.
    pub id: String,
    /// The title of the tab.
    pub title: String,
    /// Lucide icon name of the tab; a puzzle piece when missing.
    #[serde(default)]
    pub icon: Option<String>,
    /// An HTML file of the extension folder that is the page, shown in a web view; the
    /// `webview` permission is needed. Without it the script describes the page.
    #[serde(default)]
    pub webview: Option<String>,
}

/// A file type the extension opens in one of its pages: the page reads and writes the
/// document through the API, and the tab shows when it has unsaved changes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorContribution {
    /// Editor id; starts with the extension id followed by `.`.
    pub id: String,
    /// What the editor is called in the Open With menu.
    pub title: String,
    /// Patterns for the file names it opens, such as `*.board.json`; they match the name of the
    /// file, not its path.
    pub patterns: Vec<String>,
    /// The page that shows the document, declared in `pages`.
    pub page: String,
    /// Whether opening a file of the type shows it in this editor. Otherwise the text editor
    /// opens it, and Open With offers this one.
    #[serde(default)]
    pub default: bool,
}

impl EditorContribution {
    /// Whether the editor opens a file with this name, which is compared ignoring case.
    pub fn matches(&self, file_name: &str) -> bool {
        self.patterns.iter().any(|pattern| {
            globset::GlobBuilder::new(pattern)
                .case_insensitive(true)
                .build()
                .is_ok_and(|glob| glob.compile_matcher().is_match(file_name))
        })
    }
}

/// The most tools a view's header may hold.
pub const MAX_VIEW_TOOLS: usize = 8;

/// An event that starts an extension's script.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum Activation {
    /// When Vireo starts.
    OnStartup,
    /// When the command with this id runs.
    OnCommand(String),
    /// When a file in this language (compared ignoring case) is opened or saved.
    OnLanguage(String),
    /// When any file is saved.
    OnSave,
    /// When the view with this id is shown for the first time.
    OnView(String),
    /// When the Testing view first lists tests.
    OnTests,
    /// When the page with this id is opened for the first time.
    OnPage(String),
    /// When a debugging session of this type starts: the `type` of a declared debugger.
    OnDebug(String),
}

impl TryFrom<String> for Activation {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        match value.as_str() {
            "onStartup" => Ok(Self::OnStartup),
            "onSave" => Ok(Self::OnSave),
            "onTests" => Ok(Self::OnTests),
            other => match other.split_once(':') {
                Some(("onCommand", id)) if !id.is_empty() => Ok(Self::OnCommand(id.to_owned())),
                Some(("onLanguage", name)) if !name.is_empty() => {
                    Ok(Self::OnLanguage(name.to_owned()))
                }
                Some(("onView", id)) if !id.is_empty() => Ok(Self::OnView(id.to_owned())),
                Some(("onPage", id)) if !id.is_empty() => Ok(Self::OnPage(id.to_owned())),
                Some(("onDebug", kind)) if !kind.is_empty() => Ok(Self::OnDebug(kind.to_owned())),
                _ => Err(format!(
                    "unknown activation event `{other}`; expected `onStartup`, `onSave`, \
                     `onCommand:<id>`, `onLanguage:<name>`, `onView:<id>`, `onPage:<id>` or \
                     `onDebug:<type>`"
                )),
            },
        }
    }
}

impl JsonSchema for Activation {
    fn schema_name() -> Cow<'static, str> {
        "Activation".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An event that starts the script.",
            "anyOf": [
                {
                    "const": "onStartup",
                    "description": "When Vireo starts."
                },
                {
                    "const": "onSave",
                    "description": "When any file is saved."
                },
                {
                    "const": "onTests",
                    "description": "When the Testing view first lists tests."
                },
                {
                    "type": "string",
                    "pattern": "^onCommand:.+$",
                    "description": "`onCommand:<id>`: When the command with this id runs."
                },
                {
                    "type": "string",
                    "pattern": "^onLanguage:.+$",
                    "description": "`onLanguage:<name>`: When a file in this language is opened or saved."
                },
                {
                    "type": "string",
                    "pattern": "^onView:.+$",
                    "description": "`onView:<id>`: When the view with this id is shown for the first time."
                },
                {
                    "type": "string",
                    "pattern": "^onPage:.+$",
                    "description": "`onPage:<id>`: When the page with this id is opened for the first time."
                },
                {
                    "type": "string",
                    "pattern": "^onDebug:.+$",
                    "description": "`onDebug:<type>`: When a debugging session of this debugger type starts."
                }
            ]
        })
    }
}

impl fmt::Display for Activation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OnStartup => f.write_str("onStartup"),
            Self::OnSave => f.write_str("onSave"),
            Self::OnTests => f.write_str("onTests"),
            Self::OnCommand(id) => write!(f, "onCommand:{id}"),
            Self::OnLanguage(name) => write!(f, "onLanguage:{name}"),
            Self::OnView(id) => write!(f, "onView:{id}"),
            Self::OnPage(id) => write!(f, "onPage:{id}"),
            Self::OnDebug(kind) => write!(f, "onDebug:{kind}"),
        }
    }
}

impl Manifest {
    /// Parses and validates manifest text. `path` only labels errors.
    ///
    /// Checks everything that does not touch the disk; file existence is
    /// checked by [`Extension::load`](crate::Extension::load).
    pub fn parse(source: &str, path: &Path) -> Result<Self, ExtensionError> {
        let mut manifest: Self =
            toml::from_str(source).map_err(|error| ExtensionError::Manifest {
                path: path.to_owned(),
                line: error.span().map(|span| line_at(source, span.start)),
                message: error.message().to_owned(),
            })?;
        manifest.validate(source, path)?;
        Ok(manifest)
    }

    /// The API version the extension declares, `"1"` when it declares none.
    pub fn api_version(&self) -> &str {
        self.api.as_deref().unwrap_or("1")
    }

    /// Whether the extension asked for `permission`.
    pub fn has_permission(&self, permission: Permission) -> bool {
        self.permissions.contains(&permission)
    }

    /// Palette label of a command: `<extension name>: <title>`.
    pub fn palette_title(&self, command: &CommandContribution) -> String {
        format!("{}: {}", self.name, command.title)
    }

    fn validate(&mut self, source: &str, path: &Path) -> Result<(), ExtensionError> {
        let fail = |needle: &str, message: String| ExtensionError::Manifest {
            path: path.to_owned(),
            line: line_of(source, needle),
            message,
        };

        if let Some(api) = &self.api {
            check_api(api).map_err(|message| fail(api, message))?;
        }
        check_id(&self.id, "id").map_err(|message| fail(&self.id, message))?;
        if crate::builtin_extension(&self.id).is_some() {
            return Err(fail(
                &self.id,
                format!(
                    "id `{}` is the id of an extension that comes with Vireo; choose another",
                    self.id
                ),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(fail("name =", "`name` must not be empty".into()));
        }
        check_version(&self.version).map_err(|message| fail(&self.version, message))?;

        if let Some(main) = &self.main {
            check_relative(main, "main").map_err(|message| fail(main, message))?;
        }
        for theme in &self.themes {
            check_relative(&theme.path, "theme path")
                .map_err(|message| fail(&theme.path, message))?;
            if !has_extension(&theme.path, "toml") {
                return Err(fail(
                    &theme.path,
                    format!("theme `{}` must be a `.toml` file", theme.path),
                ));
            }
        }
        for theme in &self.icon_themes {
            check_relative(&theme.path, "icon theme path")
                .map_err(|message| fail(&theme.path, message))?;
            if !has_extension(&theme.path, "json") {
                return Err(fail(
                    &theme.path,
                    format!("icon theme `{}` must be a `.json` file", theme.path),
                ));
            }
        }
        for language in &self.languages {
            language
                .validate(&self.language_servers)
                .map_err(|message| fail(&language.name, message))?;
        }
        for server in &self.language_servers {
            for (field, value) in [
                ("language", &server.language),
                ("name", &server.name),
                ("command", &server.command),
            ] {
                if value.trim().is_empty() {
                    return Err(fail(
                        &server.name,
                        format!("language server `{field}` must not be empty"),
                    ));
                }
            }
        }
        if let Some(server) = self.language_servers.first()
            && !self.has_permission(Permission::Process)
        {
            return Err(fail(
                &server.name,
                "language servers run programs, so the extension must list the `process` \
                 permission"
                    .to_owned(),
            ));
        }
        for snippets in &self.snippets {
            check_relative(&snippets.path, "snippets path")
                .map_err(|message| fail(&snippets.path, message))?;
            if !has_extension(&snippets.path, "toml") {
                return Err(fail(
                    &snippets.path,
                    format!("snippets file `{}` must be a `.toml` file", snippets.path),
                ));
            }
            if snippets.language.trim().is_empty() {
                return Err(fail(
                    &snippets.path,
                    format!("the snippets in `{}` need a `language`", snippets.path),
                ));
            }
        }
        self.validate_commands(&fail)?;
        self.validate_views(&fail)?;
        self.validate_pages(&fail)?;
        self.validate_contributions(&fail)?;
        self.validate_automation(&fail)?;
        self.validate_debuggers(&fail)?;
        self.validate_activation(&fail)
    }

    /// Everything that refers to a command or must be unique.
    fn validate_contributions(
        &self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let declared = |command: &str, what: &str| {
            if self.commands.iter().any(|declared| declared.id == command) {
                Ok(())
            } else {
                Err(fail(
                    command,
                    format!("{what} refers to `{command}`, which is not a declared command"),
                ))
            }
        };
        // Where a command of Vireo's own does as well as one the extension declares.
        let runnable = |command: &str, what: &str| {
            if builtin_command(command).is_some() {
                Ok(())
            } else {
                declared(command, what)
            }
        };
        for binding in &self.keybindings {
            check_keystrokes(&binding.key).map_err(|message| fail(&binding.key, message))?;
            runnable(&binding.command, "a key binding")?;
        }
        for menu in &self.menus {
            runnable(&menu.command, "a menu item")?;
        }
        let mut ids = HashSet::new();
        for item in &self.status_items {
            check_id(&item.id, "status item id").map_err(|message| fail(&item.id, message))?;
            if !ids.insert(item.id.as_str()) {
                return Err(fail(
                    &item.id,
                    format!("status item `{}` is declared twice", item.id),
                ));
            }
            if let Some(command) = &item.command {
                runnable(command, "a status item")?;
            }
        }
        let mut keys = HashSet::new();
        for setting in &self.settings {
            if !keys.insert(setting.key.as_str()) {
                return Err(fail(
                    &setting.key,
                    format!("setting `{}` is declared twice", setting.key),
                ));
            }
        }
        let mut seen = HashSet::new();
        for permission in &self.permissions {
            if !seen.insert(permission) {
                return Err(fail(
                    permission.name(),
                    format!("permission `{permission}` is listed twice"),
                ));
            }
        }
        Ok(())
    }

    /// Tasks, test providers and dependencies.
    fn validate_automation(
        &self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let mut names = HashSet::new();
        for task in &self.tasks {
            let name = task.name.as_str();
            if name.trim().is_empty() || task.command.trim().is_empty() {
                return Err(fail(
                    name,
                    "a task needs a non-empty `name` and `command`".to_owned(),
                ));
            }
            if !names.insert(name) {
                return Err(fail(name, format!("task `{name}` is declared twice")));
            }
            if let Some(cwd) = &task.cwd {
                check_relative(cwd, "task folder").map_err(|message| fail(cwd, message))?;
            }
            if let Some(matcher) = &task.problem_matcher
                && !PROBLEM_MATCHERS.contains(&matcher.trim().to_ascii_lowercase().as_str())
            {
                return Err(fail(
                    matcher,
                    format!(
                        "task `{name}` reads its output with `{matcher}`; expected one of `{}`",
                        PROBLEM_MATCHERS.join("`, `")
                    ),
                ));
            }
        }
        if !self.tasks.is_empty() && !self.has_permission(Permission::Process) {
            return Err(fail(
                &self.tasks[0].name,
                "tasks run programs, so the extension must list the `process` permission"
                    .to_owned(),
            ));
        }
        let prefix = format!("{}.", self.id);
        let mut providers = HashSet::new();
        for provider in &self.test_providers {
            let id = provider.id.as_str();
            if id.strip_prefix(&prefix).unwrap_or_default().is_empty() {
                return Err(fail(
                    id,
                    format!(
                        "test provider id `{id}` must start with `{prefix}` and continue after it"
                    ),
                ));
            }
            check_id(id, "test provider id").map_err(|message| fail(id, message))?;
            if provider.name.trim().is_empty() {
                return Err(fail(
                    id,
                    format!("test provider `{id}` needs a non-empty `name`"),
                ));
            }
            if !providers.insert(id) {
                return Err(fail(id, format!("test provider `{id}` is declared twice")));
            }
        }
        let mut required = HashSet::new();
        for dependency in &self.dependencies {
            check_id(dependency, "dependency").map_err(|message| fail(dependency, message))?;
            if *dependency == self.id {
                return Err(fail(
                    dependency,
                    "an extension cannot depend on itself".to_owned(),
                ));
            }
            if !required.insert(dependency.as_str()) {
                return Err(fail(
                    dependency,
                    format!("dependency `{dependency}` is listed twice"),
                ));
            }
        }
        Ok(())
    }

    /// Debuggers: names that are free and unique, a way to reach each adapter, and
    /// configurations that name their own debugger.
    fn validate_debuggers(
        &mut self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let permitted = self.has_permission(Permission::Process);
        let networked = self.has_permission(Permission::Network);
        let mut kinds = HashSet::new();
        for debugger in &mut self.debuggers {
            check_debugger(debugger, permitted, networked, &mut kinds, fail)?;
        }
        Ok(())
    }

    fn validate_commands(
        &self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let prefix = format!("{}.", self.id);
        let mut seen = HashSet::new();
        for command in &self.commands {
            let id = command.id.as_str();
            if builtin_command(id).is_some() {
                return Err(fail(
                    id,
                    format!("`{id}` is the id of a command of Vireo's own; pick another"),
                ));
            }
            let suffix = id.strip_prefix(&prefix).unwrap_or_default();
            if suffix.is_empty() {
                return Err(fail(
                    id,
                    format!("command id `{id}` must start with `{prefix}` and continue after it"),
                ));
            }
            check_id(id, "command id").map_err(|message| fail(id, message))?;
            if command.title.trim().is_empty() {
                return Err(fail(
                    id,
                    format!("command `{id}` needs a non-empty `title`"),
                ));
            }
            if !seen.insert(id) {
                return Err(fail(id, format!("command `{id}` is declared twice")));
            }
        }
        Ok(())
    }

    fn validate_views(
        &self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let prefix = format!("{}.", self.id);
        let mut seen = HashSet::new();
        for view in &self.views {
            let id = view.id.as_str();
            self.validate_tools(view, fail)?;
            if id.strip_prefix(&prefix).unwrap_or_default().is_empty() {
                return Err(fail(
                    id,
                    format!("view id `{id}` must start with `{prefix}` and continue after it"),
                ));
            }
            check_id(id, "view id").map_err(|message| fail(id, message))?;
            if view.title.trim().is_empty() {
                return Err(fail(id, format!("view `{id}` needs a non-empty `title`")));
            }
            if view
                .icon
                .as_deref()
                .is_some_and(|icon| icon.trim().is_empty())
            {
                return Err(fail(id, format!("`icon` of view `{id}` must not be empty")));
            }
            if !seen.insert(id) {
                return Err(fail(id, format!("view `{id}` is declared twice")));
            }
        }
        Ok(())
    }

    /// The pages and the editors that open in them.
    fn validate_pages(
        &self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let prefix = format!("{}.", self.id);
        let mut seen = HashSet::new();
        for page in &self.pages {
            let id = page.id.as_str();
            if id.strip_prefix(&prefix).unwrap_or_default().is_empty() {
                return Err(fail(
                    id,
                    format!("page id `{id}` must start with `{prefix}` and continue after it"),
                ));
            }
            check_id(id, "page id").map_err(|message| fail(id, message))?;
            if page.title.trim().is_empty() {
                return Err(fail(id, format!("page `{id}` needs a non-empty `title`")));
            }
            if page
                .icon
                .as_deref()
                .is_some_and(|icon| icon.trim().is_empty())
            {
                return Err(fail(id, format!("`icon` of page `{id}` must not be empty")));
            }
            if let Some(file) = &page.webview {
                check_relative(file, "webview file").map_err(|message| fail(file, message))?;
                if !has_extension(file, "html") && !has_extension(file, "htm") {
                    return Err(fail(
                        file,
                        format!("webview file `{file}` of page `{id}` must be an `.html` file"),
                    ));
                }
                if !self.has_permission(Permission::Webview) {
                    return Err(fail(
                        file,
                        format!("page `{id}` is a web page, which needs the `webview` permission"),
                    ));
                }
            }
            if !seen.insert(id) || self.views.iter().any(|view| view.id == id) {
                return Err(fail(id, format!("`{id}` is declared twice")));
            }
        }
        let mut editors = HashSet::new();
        for editor in &self.editors {
            let id = editor.id.as_str();
            if id.strip_prefix(&prefix).unwrap_or_default().is_empty() {
                return Err(fail(
                    id,
                    format!("editor id `{id}` must start with `{prefix}` and continue after it"),
                ));
            }
            check_id(id, "editor id").map_err(|message| fail(id, message))?;
            if editor.title.trim().is_empty() {
                return Err(fail(id, format!("editor `{id}` needs a non-empty `title`")));
            }
            if !editors.insert(id) {
                return Err(fail(id, format!("editor `{id}` is declared twice")));
            }
            if !self.pages.iter().any(|page| page.id == editor.page) {
                return Err(fail(
                    &editor.page,
                    format!(
                        "editor `{id}` opens `{}`, which is not a declared page",
                        editor.page
                    ),
                ));
            }
            if editor.patterns.is_empty() {
                return Err(fail(
                    id,
                    format!("editor `{id}` needs at least one pattern, such as `*.board.json`"),
                ));
            }
            for pattern in &editor.patterns {
                if pattern.is_empty()
                    || pattern.contains(['/', '\\'])
                    || globset::Glob::new(pattern).is_err()
                {
                    return Err(fail(
                        pattern,
                        format!(
                            "pattern `{pattern}` of editor `{id}` must be a file name pattern \
                             such as `*.board.json`"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The tools in the header of `view`: each has an icon, a tip and a command that exists.
    fn validate_tools(
        &self,
        view: &ViewContribution,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        let id = view.id.as_str();
        if view.tools.len() > MAX_VIEW_TOOLS {
            return Err(fail(
                id,
                format!("view `{id}` has more than {MAX_VIEW_TOOLS} tools"),
            ));
        }
        for tool in &view.tools {
            for (field, value) in [("icon", &tool.icon), ("tooltip", &tool.tooltip)] {
                if value.trim().is_empty() {
                    return Err(fail(
                        id,
                        format!("a tool of view `{id}` needs a non-empty `{field}`"),
                    ));
                }
            }
            let command = tool.command.as_str();
            if builtin_command(command).is_none()
                && !self.commands.iter().any(|declared| declared.id == command)
            {
                return Err(fail(
                    command,
                    format!(
                        "a tool of view `{id}` refers to `{command}`, which is not a declared command"
                    ),
                ));
            }
        }
        Ok(())
    }

    fn validate_activation(
        &mut self,
        fail: &impl Fn(&str, String) -> ExtensionError,
    ) -> Result<(), ExtensionError> {
        for event in &self.activation {
            if let Activation::OnCommand(id) = event
                && !self.commands.iter().any(|command| &command.id == id)
            {
                return Err(fail(
                    id,
                    format!("activation `{event}` refers to a command that is not declared"),
                ));
            }
            if let Activation::OnView(id) = event
                && !self.views.iter().any(|view| &view.id == id)
            {
                return Err(fail(
                    id,
                    format!("activation `{event}` refers to a view that is not declared"),
                ));
            }
            if let Activation::OnPage(id) = event
                && !self.pages.iter().any(|page| &page.id == id)
            {
                return Err(fail(
                    id,
                    format!("activation `{event}` refers to a page that is not declared"),
                ));
            }
            if let Activation::OnDebug(kind) = event
                && !self.debuggers.iter().any(|debugger| &debugger.kind == kind)
            {
                return Err(fail(
                    kind,
                    format!("activation `{event}` refers to a debugger that is not declared"),
                ));
            }
        }
        if self.activation.is_empty() {
            self.activation = self
                .commands
                .iter()
                .map(|command| Activation::OnCommand(command.id.clone()))
                .chain(
                    self.views
                        .iter()
                        .map(|view| Activation::OnView(view.id.clone())),
                )
                .chain(
                    self.pages
                        .iter()
                        .map(|page| Activation::OnPage(page.id.clone())),
                )
                .chain((!self.test_providers.is_empty()).then_some(Activation::OnTests))
                .chain(
                    self.debuggers
                        .iter()
                        .map(|debugger| Activation::OnDebug(debugger.kind.clone())),
                )
                .collect();
        }
        Ok(())
    }
}

/// Whether `host` of an `address` is this computer: the adapter is then no one else's server.
fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Checks one debugger: a free name, a way to reach the adapter, attributes that are unique and
/// configurations that name their own debugger, which they get when they say nothing.
fn check_debugger(
    debugger: &mut DebuggerContribution,
    permitted: bool,
    networked: bool,
    kinds: &mut HashSet<String>,
    fail: &impl Fn(&str, String) -> ExtensionError,
) -> Result<(), ExtensionError> {
    let kind = debugger.kind.clone();
    let valid = !kind.is_empty()
        && kind
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if !valid {
        return Err(fail(
            &kind,
            format!("debugger type `{kind}` is invalid: use lowercase letters, digits and `-`"),
        ));
    }
    if RESERVED_TYPES.contains(&kind.as_str()) {
        return Err(fail(
            &kind,
            format!("`{kind}` is the name of an adapter of Vireo's own; pick another"),
        ));
    }
    if !kinds.insert(kind.clone()) {
        return Err(fail(&kind, format!("debugger `{kind}` is declared twice")));
    }
    if debugger.label.trim().is_empty() {
        return Err(fail(
            &kind,
            format!("debugger `{kind}` needs a non-empty `label`"),
        ));
    }
    let variants = [&debugger.windows, &debugger.linux, &debugger.macos];
    let programs = std::iter::once(debugger.program.as_ref()).chain(
        variants
            .into_iter()
            .map(|v| v.as_ref().and_then(|v| v.program.as_ref())),
    );
    for program in programs.flatten() {
        check_relative(program, "debugger program").map_err(|message| fail(program, message))?;
    }
    if let Some(address) = &debugger.address
        && address
            .rsplit_once(':')
            .is_none_or(|(host, port)| host.is_empty() || port.parse::<u16>().is_err())
    {
        return Err(fail(
            address,
            format!("`address` of debugger `{kind}` must be `host:port`"),
        ));
    }
    if let Some(address) = &debugger.address
        && !networked
        && address
            .rsplit_once(':')
            .is_some_and(|(host, _)| !is_loopback(host))
    {
        return Err(fail(
            address,
            format!(
                "debugger `{kind}` reaches an adapter on another computer, so the extension \
                 must list the `network` permission"
            ),
        ));
    }
    if !debugger.runs_a_program() && debugger.address.is_none() {
        return Err(fail(
            &kind,
            format!("debugger `{kind}` needs a `program` to start or an `address` to reach"),
        ));
    }
    if debugger.runs_a_program() && !permitted {
        return Err(fail(
            &kind,
            format!(
                "debugger `{kind}` runs a program, so the extension must list the `process` \
                 permission"
            ),
        ));
    }
    check_debugger_contents(debugger, fail)
}

/// The attributes of a debugger are named and told apart, and its configurations name it.
fn check_debugger_contents(
    debugger: &mut DebuggerContribution,
    fail: &impl Fn(&str, String) -> ExtensionError,
) -> Result<(), ExtensionError> {
    let kind = debugger.kind.clone();
    let mut declared = HashSet::new();
    for attribute in &debugger.attributes {
        if attribute.name.trim().is_empty() || attribute.description.trim().is_empty() {
            return Err(fail(
                &kind,
                format!("an attribute of `{kind}` needs a `name` and a `description`"),
            ));
        }
        if !declared.insert(attribute.name.as_str()) {
            return Err(fail(
                &attribute.name,
                format!(
                    "attribute `{}` of `{kind}` is declared twice",
                    attribute.name
                ),
            ));
        }
    }
    for configuration in &mut debugger.configurations {
        let label = configuration.label.clone();
        if label.trim().is_empty() {
            return Err(fail(
                &kind,
                format!("a configuration of `{kind}` needs a non-empty `label`"),
            ));
        }
        let body = &mut configuration.body;
        if body.get("name").and_then(|name| name.as_str()).is_none() {
            return Err(fail(
                &label,
                format!("configuration `{label}` needs a `name` in its body"),
            ));
        }
        let named = body.get("adapter").or_else(|| body.get("type"));
        match named.and_then(|value| value.as_str()) {
            None => {
                body.insert("adapter".to_owned(), kind.clone().into());
            }
            Some(found) if found == kind => {}
            Some(found) => {
                return Err(fail(
                    &label,
                    format!("configuration `{label}` has the `type` `{found}`, not `{kind}`"),
                ));
            }
        }
    }
    Ok(())
}

/// Accepts the supported major version, written `1` or `1.2`.
fn check_api(api: &str) -> Result<(), String> {
    let mut parts = api.split('.');
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let major = parts.next().filter(|part| numeric(part));
    if !major.is_some_and(|_| parts.all(numeric)) {
        return Err(format!(
            "api `{api}` is invalid: write the major version, such as `\"{API_VERSION}\"`"
        ));
    }
    match major.and_then(|major| major.parse::<u32>().ok()) {
        Some(API_VERSION) => Ok(()),
        Some(newer) if newer > API_VERSION => Err(format!(
            "the extension needs api {newer}, but this Vireo supports api {API_VERSION}; \
             update Vireo"
        )),
        _ => Err(format!(
            "the extension targets api `{api}`, which this Vireo no longer supports; it \
             supports api {API_VERSION}"
        )),
    }
}

fn check_id(id: &str, what: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.split('.').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('-')
                && !segment.ends_with('-')
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        });
    if valid {
        Ok(())
    } else {
        Err(format!(
            "{what} `{id}` is invalid: use lowercase letters, digits and `-` in non-empty \
             segments separated by `.` (at most {MAX_ID_LEN} characters)"
        ))
    }
}

fn check_version(version: &str) -> Result<(), String> {
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    let numeric = parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    let pre_ok = pre.is_none_or(|pre| {
        !pre.is_empty()
            && pre
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    });
    if numeric && pre_ok {
        Ok(())
    } else {
        Err(format!(
            "version `{version}` is invalid: expected `major.minor.patch` with an optional `-pre` suffix"
        ))
    }
}

/// Lexical check: no absolute paths, no `..`, `/` as the only separator.
fn check_relative(path: &str, what: &str) -> Result<(), String> {
    let escapes = path.is_empty()
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if escapes {
        Err(format!(
            "{what} `{path}` must be a relative path with `/` separators that stays inside the \
             extension folder"
        ))
    } else {
        Ok(())
    }
}

pub(crate) fn has_extension(path: &str, extension: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

fn line_at(source: &str, offset: usize) -> usize {
    let end = offset.min(source.len());
    source.as_bytes()[..end]
        .split(|&byte| byte == b'\n')
        .count()
}

/// First line mentioning `needle`; validation errors come from values, so
/// this is the closest cheap pointer to them.
pub(crate) fn line_of(source: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    source
        .lines()
        .position(|line| line.contains(needle))
        .map(|index| index + 1)
}
