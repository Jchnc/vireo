//! User settings, read from `settings.json` in the configuration folder.
//!
//! Every key is optional; missing ones keep their defaults, so the file
//! only needs what the user changes. Saving it from the editor applies it.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vireo_editor_view::{Appearance, CursorShape, InlineDiagnostics, LineNumbers, Whitespace};
use vireo_theme::IconThemeRegistry;
use vireo_ui::gpui::{App, Global, Window};
use vireo_webview::route::{LinkPolicy, LocalPolicy};

pub(crate) mod catalogue;
pub(crate) mod comment_tags;
pub(crate) mod document;
mod edit;
pub(crate) mod editorconfig;
pub(crate) mod extension;
pub(crate) mod layers;
pub(crate) mod leaves;
pub(crate) mod ligatures;
mod scan;
pub(crate) mod secrets;

pub(crate) use edit::set_at as set_member;

use comment_tags::CommentTag;
use ligatures::FontLigatures;

const SETTINGS_FILE: &str = layers::FILE_NAME;

/// All settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// How text is edited and drawn.
    pub editor: EditorSettings,
    /// What happens when files are saved.
    pub files: FileSettings,
    /// Which formatter formats files, and how.
    pub format: FormatSettings,
    /// How the window starts.
    pub window: WindowSettings,
    /// The integrated terminal.
    pub terminal: TerminalSettings,
    /// Build, test and script tasks.
    pub tasks: TaskSettings,
    /// Version control.
    pub git: GitSettings,
    /// How the workbench around the editors looks.
    pub workbench: WorkbenchSettings,
    /// The copies of files kept as they are saved, reloaded or restored.
    pub local_history: LocalHistorySettings,
    /// Searching the text of the open folder.
    pub search: SearchSettings,
    /// Looking for newer versions of Vireo.
    pub update: UpdateSettings,
    /// Finding and updating extensions in registries.
    pub gallery: GallerySettings,
    /// Abbreviations that expand into markup and style rules.
    pub emmet: EmmetSettings,
    /// How the HTTP client sends requests.
    pub requests: RequestSettings,
    /// Which folders may run their own code.
    pub security: SecuritySettings,
    /// The settings of extensions, an object for each, see [`extension`].
    pub extensions: serde_json::Map<String, serde_json::Value>,
}

/// How text is edited and drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own in the settings file"
)]
pub struct EditorSettings {
    /// Font family; empty keeps the theme's.
    pub font_family: String,
    /// Font size in points; 0 keeps the theme's.
    pub font_size: f32,
    /// Line height as a multiple of the font size; 0 keeps the theme's.
    pub line_height: f32,
    /// Draw `=>` and `!==` with the ligatures of the font, when it has some: `true`, `false`, or the
    /// OpenType features to turn on, such as `"'calt', 'ss01'"`.
    pub font_ligatures: FontLigatures,
    /// Width of a tab stop and of one indent level.
    pub tab_size: usize,
    /// Indent with spaces rather than tabs.
    pub insert_spaces: bool,
    /// Follow the indentation a file already uses when it is opened.
    pub detect_indentation: bool,
    /// Move pasted code to the indentation of the cursor, in the style of the file.
    pub smart_paste: bool,
    /// Format pasted text, as part of the paste's undo step.
    pub format_on_paste: bool,
    /// Type closing brackets and quotes along with opening ones.
    pub auto_close_brackets: bool,
    /// `on` wraps long lines at the edge of the editor instead of
    /// scrolling sideways.
    pub word_wrap: WordWrap,
    /// Show the path of the file and the symbols around the cursor above
    /// the editor.
    pub breadcrumbs: bool,
    /// `on` shows what language servers infer, such as types and parameter
    /// names, inside the code.
    pub inlay_hints: InlayHints,
    /// The folder PowerShell Editor Services was unpacked to, when it is not in one of the
    /// places looked in; empty looks in them.
    pub powershell_editor_services: String,
    /// `line`, `block` or `underline`.
    pub cursor_style: CursorStyle,
    /// Whether the cursor blinks; off keeps it visible.
    pub cursor_blinking: bool,
    /// `on`, `relative` (distances from the cursor's line) or `off`.
    pub line_numbers: LineNumberStyle,
    /// Which spaces and tabs are drawn as marks: `none`, `boundary`
    /// (tabs, spaces at the ends of lines and runs of several), `selection`
    /// or `all`.
    pub render_whitespace: RenderWhitespace,
    /// Give the line of the cursor a background of its own.
    pub highlight_active_line: bool,
    /// Draw vertical guides at the indentation levels.
    pub indent_guides: bool,
    /// Zoom the text of the editor with the mouse wheel while Ctrl is held.
    pub mouse_wheel_zoom: bool,
    /// Let blocks of code fold away from a chevron beside the line numbers.
    pub folding: bool,
    /// Keep the headers of the blocks around the top line pinned above the
    /// text while scrolling.
    pub sticky_scroll: bool,
    /// How many of those headers show at most, from 1 to 10.
    pub sticky_scroll_max_lines: usize,
    /// Show an overview of the whole file along the right edge of the
    /// editor, which scrolls it.
    pub minimap: bool,
    /// How large the overview is drawn, from 1 to 3 pixels for each
    /// character.
    pub minimap_scale: usize,
    /// Which diagnostics are written after the end of their line: `off`,
    /// `errors`, `warnings` (errors too) or `all`.
    pub inline_diagnostics: InlineDiagnosticStyle,
    /// Tint the line of a diagnostic written after it.
    pub diagnostic_line_highlight: bool,
    /// Show a play button in the gutter beside programs and tests, which
    /// runs them as a task.
    pub run_buttons: bool,
    /// Show a lightbulb in the gutter beside the line of the cursor when the
    /// language server has code actions there, which a click lists.
    pub lightbulb: bool,
    /// Show the signature and documentation of the selected completion in a
    /// panel beside the list; Ctrl+Space toggles it while the list is open.
    pub completion_docs: bool,
    /// Where snippets are listed among the completions: `first`, `inline`
    /// (sorted in with the rest) or `last`.
    pub snippet_suggestions: SnippetSuggestions,
    /// Tint the comments that start with a tag, such as `TODO`, `FIXME` or
    /// `!`, in the color of the tag.
    pub comment_accents: bool,
    /// The tags and how their comments are drawn; each has a `tag`, and a
    /// `color` and the switches `bold`, `italic`, `strikethrough`,
    /// `background` and `list` to differ from a plain one.
    pub comment_tags: Vec<CommentTag>,
    /// List the comments of the tags marked `list`, `TODO` and `FIXME` by
    /// default, of the whole folder under Bookmarks.
    pub todo_tree: bool,
}

/// Where snippets are listed among the completions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetSuggestions {
    /// Above the other completions.
    First,
    /// Sorted in with the other completions.
    #[default]
    Inline,
    /// Below the other completions.
    Last,
}

/// How the cursor is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    /// A thin bar before the character.
    #[default]
    Line,
    /// A box over the character.
    Block,
    /// A bar under the character.
    Underline,
}

/// Which diagnostics are written after their line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineDiagnosticStyle {
    /// None.
    Off,
    /// Errors.
    Errors,
    /// Errors and warnings.
    #[default]
    Warnings,
    /// Everything, down to hints.
    All,
}

/// Which line numbers the gutter shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineNumberStyle {
    /// Each line's number.
    #[default]
    On,
    /// The distance from the cursor's line, which shows its own number.
    Relative,
    /// No numbers; the gutter keeps the marks of changed lines.
    Off,
}

/// Which spaces and tabs are drawn as marks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderWhitespace {
    /// None.
    #[default]
    None,
    /// Tabs, spaces at the ends of lines and runs of several.
    Boundary,
    /// Those inside the selection.
    Selection,
    /// All of them.
    All,
}

/// Whether long lines wrap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordWrap {
    /// Long lines scroll sideways.
    #[default]
    Off,
    /// Long lines wrap at the edge of the editor.
    On,
}

impl WordWrap {
    /// Whether lines wrap.
    pub fn is_on(self) -> bool {
        self == Self::On
    }
}

/// Whether language servers' inlay hints are shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlayHints {
    /// Hints are shown in the code.
    #[default]
    On,
    /// The code is shown as it is.
    Off,
}

impl InlayHints {
    /// Whether hints are shown.
    pub fn is_on(self) -> bool {
        self == Self::On
    }
}

/// What happens when files are saved, and how some kinds of file are shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own in the settings file"
)]
pub struct FileSettings {
    /// `off`, `after_delay` (a while after typing stops),
    /// `on_focus_change` (when the editor or the window loses the focus) or
    /// `on_window_change` (when the window loses the focus).
    pub auto_save: AutoSave,
    /// Seconds after the last edit at which `after_delay` saves, from half a
    /// second to ten minutes.
    pub auto_save_delay: f32,
    /// Remove spaces and tabs at the ends of lines on save.
    pub trim_trailing_whitespace: bool,
    /// End the file with a line break on save.
    pub insert_final_newline: bool,
    /// Format the file before saving it.
    pub format_on_save: bool,
    /// Draw the values in `.env` files as bullets until they are shown.
    pub env_censor: bool,
}

