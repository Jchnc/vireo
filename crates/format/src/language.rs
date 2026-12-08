use std::path::Path;

/// A kind of file the built-in formatters know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    /// XML and what is written in it: project files, XAML, SVG, property lists, Android layouts.
    Xml,
    /// JSON.
    Json,
    /// JSON with comments, which also takes trailing commas.
    Jsonc,
    /// JavaScript.
    JavaScript,
    /// JavaScript with JSX.
    Jsx,
    /// TypeScript.
    TypeScript,
    /// TypeScript with JSX.
    Tsx,
    /// CSS.
    Css,
    /// SCSS, which is CSS with variables, nesting and mixins.
    Scss,
    /// Sass in its indented syntax, which has no braces or semicolons.
    Sass,
    /// Less, which is CSS with variables, nesting and mixins of its own kind.
    Less,
    /// HTML.
    Html,
    /// Vue single-file components: a template, a script and styles.
    Vue,
    /// Svelte components: markup, a script and styles.
    Svelte,
    /// Markdown.
    Markdown,
    /// YAML.
    Yaml,
    /// TOML.
    Toml,
    /// SQL, of whatever database.
    Sql,
}

/// Extensions of files that are XML though no one calls them that.
pub const XML_EXTENSIONS: &[&str] = &[
    "xml",
    "csproj",
    "vbproj",
    "fsproj",
    "vcxproj",
    "props",
    "targets",
    "nuspec",
    "resx",
    "xaml",
    "axaml",
    "svg",
    "plist",
    "xsd",
    "xsl",
    "xslt",
    "wsdl",
    "config",
    "manifest",
    "storyboard",
    "xib",
    "rss",
    "atom",
    "gpx",
    "kml",
    "ui",
    "glade",
    "iml",
    "launch",
    "xliff",
    "ruleset",
    "appxmanifest",
    "pubxml",
    "slnx",
    "csl",
    "dtd",
    "mm",
    "rdf",
    "xhtml",
    "fxml",
    "mxml",
];

impl Language {
    /// The kind of file at `path`, from its name, or from `name`, the name of the language the
    /// editor recognised it as, when that is better: a `.js` file with JSX in it is `Jsx`, but
    /// the editor calls it JavaScript.
    pub fn detect(path: Option<&Path>, name: Option<&str>) -> Option<Self> {
        let extension = path
            .and_then(Path::extension)
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
        let extension = extension.as_deref();
        // The editor reads these as the language they are built on, and a stylesheet or a
        // component is formatted as the language it is written in.
        match extension {
            Some("scss") => return Some(Self::Scss),
            Some("sass") => return Some(Self::Sass),
            Some("less") => return Some(Self::Less),
            Some("vue") => return Some(Self::Vue),
            Some("svelte") => return Some(Self::Svelte),
            _ => {}
        }
        match name {
            Some("XML") => return Some(Self::Xml),
            Some("JSON") => return Some(Self::Json),
            Some("JSONC") => return Some(Self::Jsonc),
            Some("JavaScript") => {
                return Some(if extension == Some("jsx") {
                    Self::Jsx
                } else {
                    Self::JavaScript
                });
            }
            Some("TypeScript") => return Some(Self::TypeScript),
            Some("TSX") => return Some(Self::Tsx),
            Some("CSS") => return Some(Self::Css),
            Some("SCSS") => return Some(Self::Scss),
            Some("Sass") => return Some(Self::Sass),
            Some("Less") => return Some(Self::Less),
            Some("HTML") => return Some(Self::Html),
            Some("Vue") => return Some(Self::Vue),
            Some("Svelte") => return Some(Self::Svelte),
            Some("Markdown") => return Some(Self::Markdown),
            Some("YAML") => return Some(Self::Yaml),
            Some("TOML") => return Some(Self::Toml),
            Some("SQL") => return Some(Self::Sql),
            _ => {}
        }
        Some(match extension? {
            ext if XML_EXTENSIONS.contains(&ext) => Self::Xml,
            "json" => Self::Json,
            "jsonc" | "code-workspace" => Self::Jsonc,
            "js" | "mjs" | "cjs" => Self::JavaScript,
            "jsx" => Self::Jsx,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "css" => Self::Css,
            "scss" => Self::Scss,
            "sass" => Self::Sass,
            "less" => Self::Less,
            "html" | "htm" => Self::Html,
            "vue" => Self::Vue,
            "svelte" => Self::Svelte,
            "md" | "markdown" => Self::Markdown,
            "yml" | "yaml" => Self::Yaml,
            "toml" => Self::Toml,
            "sql" | "ddl" | "dml" | "pgsql" | "psql" | "mysql" | "tsql" => Self::Sql,
            _ => return None,
        })
    }

