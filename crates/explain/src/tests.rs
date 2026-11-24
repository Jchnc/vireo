use std::sync::Mutex;

use super::*;

/// A machine whose tools answer from a script, and remember what they were asked.
struct Machine {
    answer: fn(&str, &[&str]) -> Result<Output, RunError>,
    asked: Mutex<Vec<String>>,
}

impl Machine {
    fn new(answer: fn(&str, &[&str]) -> Result<Output, RunError>) -> Self {
        Self {
            answer,
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("lock").clone()
    }
}

impl Runner for Machine {
    fn run(&self, program: &str, args: &[&str]) -> Result<Output, RunError> {
        self.asked
            .lock()
            .expect("lock")
            .push(format!("{program} {}", args.join(" ")));
        (self.answer)(program, args)
    }
}

fn printed(stdout: &str) -> Output {
    Output {
        success: true,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

/// A machine with a compiler and Clippy that know a code and a lint each.
fn installed(program: &str, args: &[&str]) -> Result<Output, RunError> {
    match (program, args) {
        ("rustc", ["--explain", "E0425"]) => Ok(printed(
            "An unresolved name was used.\n\nErroneous code examples:\n\n```\nlet x = y;\n```\n",
        )),
        ("rustc", _) => Ok(Output {
            success: false,
            stdout: String::new(),
            stderr: "error: E9999 is not a valid error code\n".to_owned(),
        }),
        ("cargo", ["clippy", "--explain", "needless_pass_by_value"]) => Ok(printed(
            "### What it does\nChecks for functions taking arguments by value.\n",
        )),
        ("cargo", _) => Ok(printed("unknown lint: made_up\n")),
        _ => Err(RunError::Missing),
    }
}

fn subject(source: Option<&str>, code: Option<&str>, docs_url: Option<&str>) -> Subject {
    Subject {
        message: "cannot find value `y` in this scope".to_owned(),
        source: source.map(str::to_owned),
        code: code.map(str::to_owned),
        docs_url: docs_url.map(str::to_owned),
    }
}

fn ask(machine: &Machine, cache: &Cache, subject: &Subject) -> Explanation {
    explain(
        subject,
        Env {
            runner: machine,
            cache,
        },
    )
}

#[test]
fn compiler_errors_are_explained_by_the_compiler() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("rustc"), Some("E0425"), None),
    );
    assert_eq!(explanation.title, "E0425");
    assert_eq!(
        explanation.origin,
        Origin::Tool("rustc --explain E0425".to_owned())
    );
    assert!(explanation.markdown.starts_with("An unresolved name"));
    // The example is highlighted as Rust.
    assert!(explanation.markdown.contains("```rust\nlet x = y;"));
    assert_eq!(
        explanation.docs_url.as_deref(),
        Some("https://doc.rust-lang.org/error_codes/E0425.html")
    );
}

#[test]
fn a_page_the_server_linked_wins_over_ours() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("rustc"), Some("E0425"), Some("https://example.com/e")),
    );
    assert_eq!(
        explanation.docs_url.as_deref(),
        Some("https://example.com/e")
    );
}

#[test]
fn a_text_is_asked_for_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = Cache::in_dir(Some(dir.path().to_path_buf()));
    let machine = Machine::new(installed);
    let wanted = subject(Some("rustc"), Some("E0425"), None);
    let first = ask(&machine, &cache, &wanted);
    // Now the machine has lost its compiler, but the text was kept.
    let gone = Machine::new(|_, _| Err(RunError::Missing));
    let second = ask(&gone, &cache, &wanted);
    assert_eq!(first, second);
    assert_eq!(machine.asked(), ["rustc --explain E0425"]);
    assert_eq!(gone.asked(), Vec::<String>::new());
}

#[test]
fn a_missing_compiler_leaves_the_page_and_says_so() {
    let machine = Machine::new(|_, _| Err(RunError::Missing));
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("rustc"), Some("E0425"), None),
    );
    assert_eq!(explanation.origin, Origin::Page);
    assert!(explanation.markdown.contains("[!WARNING]"));
    assert!(explanation.markdown.contains("was not found"));
    assert!(explanation.docs_url.is_some());
}

#[test]
fn an_unknown_error_code_has_no_page() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("rustc"), Some("E9999"), None),
    );
    assert_eq!(explanation.origin, Origin::Nothing);
    assert!(explanation.markdown.contains("does not know `E9999`"));
    assert_eq!(explanation.docs_url, None);
}

#[test]
fn a_tool_that_fails_is_quoted() {
    let explanation = ask(
        &Machine::new(|_, _| {
            Ok(Output {
                success: false,
                stdout: String::new(),
                stderr: "\nerror: the toolchain is not installed\n".to_owned(),
            })
        }),
        &Cache::default(),
        &subject(Some("rustc"), Some("E0425"), None),
    );
    assert!(
        explanation
            .markdown
            .contains("`rustc --explain E0425` did not give")
    );
    assert!(
        explanation
            .markdown
            .contains("the toolchain is not installed")
    );
    assert!(explanation.docs_url.is_some());
}

