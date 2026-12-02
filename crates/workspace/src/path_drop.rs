//! What a file dropped into the text of an editor becomes. Dropped files are
//! written as a path that fits where they land: relative to the file being
//! edited inside a string or an `import`, a link in Markdown, a path from the
//! root of the workspace anywhere else. All of it is text in, text out; the
//! editor only tells what surrounds the drop.

mod context;
mod rows;
mod tsconfig;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use self::context::{Around, Context, Family};
pub(crate) use self::tsconfig::TsConfig;

/// Pictures that Markdown shows with `![]()`.
const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "svg", "webp", "avif", "bmp", "ico", "apng",
];

/// Where a drop lands.
pub(crate) struct Spot<'a> {
    /// The file being edited; `None` for a document that has none yet, which
    /// gets paths from the root of the workspace.
    pub file: Option<&'a Path>,
    /// The folders of the workspace.
    pub roots: &'a [PathBuf],
    /// The language of a document that has no file.
    pub language: Option<&'a str>,
    /// The text of the line before the drop, and after it.
    pub before: &'a str,
    pub after: &'a str,
    /// The lines above the one of the drop, and the lines below it, which tell whether it is in
    /// a list that goes over several lines.
    pub above: &'a str,
    pub below: &'a str,
}

/// What dropping files writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    /// The text that goes where the files are dropped.
    pub text: String,
    /// How many bytes after the drop the text goes: a drop inside the comment that ends a line
    /// of a list writes after it.
    pub past: usize,
    /// How many bytes before the place the text goes a comma goes too, when the entry of a
    /// list that ends there lacks the one that the entries to come need.
    pub comma_back: Option<usize>,
}

/// What dropping `files` at `spot` writes.
pub(crate) fn text_for(files: &[PathBuf], spot: &Spot) -> Written {
    let family = Family::of(spot.file, spot.language);
    let config = (family == Family::Script)
        .then(|| spot.file.and_then(|file| TsConfig::near(file, spot.roots)))
        .flatten();
    write(files, spot, family, config.as_ref())
}

fn write(files: &[PathBuf], spot: &Spot, family: Family, config: Option<&TsConfig>) -> Written {
    let around = Around {
        before: spot.before,
        after: spot.after,
        above: spot.above,
        below: spot.below,
    };
    // JSON has no comma after the last entry of a list.
    let trailing = !spot.file.is_some_and(|file| {
        file.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    });
    let context = Context::at(family, around, trailing);
    let name =
        |file: &PathBuf, import: bool, dot: bool| module_path(file, spot, config, import, dot);
    let (past, comma_back) = match &context {
        Context::Rows(rows) => (rows.past, rows.comma_back),
        _ => (0, None),
    };
    let text = match context {
        Context::Quoted { quote, import } => {
            let separator = format!("{quote}, {quote}");
            join_with(files, &separator, |file| {
                escape(&name(file, import, true), quote, family)
            })
        }
        Context::Bare => join_with(files, ", ", |file| name(file, false, false)),
        Context::List { quote } => join_with(files, ", ", |file| {
            let path = escape(&name(file, false, true), quote, family);
            format!("{quote}{path}{quote}")
        }),
        Context::Rows(rows) => {
            let entries = join_with(files, &format!(",\n{}", rows.indent), |file| {
                let quote = rows.quote;
                let path = escape(&name(file, false, true), quote, family);
                format!("{quote}{path}{quote}")
            });
            let comma = if rows.trailing { "," } else { "" };
            format!("{}{entries}{comma}", rows.lead)
        }
        Context::Import { quote } => join_with(files, ", ", |file| {
            let path = escape(&name(file, true, true), quote, family);
            format!("{quote}{path}{quote}")
        }),
        Context::Link => join_with(files, "\n", |file| link(file, &name(file, false, false))),
        Context::Plain => join_with(files, "\n", |file| {
            let path = workspace_path(file, spot.roots);
            if path.contains(char::is_whitespace) {
                format!("\"{path}\"")
            } else {
                path
            }
        }),
    };
    Written {
        text,
        past,
        comma_back,
    }
}

fn join_with(files: &[PathBuf], separator: &str, each: impl Fn(&PathBuf) -> String) -> String {
    files.iter().map(each).collect::<Vec<_>>().join(separator)
}

