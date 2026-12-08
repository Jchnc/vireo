//! What real language servers answer a hover with, as the editor's popup receives it.
//!
//! Ignored by default because each test needs its server installed, and skips itself when the
//! server is not found. Run them with
//! `cargo test -p vireo-lsp --test hover_servers -- --ignored --nocapture`, which prints what
//! every server said.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use ropey::Rope;
use vireo_editor_core::Point;
use vireo_lsp::{LanguageServer, ServerEvent, ServerRegistry, hover_markdown};

const LOADING: Duration = Duration::from_secs(120);

/// A word of the source to hover and what its hover has to say.
struct Probe {
    /// Text that starts at the hovered word, found in the source.
    at: &'static str,
    /// Pieces of the Markdown the popup is made from.
    says: &'static [&'static str],
}

/// Where the first place `needle` is in `source`, as a row and a column.
fn locate(source: &str, needle: &str) -> Point {
    let at = source
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} is in the source"));
    let row = source[..at].matches('\n').count();
    let column = at - source[..at].rfind('\n').map_or(0, |newline| newline + 1);
    Point { row, column }
}

/// Opens `source` as `file` of a folder holding `project`, and hovers each probe, waiting for a
/// server that is still loading to answer the first. Returns without a word when the server for
/// `language` is not installed.
fn hovers(
    language: &str,
    language_id: &str,
    file: &str,
    project: &[(&str, &str)],
    source: &str,
    probes: &[Probe],
) {
    let Some(config) = ServerRegistry::builtin().find(language) else {
        eprintln!("{language}: no language server installed, skipped");
        return;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    for (name, text) in project {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("mkdir");
        fs::write(path, text).expect("write");
    }
    let main = root.join(file);
    fs::create_dir_all(main.parent().expect("a folder")).expect("mkdir");
    fs::write(&main, source).expect("write");
    let rope = Rope::from_str(source);

    let (events, received) = mpsc::channel();
    let server = LanguageServer::start(&config, root, move |event| {
        let _ = events.send(event);
    })
    .expect("starts");
    server
        .did_open(&main, language_id, 1, &rope)
        .expect("opens");
    // Servers that analyze the project first say so with their first diagnostics.
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match received.recv_timeout(Duration::from_secs(2)) {
            Ok(ServerEvent::Diagnostics { .. }) => break,
            Ok(ServerEvent::Exited { status, stderr }) => {
                panic!("server exited: {status:?} {stderr:?}")
            }
            _ => {}
        }
    }

    for probe in probes {
        let point = locate(source, probe.at);
        let text = ask(&server, &main, &rope, point);
        eprintln!("--- {language}: {}\n{text}\n", probe.at);
        for piece in probe.says {
            assert!(
                text.contains(piece),
                "{language}: the hover of {:?} lacks {piece:?}: {text}",
                probe.at
            );
        }
    }
    server.shutdown();
}

/// The hover at `point`, asked again while the server has nothing to say as it loads.
fn ask(server: &LanguageServer, path: &Path, rope: &Rope, point: Point) -> String {
    let deadline = Instant::now() + LOADING;
    loop {
        let started = Instant::now();
        // A server that is indexing says its answer went stale, which is asked again.
        let answer = match block_on(server.hover(path, rope, point)) {
            Err(error) if error.is_stale() => None,
            other => other
                .expect("hover answers")
                .map(|hover| hover_markdown(hover.contents))
                .filter(|text| !text.trim().is_empty()),
        };
        if let Some(text) = answer {
            eprintln!("answered in {:?}", started.elapsed());
            return text;
        }
        assert!(Instant::now() < deadline, "no hover at {point:?}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

const TYPESCRIPT: &str = r#"type PropertyType = "apartment" | "house" | "studio";
type Tenure = "freehold" | "leasehold";

declare function enumValues<T extends string>(): <const V extends readonly T[]>(values: V) => V;

/** The types people live in, in the order they are listed. */
export const residentialTypes = [
  "apartment",
  "house",
] as const satisfies readonly PropertyType[];

export const tenures = enumValues<Tenure>()([
  "freehold",
  "leasehold",
]);

/**
 * Adds two numbers.
 *
 * @param a the first
 * @param b the second
 * @returns their sum
 * @example
 * add(1, 2);
 */
export function add(a: number, b: number): number {
  return a + b;
}

const total = add(1, 2);
"#;

#[test]
#[ignore = "needs typescript-language-server"]
fn typescript_says_the_type_and_the_docs() {
    hovers(
        "TypeScript",
        "typescript",
        "main.ts",
        &[(
            "tsconfig.json",
            r#"{"compilerOptions": {"strict": true, "target": "es2022", "module": "esnext"}}"#,
        )],
        TYPESCRIPT,
        &[
            // The type the server works out comes with the doc comment.
            Probe {
                at: "residentialTypes =",
                says: &[
                    "const residentialTypes: readonly [\"apartment\", \"house\"]",
                    "The types people live in",
                ],
            },
            // And a declaration nobody commented still has its type.
            Probe {
                at: "tenures =",
                says: &["const tenures: readonly [\"freehold\", \"leasehold\"]"],
            },
            Probe {
                at: "add(a",
                says: &[
                    "function add(a: number, b: number): number",
                    "Adds two numbers.",
                    "@param",
                    "@returns",
                    "@example",
                ],
            },
            Probe {
                at: "total =",
                says: &["const total: number"],
            },
        ],
    );
}

const PYTHON: &str = r#"def add(a: int, b: int) -> int:
    """Adds two numbers.

    Args:
        a: the first
        b: the second
    """
    return a + b


total = add(1, 2)
"#;

#[test]
#[ignore = "needs pyright or basedpyright"]
fn python_says_the_signature_and_the_docstring() {
    hovers(
        "Python",
        "python",
        "main.py",
        &[],
        PYTHON,
        &[
            Probe {
                at: "add(a",
                says: &["def add(", "a: int,", "-> int", "Adds two numbers."],
            },
            Probe {
                at: "total =",
                says: &["total: int"],
            },
        ],
    );
}

const RUST: &str = "/// Adds two numbers.\n///\n/// # Examples\n///\n/// ```\n/// assert_eq!(probe::add(1, 2), 3);\n/// ```\npub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n\nfn main() {\n    let total = add(1, 2);\n    println!(\"{total}\");\n}\n";

#[test]
#[ignore = "needs rust-analyzer"]
fn rust_says_the_signature_and_the_docs() {
    hovers(
        "Rust",
        "rust",
        "src/main.rs",
        &[(
            "Cargo.toml",
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )],
        RUST,
        &[
            Probe {
                at: "add(a",
                says: &["pub fn add(a: u32, b: u32) -> u32", "Adds two numbers."],
            },
            Probe {
                at: "total =",
                says: &["let total: u32"],
            },
        ],
    );
}

const LUAU: &str = "--- Adds two numbers.\nlocal function add(a: number, b: number): number\n\treturn a + b\nend\n\nlocal total = add(1, 2)\nprint(total)\n";

#[test]
#[ignore = "needs luau-lsp"]
fn luau_says_the_signature() {
    hovers(
        "Luau",
        "luau",
        "main.luau",
        &[],
        LUAU,
        &[Probe {
            at: "add(a",
            says: &["add"],
        }],
    );
}