/// Which formatter formats files, and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormatSettings {
    /// Who formats: `auto` (Vireo's own formatter for the kinds of file it has one for, else the
    /// language server, else a formatter an extension registered), `builtin`, `language_server`,
    /// `extension` (the formatter an extension registered for the language), `prettier` or
    /// `biome` (the one the project has installed), or `off`. Set it for a language with a
    /// `"[language]"` block.
    pub formatter: Formatter,
    /// Let `auto` run the `prettier` or `biome` the project has installed, when it has one,
    /// instead of Vireo's own formatter.
    pub prefer_project_tool: bool,
    /// Format as a `.prettierrc`, `biome.json` or `dprint.json` of the project asks, when it has
    /// one, instead of by these settings.
    pub project_config: bool,
    /// The width lines are kept within, where they can be broken.
    pub print_width: usize,
    /// `double` or `single` quotes in JavaScript, TypeScript and CSS.
    pub quote_style: FormatQuotes,
    /// `always` ends JavaScript and TypeScript statements with a semicolon; `as_needed` leaves
    /// out the ones that can be.
    pub semicolons: FormatSemicolons,
    /// `auto` (JavaScript and TypeScript take them everywhere, JSON with comments keeps the ones
    /// it has), `all`, `es5` (not after parameters) or `none`.
    pub trailing_commas: FormatCommas,
}

impl Default for FormatSettings {
    fn default() -> Self {
        Self {
            formatter: Formatter::Auto,
            prefer_project_tool: false,
            project_config: true,
            print_width: 80,
            quote_style: FormatQuotes::Double,
            semicolons: FormatSemicolons::Always,
            trailing_commas: FormatCommas::Auto,
        }
    }
}

/// Who formats a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Formatter {
    /// Vireo's own formatter where it has one, else the language server.
    #[default]
    Auto,
    /// Vireo's own formatter.
    Builtin,
    /// The language server of the file.
    LanguageServer,
    /// The formatter an extension registered for the language.
    Extension,
    /// The `prettier` the project has installed.
    Prettier,
    /// The `biome` the project has installed.
    Biome,
    /// No one.
    Off,
}

/// The quotes of strings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatQuotes {
    /// `"double"`.
    #[default]
    Double,
    /// `'single'`.
    Single,
}

/// Whether statements end with a semicolon.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatSemicolons {
    /// Always.
    #[default]
    Always,
    /// Only where they are needed.
    AsNeeded,
}

/// Trailing commas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatCommas {
    /// What the language does.
    #[default]
    Auto,
    /// Everywhere that allows one.
    All,
    /// Where ES5 allows one.
    Es5,
    /// Nowhere.
    None,
}

impl FormatSettings {
    /// The options of the formatters for a file indented with spaces or tabs, whose tab stops
    /// are `tab_width` columns wide, in a project whose `.editorconfig` allows lines of
    /// `max_line_length`.
    pub fn options(
        &self,
        insert_spaces: bool,
        tab_width: usize,
        max_line_length: Option<usize>,
    ) -> vireo_format::Options {
        use vireo_format::{Indent, Quotes, Semicolons, TrailingCommas};
        vireo_format::Options {
            print_width: max_line_length.unwrap_or(self.print_width),
            indent: if insert_spaces {
                Indent::Spaces(u8::try_from(tab_width.clamp(1, 16)).unwrap_or(4))
            } else {
                Indent::Tabs
            },
            tab_width,
            quotes: match self.quote_style {
                FormatQuotes::Double => Quotes::Double,
                FormatQuotes::Single => Quotes::Single,
            },
            semicolons: match self.semicolons {
                FormatSemicolons::Always => Semicolons::Always,
                FormatSemicolons::AsNeeded => Semicolons::AsNeeded,
            },
            trailing_commas: match self.trailing_commas {
                FormatCommas::Auto => TrailingCommas::Auto,
                FormatCommas::All => TrailingCommas::All,
                FormatCommas::Es5 => TrailingCommas::Es5,
                FormatCommas::None => TrailingCommas::None,
            },
            ..vireo_format::Options::default()
        }
    }
}

/// Seconds after the last edit at which `after_delay` saves, unless the
/// settings say otherwise: long enough to type a word, short enough that a
/// crash loses almost nothing.
pub const AUTO_SAVE_DELAY_DEFAULT: f32 = 1.0;

/// The least and the most seconds `auto_save_delay` may be. Below the least a
/// file would be written between keystrokes; above the most the setting is
/// as good as off.
pub const AUTO_SAVE_DELAY_RANGE: (f32, f32) = (0.5, 600.0);

/// When files save themselves. Whatever the mode, a file that saves itself is
/// written as it is: formatting, the tidying of whitespace and code actions
/// belong to a save the person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSave {
    /// Files save only when asked to.
    Off,
    /// A while after typing stops, as long as `auto_save_delay` says.
    AfterDelay,
    /// When the editor loses the focus to another tab, pane or panel, and when
    /// the window is left.
    OnFocusChange,
    /// When the window is left for another window or program.
    OnWindowChange,
}

/// How the window starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowSettings {
    /// Reopen the windows of the last session, each with its folder and
    /// files, when started without arguments.
    pub restore_session: bool,
    /// How large the whole window is drawn, as a multiple of its usual size.
    pub zoom: f32,
    /// `visible` shows File, Edit and the other menus in the title bar,
    /// `compact` folds them into one button, and `hidden` shows them only
    /// while Alt is pressed.
    pub menu_bar: MenuBarStyle,
    /// Where a folder chosen in a window opens: `default` replaces the folder
    /// of this window, after asking about what is not saved, and `on` opens it
    /// in a new window. The command that opens a folder in a new window does so
    /// whatever this says.
    pub open_folders_in_new_window: OpenFolders,
}

/// Where a folder chosen in a window opens, see
/// [`WindowSettings::open_folders_in_new_window`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenFolders {
    /// In the window, replacing the folder it has. `off`, which said the same
    /// before this was the default, is read as this.
    #[default]
    #[serde(alias = "off")]
    Default,
    /// In a new window.
    On,
}

impl OpenFolders {
    /// Whether a folder opens in a new window.
    pub fn in_new_window(self) -> bool {
        self == Self::On
    }
}

/// How the menus of the window are shown in its title bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuBarStyle {
    /// Every menu has its name in the title bar.
    #[default]
    Visible,
    /// One button opens the menus as a cascade.
    Compact,
    /// Nothing, until Alt brings the menus up.
    Hidden,
}

impl MenuBarStyle {
    /// How the menu bar is drawn in this style.
    pub fn layout(self) -> vireo_ui::menu::Layout {
        match self {
            Self::Visible => vireo_ui::menu::Layout::Full,
            Self::Compact => vireo_ui::menu::Layout::Compact,
            Self::Hidden => vireo_ui::menu::Layout::Hidden,
        }
    }
}

/// The integrated terminal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalSettings {
    /// Font size in points; 0 uses the editor's.
    pub font_size: f32,
    /// Draw the text with the ligatures of the font, when it has some: `true`, `false`, or the
    /// OpenType features to turn on, such as `"'calt', 'ss01'"`.
    pub font_ligatures: FontLigatures,
    /// Program to run in new terminals; empty picks PowerShell (`pwsh`,
    /// else Windows PowerShell) on Windows and `$SHELL` elsewhere.
    pub shell: String,
    /// Arguments for `shell`; empty keeps the ones the default shell gets.
    pub shell_args: Vec<String>,
    /// Lines of output kept above the screen in new terminals.
    pub scrollback: usize,
    /// Copy text to the clipboard as soon as it is selected.
    pub copy_on_select: bool,
    /// `block`, `bar` or `underline`.
    pub cursor_style: TerminalCursorStyle,
    /// `minimal` shows each command as a block with a small prompt, `shell` keeps the prompt
    /// the shell draws.
    pub prompt: TerminalPrompt,
    /// What happens when a program in a terminal asks to put text on the clipboard: `ask` offers
    /// it in a notification that copies on a click, `always` copies it, `never` ignores it.
    pub clipboard_write: TerminalClipboardWrite,
}

/// Build, test and script tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskSettings {
    /// List the tasks the project's manifests describe (Cargo, npm,
    /// Makefile, justfile) beside the ones in `.vireo/tasks.json`.
    pub auto_detect: bool,
    /// Empty a task's terminal before the task runs again.
    pub clear_terminal: bool,
}

impl Default for TaskSettings {
    fn default() -> Self {
        Self {
            auto_detect: true,
            clear_terminal: false,
        }
    }
}

/// Version control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own in the settings file"
)]
pub struct GitSettings {
    /// Fetch from the remote every few minutes, so the status bar and the branch list show what
    /// is new there.
    pub autofetch: bool,
    /// Show who last changed the line at the cursor, as muted text after it.
    pub inline_blame: bool,
    /// Ask before publishing a branch that has no upstream branch yet.
    pub confirm_publish: bool,
    /// Ask before checking out a commit, which detaches `HEAD`.
    pub confirm_checkout: bool,
}

impl Default for GitSettings {
    fn default() -> Self {
        Self {
            autofetch: true,
            inline_blame: true,
            confirm_publish: true,
            confirm_checkout: true,
        }
    }
}

