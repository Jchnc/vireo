//! Every setting the settings editor shows, described once.
//!
//! Adding a setting is one entry in [`CATALOGUE`]; a test keeps the table
//! and [`Settings`](super::Settings) from drifting apart.

/// A group of settings, as the keys of the settings file group them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// How text is edited and drawn.
    Editor,
    /// What happens when files are saved.
    Files,
    /// Which formatter formats files, and how.
    Format,
    /// How the integrated terminal starts and looks.
    Terminal,
    /// Which build and test tasks are offered and how they run.
    Tasks,
    /// How git talks to remotes.
    Git,
    /// How the window starts.
    Window,
    /// How the workbench around the editors looks.
    Workbench,
    /// The copies of files kept for restoring.
    LocalHistory,
    /// How the contents of the folder are searched.
    Search,
    /// How the HTTP client sends requests.
    Requests,
    /// Looking for newer versions of Vireo.
    Update,
    /// Registries of extensions and their updates.
    Gallery,
    /// Abbreviations that expand into markup and style rules.
    Emmet,
    /// Which folders may run their own code.
    Security,
}

impl Section {
    /// The key of the section in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Self::Editor => "editor",
            Self::Files => "files",
            Self::Format => "format",
            Self::Terminal => "terminal",
            Self::Tasks => "tasks",
            Self::Git => "git",
            Self::Window => "window",
            Self::Workbench => "workbench",
            Self::LocalHistory => "local_history",
            Self::Search => "search",
            Self::Requests => "requests",
            Self::Update => "update",
            Self::Gallery => "gallery",
            Self::Emmet => "emmet",
            Self::Security => "security",
        }
    }

    /// The name shown to people.
    pub fn title(self) -> &'static str {
        match self {
            Self::Editor => "Editor",
            Self::Files => "Files",
            Self::Format => "Formatting",
            Self::Terminal => "Terminal",
            Self::Tasks => "Tasks",
            Self::Git => "Git",
            Self::Window => "Window",
            Self::Workbench => "Workbench",
            Self::LocalHistory => "Local History",
            Self::Search => "Search",
            Self::Requests => "Requests",
            Self::Update => "Updates",
            Self::Gallery => "Extension Gallery",
            Self::Emmet => "Emmet",
            Self::Security => "Security",
        }
    }

    /// One line telling what the section covers.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Editor => "How text is shown, indented and edited.",
            Self::Files => "What happens when files are saved.",
            Self::Format => "Which formatter formats files, and the style it follows.",
            Self::Terminal => "How the integrated terminal starts and looks.",
            Self::Tasks => "Which build and test tasks are offered and how they run.",
            Self::Git => "How git talks to remotes.",
            Self::Window => "How the window starts.",
            Self::Workbench => "How the tabs and panels around the editors look.",
            Self::LocalHistory => "The copies of files kept for restoring, without git.",
            Self::Search => "How the text of the open folder is searched.",
            Self::Requests => {
                "How the HTTP client sends requests: time limit, proxy and certificates."
            }
            Self::Update => "Which new versions of Vireo it looks for, and where.",
            Self::Gallery => "Where extensions are found, and how they are kept up to date.",
            Self::Emmet => "Abbreviations that expand into markup and style rules.",
            Self::Security => "Which folders may run their tasks, tests and tools.",
        }
    }
}

/// Where a setting may be set: only in the user's `settings.json`, or in a
/// folder's `.vireo/settings.json` as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Settings of the folder may override it.
    Folder,
    /// Belongs to the window or the whole application, such as its zoom and
    /// menu bar, so only the user's file sets it.
    User,
    /// Could make Vireo run a program a folder names, so only a folder the user
    /// trusts may set it.
    Restricted,
}

impl Scope {
    /// Whether a folder's settings file may set it.
    pub fn allows_folder(self) -> bool {
        self == Self::Folder
    }
}

/// What kind of value a setting holds, and so which control edits it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// On or off.
    Bool,
    /// A number within `min..=max`, stepped by `step`. Whole numbers when
    /// the default is one.
    Number {
        /// Smallest accepted value.
        min: f64,
        /// Largest accepted value.
        max: f64,
        /// Amount the stepper buttons and arrow keys add.
        step: f64,
    },
    /// One of a fixed list of `(value in the file, label)`.
    Enum(&'static [(&'static str, &'static str)]),
    /// Free text; `placeholder` tells what an empty field does.
    Text {
        /// Shown in the field while it is empty.
        placeholder: &'static str,
    },
    /// Whether a font draws its ligatures: kept as `true`, `false` or a list of OpenType
    /// features, and typed in a field as `on`, `off` or that list.
    Ligatures,
    /// The addresses of the gallery's registries, kept as one text separated by `;` and edited as a
    /// list with its own control.
    Registries,
    /// A list of folders, kept as a list of paths and edited as a list with its own control.
    Folders(FolderList),
}

/// Which folders a [`Kind::Folders`] setting lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderList {
    /// The folders the user trusts.
    Trusted,
    /// The folders the user chose to keep restricted.
    KeptRestricted,
}

/// One setting: where it lives in the file and how it is shown.
#[derive(Debug, Clone, Copy)]
pub struct SettingSpec {
    /// Dotted path in the settings file, such as `editor.word_wrap`.
    pub key: &'static str,
    /// The page it is listed on.
    pub section: Section,
    /// Whether a folder's settings may override it.
    pub scope: Scope,
    /// The titled group of its page it belongs to; a group's settings are
    /// listed together.
    pub group: &'static str,
    /// Short name shown on the row.
    pub title: &'static str,
    /// One line telling what the setting does.
    pub description: &'static str,
    /// The kind of value, which picks the control.
    pub kind: Kind,
}