/// How `file` is named from the file being edited: relative to it, or from
/// the root of the workspace when there is none or the two are on different
/// drives. A script that imports leaves out the extension the project
/// resolves by itself, and names a file far up by its alias, if it has one.
/// `dot` puts `./` before what is not above the file.
fn module_path(
    file: &Path,
    spot: &Spot,
    config: Option<&TsConfig>,
    import: bool,
    dot: bool,
) -> String {
    let config = config.filter(|_| import);
    let target = if import {
        script_name(file, config.is_some_and(|config| config.strict_esm))
    } else {
        file.to_path_buf()
    };
    let relative = spot
        .file
        .and_then(Path::parent)
        .and_then(|dir| relative_path(dir, &target));
    let Some(relative) = relative else {
        return workspace_path(&target, spot.roots);
    };
    if relative.starts_with("../") {
        config
            .and_then(|config| config.alias_for(&target))
            .unwrap_or(relative)
    } else if dot {
        format!("./{relative}")
    } else {
        relative
    }
}

/// `file` as a script imports it: without an extension that the project
/// resolves, or with the one the compiled file has when it resolves none.
fn script_name(file: &Path, strict: bool) -> PathBuf {
    let extension = file
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    match (extension.as_deref(), strict) {
        (Some("ts" | "tsx" | "js" | "jsx"), false) => file.with_extension(""),
        (Some("ts" | "tsx" | "jsx"), true) => file.with_extension("js"),
        (Some("mts"), true) => file.with_extension("mjs"),
        (Some("cts"), true) => file.with_extension("cjs"),
        _ => file.to_path_buf(),
    }
}

/// A link to `file` at `destination`, or the picture itself for one.
fn link(file: &Path, destination: &str) -> String {
    let text = file
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let picture = file.extension().is_some_and(|extension| {
        IMAGES
            .iter()
            .any(|image| extension.eq_ignore_ascii_case(image))
    });
    let destination = if destination.contains(|c: char| c.is_whitespace() || "()<>".contains(c)) {
        format!("<{destination}>")
    } else {
        destination.to_owned()
    };
    if picture {
        let alt = file
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        format!("![{}]({destination})", alt.replace(['[', ']'], ""))
    } else {
        format!("[{}]({destination})", text.replace(['[', ']'], ""))
    }
}

/// `text` for the inside of a string quoted with `quote`.
fn escape(text: &str, quote: char, family: Family) -> String {
    if family == Family::Markup {
        return text.to_owned();
    }
    text.replace(quote, &format!("\\{quote}"))
}

/// `path` from the root of the workspace that holds it, or all of it when it
/// is in none, with `/` on every platform.
fn workspace_path(path: &Path, roots: &[PathBuf]) -> String {
    let own = parts(path);
    let below = roots
        .iter()
        .filter_map(|root| own.strip_prefix(parts(root).as_slice()))
        .min_by_key(|rest| rest.len());
    match below {
        Some(rest) if !rest.is_empty() => join(rest),
        _ => {
            let text = path.to_string_lossy();
            let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
            if cfg!(windows) {
                text.replace('\\', "/")
            } else {
                text.to_owned()
            }
        }
    }
}

/// How to get from the folder `dir` to `target`, with `/`; `None` when they
/// have no folder in common, as on two drives.
fn relative_path(dir: &Path, target: &Path) -> Option<String> {
    let (from, to) = (parts(dir), parts(target));
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return None;
    }
    let up = std::iter::repeat_n("..", from.len() - shared).map(str::to_owned);
    let down = to[shared..].iter().map(Part::text);
    Some(up.chain(down).collect::<Vec<_>>().join("/"))
}

/// A part of a path. Parts are the same when they differ only in case on
/// Windows and macOS, where file names are.
#[derive(Debug, Clone, Copy)]
struct Part<'a>(&'a OsStr);

impl PartialEq for Part<'_> {
    fn eq(&self, other: &Self) -> bool {
        if vireo_platform::PATHS_IGNORE_CASE {
            self.0.eq_ignore_ascii_case(other.0)
        } else {
            self.0 == other.0
        }
    }
}

impl Part<'_> {
    fn text(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

fn parts(path: &Path) -> Vec<Part<'_>> {
    path.components()
        .map(|part| Part(part.as_os_str()))
        .collect()
}