/// The copies of files kept as they are saved, reloaded or restored, which
/// the history of a file lists whether or not git knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocalHistorySettings {
    /// Keep a copy of a file before a save, a reload or a restore replaces it.
    pub enabled: bool,
    /// Copies kept of each file; the oldest go first.
    pub max_entries: usize,
    /// Largest file, in kilobytes, that is copied; bigger ones are skipped.
    pub max_file_size_kb: usize,
    /// Days a copy is kept.
    pub max_age_days: usize,
}

impl Default for LocalHistorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: 50,
            max_file_size_kb: 1024,
            max_age_days: 30,
        }
    }
}

/// Searching the text of the open folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchSettings {
    /// Keep an index of the text of the folder in memory, so a search opens
    /// only the files that can match. Results are the same with or without it.
    pub index: bool,
    /// Most text, in megabytes, that is indexed; files past it are searched
    /// without the index. The index takes about half of this in memory.
    pub index_max_size_mb: usize,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            index: true,
            index_max_size_mb: 256,
        }
    }
}

impl SearchSettings {
    /// What the index may hold, or `None` when it is turned off.
    pub fn index_limits(&self) -> Option<vireo_search::IndexLimits> {
        self.index.then(|| vireo_search::IndexLimits {
            max_total_bytes: u64::try_from(self.index_max_size_mb)
                .unwrap_or(u64::MAX)
                .saturating_mul(1 << 20),
            ..vireo_search::IndexLimits::default()
        })
    }
}

/// How the HTTP client sends requests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RequestSettings {
    /// How many seconds a request may take, its redirects and its body included.
    pub timeout_seconds: usize,
    /// Follow redirects; a request's own `# @no-redirect` wins.
    pub follow_redirects: bool,
    /// `system` for the proxy the environment names, `none` for no proxy, or the address of one,
    /// such as `http://localhost:8080`.
    pub proxy: String,
    /// Check the certificate of a server over TLS.
    pub verify_tls: bool,
    /// Files of certificate authorities to trust besides those of the system, separated by `;`.
    pub ca_certificates: String,
}

impl Default for RequestSettings {
    fn default() -> Self {
        Self {
            timeout_seconds: 30,
            follow_redirects: true,
            proxy: "system".to_owned(),
            verify_tls: true,
            ca_certificates: String::new(),
        }
    }
}

impl RequestSettings {
    /// How the engine goes about a request, as these settings say.
    pub fn options(&self) -> vireo_chirp::Options {
        let proxy = match self.proxy.trim() {
            "" | "system" => vireo_chirp::ProxyMode::Environment,
            "none" | "direct" => vireo_chirp::ProxyMode::Direct,
            // The password of the address is in the keychain, not in the file.
            address => vireo_chirp::ProxyMode::Url(secrets::reveal(address)),
        };
        vireo_chirp::Options {
            timeout: std::time::Duration::from_secs(self.timeout_seconds.max(1) as u64),
            follow_redirects: self.follow_redirects,
            proxy,
            verify_tls: self.verify_tls,
            ca_files: self
                .ca_certificates
                .split(';')
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .collect(),
            ..vireo_chirp::Options::default()
        }
    }
}

/// Which folders may run their own code, see [`crate::trust`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecuritySettings {
    /// Keep a folder that was not trusted restricted: what would run its code stays off. Off,
    /// every folder is trusted.
    pub workspace_trust: bool,
    /// The folders that were trusted, as absolute paths; each covers the folders inside it.
    pub trusted_folders: Vec<String>,
    /// The folders whose bar was answered with Keep Restricted, which stay restricted and are not
    /// asked about again.
    pub kept_restricted: Vec<String>,
}

impl Default for SecuritySettings {
    fn default() -> Self {
        Self {
            workspace_trust: true,
            trusted_folders: Vec::new(),
            kept_restricted: Vec::new(),
        }
    }
}

/// Looking for newer versions of Vireo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateSettings {
    /// Which releases to hear about: `stable`, `preview` (pre-releases too)
    /// or `none`, which never looks for updates.
    pub channel: vireo_update::Channel,
    /// The address of the feed that lists the releases; empty uses the one
    /// built into Vireo, if it has one.
    pub feed_url: String,
}

/// Registries of extensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GallerySettings {
    /// Addresses of registries to browse besides the starters built into
    /// Vireo, separated by `;`: a link to an `index.json`, or a folder.
    pub registries: String,
    /// Look for newer versions of installed extensions once a day. Nothing is
    /// fetched until the Extensions view is opened or this is on.
    pub check_updates: bool,
}

impl Default for GallerySettings {
    fn default() -> Self {
        Self {
            registries: String::new(),
            check_updates: true,
        }
    }
}

/// Abbreviations that expand into markup and style rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EmmetSettings {
    /// Offer abbreviations in the completion list and expand them.
    pub enabled: bool,
    /// Expand the abbreviation before the cursor when Tab is pressed.
    pub trigger_on_tab: bool,
    /// Languages read as a syntax besides the ones that are known, each written
    /// `language=syntax`, such as `Handlebars=html`. The syntax is one of `html`, `xml`,
    /// `jsx`, `css`, `scss`, `sass` or `less`; the language is named as in the status bar.
    pub languages: Vec<String>,
}

impl Default for EmmetSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_on_tab: true,
            languages: Vec::new(),
        }
    }
}

impl EmmetSettings {
    /// The settings as the engine reads them. A language written in a way that is not
    /// understood is left out.
    #[must_use]
    pub fn config(&self) -> vireo_emmet::Config {
        let languages = self
            .languages
            .iter()
            .filter_map(|entry| {
                let (language, syntax) = entry.split_once('=')?;
                let syntax = vireo_emmet::Syntax::from_name(syntax.trim())?;
                let language = language.trim();
                (!language.is_empty()).then(|| (language.to_owned(), syntax))
            })
            .collect();
        vireo_emmet::Config {
            enabled: self.enabled,
            trigger_on_tab: self.trigger_on_tab,
            languages,
        }
    }
}

/// How the workbench around the editors looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own in the settings file"
)]
pub struct WorkbenchSettings {
    /// `compact`, `pills` or `classic`.
    pub tab_style: TabStyle,
    /// `top` or `side`.
    pub tab_position: TabPosition,
    /// `fit`, `fixed` or `shrink`: how wide the tabs of a strip are.
    pub tab_sizing: TabSizing,
    /// How wide every tab is, in pixels, with `tab_sizing` set to `fixed`.
    pub tab_fixed_width: usize,
    /// The least a tab shrinks to, in pixels, with `tab_sizing` set to `shrink`.
    pub tab_min_width: usize,
    /// `scroll` or `wrap`: what a strip does with tabs that do not fit.
    pub tab_overflow: TabOverflow,
    /// `compact` or `normal`: whether a pinned tab shows its icon alone or its name too.
    pub pinned_tab_size: PinnedTabSize,
    /// Switch the views of the sidebar from a slim rail down the left edge of
    /// the window; off, the switcher sits in the sidebar's header instead.
    pub view_rail: bool,
    /// Draw thin guide lines down the trees of the sidebar, one for each
    /// level, that show which rows belong to which folder.
    pub tree_lines: bool,
    /// `auto` or `always`.
    pub scrollbars: Scrollbars,
    /// Draw files with an icon and a color for their language, rather than
    /// with one generic icon.
    pub file_icons: bool,
    /// The name of the icon theme that picks the icons of files and
    /// folders; the default is used when none has this name.
    pub icon_theme: String,
    /// Hold still instead of animating: `system` follows the operating system, `on` reduces
    /// motion and `off` allows it.
    pub reduce_motion: ReduceMotion,
    /// The color that tells the window apart from the others: a hex code such as `#5b8def`,
    /// `auto` to derive one from the repository's remote or the folder's name, or empty for
    /// none. A folder's own settings file sets it, which shares the color with the folder.
    pub accent_color: String,
    /// `subtle` or `bold`: how much of the window the accent color marks.
    pub accent_intensity: AccentIntensity,
    /// Where a link opens: `ask`, `vireo` or `system`.
    pub open_links: LinkPolicy,
    /// Where a link to this computer, such as `localhost`, opens: `same`,
    /// `ask`, `vireo` or `system`.
    pub open_local_links: LocalPolicy,
    /// Offer to open a development server in the browser when a terminal
    /// prints its address.
    pub detect_dev_servers: bool,
    /// Reload the browser tabs when a file of the folder changes.
    pub browser_live_reload: bool,
    /// The devices saved for the browser's responsive mode, each with a `name`, a `width` and
    /// a `height` in CSS pixels, and optionally a `scale` (device pixels to a CSS pixel) and
    /// whether it has `touch`. Saved from the responsive bar, and listed in the device picker.
    pub browser_devices: Vec<vireo_webview::device::Saved>,
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            tab_style: TabStyle::default(),
            tab_position: TabPosition::default(),
            tab_sizing: TabSizing::default(),
            tab_fixed_width: TAB_FIXED_WIDTH_DEFAULT,
            tab_min_width: TAB_MIN_WIDTH_DEFAULT,
            tab_overflow: TabOverflow::default(),
            pinned_tab_size: PinnedTabSize::default(),
            view_rail: true,
            tree_lines: true,
            scrollbars: Scrollbars::default(),
            file_icons: true,
            icon_theme: IconThemeRegistry::DEFAULT.to_owned(),
            reduce_motion: ReduceMotion::default(),
            accent_color: String::new(),
            accent_intensity: AccentIntensity::default(),
            open_links: LinkPolicy::default(),
            open_local_links: LocalPolicy::default(),
            detect_dev_servers: true,
            browser_live_reload: false,
            browser_devices: Vec::new(),
        }
    }
}