#[test]
fn a_tool_that_hangs_is_reported() {
    let explanation = ask(
        &Machine::new(|_, _| Err(RunError::TimedOut)),
        &Cache::default(),
        &subject(Some("rustc"), Some("E0425"), None),
    );
    assert!(explanation.markdown.contains("took too long"));
}

#[test]
fn lints_are_explained_by_clippy() {
    for code in ["clippy::needless_pass_by_value", "needless_pass_by_value"] {
        let machine = Machine::new(installed);
        let explanation = ask(
            &machine,
            &Cache::default(),
            &subject(Some("clippy"), Some(code), None),
        );
        assert_eq!(
            explanation.origin,
            Origin::Tool("cargo clippy --explain needless_pass_by_value".to_owned())
        );
        assert!(explanation.markdown.contains("### What it does"));
        assert_eq!(
            explanation.docs_url.as_deref(),
            Some(
                "https://rust-lang.github.io/rust-clippy/master/index.html#needless_pass_by_value"
            )
        );
    }
}

#[test]
fn a_bare_code_is_a_lint_only_from_clippy() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("eslint"), Some("needless_pass_by_value"), None),
    );
    assert_eq!(explanation.origin, Origin::Nothing);
    assert_eq!(machine.asked(), Vec::<String>::new());
}

#[test]
fn an_unknown_lint_is_said_so() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("clippy"), Some("clippy::made_up"), None),
    );
    assert_eq!(explanation.origin, Origin::Nothing);
    assert!(explanation.markdown.contains("does not know `made_up`"));
}

#[test]
fn a_linked_page_is_offered_for_other_tools() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(
            Some("ts"),
            Some("TS2304"),
            Some("https://typescript.tv/errors/#TS2304"),
        ),
    );
    assert_eq!(explanation.origin, Origin::Page);
    assert_eq!(
        explanation.docs_url.as_deref(),
        Some("https://typescript.tv/errors/#TS2304")
    );
    assert!(explanation.markdown.contains("`ts` documents `TS2304`"));
    assert_eq!(machine.asked(), Vec::<String>::new());
}

#[test]
fn anything_else_is_left_to_a_search() {
    let machine = Machine::new(installed);
    let explanation = ask(
        &machine,
        &Cache::default(),
        &subject(Some("ruff"), Some("F401"), None),
    );
    assert_eq!(explanation.origin, Origin::Nothing);
    assert_eq!(explanation.docs_url, None);
    assert_eq!(
        explanation.search_url,
        "https://duckduckgo.com/?q=ruff%20F401%20cannot%20find%20value%20%60y%60%20in%20this%20scope"
    );
}

#[test]
fn a_diagnostic_without_a_code_is_still_answered() {
    let explanation = ask(
        &Machine::new(installed),
        &Cache::default(),
        &subject(None, None, None),
    );
    assert_eq!(explanation.title, "Diagnostic");
    assert_eq!(explanation.origin, Origin::Nothing);
}

#[test]
fn searches_use_the_first_line_only() {
    let mut long = subject(Some("tsc"), Some("TS2304"), None);
    long.message = format!("Cannot find name 'x'.\n  second line {}", "y".repeat(500));
    assert_eq!(
        text::search_url(&long),
        "https://duckduckgo.com/?q=tsc%20TS2304%20Cannot%20find%20name%20%27x%27."
    );
}

#[test]
fn only_untagged_blocks_become_rust() {
    let markdown = "Text.\n\n```\nfn a() {}\n```\n\n```compile_fail,E0425\nlet x = y;\n```\n\n\
                    ```text\nplain\n```\n\n```sh\nls\n```\n";
    let tagged = text::tag_rust_fences(markdown);
    assert!(tagged.contains("```rust\nfn a() {}\n```"));
    assert!(tagged.contains("```rust\nlet x = y;\n```"));
    assert!(tagged.contains("```text\nplain\n```"));
    assert!(tagged.contains("```sh\nls\n```"));
}

#[test]
fn error_codes_are_the_letter_and_four_digits() {
    assert!(rust::is_error_code("E0425"));
    assert!(!rust::is_error_code("E501"));
    assert!(!rust::is_error_code("E04255"));
    assert!(!rust::is_error_code("TS2304"));
    assert!(!rust::is_error_code("e0425"));
}

#[test]
fn error_codes_and_clippy_lints_have_a_documentation_page() {
    assert_eq!(
        docs_page("E0425").as_deref(),
        Some("https://doc.rust-lang.org/error_codes/E0425.html")
    );
    assert_eq!(
        docs_page("clippy::len_zero").as_deref(),
        Some("https://rust-lang.github.io/rust-clippy/master/index.html#len_zero")
    );
    assert_eq!(docs_page("unused_variables"), None);
    assert_eq!(docs_page("E04"), None);
}