fn join(parts: &[Part]) -> String {
    parts.iter().map(Part::text).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute path made of `names`, as the platform writes it.
    fn abs(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:\\{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(format!("/{path}"))
        }
    }

    /// The text that dropping `files` at `spot` writes.
    fn text_of(files: &[PathBuf], spot: &Spot) -> String {
        text_for(files, spot).text
    }

    /// What dropping `dropped` at the `|` of `text`, of one line or more, in
    /// `file` inserts, in the workspace `w`.
    fn drop_at(file: Option<&str>, text: &str, dropped: &[&str]) -> String {
        written_at(file, text, dropped).text
    }

    /// What dropping `dropped` at the `|` of `text` writes, with where else.
    fn written_at(file: Option<&str>, text: &str, dropped: &[&str]) -> Written {
        let (head, tail) = text.split_once('|').expect("a | marks the drop");
        let start = head.rfind('\n').map_or(0, |newline| newline + 1);
        let (above, before) = head.split_at(start);
        let (after, below) = tail.split_once('\n').unwrap_or((tail, ""));
        let file = file.map(abs);
        let roots = [abs("w")];
        let files: Vec<PathBuf> = dropped.iter().map(|path| abs(path)).collect();
        let spot = Spot {
            file: file.as_deref(),
            roots: &roots,
            language: None,
            before,
            after,
            above,
            below,
        };
        text_for(&files, &spot)
    }

    #[test]
    fn relative_paths_climb_and_descend() {
        let rel = |dir: &str, target: &str| relative_path(&abs(dir), &abs(target));
        assert_eq!(rel("w/src", "w/src/a.ts"), Some("a.ts".into()));
        assert_eq!(
            rel("w/src/ui", "w/src/lib/a.ts"),
            Some("../lib/a.ts".into())
        );
        assert_eq!(rel("w/src/ui", "w/x.png"), Some("../../x.png".into()));
        assert_eq!(rel("w/a", "w/a/b/c.txt"), Some("b/c.txt".into()));
    }

    #[test]
    fn another_drive_has_no_relative_path() {
        if cfg!(windows) {
            let other = Path::new(r"D:\x\a.ts");
            assert_eq!(relative_path(Path::new(r"C:\w"), other), None);
            let spot = Spot {
                file: Some(Path::new(r"C:\w\a.ts")),
                roots: &[PathBuf::from(r"C:\w")],
                language: None,
                before: "\"",
                after: "\"",
                above: "",
                below: "",
            };
            assert_eq!(text_of(&[other.to_path_buf()], &spot), "D:/x/a.ts");
        }
    }

    #[test]
    fn case_does_not_matter_on_windows() {
        if cfg!(windows) {
            let spot = Spot {
                file: Some(Path::new(r"C:\W\src\a.rs")),
                roots: &[PathBuf::from(r"c:\w")],
                language: None,
                before: "\"",
                after: "\"",
                above: "",
                below: "",
            };
            assert_eq!(
                text_of(&[PathBuf::from(r"c:\w\src\b\c.txt")], &spot),
                "./b/c.txt"
            );
        }
    }

    #[test]
    fn a_string_gets_the_path_from_the_file() {
        assert_eq!(
            drop_at(Some("w/src/a.rs"), "let p = \"|\";", &["w/data/x.json"]),
            "../data/x.json"
        );
        assert_eq!(
            drop_at(Some("w/src/a.rs"), "let p = \"|\";", &["w/src/x.json"]),
            "./x.json"
        );
        assert_eq!(
            drop_at(Some("w/index.html"), "<img src=\"|\">", &["w/img/a b.png"]),
            "./img/a b.png"
        );
        assert_eq!(
            drop_at(Some("w/a.css"), "a { background: url(|) }", &["w/i/a.svg"]),
            "i/a.svg"
        );
    }

    #[test]
    fn several_files_close_and_open_the_string_between_them() {
        assert_eq!(
            drop_at(
                Some("w/a.json"),
                "{ \"files\": [\"|\"] }",
                &["w/b.txt", "w/c/d.txt"]
            ),
            "./b.txt\", \"./c/d.txt"
        );
    }

    #[test]
    fn a_quote_in_the_name_is_escaped() {
        assert_eq!(
            drop_at(Some("w/a.rs"), "let p = '|';", &["w/it's.txt"]),
            "./it\\'s.txt"
        );
    }

    #[test]
    fn imports_leave_out_the_extension() {
        let ts = Some("w/src/a.ts");
        assert_eq!(
            drop_at(ts, "import { b } from './|';", &["w/src/lib/b.ts"]),
            "./lib/b"
        );
        assert_eq!(drop_at(ts, "import b from \"|\";", &["w/src/B.tsx"]), "./B");
        assert_eq!(
            drop_at(ts, "import s from '|';", &["w/src/s.css"]),
            "./s.css"
        );
        assert_eq!(
            drop_at(ts, "const j = require('|');", &["w/j.json"]),
            "../j.json"
        );
        // Reading a file by its name is no import.
        assert_eq!(
            drop_at(ts, "const t = readFileSync('|');", &["w/src/b.ts"]),
            "./b.ts"
        );
    }

    #[test]
    fn several_files_in_a_list_are_quoted_and_separated_by_commas() {
        let ts = Some("w/src/app.ts");
        assert_eq!(
            drop_at(
                ts,
                "const files = [|];",
                &["w/src/a.ts", "w/lib/b.ts", "w/it's.ts"]
            ),
            "'./a.ts', '../lib/b.ts', '../it\\'s.ts'"
        );
        assert_eq!(
            drop_at(ts, "const files = [\"x\", |];", &["w/src/a.ts"]),
            "\"./a.ts\""
        );
        assert_eq!(
            drop_at(Some("w/a.rs"), "let files = [|];", &["w/b.txt", "w/c.txt"]),
            "\"./b.txt\", \"./c.txt\""
        );
        // A list the lines read do not close yet is one, a parenthesis is not.
        assert_eq!(
            drop_at(ts, "const files = [|", &["w/src/a.ts", "w/src/b.ts"]),
            "\n  './a.ts',\n  './b.ts',"
        );
        assert_eq!(
            drop_at(ts, "run(|", &["w/src/a.ts", "w/src/b.ts"]),
            "src/a.ts\nsrc/b.ts"
        );
    }

    #[test]
    fn several_files_in_a_list_over_several_lines_take_a_line_each() {
        let ts = Some("w/src/app.ts");
        let files = &["w/src/a.ts", "w/lib/b.ts", "w/it's.ts"];
        assert_eq!(
            drop_at(ts, "const files = [\n  'x.ts',\n|\n];", files),
            "  './a.ts',\n  '../lib/b.ts',\n  '../it\\'s.ts',"
        );
        // Under the line that opens the list, and after an entry, wherever on it.
        assert_eq!(
            drop_at(ts, "const files = [|\n];", &files[..2]),
            "\n  './a.ts',\n  '../lib/b.ts',"
        );
        assert_eq!(
            drop_at(
                ts,
                "export default [\n  \"x.ts\",|\n  \"y.ts\",\n];",
                &files[..2]
            ),
            "\n  \"./a.ts\",\n  \"../lib/b.ts\","
        );
        // Strict JSON keeps no comma after the last entry.
        assert_eq!(
            drop_at(
                Some("w/c.json"),
                "{\n  \"files\": [\n    \"x.txt\"|\n  ]\n}",
                &["w/a.txt", "w/b.txt"]
            ),
            ",\n    \"./a.txt\",\n    \"./b.txt\""
        );
        // A block of code takes paths as text, one to a line.
        assert_eq!(
            drop_at(ts, "if (a) {\n  |\n}", &["w/src/a.ts", "w/src/b.ts"]),
            "src/a.ts\nsrc/b.ts"
        );
    }

    #[test]
    fn an_entry_without_its_comma_is_mended_when_files_are_dropped_after_it() {
        let ts = Some("w/src/app.ts");
        let written = written_at(
            ts,
            "const f = [
  'x.ts'
|
  'y.ts',
];",
            &["w/src/a.ts"],
        );
        assert_eq!(written.text, "  './a.ts',");
        assert_eq!(written.comma_back, Some(1));
        // Nothing to mend where the entry has its comma, or the list has no entry yet.
        let kept = written_at(
            ts,
            "const f = [
  'x.ts',
|
];",
            &["w/src/a.ts"],
        );
        assert_eq!(kept.comma_back, None);
        let first = written_at(
            ts,
            "const f = [
|
];",
            &["w/src/a.ts"],
        );
        assert_eq!(first.comma_back, None);
    }

    /// The text that dropping `dropped` at the `|` of `text` leaves, as the editor writes it.
    fn dropped_into(text: &str, dropped: &[&str]) -> String {
        let written = written_at(Some("w/src/app.ts"), text, dropped);
        let drop = text.find('|').expect("a | marks the drop");
        let mut result = text.replacen('|', "", 1);
        let at = drop + written.past;
        result.insert_str(at, &written.text);
        if let Some(back) = written.comma_back {
            result.insert(at - back, ',');
        }
        result
    }

    #[test]
    fn an_entry_with_a_comment_gets_its_comma_before_the_comment() {
        let list = |entry: &str| format!("const f = [\n  {entry}\n];");
        // At the end of the line, and inside the comment, the new entries come after the comment.
        // The list keeps no comma after its last entry, as it had none.
        let expected = "const f = [\n  'x.ts', // the main one\n  './a.ts'\n];";
        for drop in ["'x.ts' // the main one|", "'x.ts' // the |main one"] {
            let result = dropped_into(&list(drop), &["w/src/a.ts"]);
            assert_eq!(result, expected, "{drop}");
        }
        // An entry that has its comma keeps it, and the comment stays where it was.
        assert_eq!(
            dropped_into(&list("'x.ts', // note|"), &["w/src/a.ts"]),
            "const f = [\n  'x.ts', // note\n  './a.ts',\n];"
        );
        // A comment on a line of its own after an entry that lacks the comma.
        assert_eq!(
            dropped_into("const f = [\n  'x.ts'\n  // more|\n];", &["w/src/a.ts"]),
            "const f = [\n  'x.ts',\n  // more\n  './a.ts'\n];"
        );
        // The opening line of the list may have one too.
        assert_eq!(
            dropped_into("const f = [ // files|\n];", &["w/src/a.ts"]),
            "const f = [ // files\n  './a.ts',\n];"
        );
    }

    #[test]
    fn an_import_without_quotes_brings_its_own() {
        let ts = Some("w/src/a.ts");
        assert_eq!(drop_at(ts, "import { b } from |", &["w/src/b.ts"]), "'./b'");
        assert_eq!(
            drop_at(ts, "import { b } from |; let a = \"x\"", &["w/src/b.ts"]),
            "\"./b\""
        );
        assert_eq!(
            drop_at(Some("w/a.scss"), "@import |", &["w/b.scss", "w/c.scss"]),
            "\"./b.scss\", \"./c.scss\""
        );
    }

    #[test]
    fn markdown_links_files_and_shows_pictures() {
        let md = Some("w/docs/guide.md");
        assert_eq!(drop_at(md, "See |", &["w/docs/api.md"]), "[api.md](api.md)");
        assert_eq!(
            drop_at(md, "|", &["w/src/lib.rs", "w/img/logo.PNG"]),
            "[lib.rs](../src/lib.rs)\n![logo](../img/logo.PNG)"
        );
        assert_eq!(
            drop_at(md, "|", &["w/docs/my notes.md"]),
            "[my notes.md](<my notes.md>)"
        );
        assert_eq!(drop_at(md, "[a](|)", &["w/docs/b.md"]), "b.md");
    }

    #[test]
    fn elsewhere_the_path_starts_at_the_workspace() {
        assert_eq!(
            drop_at(Some("w/src/a.rs"), "// see |", &["w/docs/x.md", "w/y.md"]),
            "docs/x.md\ny.md"
        );
        assert_eq!(
            drop_at(Some("w/src/a.rs"), "// see |", &["w/docs/my x.md"]),
            "\"docs/my x.md\""
        );
        assert_eq!(
            drop_at(Some("w/notes.txt"), "it's |", &["w/a.txt"]),
            "a.txt"
        );
    }

    #[test]
    fn a_document_without_a_file_gets_paths_from_the_workspace() {
        assert_eq!(drop_at(None, "|", &["w/src/a.ts"]), "src/a.ts");
        assert_eq!(drop_at(None, "'|'", &["w/src/a.ts"]), "src/a.ts");
    }

    #[test]
    fn a_file_outside_the_workspace_keeps_its_whole_path() {
        let whole = abs("elsewhere/a.txt").to_string_lossy().replace('\\', "/");
        assert_eq!(drop_at(None, "|", &["elsewhere/a.txt"]), whole);
        assert_eq!(
            drop_at(Some("w/a.rs"), "\"|\"", &["elsewhere/a.txt"]),
            "../elsewhere/a.txt"
        );
    }

    #[test]
    fn the_project_decides_how_scripts_name_each_other() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let root = dir.path().to_path_buf();
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
            std::fs::write(path, text).expect("a file");
        };
        write(
            "tsconfig.json",
            r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#,
        );
        let roots = [root.clone()];
        let from = root.join("src/deep/er/a.ts");
        let spot = |before| Spot {
            file: Some(&from),
            roots: &roots,
            language: None,
            before,
            after: "';",
            above: "",
            below: "",
        };
        let files = [root.join("src/lib/b.ts")];
        // Far up, the alias is shorter; close by, relative is as it was.
        assert_eq!(text_of(&files, &spot("import b from '")), "@/lib/b");
        assert_eq!(
            text_of(&[root.join("src/deep/er/c.ts")], &spot("import b from '")),
            "./c"
        );
        // A path read at run time is relative to the file, which no alias is.
        assert_eq!(text_of(&files, &spot("read('")), "../../lib/b.ts");

        write(
            "tsconfig.json",
            r#"{ "compilerOptions": { "moduleResolution": "nodenext" } }"#,
        );
        assert_eq!(text_of(&files, &spot("import b from '")), "../../lib/b.js");
    }
}