/// How much of the window the accent color marks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentIntensity {
    /// A dot beside the folder's name, the mark of the view showing and a hairline border
    /// around the window.
    #[default]
    Subtle,
    /// Those, with the border twice as thick.
    Bold,
}

impl AccentIntensity {
    /// How thick the accent's border around the window is, in device pixels.
    pub const fn border_width(self) -> u8 {
        match self {
            Self::Subtle => 1,
            Self::Bold => 2,
        }
    }
}

/// How the tabs of the editors are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabStyle {
    /// Low flat tabs: the selected one merges with the editor below, the
    /// rest are muted text; tab groups are underlined.
    Compact,
    /// Small rounded pills on a calm strip; tab groups are tinted capsules.
    #[default]
    Pills,
    /// Flat tabs side by side with separators; tab groups are underlined.
    Classic,
}

/// How wide the tabs of a strip are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabSizing {
    /// As wide as the name.
    #[default]
    Fit,
    /// All the same width, with names that do not fit cut off by an ellipsis.
    Fixed,
    /// As wide as the name until the row is full, then all narrower, evenly, down to a least
    /// width; only then does the row overflow.
    Shrink,
}

/// What a strip of tabs does with the tabs that do not fit its width.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabOverflow {
    /// The strip scrolls sideways.
    #[default]
    Scroll,
    /// The tabs go on in more rows, and the strip grows to hold them.
    Wrap,
}

/// How much of a pinned tab is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinnedTabSize {
    /// The icon alone, which the name is a tip on.
    #[default]
    Compact,
    /// The icon and the name, with a pin where the close button would be.
    Normal,
}

/// The widths a tab can be given with `tab_sizing` set to `fixed`, in pixels, and what it is
/// without a choice.
pub const TAB_FIXED_WIDTH: std::ops::RangeInclusive<usize> = 60..=240;
/// The default of `tab_fixed_width`.
pub const TAB_FIXED_WIDTH_DEFAULT: usize = 160;
/// The least widths a tab can shrink to with `tab_sizing` set to `shrink`, in pixels.
pub const TAB_MIN_WIDTH: std::ops::RangeInclusive<usize> = 44..=160;
/// The default of `tab_min_width`.
pub const TAB_MIN_WIDTH_DEFAULT: usize = 80;

/// Where the tabs of an editor group are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabPosition {
    /// A strip along the top of the group.
    #[default]
    Top,
    /// A list down the left side of the group.
    Side,
}

/// Whether the interface holds still instead of animating.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReduceMotion {
    /// As the operating system's setting for animations says.
    #[default]
    System,
    /// Hold still: switches jump to their new state, loading indicators stop and what
    /// appears does so at once.
    On,
    /// Animate, whatever the system says.
    Off,
}

impl ReduceMotion {
    /// What decides whether the application reduces motion.
    pub fn preference(self) -> vireo_ui::motion::Preference {
        match self {
            Self::System => vireo_ui::motion::Preference::System,
            Self::On => vireo_ui::motion::Preference::Reduce,
            Self::Off => vireo_ui::motion::Preference::Allow,
        }
    }
}

/// An earlier version had a switch: `true` reads as `on` and `false` as `off`.
impl<'de> Deserialize<'de> for ReduceMotion {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Word {
            System,
            On,
            Off,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Switch(bool),
            Word(Word),
        }
        Ok(match Written::deserialize(deserializer)? {
            Written::Switch(true) | Written::Word(Word::On) => Self::On,
            Written::Switch(false) | Written::Word(Word::Off) => Self::Off,
            Written::Word(Word::System) => Self::System,
        })
    }
}

/// When the scrollbars of the lists and panels show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scrollbars {
    /// As the system does: out of the way until the pointer is over the
    /// area or it scrolls.
    #[default]
    Auto,
    /// Always in view while there is more to scroll.
    Always,
}

/// How the menu bar is shown in the title bar, as set.
pub fn menu_bar_style(cx: &App) -> MenuBarStyle {
    cx.try_global::<Settings>()
        .map(|settings| settings.window.menu_bar)
        .unwrap_or_default()
}

/// The tab style in effect.
pub fn tab_style(cx: &App) -> TabStyle {
    cx.try_global::<Settings>()
        .map(|settings| settings.workbench.tab_style)
        .unwrap_or_default()
}

/// Where the tabs are in effect.
pub fn tab_position(cx: &App) -> TabPosition {
    cx.try_global::<Settings>()
        .map(|settings| settings.workbench.tab_position)
        .unwrap_or_default()
}

/// How the tabs of a strip are sized in effect, with the width of every tab of the `fixed` kind
/// and the least width of the `shrink` kind, in pixels, each within what is allowed.
pub fn tab_widths(cx: &App) -> (TabSizing, f32, f32) {
    let settings = cx
        .try_global::<Settings>()
        .map(|settings| settings.workbench.clone())
        .unwrap_or_default();
    (
        settings.tab_sizing,
        clamped_width(settings.tab_fixed_width, &TAB_FIXED_WIDTH),
        clamped_width(settings.tab_min_width, &TAB_MIN_WIDTH),
    )
}

/// What a strip does with the tabs that do not fit in effect.
pub fn tab_overflow(cx: &App) -> TabOverflow {
    cx.try_global::<Settings>()
        .map(|settings| settings.workbench.tab_overflow)
        .unwrap_or_default()
}

/// How much of a pinned tab is drawn, in effect.
pub fn pinned_tab_size(cx: &App) -> PinnedTabSize {
    cx.try_global::<Settings>()
        .map(|settings| settings.workbench.pinned_tab_size)
        .unwrap_or_default()
}

/// `width` kept within `range`, as the pixels a strip is laid out in.
#[expect(
    clippy::cast_precision_loss,
    reason = "widths are a few hundred pixels at most"
)]
fn clamped_width(width: usize, range: &std::ops::RangeInclusive<usize>) -> f32 {
    width.clamp(*range.start(), *range.end()) as f32
}

/// Whether the views of the sidebar are switched from a rail along the
/// window's left edge, rather than from the sidebar's header.
pub fn view_rail(cx: &App) -> bool {
    cx.try_global::<Settings>()
        .is_none_or(|settings| settings.workbench.view_rail)
}

/// Whether the trees of the sidebar are drawn with guide lines down their
/// levels.
pub fn tree_lines(cx: &App) -> bool {
    cx.try_global::<Settings>()
        .is_none_or(|settings| settings.workbench.tree_lines)
}

/// Whether files are drawn with an icon of their language.
pub fn file_icons(cx: &App) -> bool {
    cx.try_global::<Settings>()
        .is_none_or(|settings| settings.workbench.file_icons)
}

/// How the terminal's cursor is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCursorStyle {
    /// A filled cell.
    #[default]
    Block,
    /// A vertical line at the left of the cell.
    Bar,
    /// A line under the cell.
    Underline,
}

impl TerminalCursorStyle {
    /// The shape the terminal emulator knows it by.
    pub fn shape(self) -> vireo_terminal::CursorShape {
        match self {
            Self::Block => vireo_terminal::CursorShape::Block,
            Self::Bar => vireo_terminal::CursorShape::Beam,
            Self::Underline => vireo_terminal::CursorShape::Underline,
        }
    }
}

/// How the terminal draws the prompt of a command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalPrompt {
    /// A small `›` below the folder and branch of the command.
    #[default]
    Minimal,
    /// The prompt of the shell, as the shell draws it.
    Shell,
}

impl TerminalPrompt {
    /// The style the terminal asks the shell integration for.
    pub fn style(self) -> vireo_terminal::PromptStyle {
        match self {
            Self::Minimal => vireo_terminal::PromptStyle::Minimal,
            Self::Shell => vireo_terminal::PromptStyle::Shell,
        }
    }
}

