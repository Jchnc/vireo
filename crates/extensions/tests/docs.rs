//! The documentation stays accurate: manifest snippets parse, Luau examples
//! type-check against the definitions, and links and anchors resolve.
//!
//! The Luau check needs `luau-lsp`. It is found on the `PATH`, or through the
//! `VIREO_LUAU_LSP` variable, and skipped when there is none.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use vireo_extensions::{API_TYPES, Manifest};

/// What a manifest snippet that is only a part of one is completed with. The id is the one the
/// reference uses for its examples, and the command is the one its snippets refer to.
const MANIFEST_HEADER: &str =
    "id = \"acme.word-count\"\nname = \"Word Count\"\nversion = \"1.0.0\"\n";
const MANIFEST_COMMAND: &str =
    "\n[[commands]]\nid = \"acme.word-count.count\"\ntitle = \"Count Words\"\n";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the crate is two levels below the repository")
        .to_owned()
}

/// Every Markdown file that documents extensions.
fn documents() -> Vec<PathBuf> {
    let root = repository();
    let mut found = vec![
        root.join("README.md"),
        root.join("docs/user-guide.md"),
        root.join("ARCHITECTURE.md"),
        root.join("crates/extensions/README.md"),
        root.join("crates/gallery/README.md"),
    ];
    let folders = [
        root.join("docs/extensions"),
        root.join("examples/extensions"),
    ];
    for folder in folders {
        for entry in fs::read_dir(&folder).expect("a documentation folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                let readme = path.join("README.md");
                if readme.is_file() {
                    found.push(readme);
                }
            } else if path.extension().is_some_and(|extension| extension == "md") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn shown(path: &Path) -> String {
    let root = repository();
    path.strip_prefix(&root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// A fenced code block.
struct Block {
    file: PathBuf,
    /// The line the first line of code is on, counted from 1.
    line: usize,
    /// What follows the opening fence: the language, then any flags.
    info: String,
    body: String,
}

fn blocks(file: &Path, source: &str) -> Vec<Block> {
    let mut found = Vec::new();
    let mut open: Option<(usize, String, usize, Vec<&str>)> = None;
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        match &mut open {
            None => {
                if let Some(info) = trimmed.strip_prefix("```") {
                    let indent = line.len() - trimmed.len();
                    open = Some((index + 2, info.trim().to_owned(), indent, Vec::new()));
                }
            }
            Some((start, info, indent, body)) => {
                if trimmed.trim_end() == "```" {
                    found.push(Block {
                        file: file.to_owned(),
                        line: *start,
                        info: std::mem::take(info),
                        body: body.join("\n") + "\n",
                    });
                    open = None;
                } else {
                    body.push(line.get(*indent..).unwrap_or(line.trim_start()));
                }
            }
        }
    }
    assert!(open.is_none(), "{} has an unclosed code block", shown(file));
    found
}

fn all_blocks() -> Vec<Block> {
    documents()
        .iter()
        .flat_map(|file| {
            let source = fs::read_to_string(file).expect("a document");
            blocks(file, &source)
        })
        .collect()
}

/// The snippet as a whole manifest. One that starts with its own `id` is one already; any other
/// gets the header, and the command its key bindings and menus name unless it declares commands.
fn completed(snippet: &str) -> String {
    let whole = snippet
        .lines()
        .take_while(|line| !line.starts_with('['))
        .any(|line| line.starts_with("id ="));
    if whole {
        return snippet.to_owned();
    }
    let command = if snippet.contains("[[commands]]") {
        ""
    } else {
        MANIFEST_COMMAND
    };
    format!("{MANIFEST_HEADER}{snippet}{command}")
}

#[test]
fn manifest_snippets_are_valid() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for block in all_blocks().iter().filter(|block| block.info == "toml") {
        checked += 1;
        let source = completed(&block.body);
        if let Err(error) = Manifest::parse(&source, &block.file) {
            failures.push(format!("{}:{}: {error}", shown(&block.file), block.line));
        }
    }
    assert!(checked >= 20, "found only {checked} manifest snippets");
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn luau_lsp() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VIREO_LUAU_LSP") {
        return Some(PathBuf::from(path));
    }
    let name = if cfg!(windows) {
        "luau-lsp.exe"
    } else {
        "luau-lsp"
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
}

/// How strictly a pass reads the examples, and what it reports.
#[derive(Clone, Copy)]
enum Pass {
    /// What a script gets by default: the arguments, fields and results are checked.
    Default,
    /// Infers the type of every local, which finds a misspelled function of a table kept in a
    /// local (`ui.empti`) that the default does not. Its other findings are about the definitions'
    /// optional fields, not about the examples, so only these are reported.
    Names,
}

impl Pass {
    /// The lines written before an example. `ui` is a local in every extension that builds views.
    fn prelude(self) -> &'static str {
        match self {
            Self::Default => "local ui = vireo.ui\n",
            Self::Names => "--!strict\nlocal ui = vireo.ui\n",
        }
    }

    /// Whether a finding says the example is wrong. A name from the code around a snippet is
    /// unknown by design.
    fn reports(self, message: &str) -> bool {
        match self {
            Self::Default => {
                (message.starts_with("SyntaxError") || message.starts_with("TypeError"))
                    && !message.contains("Unknown global")
                    && !message.contains("Unknown require")
            }
            Self::Names => {
                message.starts_with("TypeError: Key '") && message.contains("' not found in")
            }
        }
    }
}

/// Runs luau-lsp over the examples and returns what is wrong with them, as `file:line: message`.
fn analyze(analyzer: &Path, definitions: &Path, examples: &[Block], pass: Pass) -> Vec<String> {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let paths: Vec<PathBuf> = examples
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let path = scratch.path().join(format!("snippet-{index:04}.luau"));
            fs::write(&path, format!("{}{}", pass.prelude(), block.body)).expect("write a snippet");
            path
        })
        .collect();
    let output = Command::new(analyzer)
        .arg("analyze")
        .arg("--definitions")
        .arg(definitions)
        .args(&paths)
        .output()
        .expect("run luau-lsp");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !text.contains("Failed to read definitions"),
        "the definitions do not load: {text}"
    );
    let skipped = pass.prelude().lines().count();
    let finding = Regex::new(r"snippet-(\d{4})\.luau\((\d+),\d+\): (.*)").expect("a pattern");
    finding
        .captures_iter(&text)
        .filter(|captures| pass.reports(&captures[3]))
        .map(|captures| {
            let block = &examples[captures[1].parse::<usize>().expect("an index")];
            let line = captures[2]
                .parse::<usize>()
                .expect("a line")
                .saturating_sub(skipped);
            format!(
                "{}:{}: {}",
                shown(&block.file),
                block.line + line - 1,
                &captures[3]
            )
        })
        .collect()
}