impl SettingSpec {
    /// Whether the setting belongs in a search for `query`: every word of
    /// it appears, in any case, in the title, description or key.
    pub fn matches(&self, query: &str) -> bool {
        matches_query(query, &[self.title, self.description, self.key])
    }
}

/// Whether every word of `query` is part of one of `fields`, ignoring case.
/// An empty query matches everything.
pub fn matches_query(query: &str, fields: &[&str]) -> bool {
    let fields: Vec<String> = fields.iter().map(|field| field.to_lowercase()).collect();
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .all(|word| fields.iter().any(|field| field.contains(&word)))
}

const ON_OFF: &[(&str, &str)] = &[("on", "On"), ("off", "Off")];

/// Settings kept in the file only, because no control edits their kind of
/// value (lists). They are the arguments of programs, so they are
/// [`Scope::Restricted`].
pub const FILE_ONLY: &[&str] = &["terminal.shell_args"];

/// Lists kept in the file only that are only the user's own, like the
/// settings of the window.
pub const FILE_ONLY_USER: &[&str] = &[
    "editor.comment_tags",
    "workbench.browser_devices",
    "emmet.languages",
];

/// All settings, in the order they are listed.
pub const CATALOGUE: &[SettingSpec] = &[
    SettingSpec {
        key: "editor.font_family",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Font",
        title: "Font Family",
        description: "Font of the editor; empty keeps the theme's.",
        kind: Kind::Text {
            placeholder: "Theme default",
        },
    },
    SettingSpec {
        key: "editor.font_size",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Font",
        title: "Font Size",
        description: "Size of the editor text in points; 0 keeps the theme's.",
        kind: Kind::Number {
            min: 0.0,
            max: 72.0,
            step: 1.0,
        },
    },
    SettingSpec {
        key: "editor.line_height",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Font",
        title: "Line Height",
        description: "Height of a line as a multiple of the font size; 0 keeps the theme's.",
        kind: Kind::Number {
            min: 0.0,
            max: 4.0,
            step: 0.1,
        },
    },
    SettingSpec {
        key: "editor.font_ligatures",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Font",
        title: "Font Ligatures",
        description: "Draw characters such as => and !== as one shape when the font has ligatures, as Fira Code, JetBrains Mono and Cascadia Code do. Type on, off, or the OpenType features to turn on, such as 'calt', 'ss01'.",
        kind: Kind::Ligatures,
    },
    SettingSpec {
        key: "editor.mouse_wheel_zoom",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Font",
        title: "Zoom with the Mouse Wheel",
        description: "Zoom the text of the editor with the mouse wheel while Ctrl is held (Cmd on macOS). Ctrl+0 sets it back.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.tab_size",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Indentation",
        title: "Tab Size",
        description: "Width of a tab stop and of one indent level.",
        kind: Kind::Number {
            min: 1.0,
            max: 16.0,
            step: 1.0,
        },
    },
    SettingSpec {
        key: "editor.insert_spaces",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Indentation",
        title: "Insert Spaces",
        description: "Indent with spaces rather than tabs.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.detect_indentation",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Indentation",
        title: "Detect Indentation",
        description: "Follow the indentation a file already uses when it is opened.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.smart_paste",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Indentation",
        title: "Smart Paste",
        description: "Move pasted code to the indentation of the cursor; Paste Plain leaves it as copied.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.line_numbers",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Line Numbers",
        description: "Numbers beside the lines: absolute, counted from the cursor, or none.",
        kind: Kind::Enum(&[("on", "On"), ("relative", "Relative"), ("off", "Off")]),
    },
    SettingSpec {
        key: "editor.word_wrap",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Word Wrap",
        description: "Wrap long lines at the edge of the editor instead of scrolling sideways.",
        kind: Kind::Enum(&[("off", "Off"), ("on", "On")]),
    },
    SettingSpec {
        key: "editor.render_whitespace",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Render Whitespace",
        description: "Which spaces and tabs are marked with faint dots and arrows.",
        kind: Kind::Enum(&[
            ("none", "None"),
            ("boundary", "Boundary"),
            ("selection", "Selection"),
            ("all", "All"),
        ]),
    },
    SettingSpec {
        key: "editor.highlight_active_line",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Highlight Active Line",
        description: "Shade the line the cursor is on.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.indent_guides",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Indent Guides",
        description: "Draw faint lines at each indentation level.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.folding",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Folding",
        description: "Fold blocks of code away from a chevron beside the line numbers.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.sticky_scroll",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Sticky Scroll",
        description: "Pin the headers of the blocks around the top line, such as the function and class you are in, over the text while scrolling.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.sticky_scroll_max_lines",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Sticky Scroll Lines",
        description: "Most headers that stay pinned at once.",
        kind: Kind::Number {
            min: 1.0,
            max: 10.0,
            step: 1.0,
        },
    },
    SettingSpec {
        key: "editor.minimap",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Minimap",
        description: "Show an overview of the whole file along the right edge; click or drag it to scroll.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.minimap_scale",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Minimap Scale",
        description: "How large the minimap is drawn, in pixels for each character.",
        kind: Kind::Number {
            min: 1.0,
            max: 3.0,
            step: 1.0,
        },
    },
    SettingSpec {
        key: "editor.breadcrumbs",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Display",
        title: "Breadcrumbs",
        description: "Show the path of the file and the symbols around the cursor.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.cursor_style",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Cursor",
        title: "Cursor Style",
        description: "Shape of the text cursor.",
        kind: Kind::Enum(&[
            ("line", "Line"),
            ("block", "Block"),
            ("underline", "Underline"),
        ]),
    },
    SettingSpec {
        key: "editor.cursor_blinking",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Cursor",
        title: "Cursor Blinking",
        description: "Blink the text cursor while the editor has focus.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.auto_close_brackets",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Auto Close Brackets",
        description: "Type closing brackets and quotes along with opening ones.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.format_on_paste",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Format on Paste",
        description: "Format pasted text, as part of the paste's undo step. Needs a formatter that can format a range, which Vireo's own do.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.inlay_hints",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Inlay Hints",
        description: "Show what language servers infer, such as types and parameter names.",
        kind: Kind::Enum(ON_OFF),
    },
    SettingSpec {
        key: "editor.powershell_editor_services",
        section: Section::Editor,
        scope: Scope::Restricted,
        group: "Language Features",
        title: "PowerShell Editor Services",
        description: "The folder the release of PowerShell Editor Services was unpacked to, the one that holds PowerShellEditorServices and PSScriptAnalyzer. Empty looks for a folder called PowerShellEditorServices in your home folder and in the places programs keep their data.",
        kind: Kind::Text {
            placeholder: "Looked for automatically",
        },
    },
    SettingSpec {
        key: "editor.inline_diagnostics",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Inline Diagnostics",
        description: "Write the most serious problem of a line after its text.",
        kind: Kind::Enum(&[
            ("off", "Off"),
            ("errors", "Errors"),
            ("warnings", "Warnings"),
            ("all", "All"),
        ]),
    },
    SettingSpec {
        key: "editor.diagnostic_line_highlight",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Tint Diagnostic Lines",
        description: "Shade a line that has a problem written after it in the problem's color.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.run_buttons",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Run Buttons",
        description: "Show a play button in the gutter beside programs and tests.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.lightbulb",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Language Features",
        title: "Code Action Lightbulb",
        description: "Show a lightbulb in the gutter beside the line of the cursor when the language server has fixes or refactorings there. Clicking it lists them, as Ctrl+. (Cmd+. on macOS) does.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.completion_docs",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Suggestions",
        title: "Suggestion Details",
        description: "Show the signature and documentation of the selected completion beside the list. Ctrl+Space shows or hides them while the list is open.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.snippet_suggestions",
        section: Section::Editor,
        scope: Scope::Folder,
        group: "Suggestions",
        title: "Snippet Suggestions",
        description: "Where snippets are listed among the completions: above them, sorted in with them, or below them.",
        kind: Kind::Enum(&[("first", "First"), ("inline", "Inline"), ("last", "Last")]),
    },
    SettingSpec {
        key: "editor.comment_accents",
        section: Section::Editor,
        scope: Scope::User,
        group: "Comments",
        title: "Comment Accents",
        description: "Tint a comment that starts with a tag in the color of the tag: ! for alerts, ? for questions, TODO, FIXME, NOTE, HACK, * for highlights and // for code commented out twice. Edit the tags, their colors and styles in settings.json, as editor.comment_tags.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "editor.todo_tree",
        section: Section::Editor,
        scope: Scope::User,
        group: "Comments",
        title: "To Do List",
        description: "List the comments of the tags marked list, TODO and FIXME by default, of every file of the open folders, under Bookmarks in the sidebar.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "files.auto_save",
        section: Section::Files,
        scope: Scope::Folder,
        group: "Auto Save",
        title: "Auto Save",
        description: "When modified files save themselves. After a Delay saves a while after typing stops; On Focus Change saves when the editor loses the focus to another tab, pane or panel, and when the window is left; On Window Change saves only when the window is left. A file that saves itself is written as it is: it is never formatted, tidied or changed by code actions, which a save you ask for does.",
        kind: Kind::Enum(&[
            ("off", "Off"),
            ("after_delay", "After a Delay"),
            ("on_focus_change", "On Focus Change"),
            ("on_window_change", "On Window Change"),
        ]),
    },
    SettingSpec {
        key: "files.auto_save_delay",
        section: Section::Files,
        scope: Scope::Folder,
        group: "Auto Save",
        title: "Auto Save Delay",
        description: "Seconds after the last edit at which After a Delay saves; each edit starts the wait again.",
        kind: Kind::Number {
            min: 0.5,
            max: 600.0,
            step: 0.5,
        },
    },
    SettingSpec {
        key: "files.trim_trailing_whitespace",
        section: Section::Files,
        scope: Scope::Folder,
        group: "On Save",
        title: "Trim Trailing Whitespace",
        description: "Remove spaces and tabs at the ends of lines on save.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "files.insert_final_newline",
        section: Section::Files,
        scope: Scope::Folder,
        group: "On Save",
        title: "Insert Final Newline",
        description: "End the file with a line break on save.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "files.format_on_save",
        section: Section::Files,
        scope: Scope::Folder,
        group: "On Save",
        title: "Format on Save",
        description: "Format the file before saving it, with the formatter chosen under Formatting.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "format.formatter",
        section: Section::Format,
        scope: Scope::Restricted,
        group: "Formatter",
        title: "Formatter",
        description: "Who formats the file. Auto uses Vireo's own formatter for XML, JSON, JavaScript, TypeScript, CSS, SCSS, Less, HTML, Vue, Svelte, Markdown, YAML, TOML and SQL, and the language server for the rest, and after it a formatter an extension registered, and after that the tool of the language that is installed (mago or php-cs-fixer, dart, rubocop or standardrb, swift-format, ruff or black, stylua, shfmt); Extension picks that formatter over the others; Prettier and Biome are the ones the project has installed. Set it for one language in a \"[language]\" block.",
        kind: Kind::Enum(&[
            ("auto", "Auto"),
            ("builtin", "Vireo"),
            ("language_server", "Language Server"),
            ("extension", "Extension"),
            ("prettier", "Prettier"),
            ("biome", "Biome"),
            ("off", "Off"),
        ]),
    },
    SettingSpec {
        key: "format.prefer_project_tool",
        section: Section::Format,
        scope: Scope::Restricted,
        group: "Formatter",
        title: "Prefer the Project's Tool",
        description: "With Auto, run the Prettier or Biome the project has installed, when it has one, instead of Vireo's own formatter. It also lets Vireo run a prettier.config.js or another configuration of the project that is a program, with Node, to read its options; without it such a file is not read.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "format.project_config",
        section: Section::Format,
        scope: Scope::Folder,
        group: "Formatter",
        title: "Follow the Project's Configuration",
        description: "Format as the .prettierrc, biome.json or dprint.json of the project says, when it has one, instead of by the settings below.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "format.print_width",
        section: Section::Format,
        scope: Scope::Folder,
        group: "Style",
        title: "Print Width",
        description: "The width lines are kept within, where they can be broken. A max_line_length in .editorconfig takes its place.",
        kind: Kind::Number {
            min: 20.0,
            max: 400.0,
            step: 10.0,
        },
    },
    SettingSpec {
        key: "format.quote_style",
        section: Section::Format,
        scope: Scope::Folder,
        group: "Style",
        title: "Quotes",
        description: "The quotes of strings in JavaScript, TypeScript and CSS.",
        kind: Kind::Enum(&[("double", "Double"), ("single", "Single")]),
    },
    SettingSpec {
        key: "format.semicolons",
        section: Section::Format,
        scope: Scope::Folder,
        group: "Style",
        title: "Semicolons",
        description: "Always end JavaScript and TypeScript statements with a semicolon, or leave out the ones that can be.",
        kind: Kind::Enum(&[("always", "Always"), ("as_needed", "As Needed")]),
    },
    SettingSpec {
        key: "format.trailing_commas",
        section: Section::Format,
        scope: Scope::Folder,
        group: "Style",
        title: "Trailing Commas",
        description: "After the last item of a list that is spread over lines. Auto writes them everywhere in JavaScript and TypeScript, and keeps the ones JSON with comments has.",
        kind: Kind::Enum(&[
            ("auto", "Auto"),
            ("all", "All"),
            ("es5", "ES5"),
            ("none", "None"),
        ]),
    },
    SettingSpec {
        key: "files.env_censor",
        section: Section::Files,
        scope: Scope::Folder,
        group: "Secrets",
        title: "Hide .env Values",
        description: "Draw the values in .env files as bullets until they are shown with the eye button above the editor. The text and the saved file stay as they are.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "terminal.shell",
        section: Section::Terminal,
        scope: Scope::Restricted,
        group: "Shell",
        title: "Shell",
        description: "Program new terminals run; empty picks PowerShell 7, then Windows PowerShell.",
        kind: Kind::Text {
            placeholder: "Default shell",
        },
    },
    SettingSpec {
        key: "terminal.font_size",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Appearance",
        title: "Font Size",
        description: "Size of the terminal text in points; 0 follows the editor.",
        kind: Kind::Number {
            min: 0.0,
            max: 72.0,
            step: 1.0,
        },
    },
    SettingSpec {
        key: "terminal.font_ligatures",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Appearance",
        title: "Font Ligatures",
        description: "Draw characters such as => and !== as one shape when the font has ligatures. Type on, off, or the OpenType features to turn on, such as 'calt', 'ss01'.",
        kind: Kind::Ligatures,
    },
    SettingSpec {
        key: "terminal.cursor_style",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Appearance",
        title: "Cursor Style",
        description: "Shape of the terminal's cursor.",
        kind: Kind::Enum(&[
            ("block", "Block"),
            ("bar", "Bar"),
            ("underline", "Underline"),
        ]),
    },
    SettingSpec {
        key: "terminal.prompt",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Appearance",
        title: "Prompt",
        description: "Minimal shows each command as a block with its folder and branch above and a small prompt below; Shell keeps the prompt your shell draws. Applies to terminals started afterwards.",
        kind: Kind::Enum(&[("minimal", "Minimal"), ("shell", "Shell")]),
    },
    SettingSpec {
        key: "terminal.scrollback",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Behavior",
        title: "Scrollback",
        description: "Lines of output kept above the screen in new terminals.",
        kind: Kind::Number {
            min: 0.0,
            max: 100_000.0,
            step: 1000.0,
        },
    },
    SettingSpec {
        key: "terminal.copy_on_select",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Behavior",
        title: "Copy on Select",
        description: "Copy text to the clipboard as soon as it is selected.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "terminal.clipboard_write",
        section: Section::Terminal,
        scope: Scope::Folder,
        group: "Behavior",
        title: "Clipboard Requests",
        description: "What happens when a program in the terminal asks to put text on the clipboard. Ask shows a notification that copies the text when you press its button; Always copies it right away; Never ignores the request.",
        kind: Kind::Enum(&[("ask", "Ask"), ("always", "Always"), ("never", "Never")]),
    },
    SettingSpec {
        key: "tasks.auto_detect",
        section: Section::Tasks,
        scope: Scope::Folder,
        group: "Detection",
        title: "Detect Tasks",
        description: "List the tasks of Cargo, npm, Makefile and justfile projects beside those in .vireo/tasks.json.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "tasks.clear_terminal",
        section: Section::Tasks,
        scope: Scope::Folder,
        group: "Running",
        title: "Clear Terminal",
        description: "Empty a task's terminal before the task runs again.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "git.autofetch",
        section: Section::Git,
        scope: Scope::Folder,
        group: "Remotes",
        title: "Auto Fetch",
        description: "Fetch from the remote every few minutes, so branches show what is new there.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "git.confirm_publish",
        section: Section::Git,
        scope: Scope::Folder,
        group: "Confirmations",
        title: "Confirm Publishing",
        description: "Ask before creating a branch on the remote when it has no upstream branch.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "git.confirm_checkout",
        section: Section::Git,
        scope: Scope::Folder,
        group: "Confirmations",
        title: "Confirm Checking Out a Commit",
        description: "Ask before checking out a commit from the graph, which detaches HEAD.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "git.inline_blame",
        section: Section::Git,
        scope: Scope::Folder,
        group: "Blame",
        title: "Inline Blame",
        description: "Show who last changed the line at the cursor, and when, after the line.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "workbench.tab_style",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Tab Style",
        description: "Pills are small rounded tabs on a calm strip; compact is a low strip of flat tabs where the selected one merges with the editor; classic has flat tabs with separators.",
        kind: Kind::Enum(&[
            ("pills", "Pills"),
            ("compact", "Compact"),
            ("classic", "Classic"),
        ]),
    },
    SettingSpec {
        key: "workbench.tab_position",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Tab Position",
        description: "Show the tabs of an editor group as a strip along its top, or as a list down its left side, which can be dragged wider or narrower.",
        kind: Kind::Enum(&[("top", "Top"), ("side", "Side")]),
    },
    SettingSpec {
        key: "workbench.tab_sizing",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Tab Sizing",
        description: "Fit makes each tab as wide as its name. Fixed makes all tabs the same width, cutting a name that does not fit short with an ellipsis. Shrink keeps tabs as wide as their names until the row is full, then makes them all narrower together, down to the minimum width.",
        kind: Kind::Enum(&[("fit", "Fit"), ("fixed", "Fixed"), ("shrink", "Shrink")]),
    },
    SettingSpec {
        key: "workbench.tab_fixed_width",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Fixed Tab Width",
        description: "How wide every tab is, in pixels, when Tab Sizing is Fixed.",
        kind: Kind::Number {
            min: 60.0,
            max: 240.0,
            step: 10.0,
        },
    },
    SettingSpec {
        key: "workbench.tab_min_width",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Minimum Tab Width",
        description: "The least a tab shrinks to, in pixels, when Tab Sizing is Shrink. Once every tab is this narrow the row scrolls.",
        kind: Kind::Number {
            min: 44.0,
            max: 160.0,
            step: 10.0,
        },
    },
    SettingSpec {
        key: "workbench.tab_overflow",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Tab Overflow",
        description: "Scroll keeps the tabs of a strip in one row, which scrolls sideways when they do not fit. Wrap continues them on more rows, and the strip grows to hold them all; a tab group stays whole in one row when it fits in one.",
        kind: Kind::Enum(&[("scroll", "Scroll"), ("wrap", "Wrap")]),
    },
    SettingSpec {
        key: "workbench.pinned_tab_size",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Tabs",
        title: "Pinned Tab Size",
        description: "Compact shows a pinned tab as its icon alone, with the name in a tip. Normal shows its name too, with a pin where the close button would be.",
        kind: Kind::Enum(&[("compact", "Compact"), ("normal", "Normal")]),
    },
    SettingSpec {
        key: "workbench.view_rail",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Sidebar",
        title: "View Rail",
        description: "Switch between the views of the sidebar from a slim rail along the left edge of the window. Off, the switcher is a row of icons in the sidebar's header.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "workbench.tree_lines",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Sidebar",
        title: "Tree Lines",
        description: "Draw thin guide lines down the file tree and the test tree, one for each level, that show which files belong to which folder. The line of the folder around the selected row shows stronger.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "workbench.scrollbars",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Scrolling",
        title: "Scrollbars",
        description: "Auto keeps the scrollbars of lists and panels out of the way until the pointer is over them or they scroll; always keeps them in view while there is more to scroll.",
        kind: Kind::Enum(&[("auto", "Auto"), ("always", "Always")]),
    },
    SettingSpec {
        key: "workbench.file_icons",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Icons",
        title: "File Icons",
        description: "Draw files with an icon and a color for their language, in the tree, the tabs and the lists, rather than one generic icon.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "workbench.icon_theme",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Icons",
        title: "File Icon Theme",
        description: "The name of the icon theme that draws files and folders. Use Preferences: File Icon Theme to see them; yours go in the icon-themes folder of the configuration.",
        kind: Kind::Text {
            placeholder: "Vireo",
        },
    },
    SettingSpec {
        key: "workbench.reduce_motion",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Motion",
        title: "Reduce Motion",
        description: "Hold still instead of animating: switches jump to their new state, loading indicators stop moving, and menus, tips and dialogs appear at once. System follows the operating system's setting for animations.",
        kind: Kind::Enum(&[("system", "System"), ("on", "Reduce"), ("off", "Allow")]),
    },
    SettingSpec {
        key: "workbench.accent_color",
        section: Section::Workbench,
        scope: Scope::Folder,
        group: "Window Accent",
        title: "Accent Color",
        description: "A color that tells this window from the others: a hex code such as #5b8def, or auto to derive one from the repository's remote or the folder's name. Kept in the folder's own settings, it goes with the folder. Click the dot beside the folder's name in the title bar to pick one.",
        kind: Kind::Text {
            placeholder: "None",
        },
    },
    SettingSpec {
        key: "workbench.accent_intensity",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Window Accent",
        title: "Accent Intensity",
        description: "How firmly the accent marks the window: subtle is a dot beside the folder's name, the mark of the view showing and a one pixel border around the window; bold makes the border two pixels thick.",
        kind: Kind::Enum(&[("subtle", "Subtle"), ("bold", "Bold")]),
    },
    SettingSpec {
        key: "workbench.open_links",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Links",
        title: "Open Links",
        description: "Where a link opens when it is clicked in the Markdown preview, a hover, the terminal or the editor: ask each time, in a tab of Vireo, or in the system's browser.",
        kind: Kind::Enum(&[
            ("ask", "Ask"),
            ("vireo", "In Vireo"),
            ("system", "In the system browser"),
        ]),
    },
    SettingSpec {
        key: "workbench.open_local_links",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Links",
        title: "Open Local Links",
        description: "The same for links to this computer, such as localhost:3000: the rule above, or its own. Local goes to Vireo and the rest to the system browser is a common choice.",
        kind: Kind::Enum(&[
            ("same", "Same as other links"),
            ("ask", "Ask"),
            ("vireo", "In Vireo"),
            ("system", "In the system browser"),
        ]),
    },
    SettingSpec {
        key: "workbench.detect_dev_servers",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Links",
        title: "Detect Development Servers",
        description: "Offer to open a development server in a browser tab when a terminal prints its address, as Vite and Next.js do.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "workbench.browser_live_reload",
        section: Section::Workbench,
        scope: Scope::User,
        group: "Links",
        title: "Reload Browser Tabs on Changes",
        description: "Reload the pages of the browser tabs when a file of the folder is saved or changes on disk. Each tab can also switch it from its menu.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "local_history.enabled",
        section: Section::LocalHistory,
        scope: Scope::Folder,
        group: "Recording",
        title: "Keep Local History",
        description: "Keep a copy of a file before a save, a reload or a restore replaces it.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "local_history.max_entries",
        section: Section::LocalHistory,
        scope: Scope::Folder,
        group: "Limits",
        title: "Copies per File",
        description: "Most copies kept of one file; the oldest go first.",
        kind: Kind::Number {
            min: 1.0,
            max: 1000.0,
            step: 10.0,
        },
    },
    SettingSpec {
        key: "local_history.max_file_size_kb",
        section: Section::LocalHistory,
        scope: Scope::Folder,
        group: "Limits",
        title: "Largest File (KB)",
        description: "Files bigger than this are not copied.",
        kind: Kind::Number {
            min: 1.0,
            max: 102_400.0,
            step: 256.0,
        },
    },
    SettingSpec {
        key: "local_history.max_age_days",
        section: Section::LocalHistory,
        scope: Scope::Folder,
        group: "Limits",
        title: "Days to Keep",
        description: "Copies older than this are removed.",
        kind: Kind::Number {
            min: 1.0,
            max: 3650.0,
            step: 1.0,
        },
    },
    SettingSpec {
        key: "search.index",
        section: Section::Search,
        scope: Scope::Folder,
        group: "Index",
        title: "Index the Folder",
        description: "Keep the text of the folder in an index in memory, so a search opens only the files that can match. The results are the same with or without it; remote folders are never indexed.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "search.index_max_size_mb",
        section: Section::Search,
        scope: Scope::Folder,
        group: "Index",
        title: "Most Text Indexed (MB)",
        description: "Files past this much text are searched without the index. The index takes about half of it in memory.",
        kind: Kind::Number {
            min: 16.0,
            max: 8192.0,
            step: 64.0,
        },
    },
    SettingSpec {
        key: "requests.timeout_seconds",
        section: Section::Requests,
        scope: Scope::User,
        group: "Sending",
        title: "Default Timeout",
        description: "How many seconds a request may take, its redirects and its body included, unless it sets its own with # @timeout.",
        kind: Kind::Number {
            min: 1.0,
            max: 3600.0,
            step: 5.0,
        },
    },
    SettingSpec {
        key: "requests.follow_redirects",
        section: Section::Requests,
        scope: Scope::User,
        group: "Sending",
        title: "Follow Redirects",
        description: "Go to the address a redirect names, and show each step, rather than stopping at the first answer.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "requests.proxy",
        section: Section::Requests,
        scope: Scope::User,
        group: "Network",
        title: "Proxy",
        description: "system uses the proxy the environment names (HTTPS_PROXY and the like), none sends directly, and an address such as http://localhost:8080 uses that proxy. A password in the address (http://me:secret@host:8080) is kept in the system keychain, not in the file.",
        kind: Kind::Text {
            placeholder: "system",
        },
    },
    SettingSpec {
        key: "requests.verify_tls",
        section: Section::Requests,
        scope: Scope::User,
        group: "Certificates",
        title: "Verify Certificates",
        description: "Refuse a server whose certificate is not trusted. Turn it off only for servers of your own, such as one made for testing.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "requests.ca_certificates",
        section: Section::Requests,
        scope: Scope::User,
        group: "Certificates",
        title: "Certificate Authorities",
        description: "PEM or DER files of certificate authorities to trust besides those of the system, separated by semicolons.",
        kind: Kind::Text {
            placeholder: "C:/certs/company.pem; /etc/ssl/dev.pem",
        },
    },
    SettingSpec {
        key: "update.channel",
        section: Section::Update,
        scope: Scope::User,
        group: "Releases",
        title: "Update Channel",
        description: "Stable offers finished releases only; preview offers pre-releases too; none never looks for updates.",
        kind: Kind::Enum(&[
            ("stable", "Stable"),
            ("preview", "Preview"),
            ("none", "None"),
        ]),
    },
    SettingSpec {
        key: "update.feed_url",
        section: Section::Update,
        scope: Scope::User,
        group: "Releases",
        title: "Update Feed",
        description: "The address of the JSON feed that lists the releases. Leave it empty to use the one built into Vireo, if there is one; no address means no updates. A password in the address is kept in the system keychain, not in the file.",
        kind: Kind::Text {
            placeholder: "Built-in address",
        },
    },
    SettingSpec {
        key: "gallery.registries",
        section: Section::Gallery,
        scope: Scope::User,
        group: "Registries",
        title: "Registries",
        description: "Where Browse looks for extensions besides the starters built into Vireo: a link to an index.json (https, or http to this computer) or a folder that holds one. When two registries list the same version of an extension, the one above is used. In the file they are one text, separated by semicolons.",
        kind: Kind::Registries,
    },
    SettingSpec {
        key: "gallery.check_updates",
        section: Section::Gallery,
        scope: Scope::User,
        group: "Updates",
        title: "Check for Updates",
        description: "Look once a day for newer versions of the extensions you installed from a registry, and count them on the Extensions icon. Turn off to look only when you open Browse.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "emmet.enabled",
        section: Section::Emmet,
        scope: Scope::Folder,
        group: "Abbreviations",
        title: "Enable Emmet",
        description: "Offer abbreviations such as ul>li*3 or m10 at the top of the completion list in HTML, XML, Vue, Svelte, JSX and stylesheets, and expand them. Words and anything inside a string, a comment or an attribute value are left alone.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "emmet.trigger_on_tab",
        section: Section::Emmet,
        scope: Scope::Folder,
        group: "Abbreviations",
        title: "Expand with Tab",
        description: "Pressing Tab expands the abbreviation before the cursor, such as ul or .box. Turn off to expand only from the completion list or the Expand Abbreviation command.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "security.workspace_trust",
        section: Section::Security,
        scope: Scope::User,
        group: "Restricted Mode",
        title: "Restrict Folders Until Trusted",
        description: "Keep a folder you have not trusted restricted: its tasks, debug launches, tests, project formatters and extensions in development stay off, language servers start in a safe mode and git runs without hooks, and everything else works. A bar in the window asks whether to trust it. Turn off to trust every folder.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "security.trusted_folders",
        section: Section::Security,
        scope: Scope::User,
        group: "Trusted Folders",
        title: "Trusted Folders",
        description: "The folders you trust to run their own code. A trusted folder covers the folders inside it, so one entry can cover all your projects. Remote folders are listed by their path under the host.",
        kind: Kind::Folders(FolderList::Trusted),
    },
    SettingSpec {
        key: "security.kept_restricted",
        section: Section::Security,
        scope: Scope::User,
        group: "Trusted Folders",
        title: "Kept Restricted",
        description: "The folders you answered Keep Restricted for. Vireo does not ask about them again; the Restricted chip in the status bar is the way to trust one. Remove a folder to be asked again the next time it opens.",
        kind: Kind::Folders(FolderList::KeptRestricted),
    },
    SettingSpec {
        key: "window.restore_session",
        section: Section::Window,
        scope: Scope::User,
        group: "Startup",
        title: "Restore Session",
        description: "Reopen the windows of the last session, each with its folder and files, when started without arguments.",
        kind: Kind::Bool,
    },
    SettingSpec {
        key: "window.open_folders_in_new_window",
        section: Section::Window,
        scope: Scope::User,
        group: "Startup",
        title: "Open Folders in New Window",
        description: "Where a folder you open goes. Default replaces the folder of the window you are in, after asking what to do with files that are not saved; On opens it in a new window. File > Open Folder in New Window always does.",
        kind: Kind::Enum(&[("default", "Default"), ("on", "On")]),
    },
    SettingSpec {
        key: "window.zoom",
        section: Section::Window,
        scope: Scope::User,
        group: "Appearance",
        title: "Zoom",
        description: "How large the whole window is drawn, as a multiple of its usual size. Ctrl+= and Ctrl+- change it and Ctrl+0 sets it back to 1 (Cmd instead of Ctrl on macOS).",
        kind: Kind::Number {
            min: 0.5,
            max: 2.0,
            step: 0.1,
        },
    },
    SettingSpec {
        key: "window.menu_bar",
        section: Section::Window,
        scope: Scope::User,
        group: "Title Bar",
        title: "Menu Bar",
        description: "Show the menus in the title bar, fold them into one button, or hide them until Alt is pressed.",
        kind: Kind::Enum(&[
            ("visible", "Visible"),
            ("compact", "Compact"),
            ("hidden", "Hidden"),
        ]),
    },
];