/// Whether a program in a terminal may put text on the clipboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalClipboardWrite {
    /// A notification offers the text, and copies it when the button is pressed.
    #[default]
    Ask,
    /// The text is copied as soon as the program asks.
    Always,
    /// The request is ignored.
    Never,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_size: 0.0,
            font_ligatures: FontLigatures::Enabled(true),
            shell: String::new(),
            shell_args: Vec::new(),
            scrollback: vireo_terminal::TerminalOptions::default().scrollback,
            copy_on_select: false,
            cursor_style: TerminalCursorStyle::Block,
            prompt: TerminalPrompt::Minimal,
            clipboard_write: TerminalClipboardWrite::Ask,
        }
    }
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_size: 0.0,
            line_height: 0.0,
            font_ligatures: FontLigatures::Enabled(true),
            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            smart_paste: true,
            format_on_paste: false,
            auto_close_brackets: true,
            word_wrap: WordWrap::Off,
            breadcrumbs: true,
            inlay_hints: InlayHints::On,
            powershell_editor_services: String::new(),
            cursor_style: CursorStyle::Line,
            cursor_blinking: true,
            line_numbers: LineNumberStyle::On,
            render_whitespace: RenderWhitespace::None,
            highlight_active_line: true,
            indent_guides: true,
            mouse_wheel_zoom: true,
            folding: true,
            sticky_scroll: false,
            sticky_scroll_max_lines: 5,
            minimap: false,
            minimap_scale: 1,
            inline_diagnostics: InlineDiagnosticStyle::Warnings,
            diagnostic_line_highlight: true,
            run_buttons: true,
            lightbulb: true,
            completion_docs: true,
            snippet_suggestions: SnippetSuggestions::Inline,
            comment_accents: true,
            comment_tags: comment_tags::default_tags(),
            todo_tree: true,
        }
    }
}

impl EditorSettings {
    /// How editors look with these settings.
    pub fn appearance(&self) -> Appearance {
        Appearance {
            cursor_shape: match self.cursor_style {
                CursorStyle::Line => CursorShape::Line,
                CursorStyle::Block => CursorShape::Block,
                CursorStyle::Underline => CursorShape::Underline,
            },
            cursor_blinking: self.cursor_blinking,
            line_numbers: match self.line_numbers {
                LineNumberStyle::On => LineNumbers::On,
                LineNumberStyle::Relative => LineNumbers::Relative,
                LineNumberStyle::Off => LineNumbers::Off,
            },
            render_whitespace: match self.render_whitespace {
                RenderWhitespace::None => Whitespace::Off,
                RenderWhitespace::Boundary => Whitespace::Boundary,
                RenderWhitespace::Selection => Whitespace::Selection,
                RenderWhitespace::All => Whitespace::All,
            },
            highlight_active_line: self.highlight_active_line,
            indent_guides: self.indent_guides,
            folding: self.folding,
            mouse_wheel_zoom: self.mouse_wheel_zoom,
            sticky_scroll: self.sticky_scroll,
            sticky_max_lines: self.sticky_scroll_max_lines.clamp(1, 10),
            minimap: self.minimap,
            minimap_scale: self.minimap_scale.clamp(1, 3),
            inline_diagnostics: match self.inline_diagnostics {
                InlineDiagnosticStyle::Off => InlineDiagnostics::Off,
                InlineDiagnosticStyle::Errors => InlineDiagnostics::Errors,
                InlineDiagnosticStyle::Warnings => InlineDiagnostics::Warnings,
                InlineDiagnosticStyle::All => InlineDiagnostics::All,
            },
            diagnostic_line_highlight: self.diagnostic_line_highlight,
            run_buttons: self.run_buttons,
            lightbulb: self.lightbulb,
            completion_docs: self.completion_docs,
        }
    }
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            auto_save: AutoSave::Off,
            auto_save_delay: AUTO_SAVE_DELAY_DEFAULT,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            format_on_save: false,
            env_censor: true,
        }
    }
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            restore_session: true,
            zoom: 1.0,
            menu_bar: MenuBarStyle::default(),
            open_folders_in_new_window: OpenFolders::default(),
        }
    }
}

impl Global for Settings {}

/// Where the settings file lives.
pub fn settings_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(SETTINGS_FILE))
}

impl Settings {
    /// Parses the text of a user's settings file. Comments, trailing commas, a
    /// byte order mark and dotted keys are fine, a key that is not right is
    /// left out, and so are the `"[language]"` blocks, which only apply to the
    /// editors of a language. The error is for a file that is not JSON, and
    /// names the line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let analysis = layers::analyze(text, layers::Origin::User);
        match analysis.error() {
            Some(error) => Err(error),
            None => Ok(analysis.layer.settings()),
        }
    }

    /// The defaults as a file to start editing from.
    pub fn default_file() -> String {
        serde_json::to_string_pretty(&Self::default()).unwrap_or_default() + "\n"
    }

    /// Makes these the user's settings, which every window starts from, and
    /// applies what takes effect application-wide.
    pub fn apply(&self, cx: &mut App) {
        let before = vireo_ui::zoom::factor();
        if (vireo_ui::zoom::set(self.window.zoom) - before).abs() > f32::EPSILON {
            // The interface shows at the new size.
            vireo_ui::set_zoom(self.window.zoom, cx);
        }
        let overrides = self.font_overrides();
        if cx.try_global::<vireo_ui::FontOverrides>() != Some(&overrides) {
            vireo_ui::set_font_overrides(overrides, cx);
        }
        crate::file_icons::choose_theme(&self.workbench.icon_theme, cx);
        vireo_ui::motion::prefer(self.workbench.reduce_motion.preference(), cx);
        vireo_ui::show_scrollbars_always(self.workbench.scrollbars == Scrollbars::Always, cx);
        let trust = crate::trust::Trust::from_settings(&self.security);
        if cx.try_global::<crate::trust::Trust>() != Some(&trust) {
            // Git is run without a repository's hooks and programs in the folders that are not
            // trusted, wherever in Vireo it is run from.
            let decision = trust.clone();
            vireo_git::restrict_where(move |folder| !decision.standing(folder).is_trusted());
            if let Some(config) = vireo_platform::config_dir() {
                vireo_git::keep_empty_hooks_in(config.join("cache"));
            }
            cx.set_global(trust);
        }
        cx.set_global(self.clone());
    }

    /// The fonts these settings ask for, on top of the theme's. Zooming the text with the wheel
    /// is not among them: it belongs to a window and outlasts a change of the settings.
    pub fn font_overrides(&self) -> vireo_ui::FontOverrides {
        let editor = &self.editor;
        vireo_ui::FontOverrides {
            editor_family: (!editor.font_family.trim().is_empty())
                .then(|| editor.font_family.trim().to_owned()),
            editor_size: (editor.font_size > 0.0).then_some(editor.font_size),
            editor_line_height: (editor.line_height > 0.0).then_some(editor.line_height),
            editor_features: Some(editor.font_ligatures.features())
                .filter(|features| !features.tag_value_list().is_empty()),
            ui_size: None,
            editor_size_offset: 0.0,
        }
    }

    /// Has the editors of `window` draw their text in the fonts these settings ask for. The
    /// theme is not touched, so another window keeps the fonts of its own settings.
    pub fn apply_fonts(&self, window: &mut Window, cx: &mut App) {
        let overrides = vireo_ui::FontOverrides {
            editor_size_offset: vireo_ui::editor_font_offset(window, cx),
            ..self.font_overrides()
        };
        vireo_ui::set_window_fonts(overrides, window, cx);
    }
}

/// The user's settings in effect: the application's own and what every
/// window starts from. A window's settings are those of its workspace,
/// which a folder may change.
pub fn settings(cx: &App) -> Settings {
    cx.try_global::<Settings>().cloned().unwrap_or_default()
}

/// The terminal settings of the user's, which name the shell.
pub fn terminal_settings(cx: &App) -> TerminalSettings {
    cx.try_global::<Settings>()
        .map(|settings| settings.terminal.clone())
        .unwrap_or_default()
}