    /// The name people know it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Xml => "XML",
            Self::Json => "JSON",
            Self::Jsonc => "JSON with Comments",
            Self::JavaScript => "JavaScript",
            Self::Jsx => "JSX",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TSX",
            Self::Css => "CSS",
            Self::Scss => "SCSS",
            Self::Sass => "Sass",
            Self::Less => "Less",
            Self::Html => "HTML",
            Self::Vue => "Vue",
            Self::Svelte => "Svelte",
            Self::Markdown => "Markdown",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::Sql => "SQL",
        }
    }

    /// The name of the parser Prettier uses for it.
    pub fn prettier_parser(self) -> &'static str {
        match self {
            Self::Xml => "xml",
            Self::Json => "json",
            Self::Jsonc => "jsonc",
            Self::JavaScript | Self::Jsx => "babel",
            Self::TypeScript | Self::Tsx => "typescript",
            Self::Css => "css",
            // Prettier reads no indented syntax; its closest parser is the one for SCSS.
            Self::Scss | Self::Sass => "scss",
            Self::Less => "less",
            Self::Html => "html",
            Self::Vue => "vue",
            Self::Svelte => "svelte",
            Self::Markdown => "markdown",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Sql => "sql",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_extension() {
        let detect = |path: &str| Language::detect(Some(Path::new(path)), None);
        assert_eq!(detect("App.csproj"), Some(Language::Xml));
        assert_eq!(detect("a/b/layout.XML"), Some(Language::Xml));
        assert_eq!(detect("logo.svg"), Some(Language::Xml));
        assert_eq!(detect("tsconfig.json"), Some(Language::Json));
        assert_eq!(detect("x.jsonc"), Some(Language::Jsonc));
        assert_eq!(detect("main.mts"), Some(Language::TypeScript));
        assert_eq!(detect("theme/_vars.SCSS"), Some(Language::Scss));
        assert_eq!(detect("a.less"), Some(Language::Less));
        assert_eq!(detect("a.sass"), Some(Language::Sass));
        assert_eq!(detect("App.vue"), Some(Language::Vue));
        assert_eq!(detect("Page.svelte"), Some(Language::Svelte));
        assert_eq!(detect("schema.SQL"), Some(Language::Sql));
        assert_eq!(detect("README"), None);
        assert_eq!(detect("a.rs"), None);
    }

    #[test]
    fn a_stylesheet_or_component_is_what_its_extension_says_not_what_the_editor_reads_it_as() {
        let path = |file: &str| Some(Path::new(file).to_owned());
        let detect = |file: &str, name: &str| Language::detect(path(file).as_deref(), Some(name));
        assert_eq!(detect("a.scss", "CSS"), Some(Language::Scss));
        assert_eq!(detect("a.less", "CSS"), Some(Language::Less));
        assert_eq!(detect("a.sass", "CSS"), Some(Language::Sass));
        assert_eq!(detect("App.vue", "HTML"), Some(Language::Vue));
        assert_eq!(detect("Page.svelte", "HTML"), Some(Language::Svelte));
        assert_eq!(detect("a.css", "CSS"), Some(Language::Css));
    }

    #[test]
    fn the_editor_calling_a_file_xml_makes_it_xml() {
        assert_eq!(Language::detect(None, Some("XML")), Some(Language::Xml));
        assert_eq!(
            Language::detect(None, Some("XML")).map(Language::name),
            Some("XML")
        );
    }

    #[test]
    fn the_name_of_the_editor_wins_except_for_jsx() {
        let path = Some(Path::new("view.jsx"));
        assert_eq!(
            Language::detect(path, Some("JavaScript")),
            Some(Language::Jsx)
        );
        assert_eq!(
            Language::detect(Some(Path::new("a.json")), Some("JSONC")),
            Some(Language::Jsonc)
        );
        assert_eq!(Language::detect(None, Some("Rust")), None);
    }
}