/// Where the setting at the dotted `key` may be set; settings that have no
/// control, such as lists, are looked up by their key alone.
pub fn scope_of(key: &str) -> Scope {
    match spec(key) {
        Some(spec) => spec.scope,
        None if FILE_ONLY.contains(&key) => Scope::Restricted,
        None if FILE_ONLY_USER.contains(&key) => Scope::User,
        None => Scope::Folder,
    }
}

/// The setting at the dotted `key`.
pub fn spec(key: &str) -> Option<&'static SettingSpec> {
    CATALOGUE.iter().find(|spec| spec.key == key)
}

/// The settings of `section`, in listing order.
pub fn in_section(section: Section) -> impl Iterator<Item = &'static SettingSpec> {
    CATALOGUE.iter().filter(move |spec| spec.section == section)
}

/// A titled run of settings that belong together.
#[derive(Debug)]
pub struct Group {
    /// Name shown above the settings.
    pub title: &'static str,
    /// The settings, in listing order.
    pub settings: Vec<&'static SettingSpec>,
}

/// The settings of `section` collected into their groups, in listing order.
pub fn groups(section: Section) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for spec in in_section(section) {
        match groups.last_mut() {
            Some(group) if group.title == spec.group => group.settings.push(spec),
            _ => groups.push(Group {
                title: spec.group,
                settings: vec![spec],
            }),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::settings::Settings;
    use crate::settings::document::default_of;

    /// Dotted keys of every leaf of a JSON object.
    fn leaves(prefix: &str, value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    leaves(&path, value, out);
                }
            }
            _ => out.push(prefix.to_owned()),
        }
    }

    #[test]
    fn catalogue_and_settings_describe_the_same_keys() {
        let defaults = serde_json::to_value(Settings::default()).expect("serializes");
        let mut in_struct = Vec::new();
        leaves("", &defaults, &mut in_struct);
        let mut in_table: Vec<String> = CATALOGUE
            .iter()
            .map(|spec| spec.key)
            .chain(FILE_ONLY.iter().copied())
            .chain(FILE_ONLY_USER.iter().copied())
            .map(str::to_owned)
            .collect();
        in_struct.sort();
        in_table.sort();
        assert_eq!(in_table, in_struct);
    }

    #[test]
    fn keys_are_unique_and_live_in_their_section() {
        for (index, spec) in CATALOGUE.iter().enumerate() {
            let (section, name) = spec.key.split_once('.').expect("dotted key");
            assert_eq!(section, spec.section.key(), "{}", spec.key);
            assert!(!name.contains('.'), "{}", spec.key);
            assert!(
                CATALOGUE[index + 1..]
                    .iter()
                    .all(|other| other.key != spec.key),
                "{} is listed twice",
                spec.key
            );
        }
    }

    #[test]
    fn groups_are_listed_in_one_piece() {
        for section in [
            Section::Editor,
            Section::Files,
            Section::Terminal,
            Section::Tasks,
            Section::Git,
            Section::Window,
            Section::Workbench,
            Section::LocalHistory,
            Section::Search,
            Section::Requests,
            Section::Update,
            Section::Gallery,
            Section::Emmet,
            Section::Security,
        ] {
            let listed = groups(section);
            let titles: Vec<_> = listed.iter().map(|group| group.title).collect();
            for (index, title) in titles.iter().enumerate() {
                assert!(
                    !titles[index + 1..].contains(title),
                    "{title} is split up in {}",
                    section.title()
                );
            }
            let count: usize = listed.iter().map(|group| group.settings.len()).sum();
            assert_eq!(count, in_section(section).count());
            assert!(listed.iter().all(|group| !group.settings.is_empty()));
        }
    }

    #[test]
    fn the_editor_page_is_split_into_its_groups() {
        let editor = groups(Section::Editor);
        let titles: Vec<_> = editor.iter().map(|group| group.title).collect();
        assert_eq!(
            titles,
            [
                "Font",
                "Indentation",
                "Display",
                "Cursor",
                "Language Features",
                "Suggestions",
                "Comments"
            ]
        );
        let font: Vec<_> = editor[0].settings.iter().map(|spec| spec.key).collect();
        assert_eq!(
            font,
            [
                "editor.font_family",
                "editor.font_size",
                "editor.line_height",
                "editor.font_ligatures",
                "editor.mouse_wheel_zoom"
            ]
        );
    }

    #[test]
    fn defaults_fit_their_kind() {
        for spec in CATALOGUE {
            let default = default_of(spec.key).expect("has a default");
            match spec.kind {
                Kind::Bool => assert!(default.is_boolean(), "{}", spec.key),
                Kind::Text { .. } | Kind::Registries => {
                    assert!(default.is_string(), "{}", spec.key);
                }
                Kind::Ligatures => {
                    assert!(default.is_boolean() || default.is_string(), "{}", spec.key);
                }
                Kind::Folders(_) => assert!(default.is_array(), "{}", spec.key),
                Kind::Number { min, max, step } => {
                    let number = default.as_f64().expect("a number");
                    assert!((min..=max).contains(&number), "{}", spec.key);
                    assert!(step > 0.0 && min < max, "{}", spec.key);
                }
                Kind::Enum(choices) => {
                    let name = default.as_str().expect("a string");
                    assert!(
                        choices.iter().any(|(value, _)| *value == name),
                        "{}",
                        spec.key
                    );
                    // Every choice must be a value the file accepts.
                    for (value, _) in choices {
                        let (section, key) = spec.key.split_once('.').expect("dotted");
                        let text = format!(r#"{{ "{section}": {{ "{key}": "{value}" }} }}"#);
                        assert!(Settings::parse(&text).is_ok(), "{text}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_tab_width_settings_offer_the_widths_a_tab_can_have() {
        use crate::settings::{TAB_FIXED_WIDTH, TAB_MIN_WIDTH};
        for (key, range) in [
            ("workbench.tab_fixed_width", TAB_FIXED_WIDTH),
            ("workbench.tab_min_width", TAB_MIN_WIDTH),
        ] {
            let Some(SettingSpec {
                kind: Kind::Number { min, max, .. },
                ..
            }) = spec(key)
            else {
                panic!("{key} is a number");
            };
            let as_number = |width: usize| f64::from(u32::try_from(width).expect("a few hundred"));
            assert!(
                (*min - as_number(*range.start())).abs() < f64::EPSILON,
                "{key}"
            );
            assert!(
                (*max - as_number(*range.end())).abs() < f64::EPSILON,
                "{key}"
            );
        }
    }

    #[test]
    fn search_looks_at_title_description_and_key() {
        let found = |query: &str| -> Vec<&str> {
            CATALOGUE
                .iter()
                .filter(|spec| spec.matches(query))
                .map(|spec| spec.key)
                .collect()
        };
        assert_eq!(found("").len(), CATALOGUE.len());
        assert_eq!(found("word wrap"), ["editor.word_wrap"]);
        assert_eq!(found("WORD_WRAP"), ["editor.word_wrap"]);
        assert!(found("language server").contains(&"editor.inlay_hints"));
        assert!(found("files.").contains(&"files.auto_save"));
        assert_eq!(found("nothing like this"), Vec::<&str>::new());
        // Every word must match, though not in the same field.
        assert_eq!(found("trailing files"), ["files.trim_trailing_whitespace"]);
    }
}