/// Indentation a text already uses, judged from its indented lines:
/// `(insert_spaces, tab_size)`, or `None` when none tells. One indented line
/// is enough: a short file that steps in once by two spaces is indented by
/// two, and the settings' width would contradict what it shows.
pub fn detect_indentation(text: &str) -> Option<(bool, usize)> {
    let mut tabs = 0_usize;
    let mut spaces = 0_usize;
    let mut widths = [0_usize; 9];
    let mut previous = 0_usize;
    for line in text.lines().take(2000) {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent > 0 {
            spaces += 1;
        }
        // The step between consecutive indent levels reveals the width.
        let step = indent.abs_diff(previous);
        if (2..=8).contains(&step) {
            widths[step] += 1;
        }
        previous = indent;
    }
    if tabs + spaces == 0 {
        return None;
    }
    if tabs > spaces {
        return Some((false, 4));
    }
    let width = (2..=8).max_by_key(|&width| (widths[width], width == 4))?;
    (widths[width] > 0).then_some((true, width))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_settings_become_the_options_of_the_formatters() {
        use vireo_format::{Indent, Quotes, Semicolons, TrailingCommas};
        let settings = Settings::parse(
            r#"{ "format": { "print_width": 100, "quote_style": "single",
                "semicolons": "as_needed", "trailing_commas": "es5" } }"#,
        )
        .expect("valid");
        let options = settings.format.options(true, 2, None);
        assert_eq!(options.print_width, 100);
        assert_eq!(options.indent, Indent::Spaces(2));
        assert_eq!(options.quotes, Quotes::Single);
        assert_eq!(options.semicolons, Semicolons::AsNeeded);
        assert_eq!(options.trailing_commas, TrailingCommas::Es5);
        // Tabs indent when the file does, and `.editorconfig` sets the width.
        let options = settings.format.options(false, 8, Some(72));
        assert_eq!(options.indent, Indent::Tabs);
        assert_eq!(options.tab_width, 8);
        assert_eq!(options.print_width, 72);
        let defaults = Settings::default().format;
        assert_eq!(defaults.formatter, Formatter::Auto);
        assert!(defaults.project_config && !defaults.prefer_project_tool);
    }

    #[test]
    fn partial_files_keep_defaults() {
        let settings = Settings::parse(r#"{ "editor": { "tab_size": 2 } }"#).expect("valid");
        assert_eq!(settings.editor.tab_size, 2);
        assert!(settings.editor.insert_spaces);
        assert_eq!(settings.files.auto_save, AutoSave::Off);
        assert!(settings.window.restore_session);
        assert!(settings.editor.breadcrumbs);
        let hidden = Settings::parse(r#"{ "editor": { "breadcrumbs": false } }"#).expect("valid");
        assert!(!hidden.editor.breadcrumbs);
    }

    #[test]
    fn a_folder_opens_in_a_new_window_as_the_setting_says() {
        // By default a folder takes the place of the one the window has.
        assert!(!OpenFolders::Default.in_new_window());
        assert!(OpenFolders::On.in_new_window());
        assert_eq!(
            Settings::default().window.open_folders_in_new_window,
            OpenFolders::Default
        );
        let on = Settings::parse(r#"{ "window": { "open_folders_in_new_window": "on" } }"#)
            .expect("valid");
        assert_eq!(on.window.open_folders_in_new_window, OpenFolders::On);
        // The value that meant replacing the folder before it was the default still does.
        let off = Settings::parse(r#"{ "window": { "open_folders_in_new_window": "off" } }"#)
            .expect("valid");
        assert_eq!(off.window.open_folders_in_new_window, OpenFolders::Default);
    }

    #[test]
    fn env_values_are_hidden_unless_the_setting_says_otherwise() {
        assert!(Settings::default().files.env_censor);
        let shown = Settings::parse(r#"{ "files": { "env_censor": false } }"#).expect("valid");
        assert!(!shown.files.env_censor);
        assert_eq!(shown.files.auto_save, AutoSave::Off);
    }

    #[test]
    fn a_byte_order_mark_is_ignored() {
        let text = "\u{feff}{ \"editor\": { \"tab_size\": 2 } }";
        let settings = Settings::parse(text).expect("valid");
        assert_eq!(settings.editor.tab_size, 2);
    }

    /// Whether the settings file `text` has a key that is left out.
    fn rejected(text: &str) -> bool {
        layers::analyze(text, layers::Origin::User).ignored() > 0
    }

    #[test]
    fn unknown_keys_are_left_out_and_reported_without_losing_the_file() {
        let text = r#"{ "editor": { "tab_sise": 2, "word_wrap": "on" } }"#;
        let analysis = layers::analyze(text, layers::Origin::User);
        assert!(analysis.problems[0].message.contains("tab_sise"));
        let settings = Settings::parse(text).expect("only a key is wrong");
        assert!(settings.editor.word_wrap.is_on());
        assert_eq!(settings.editor.tab_size, 4);
        assert!(Settings::parse(r#"{ "files": { "auto_save": "after_delay" } }"#).is_ok());
        // A file that is not JSON is the one mistake that loses the file.
        assert!(Settings::parse(r#"{ "editor": { "tab_size": } }"#).is_err());
    }

    #[test]
    fn auto_save_has_four_modes_and_a_delay_of_a_second_unless_set() {
        let defaults = Settings::default().files;
        assert_eq!(defaults.auto_save, AutoSave::Off);
        assert!((defaults.auto_save_delay - 1.0).abs() < f32::EPSILON);
        for (name, mode) in [
            ("off", AutoSave::Off),
            ("after_delay", AutoSave::AfterDelay),
            ("on_focus_change", AutoSave::OnFocusChange),
            ("on_window_change", AutoSave::OnWindowChange),
        ] {
            let text = format!(r#"{{ "files": {{ "auto_save": "{name}" }} }}"#);
            let settings = Settings::parse(&text).expect("valid");
            assert_eq!(settings.files.auto_save, mode, "{name}");
        }
        let slow = Settings::parse(r#"{ "files": { "auto_save_delay": 2.5 } }"#).expect("valid");
        assert!((slow.files.auto_save_delay - 2.5).abs() < f32::EPSILON);
        // A whole number is a number of seconds too.
        let whole = Settings::parse(r#"{ "files": { "auto_save_delay": 30 } }"#).expect("valid");
        assert!((whole.files.auto_save_delay - 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn smart_paste_is_on_unless_turned_off() {
        assert!(Settings::default().editor.smart_paste);
        let off = Settings::parse(r#"{ "editor": { "smart_paste": false } }"#).expect("valid");
        assert!(!off.editor.smart_paste);
        assert!(!Settings::default().editor.format_on_paste);
        let formatted =
            Settings::parse(r#"{ "editor": { "format_on_paste": true } }"#).expect("valid");
        assert!(formatted.editor.format_on_paste);
        assert!(rejected(r#"{ "editor": { "smart_paste": "off" } }"#));
    }

    #[test]
    fn inlay_hints_are_on_unless_turned_off() {
        assert!(Settings::default().editor.inlay_hints.is_on());
        let off = Settings::parse(r#"{ "editor": { "inlay_hints": "off" } }"#).expect("valid");
        assert!(!off.editor.inlay_hints.is_on());
        assert!(rejected(r#"{ "editor": { "inlay_hints": "maybe" } }"#));
    }

    #[test]
    fn appearance_keys_default_to_the_current_look() {
        let defaults = Settings::default().editor;
        assert_eq!(defaults.appearance(), Appearance::default());
        let mut tuned = Settings::parse(
            r#"{ "editor": {
                "cursor_style": "block",
                "cursor_blinking": false,
                "line_numbers": "relative",
                "render_whitespace": "boundary",
                "highlight_active_line": false,
                "indent_guides": false,
                "folding": false,
                "sticky_scroll": true,
                "minimap": true,
                "inline_diagnostics": "all",
                "diagnostic_line_highlight": false,
                "run_buttons": false,
                "lightbulb": false,
                "completion_docs": false,
                "mouse_wheel_zoom": false
            } }"#,
        )
        .expect("valid")
        .editor;
        // A file does not take values out of range, but a menu or a button might set them.
        tuned.sticky_scroll_max_lines = 99;
        tuned.minimap_scale = 9;
        let tuned = tuned.appearance();
        assert_eq!(
            tuned,
            Appearance {
                cursor_shape: CursorShape::Block,
                cursor_blinking: false,
                line_numbers: LineNumbers::Relative,
                render_whitespace: Whitespace::Boundary,
                highlight_active_line: false,
                indent_guides: false,
                folding: false,
                sticky_scroll: true,
                // Out of range values are kept within it.
                sticky_max_lines: 10,
                minimap: true,
                minimap_scale: 3,
                inline_diagnostics: InlineDiagnostics::All,
                diagnostic_line_highlight: false,
                run_buttons: false,
                lightbulb: false,
                completion_docs: false,
                mouse_wheel_zoom: false,
            }
        );
        for bad in [
            r#"{ "editor": { "cursor_style": "beam" } }"#,
            r#"{ "editor": { "line_numbers": "true" } }"#,
            r#"{ "editor": { "render_whitespace": "some" } }"#,
            r#"{ "editor": { "inline_diagnostics": "warning" } }"#,
        ] {
            assert!(rejected(bad), "{bad}");
        }
    }

    #[test]
    fn emmet_is_on_and_reads_the_languages_it_is_given() {
        let defaults = Settings::default().emmet.config();
        assert!(defaults.enabled && defaults.trigger_on_tab && defaults.languages.is_empty());
        let parsed = Settings::parse(
            r#"{ "emmet": { "trigger_on_tab": false,
                 "languages": ["Handlebars = html", "Broken", "Nothing=nope", "=css", "Pug=XML"] } }"#,
        )
        .expect("valid");
        let config = parsed.emmet.config();
        assert!(config.enabled && !config.trigger_on_tab);
        assert_eq!(
            config.languages,
            [
                ("Handlebars".to_owned(), vireo_emmet::Syntax::Html),
                ("Pug".to_owned(), vireo_emmet::Syntax::Xml)
            ]
        );
    }

    #[test]
    fn snippets_are_listed_inline_unless_told_otherwise() {
        assert_eq!(
            Settings::default().editor.snippet_suggestions,
            SnippetSuggestions::Inline
        );
        for (name, expected) in [
            ("first", SnippetSuggestions::First),
            ("inline", SnippetSuggestions::Inline),
            ("last", SnippetSuggestions::Last),
        ] {
            let text = format!(r#"{{ "editor": {{ "snippet_suggestions": "{name}" }} }}"#);
            let parsed = Settings::parse(&text).expect("valid");
            assert_eq!(parsed.editor.snippet_suggestions, expected);
        }
        assert!(rejected(
            r#"{ "editor": { "snippet_suggestions": "top" } }"#
        ));
    }

    #[test]
    fn terminal_settings_keep_defaults_and_parse_their_values() {
        let defaults = TerminalSettings::default();
        assert_eq!(defaults.scrollback, 10_000);
        assert_eq!(defaults.cursor_style, TerminalCursorStyle::Block);
        assert!(defaults.shell.is_empty() && defaults.shell_args.is_empty());
        assert!(!defaults.copy_on_select);
        assert_eq!(defaults.prompt, TerminalPrompt::Minimal);
        assert_eq!(defaults.clipboard_write, TerminalClipboardWrite::Ask);

        let text = r#"{ "terminal": {
            "font_size": 12.5,
            "shell": "/usr/bin/zsh",
            "shell_args": ["--login", "-i"],
            "scrollback": 500,
            "copy_on_select": true,
            "cursor_style": "bar",
            "prompt": "shell",
            "clipboard_write": "never"
        } }"#;
        let terminal = Settings::parse(text).expect("valid").terminal;
        assert_eq!(terminal.shell, "/usr/bin/zsh");
        assert_eq!(terminal.shell_args, ["--login", "-i"]);
        assert_eq!(terminal.scrollback, 500);
        assert!(terminal.copy_on_select);
        assert_eq!(terminal.cursor_style, TerminalCursorStyle::Bar);
        assert_eq!(terminal.prompt, TerminalPrompt::Shell);
        assert_eq!(terminal.clipboard_write, TerminalClipboardWrite::Never);
        assert!((terminal.font_size - 12.5).abs() < f32::EPSILON);

        let partial = Settings::parse(r#"{ "terminal": { "scrollback": 1 } }"#).expect("valid");
        assert_eq!(partial.terminal.cursor_style, TerminalCursorStyle::Block);
        assert!(rejected(r#"{ "terminal": { "cursor": "bar" } }"#));
        assert!(rejected(r#"{ "terminal": { "cursor_style": "beam" } }"#));
        assert!(rejected(r#"{ "terminal": { "prompt": "fancy" } }"#));
        assert!(rejected(
            r#"{ "terminal": { "clipboard_write": "sometimes" } }"#
        ));
    }

    #[test]
    fn ligatures_are_on_by_default_and_reach_the_fonts_of_each_place() {
        let defaults = Settings::default();
        assert_eq!(defaults.editor.font_ligatures, FontLigatures::Enabled(true));
        assert_eq!(
            defaults.terminal.font_ligatures,
            FontLigatures::Enabled(true)
        );
        // The fonts of the theme are untouched while the ligatures are as the font has them.
        assert!(defaults.font_overrides().editor_features.is_none());

        let text = r#"{
            "editor": { "font_ligatures": false },
            "terminal": { "font_ligatures": "'calt', 'ss01'" }
        }"#;
        let settings = Settings::parse(text).expect("valid");
        let editor = settings.font_overrides().editor_features.expect("set");
        assert!(editor.tag_value_list().contains(&("calt".to_owned(), 0)));
        let terminal = settings.terminal.font_ligatures.features();
        assert_eq!(
            terminal.tag_value_list(),
            [("calt".to_owned(), 1), ("ss01".to_owned(), 1)]
        );
        assert!(rejected(r#"{ "editor": { "font_ligatures": "ss1" } }"#));
        assert!(rejected(r#"{ "terminal": { "font_ligatures": 2 } }"#));
    }

    #[test]
    fn cursor_styles_map_to_emulator_shapes() {
        use vireo_terminal::CursorShape;
        assert_eq!(TerminalCursorStyle::Block.shape(), CursorShape::Block);
        assert_eq!(TerminalCursorStyle::Bar.shape(), CursorShape::Beam);
        assert_eq!(
            TerminalCursorStyle::Underline.shape(),
            CursorShape::Underline
        );
    }

    #[test]
    fn tasks_are_detected_and_keep_their_output_unless_told_otherwise() {
        let defaults = Settings::default().tasks;
        assert!(defaults.auto_detect);
        assert!(!defaults.clear_terminal);
        let text = r#"{ "tasks": { "auto_detect": false, "clear_terminal": true } }"#;
        let tasks = Settings::parse(text).expect("valid").tasks;
        assert!(!tasks.auto_detect);
        assert!(tasks.clear_terminal);
        let partial = Settings::parse(r#"{ "tasks": { "clear_terminal": true } }"#).expect("valid");
        assert!(partial.tasks.auto_detect);
        assert!(rejected(r#"{ "tasks": { "autodetect": true } }"#));
    }

    #[test]
    fn git_fetches_in_the_background_unless_turned_off() {
        assert!(Settings::default().git.autofetch);
        let off = Settings::parse(r#"{ "git": { "autofetch": false } }"#).expect("valid");
        assert!(!off.git.autofetch);
        assert!(rejected(r#"{ "git": { "autofetch": "no" } }"#));
        assert!(rejected(r#"{ "git": { "auto_fetch": true } }"#));
    }

    #[test]
    fn inline_blame_is_on_unless_turned_off() {
        assert!(Settings::default().git.inline_blame);
        let off = Settings::parse(r#"{ "git": { "inline_blame": false } }"#).expect("valid");
        assert!(!off.git.inline_blame);
        assert!(off.git.autofetch);
        assert!(rejected(r#"{ "git": { "inline_blame": "yes" } }"#));
    }

    #[test]
    fn git_questions_are_asked_unless_turned_off() {
        let defaults = Settings::default().git;
        assert!(defaults.confirm_publish && defaults.confirm_checkout);
        let off = Settings::parse(r#"{ "git": { "confirm_publish": false } }"#).expect("valid");
        assert!(!off.git.confirm_publish);
        assert!(off.git.confirm_checkout);
    }

    #[test]
    fn updates_follow_the_stable_channel_and_have_no_feed_unless_one_is_set() {
        let defaults = Settings::default().update;
        assert_eq!(defaults.channel, vireo_update::Channel::Stable);
        assert_eq!(defaults.feed_url, "");

        let tuned = Settings::parse(
            r#"{ "update": { "channel": "preview", "feed_url": "https://updates.example.org/feed.json" } }"#,
        )
        .expect("valid");
        assert_eq!(tuned.update.channel, vireo_update::Channel::Preview);
        assert_eq!(
            tuned.update.feed_url,
            "https://updates.example.org/feed.json"
        );

        let off = Settings::parse(r#"{ "update": { "channel": "none" } }"#).expect("valid");
        assert_eq!(off.update.channel, vireo_update::Channel::Off);
        assert!(rejected(r#"{ "update": { "channel": "nightly" } }"#));
        assert!(rejected(r#"{ "update": { "url": "x" } }"#));
    }

    #[test]
    fn local_history_is_kept_with_limits_unless_turned_off() {
        let defaults = Settings::default().local_history;
        assert!(defaults.enabled);
        assert_eq!(
            (
                defaults.max_entries,
                defaults.max_file_size_kb,
                defaults.max_age_days
            ),
            (50, 1024, 30)
        );
        let tuned = Settings::parse(
            r#"{ "local_history": { "enabled": false, "max_entries": 5, "max_age_days": 2 } }"#,
        )
        .expect("valid");
        assert!(!tuned.local_history.enabled);
        assert_eq!(tuned.local_history.max_entries, 5);
        assert_eq!(tuned.local_history.max_file_size_kb, 1024);
        assert!(rejected(r#"{ "local_history": { "max_entries": -1 } }"#));
        assert!(rejected(r#"{ "local_history": { "max_age": 3 } }"#));
    }

    #[test]
    fn the_search_index_is_on_with_a_size_limit_unless_changed() {
        let defaults = Settings::default().search;
        assert!(defaults.index);
        assert_eq!(defaults.index_max_size_mb, 256);
        let limits = defaults.index_limits().expect("indexing is on");
        assert_eq!(limits.max_total_bytes, 256 << 20);

        let tuned = Settings::parse(r#"{ "search": { "index_max_size_mb": 64 } }"#).expect("valid");
        assert!(tuned.search.index);
        assert_eq!(
            tuned
                .search
                .index_limits()
                .map(|limits| limits.max_total_bytes),
            Some(64 << 20)
        );
        let off = Settings::parse(r#"{ "search": { "index": false } }"#).expect("valid");
        assert_eq!(off.search.index_limits(), None);
        assert!(rejected(r#"{ "search": { "index": "yes" } }"#));
        assert!(rejected(r#"{ "search": { "index_max_size_mb": -1 } }"#));
        assert!(rejected(r#"{ "search": { "indexing": true } }"#));
    }

    #[test]
    fn tabs_are_pills_unless_set_to_compact_or_classic() {
        assert_eq!(Settings::default().workbench.tab_style, TabStyle::Pills);
        let compact =
            Settings::parse(r#"{ "workbench": { "tab_style": "compact" } }"#).expect("valid");
        assert_eq!(compact.workbench.tab_style, TabStyle::Compact);
        let classic =
            Settings::parse(r#"{ "workbench": { "tab_style": "classic" } }"#).expect("valid");
        assert_eq!(classic.workbench.tab_style, TabStyle::Classic);
        assert!(rejected(r#"{ "workbench": { "tab_style": "flat" } }"#));
        assert!(rejected(r#"{ "workbench": { "tabstyle": "pills" } }"#));
    }

    #[test]
    fn tabs_are_on_top_unless_set_to_the_side() {
        assert_eq!(Settings::default().workbench.tab_position, TabPosition::Top);
        let side =
            Settings::parse(r#"{ "workbench": { "tab_position": "side" } }"#).expect("valid");
        assert_eq!(side.workbench.tab_position, TabPosition::Side);
        assert!(rejected(r#"{ "workbench": { "tab_position": "left" } }"#));
    }

    #[test]
    fn tabs_fit_their_names_unless_sized_otherwise() {
        let defaults = Settings::default().workbench;
        assert_eq!(defaults.tab_sizing, TabSizing::Fit);
        assert_eq!(defaults.tab_fixed_width, 160);
        assert_eq!(defaults.tab_min_width, 80);
        for (name, sizing) in [
            ("fit", TabSizing::Fit),
            ("fixed", TabSizing::Fixed),
            ("shrink", TabSizing::Shrink),
        ] {
            let text = format!(r#"{{ "workbench": {{ "tab_sizing": "{name}" }} }}"#);
            assert_eq!(
                Settings::parse(&text).expect("valid").workbench.tab_sizing,
                sizing
            );
        }
        let widths =
            Settings::parse(r#"{ "workbench": { "tab_fixed_width": 200, "tab_min_width": 60 } }"#)
                .expect("valid");
        assert_eq!(widths.workbench.tab_fixed_width, 200);
        assert_eq!(widths.workbench.tab_min_width, 60);
        assert!(rejected(r#"{ "workbench": { "tab_sizing": "wide" } }"#));
        assert!(rejected(
            r#"{ "workbench": { "tab_fixed_width": "wide" } }"#
        ));
        assert!(rejected(r#"{ "workbench": { "tab_min_width": -4 } }"#));
    }

    #[test]
    fn tabs_scroll_when_they_do_not_fit_unless_set_to_wrap() {
        assert_eq!(
            Settings::default().workbench.tab_overflow,
            TabOverflow::Scroll
        );
        let wrap =
            Settings::parse(r#"{ "workbench": { "tab_overflow": "wrap" } }"#).expect("valid");
        assert_eq!(wrap.workbench.tab_overflow, TabOverflow::Wrap);
        assert!(rejected(r#"{ "workbench": { "tab_overflow": "hide" } }"#));
    }

    #[test]
    fn pinned_tabs_are_compact_unless_asked() {
        assert_eq!(
            Settings::default().workbench.pinned_tab_size,
            PinnedTabSize::Compact
        );
        let normal =
            Settings::parse(r#"{ "workbench": { "pinned_tab_size": "normal" } }"#).expect("valid");
        assert_eq!(normal.workbench.pinned_tab_size, PinnedTabSize::Normal);
        assert!(rejected(
            r#"{ "workbench": { "pinned_tab_size": "tiny" } }"#
        ));
    }

    #[test]
    fn tab_widths_stay_within_what_a_tab_can_be() {
        assert!(TAB_FIXED_WIDTH.contains(&TAB_FIXED_WIDTH_DEFAULT));
        assert!(TAB_MIN_WIDTH.contains(&TAB_MIN_WIDTH_DEFAULT));
        assert!((clamped_width(5, &TAB_FIXED_WIDTH) - 60.0).abs() < f32::EPSILON);
        assert!((clamped_width(9000, &TAB_FIXED_WIDTH) - 240.0).abs() < f32::EPSILON);
        assert!((clamped_width(5, &TAB_MIN_WIDTH) - 44.0).abs() < f32::EPSILON);
        // A tab never shrinks below what a pill can be drawn at.
        assert!(clamped_width(0, &TAB_MIN_WIDTH) >= vireo_ui::list::PILL_MIN_WIDTH);
    }

    #[test]
    fn the_icon_theme_is_vireo_unless_another_is_named() {
        assert_eq!(Settings::default().workbench.icon_theme, "Vireo");
        let named = Settings::parse(r#"{ "workbench": { "icon_theme": "Mine" } }"#).expect("valid");
        assert_eq!(named.workbench.icon_theme, "Mine");
        assert!(rejected(r#"{ "workbench": { "icon_theme": 3 } }"#));
    }

    #[test]
    fn motion_follows_the_system_unless_set() {
        assert_eq!(
            Settings::default().workbench.reduce_motion,
            ReduceMotion::System
        );
        let read = |text: &str| {
            Settings::parse(text)
                .expect("valid")
                .workbench
                .reduce_motion
        };
        assert_eq!(
            read(r#"{ "workbench": { "reduce_motion": "on" } }"#),
            ReduceMotion::On
        );
        assert_eq!(
            read(r#"{ "workbench": { "reduce_motion": "off" } }"#),
            ReduceMotion::Off
        );
        assert!(rejected(r#"{ "workbench": { "reduce_motion": "yes" } }"#));
    }

    #[test]
    fn the_switch_of_an_earlier_version_still_reads() {
        let read = |text: &str| {
            Settings::parse(text)
                .expect("valid")
                .workbench
                .reduce_motion
        };
        assert_eq!(
            read(r#"{ "workbench": { "reduce_motion": true } }"#),
            ReduceMotion::On
        );
        assert_eq!(
            read(r#"{ "workbench": { "reduce_motion": false } }"#),
            ReduceMotion::Off
        );
    }

    #[test]
    fn each_choice_of_motion_has_a_preference_of_its_own() {
        use vireo_ui::motion::Preference;
        assert_eq!(ReduceMotion::System.preference(), Preference::System);
        assert_eq!(ReduceMotion::On.preference(), Preference::Reduce);
        assert_eq!(ReduceMotion::Off.preference(), Preference::Allow);
    }

    #[test]
    fn the_window_has_no_accent_unless_one_is_set() {
        let workbench = Settings::default().workbench;
        assert_eq!(workbench.accent_color, "");
        assert_eq!(workbench.accent_intensity, AccentIntensity::Subtle);
        let set = Settings::parse(
            r##"{ "workbench": { "accent_color": "#5b8def", "accent_intensity": "bold" } }"##,
        )
        .expect("valid");
        assert_eq!(set.workbench.accent_color, "#5b8def");
        assert_eq!(set.workbench.accent_intensity, AccentIntensity::Bold);
        // The bold border is twice as thick as the hairline of the subtle one.
        assert_eq!(AccentIntensity::Subtle.border_width(), 1);
        assert_eq!(AccentIntensity::Bold.border_width(), 2);
        assert!(rejected(r#"{ "workbench": { "accent_color": 3 } }"#));
        assert!(rejected(
            r#"{ "workbench": { "accent_intensity": "loud" } }"#
        ));
    }

    #[test]
    fn scrollbars_follow_the_system_unless_asked_to_stay() {
        assert_eq!(Settings::default().workbench.scrollbars, Scrollbars::Auto);
        let shown =
            Settings::parse(r#"{ "workbench": { "scrollbars": "always" } }"#).expect("valid");
        assert_eq!(shown.workbench.scrollbars, Scrollbars::Always);
        assert!(rejected(r#"{ "workbench": { "scrollbars": "never" } }"#));
    }

    #[test]
    fn the_view_rail_is_on_unless_turned_off() {
        assert!(Settings::default().workbench.view_rail);
        let off = Settings::parse(r#"{ "workbench": { "view_rail": false } }"#).expect("valid");
        assert!(!off.workbench.view_rail);
        assert!(rejected(r#"{ "workbench": { "view_rail": "no" } }"#));
    }

    #[test]
    fn tree_lines_are_on_unless_turned_off() {
        assert!(Settings::default().workbench.tree_lines);
        let off = Settings::parse(r#"{ "workbench": { "tree_lines": false } }"#).expect("valid");
        assert!(!off.workbench.tree_lines);
        assert!(rejected(r#"{ "workbench": { "tree_lines": 1 } }"#));
    }

    #[test]
    fn file_icons_are_on_unless_turned_off() {
        assert!(Settings::default().workbench.file_icons);
        let off = Settings::parse(r#"{ "workbench": { "file_icons": false } }"#).expect("valid");
        assert!(!off.workbench.file_icons);
        assert!(rejected(r#"{ "workbench": { "file_icons": "yes" } }"#));
    }

    #[test]
    fn default_file_parses_back() {
        assert_eq!(
            Settings::parse(&Settings::default_file()).expect("valid"),
            Settings::default()
        );
    }

    #[test]
    fn indentation_is_detected() {
        let two = "fn a() {\n  if x {\n    y();\n  }\n}\nfn b() {\n  z();\n}\n";
        assert_eq!(detect_indentation(two), Some((true, 2)));
        let four = "a:\n    b\n        c\n    d\ne:\n    f\n";
        assert_eq!(detect_indentation(four), Some((true, 4)));
        let tabs = "a {\n\tb\n\t\tc\n\td\n}\n";
        assert_eq!(detect_indentation(tabs), Some((false, 4)));
        assert_eq!(detect_indentation("plain\ntext\n"), None);
    }

    #[test]
    fn one_indented_line_is_enough_to_tell() {
        let html = "<!DOCTYPE html>\n<html>\n  <body></body>\n</html>\n";
        assert_eq!(detect_indentation(html), Some((true, 2)));
        assert_eq!(detect_indentation("a:\n\tb\n"), Some((false, 4)));
        // A single space is alignment, not a width.
        assert_eq!(detect_indentation("/**\n * text\n */\n"), None);
    }
}