#[test]
fn luau_examples_type_check() {
    let Some(analyzer) = luau_lsp() else {
        eprintln!("luau-lsp is not on the PATH (or in VIREO_LUAU_LSP): Luau examples not checked");
        return;
    };
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let definitions = scratch.path().join("vireo.d.luau");
    fs::write(&definitions, API_TYPES).expect("write the definitions");

    let examples: Vec<Block> = all_blocks()
        .into_iter()
        .filter(|block| block.info == "luau")
        .collect();
    assert!(
        examples.len() >= 100,
        "found only {} Luau examples",
        examples.len()
    );

    let mut failures = analyze(&analyzer, &definitions, &examples, Pass::Default);
    failures.extend(analyze(&analyzer, &definitions, &examples, Pass::Names));
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// The id GitHub gives a heading: lower case, punctuation dropped, spaces as hyphens.
fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_'))
        .map(|ch| if ch == ' ' { '-' } else { ch })
        .collect()
}

/// Lines of a document outside its code blocks, with their numbers from 1.
fn prose(source: &str) -> Vec<(usize, &str)> {
    let mut inside = false;
    let mut lines = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            inside = !inside;
        } else if !inside {
            lines.push((index + 1, line));
        }
    }
    lines
}

fn anchors(source: &str) -> BTreeSet<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut found = BTreeSet::new();
    for (_, line) in prose(source) {
        let Some(heading) = line.strip_prefix('#') else {
            continue;
        };
        let text = heading.trim_start_matches('#').replace('`', "");
        let base = slug(&text);
        let count = seen.entry(base.clone()).or_insert(0);
        found.insert(if *count == 0 {
            base
        } else {
            format!("{base}-{count}")
        });
        *count += 1;
    }
    found
}

#[test]
fn links_and_anchors_resolve() {
    let link = Regex::new(r"\]\(([^)\s]+)\)").expect("a pattern");
    let mut failures = Vec::new();
    for file in documents() {
        let source = fs::read_to_string(&file).expect("a document");
        for (number, line) in prose(&source) {
            for captures in link.captures_iter(line) {
                let target = &captures[1];
                if target.contains("://") || target.starts_with("mailto:") {
                    continue;
                }
                let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
                let destination = if path.is_empty() {
                    file.clone()
                } else {
                    file.parent().expect("a folder").join(path)
                };
                let problem = if !destination.exists() {
                    Some("does not exist".to_owned())
                } else if !anchor.is_empty() {
                    let text = fs::read_to_string(&destination).unwrap_or_default();
                    (!anchors(&text).contains(anchor)).then(|| format!("has no heading `{anchor}`"))
                } else {
                    None
                };
                if let Some(problem) = problem {
                    let mut message = String::new();
                    write!(message, "{}:{number}: `{target}` {problem}", shown(&file))
                        .expect("a string takes text");
                    failures.push(message);
                }
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn the_index_leads_to_every_page() {
    let folder = repository().join("docs/extensions");
    let index = fs::read_to_string(folder.join("README.md")).expect("the index");
    let mut missing = Vec::new();
    for entry in fs::read_dir(&folder).expect("the docs folder") {
        let name = entry
            .expect("an entry")
            .file_name()
            .to_string_lossy()
            .into_owned();
        if name != "README.md"
            && Path::new(&name).extension().is_some_and(|ext| ext == "md")
            && !index.contains(&format!("]({name}"))
        // `](name)` or `](name#anchor)`
        {
            missing.push(name);
        }
    }
    assert!(missing.is_empty(), "the index does not link to {missing:?}");
}
