#![allow(clippy::assert_is_empty, clippy::single_range_in_vec_init)]

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use vireo_search::{FileMatches, SearchOptions, SearchQuery};

use super::*;
use crate::exec::ExecStream;
use crate::testing::{LocalShell, shell};

fn query(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.to_owned(),
        case_sensitive: false,
        whole_word: false,
        regex: false,
    }
}

/// A host that answers every command with the same events.
struct Canned {
    events: Vec<ExecEvent>,
    commands: Mutex<Vec<String>>,
}

impl Canned {
    fn new(events: Vec<ExecEvent>) -> Arc<Self> {
        Arc::new(Self {
            events,
            commands: Mutex::new(Vec::new()),
        })
    }

    fn output(text: &str, status: u32) -> Arc<Self> {
        Self::new(vec![
            ExecEvent::Stdout(text.as_bytes().to_vec()),
            ExecEvent::Exit(Some(status)),
        ])
    }
}

impl CommandRunner for Canned {
    fn stream(&self, command: &str) -> ExecStream {
        self.commands.lock().unwrap().push(command.to_owned());
        let (sender, receiver) = mpsc::channel();
        for event in &self.events {
            sender.send(event.clone()).unwrap();
        }
        ExecStream::from_channel(receiver)
    }
}

fn root() -> PathBuf {
    paths::root_for("box")
}

fn searcher(runner: Arc<Canned>, tool: Tool) -> RemoteSearch {
    RemoteSearch::new(runner, root(), "/srv/app".to_owned()).using(tool)
}

fn run(
    search: &RemoteSearch,
    query: &SearchQuery,
    options: &SearchOptions,
) -> (Result<SearchSummary, SearchError>, Vec<FileMatches>) {
    let found = Mutex::new(Vec::new());
    let cancel = AtomicBool::new(false);
    let result = search.search(query, options, &cancel, &|file| {
        found.lock().unwrap().push(file);
    });
    let mut files = found.into_inner().unwrap();
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    (result, files)
}

#[test]
fn ripgrep_gets_every_option_and_escapes_the_query() {
    let query = SearchQuery {
        text: "it's $(rm -rf ~)".to_owned(),
        case_sensitive: true,
        whole_word: true,
        regex: false,
    };
    let options = SearchOptions {
        include: vec!["*.rs".to_owned()],
        exclude: vec!["target/**".to_owned()],
        include_hidden: true,
        max_file_size: 1000,
        ..SearchOptions::default()
    };
    let command = search_command(Tool::Ripgrep, "/srv/my app", &query, &options, &[]);
    let inner = "cd '/srv/my app' || exit 3; exec rg --no-config --null --line-number \
                 --with-filename --no-heading --color never --no-require-git --crlf \
                 --max-filesize 1000 --hidden -g '!.git' -g '*.rs' -g '!target/**' -s -w -F \
                 -e 'it'\\''s $(rm -rf ~)' -- .";
    assert_eq!(command, posix(inner));
}

#[test]
fn ripgrep_regex_mode_adds_no_flag_and_insensitive_is_explicit() {
    let regex = SearchQuery {
        regex: true,
        ..query(r"fn \w+")
    };
    let command = search_command(Tool::Ripgrep, "/r", &regex, &SearchOptions::default(), &[]);
    assert!(command.contains(" -i "), "{command}");
    assert!(!command.contains(" -F "), "{command}");
    assert!(!command.contains(" -E "), "{command}");
    assert!(!command.contains("--hidden"), "{command}");
}

#[test]
fn grep_and_git_grep_use_extended_expressions_and_exclude_git() {
    let regex = SearchQuery {
        regex: true,
        case_sensitive: true,
        ..query("a|b")
    };
    let grep = search_command(Tool::Grep, "/r", &regex, &SearchOptions::default(), &[]);
    assert_eq!(
        grep,
        posix(
            "cd /r || exit 3; exec grep -r -n -I -H --null --color=never --exclude-dir=.git \
             -E -e 'a|b' -- ."
        )
    );
    let git = search_command(
        Tool::GitGrep,
        "/r",
        &query("x"),
        &SearchOptions::default(),
        &[],
    );
    assert_eq!(
        git,
        posix(
            "cd /r || exit 3; exec git grep -n -I --null --no-color --untracked \
             --exclude-standard -i -F -e x -- ."
        )
    );
}

#[test]
fn git_is_given_the_guard_of_a_restricted_folder_to_probe_and_to_search() {
    let guard = vec!["-c".to_owned(), "core.fsmonitor=false".to_owned()];
    let probe = probe_command("/srv/app", &guard);
    assert!(
        probe.contains("git -c core.fsmonitor=false rev-parse --is-inside-work-tree"),
        "{probe}"
    );
    let git = search_command(
        Tool::GitGrep,
        "/r",
        &query("x"),
        &SearchOptions::default(),
        &guard,
    );
    assert!(
        git.contains("exec git -c core.fsmonitor=false grep -n"),
        "{git}"
    );
    // The other tools do not read a repository.
    let ripgrep = search_command(
        Tool::Ripgrep,
        "/r",
        &query("x"),
        &SearchOptions::default(),
        &guard,
    );
    assert!(!ripgrep.contains("core.fsmonitor"), "{ripgrep}");
}

#[test]
fn a_search_in_a_folder_that_is_not_trusted_runs_git_with_the_guard() {
    vireo_git::restrict_where(|folder| folder.ends_with("untrusted-app"));
    let runner = Canned::output("", 1);
    let trusted = RemoteSearch::new(Arc::clone(&runner) as _, root(), "/srv/app".to_owned())
        .using(Tool::GitGrep);
    run(&trusted, &query("x"), &SearchOptions::default())
        .0
        .unwrap();
    let restricted = RemoteSearch::new(
        Arc::clone(&runner) as _,
        root(),
        "/srv/untrusted-app".to_owned(),
    )
    .using(Tool::GitGrep);
    run(&restricted, &query("x"), &SearchOptions::default())
        .0
        .unwrap();
    let commands = runner.commands.lock().unwrap().clone();
    assert!(
        !commands[0].contains("core.fsmonitor=false"),
        "{}",
        commands[0]
    );
    assert!(
        commands[1].contains("core.fsmonitor=false"),
        "{}",
        commands[1]
    );
    assert!(
        commands[1].contains("core.hooksPath=/dev/null"),
        "{}",
        commands[1]
    );
}

#[test]
fn hits_parse_in_every_tools_shape() {
    let hit = |path: &str, number, text: &str| Hit {
        path: path.to_owned(),
        number,
        text: text.to_owned(),
    };
    // ripgrep and grep: a colon after the number.
    assert_eq!(
        parse_hit(b"src/a.rs\x0012:let x = 1;"),
        Some(hit("src/a.rs", 12, "let x = 1;"))
    );
    // git grep: a second NUL.
    assert_eq!(
        parse_hit(b"src/a.rs\x0012\x00let x = 1;"),
        Some(hit("src/a.rs", 12, "let x = 1;"))
    );
    // grep prefixes `./`; CRLF files keep no `\r`; text may hold colons and
    // NULs.
    assert_eq!(
        parse_hit(b"./a b:c.txt\x001:a:b\x00c\r"),
        Some(hit("a b:c.txt", 1, "a:b\x00c"))
    );
    assert_eq!(parse_hit(b"a.txt\x005:"), Some(hit("a.txt", 5, "")));
    // Not hits.
    assert_eq!(parse_hit(b"Binary file x matches"), None);
    assert_eq!(parse_hit(b"a.txt\x00x:1"), None);
    assert_eq!(parse_hit(b"a.txt\x0012"), None);
    assert_eq!(parse_hit(b""), None);
}

#[test]
fn a_line_of_output_that_never_ends_does_not_fill_the_memory() {
    let long = vec![b'a'; MAX_LINE + 10];
    let mut events = vec![ExecEvent::Stdout(b"x.rs\x001:hit\n".to_vec())];
    events.push(ExecEvent::Stdout(long));
    events.push(ExecEvent::Stdout(b" more\ny.rs\x002:hit\n".to_vec()));
    events.push(ExecEvent::Exit(Some(0)));
    let (result, files) = run(
        &searcher(Canned::new(events), Tool::Ripgrep),
        &query("hit"),
        &SearchOptions::default(),
    );
    assert_eq!(result.unwrap().matches, 2);
    assert_eq!(files.len(), 2);
}

#[test]
fn results_are_grouped_by_file_with_remote_paths_mapped() {
    let runner = Canned::output(
        "src/a.rs\x003:fn main() {\nsrc/a.rs\x009:  main();\nb.rs\x001:// main\n",
        0,
    );
    let (result, files) = run(
        &searcher(runner, Tool::Ripgrep),
        &query("main"),
        &SearchOptions::default(),
    );
    let summary = result.unwrap();
    assert_eq!((summary.matches, summary.files_searched), (3, 2));
    assert!(!summary.truncated);
    assert_eq!(files[0].relative, "b.rs");
    assert_eq!(files[0].path, root().join("srv").join("app").join("b.rs"));
    assert_eq!(files[1].relative, "src/a.rs");
    let lines: Vec<_> = files[1]
        .lines
        .iter()
        .map(|l| (l.line, l.ranges.clone()))
        .collect();
    // Zero-based lines, highlights found again locally.
    assert_eq!(lines, [(2, vec![3..7]), (8, vec![2..6])]);
}

#[test]
fn the_result_limit_stops_the_search_and_reports_truncation() {
    let runner = Canned::output("a\x001:x\na\x002:x\na\x003:x\nb\x001:x\n", 0);
    let options = SearchOptions {
        max_results: 2,
        ..SearchOptions::default()
    };
    let (result, files) = run(&searcher(runner, Tool::Ripgrep), &query("x"), &options);
    let summary = result.unwrap();
    assert!(summary.truncated);
    assert_eq!(summary.matches, 2);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].lines.len(), 2);

    // Exactly at the limit is not truncation.
    let runner = Canned::output("a\x001:x\na\x002:x\n", 0);
    let (result, _) = run(&searcher(runner, Tool::Ripgrep), &query("x"), &options);
    assert!(!result.unwrap().truncated);
}

#[test]
fn a_cancelled_search_returns_what_it_has() {
    let runner = Canned::new(vec![ExecEvent::Stdout(b"a\x001:x\n".to_vec())]);
    let cancel = AtomicBool::new(true);
    let found = Mutex::new(Vec::new());
    let result = searcher(runner, Tool::Ripgrep).search(
        &query("x"),
        &SearchOptions::default(),
        &cancel,
        &|file| found.lock().unwrap().push(file),
    );
    assert_eq!(result.unwrap().matches, 0);
    assert!(found.lock().unwrap().is_empty());
}

#[test]
fn exit_codes_tell_no_match_from_failure() {
    let nothing = Canned::output("", 1);
    let (result, files) = run(
        &searcher(nothing, Tool::Ripgrep),
        &query("x"),
        &SearchOptions::default(),
    );
    assert_eq!(result.unwrap().matches, 0);
    assert!(files.is_empty());

    let broken = Canned::new(vec![
        ExecEvent::Stderr(b"rg: regex parse error\n".to_vec()),
        ExecEvent::Exit(Some(2)),
    ]);
    let (result, _) = run(
        &searcher(broken, Tool::Ripgrep),
        &query("x"),
        &SearchOptions::default(),
    );
    assert!(matches!(result, Err(SearchError::Failed(m)) if m == "rg: regex parse error"));

    // Unreadable files make ripgrep exit 2 even when it found things.
    let partial = Canned::new(vec![
        ExecEvent::Stdout(b"a\x001:x\n".to_vec()),
        ExecEvent::Stderr(b"permission denied\n".to_vec()),
        ExecEvent::Exit(Some(2)),
    ]);
    let (result, files) = run(
        &searcher(partial, Tool::Ripgrep),
        &query("x"),
        &SearchOptions::default(),
    );
    assert_eq!(result.unwrap().matches, 1);
    assert_eq!(files.len(), 1);

    let dropped = Canned::new(vec![]);
    let (result, _) = run(
        &searcher(dropped, Tool::Ripgrep),
        &query("x"),
        &SearchOptions::default(),
    );
    assert!(matches!(result, Err(SearchError::Failed(_))));
}

#[test]
fn bad_queries_fail_before_anything_runs() {
    let runner = Canned::output("", 1);
    let search = searcher(Arc::clone(&runner), Tool::Ripgrep);
    let regex = SearchQuery {
        regex: true,
        ..query("(")
    };
    let (result, _) = run(&search, &regex, &SearchOptions::default());
    assert!(matches!(result, Err(SearchError::InvalidRegex(_))));
    let (result, _) = run(&search, &query(""), &SearchOptions::default());
    assert!(matches!(result, Err(SearchError::EmptyQuery)));
    let globs = SearchOptions {
        include: vec!["[".to_owned()],
        ..SearchOptions::default()
    };
    let (result, _) = run(&search, &query("x"), &globs);
    assert!(matches!(result, Err(SearchError::InvalidGlob(_))));
    assert!(runner.commands.lock().unwrap().is_empty());
}

#[test]
fn fallback_tools_get_their_results_filtered_like_a_local_search() {
    let runner = Canned::output(
        "./src/a.rs\x001:needle\n./.hidden/b.rs\x001:needle\n./docs/c.md\x001:needle\n\
         ./src/d.rs\x001:no match here\n",
        0,
    );
    let options = SearchOptions {
        include: vec!["*.rs".to_owned()],
        ..SearchOptions::default()
    };
    let (result, files) = run(&searcher(runner, Tool::Grep), &query("needle"), &options);
    let names: Vec<_> = files.iter().map(|f| f.relative.as_str()).collect();
    // Hidden folder, the wrong extension, and a line the query does not
    // match (grep's idea of a match differed) are all dropped.
    assert_eq!(names, ["src/a.rs"]);
    assert_eq!(result.unwrap().matches, 1);
}

#[test]
fn the_installed_tool_is_found_once_and_remembered() {
    let rg = Canned::output("rg\n", 0);
    let search = RemoteSearch::new(Arc::clone(&rg) as _, root(), "/srv/app".to_owned());
    assert_eq!(search.tool().unwrap(), Tool::Ripgrep);
    assert_eq!(search.tool().unwrap(), Tool::Ripgrep);
    assert_eq!(rg.commands.lock().unwrap().len(), 1);
    assert!(rg.commands.lock().unwrap()[0].starts_with("sh -c 'cd /srv/app || exit 3;"));

    for (answer, tool) in [("git\n", Tool::GitGrep), ("grep\n", Tool::Grep)] {
        let search = RemoteSearch::new(Canned::output(answer, 0), root(), "/r".to_owned());
        assert_eq!(search.tool().unwrap(), tool);
    }
    let none = RemoteSearch::new(Canned::output("none\n", 0), root(), "/r".to_owned());
    assert!(matches!(none.tool(), Err(SearchError::Failed(m)) if m.contains("neither")));

    let missing = Canned::new(vec![
        ExecEvent::Stderr(b"sh: cd: /gone: No such file\n".to_vec()),
        ExecEvent::Exit(Some(3)),
    ]);
    let search = RemoteSearch::new(missing, root(), "/gone".to_owned());
    assert!(matches!(search.tool(), Err(SearchError::Failed(m)) if m.contains("/gone")));
}

// The tests below run the real commands with this machine's shell and the
// `grep` and `git` it has, so the output formats are the real ones.

fn tools_present() -> bool {
    LocalShell::available() && which("grep") && which("git")
}

fn which(program: &str) -> bool {
    shell(&format!("{program} --version >/dev/null 2>&1"))
        .status()
        .is_ok_and(|status| status.success())
}

/// A folder holding a git repository with ignored, hidden and binary files.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &[u8]| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("src/a.rs", b"fn needle() {}\nlet x = 1;\nNEEDLE again\n");
    write("src/odd name's.rs", b"// needle\r\n");
    write("docs/guide.md", b"a needle in docs\n");
    write("ignored.log", b"needle in an ignored file\n");
    write(".hidden/h.rs", b"needle hidden\n");
    write("bin.dat", b"needle\0binary");
    write(".gitignore", b"*.log\n");
    // `git grep` searches the untracked files that are not ignored too, so
    // nothing needs adding.
    vireo_git::Repository::init(dir.path()).unwrap();
    dir
}

fn on_this_machine(dir: &Path, tool: Option<Tool>) -> RemoteSearch {
    let root = dir.to_string_lossy().replace('\\', "/");
    let search = RemoteSearch::new(Arc::new(LocalShell), PathBuf::from("/vireo-ssh/box"), root);
    match tool {
        Some(tool) => search.using(tool),
        None => search,
    }
}

fn relatives(files: &[FileMatches]) -> Vec<&str> {
    files.iter().map(|file| file.relative.as_str()).collect()
}

#[test]
fn real_git_grep_honours_gitignore_and_skips_binary_files() {
    if !tools_present() {
        eprintln!("skipped: needs sh, grep and git");
        return;
    }
    let dir = project();
    let search = on_this_machine(dir.path(), None);
    assert_eq!(search.tool().unwrap(), Tool::GitGrep);

    let (result, files) = run(&search, &query("needle"), &SearchOptions::default());

    assert_eq!(
        relatives(&files),
        ["docs/guide.md", "src/a.rs", "src/odd name's.rs"]
    );
    let a = &files[1];
    assert_eq!(a.lines.len(), 2, "case-insensitive finds NEEDLE too");
    assert_eq!(
        (a.lines[0].line, a.lines[0].ranges.clone()),
        (0, vec![3..9])
    );
    assert_eq!(a.lines[1].line, 2);
    assert_eq!(files[2].lines[0].text, "// needle", "no carriage return");
    assert_eq!(result.unwrap().matches, 4);
}

#[test]
fn real_git_grep_applies_case_words_regex_and_globs() {
    if !tools_present() {
        eprintln!("skipped: needs sh, grep and git");
        return;
    }
    let dir = project();
    let search = on_this_machine(dir.path(), Some(Tool::GitGrep));

    let sensitive = SearchQuery {
        case_sensitive: true,
        ..query("needle")
    };
    let (_, files) = run(&search, &sensitive, &SearchOptions::default());
    assert_eq!(files.iter().map(|f| f.lines.len()).sum::<usize>(), 3);

    let words = SearchQuery {
        whole_word: true,
        ..query("need")
    };
    assert!(run(&search, &words, &SearchOptions::default()).1.is_empty());

    let regex = SearchQuery {
        regex: true,
        ..query("fn [a-z]+\\(")
    };
    let (_, files) = run(&search, &regex, &SearchOptions::default());
    assert_eq!(relatives(&files), ["src/a.rs"]);

    let globs = SearchOptions {
        include: vec!["*.md".to_owned()],
        ..SearchOptions::default()
    };
    let (_, files) = run(&search, &query("needle"), &globs);
    assert_eq!(relatives(&files), ["docs/guide.md"]);
    let globs = SearchOptions {
        exclude: vec!["docs".to_owned(), "src/odd*".to_owned()],
        ..SearchOptions::default()
    };
    let (_, files) = run(&search, &query("needle"), &globs);
    assert_eq!(relatives(&files), ["src/a.rs"]);
}

#[test]
fn real_grep_fallback_filters_hidden_and_binary_files() {
    if !tools_present() {
        eprintln!("skipped: needs sh, grep and git");
        return;
    }
    let dir = project();
    let search = on_this_machine(dir.path(), Some(Tool::Grep));

    let (result, files) = run(&search, &query("needle"), &SearchOptions::default());

    // Plain grep knows nothing of .gitignore, so the log file is found, but
    // hidden folders and binary files are not.
    assert_eq!(
        relatives(&files),
        [
            "docs/guide.md",
            "ignored.log",
            "src/a.rs",
            "src/odd name's.rs"
        ]
    );
    assert_eq!(result.unwrap().matches, 5);
    let hidden = SearchOptions {
        include_hidden: true,
        ..SearchOptions::default()
    };
    let (_, files) = run(&search, &query("needle"), &hidden);
    assert!(relatives(&files).contains(&".hidden/h.rs"));
}

#[test]
fn a_missing_folder_is_reported() {
    if !tools_present() {
        eprintln!("skipped: needs sh, grep and git");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    let search = on_this_machine(&gone, None);
    assert!(matches!(search.tool(), Err(SearchError::Failed(_))));
}

#[test]
fn replacing_through_a_file_system_rewrites_what_the_search_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "one needle\ntwo\r\nthree needle needle\n").unwrap();
    let hits = vec![
        {
            let matcher = LineMatcher::new(&query("needle")).unwrap();
            matcher.line(0, "one needle")
        },
        LineMatcher::new(&query("needle"))
            .unwrap()
            .line(2, "three needle needle"),
    ];
    let replacement = vireo_search::Replacement::new(&query("needle"), "pin").unwrap();
    let fs = vireo_fs::local();

    let outcome = futures::executor::block_on(replacement.replace_file_on(&*fs, &path, &hits));

    // The file has mixed line endings, which is refused as it is locally.
    assert!(matches!(
        outcome,
        Err(vireo_search::ReplaceError::MixedLineEndings)
    ));
    std::fs::write(&path, "one needle\ntwo\nthree needle needle\n").unwrap();
    let outcome = futures::executor::block_on(replacement.replace_file_on(&*fs, &path, &hits));
    assert_eq!(outcome.unwrap(), 3);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "one pin\ntwo\nthree pin pin\n"
    );
    // Searching again for the old lines now finds them changed.
    let again = futures::executor::block_on(replacement.replace_file_on(&*fs, &path, &hits));
    assert!(matches!(again, Err(vireo_search::ReplaceError::Changed)));
}

#[test]
fn searching_over_ssh_runs_on_the_host_and_maps_paths_back() {
    use crate::RemoteFs;
    use crate::testing::{KeyLogin, ServerOptions};

    if !tools_present() {
        eprintln!("skipped: needs sh, grep and git");
        return;
    }
    let login = KeyLogin::with(ServerOptions {
        run_shell: true,
        ..ServerOptions::default()
    });
    let write = |name: &str, text: &str| {
        let path = login.server.on_disk(&format!("/home/tester/proj/{name}"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "src/a.rs",
        "fn needle() {}
let x = 1;
",
    );
    write(
        "docs/b.md",
        "no match here
",
    );
    let fs = RemoteFs::new(login.connect());
    let folder = fs.to_local("/home/tester/proj");
    let search = fs.text_search(&folder).expect("the folder is on the host");

    let (result, files) = run(&search, &query("needle"), &SearchOptions::default());

    assert_eq!(result.unwrap().matches, 1);
    assert_eq!(relatives(&files), ["src/a.rs"]);
    assert_eq!(files[0].path, folder.join("src").join("a.rs"));
    assert_eq!(
        fs.to_remote(&files[0].path).unwrap(),
        "/home/tester/proj/src/a.rs"
    );
    assert_eq!(files[0].lines[0].ranges, [3..9]);

    // A folder that is not on this host cannot be searched.
    assert!(fs.text_search(Path::new("/vireo-ssh/other/x")).is_none());
}

/// A host that only transfers files: it refuses every command.
struct FilesOnly;

impl CommandRunner for FilesOnly {
    fn stream(&self, _: &str) -> ExecStream {
        panic!("a connection for files must not be asked to run a program");
    }

    fn allows_exec(&self) -> bool {
        false
    }
}

#[test]
fn a_connection_for_files_does_not_search_and_says_why() {
    let search = RemoteSearch::new(Arc::new(FilesOnly), root(), "/srv".to_owned());
    let result = search.search(
        &query("needle"),
        &SearchOptions::default(),
        &AtomicBool::new(false),
        &|_| {},
    );
    let Err(SearchError::Failed(message)) = result else {
        panic!("the search fails, got {result:?}");
    };
    assert!(message.contains("SSH connection"), "{message}");
}

#[test]
fn a_connection_for_files_searches_by_reading_them_when_it_has_the_files() {
    let dir = tempfile::tempdir().expect("a temp folder");
    std::fs::create_dir(dir.path().join("src")).expect("makes a folder");
    std::fs::write(
        dir.path().join("src").join("a.rs"),
        "let needle = 1;
",
    )
    .expect("writes");
    let search = RemoteSearch::new(
        Arc::new(FilesOnly),
        dir.path().to_path_buf(),
        "/".to_owned(),
    )
    .reading_files_through(vireo_fs::local());
    let found = Mutex::new(Vec::new());
    let summary = search
        .search(
            &query("needle"),
            &SearchOptions::default(),
            &AtomicBool::new(false),
            &|file| found.lock().unwrap().push(file.relative),
        )
        .expect("searches");
    assert_eq!(*found.lock().unwrap(), ["src/a.rs"]);
    assert_eq!(summary.matches, 1);
}

#[test]
fn a_file_name_with_a_newline_does_not_forge_a_hit_for_another_file() {
    // A folder named "q\nsub" holding f, and one named "q\n..": the program prints the names
    // as they are, and the newline cuts each into two lines.
    let runner = Canned::output(
        "./q\nsub/f\x003:forged\n./q\n../X/f\x004:forged\nreal.rs\x001:forged\n",
        0,
    );
    let (result, files) = run(
        &searcher(runner, Tool::Ripgrep),
        &query("forged"),
        &SearchOptions::default(),
    );
    let names: Vec<_> = files.iter().map(|file| file.relative.as_str()).collect();
    assert_eq!(names, ["real.rs"]);
    assert_eq!(result.unwrap().matches, 1);
}

#[test]
fn a_hit_that_climbs_out_of_the_folder_or_is_not_a_name_here_is_left_out() {
    let runner = Canned::output(
        "../x\x001:hit\n/etc/hosts\x001:hit\na/../b\x001:hit\nok/c.rs\x001:hit\n",
        0,
    );
    let (_, files) = run(
        &searcher(runner, Tool::Ripgrep),
        &query("hit"),
        &SearchOptions::default(),
    );
    let names: Vec<_> = files.iter().map(|file| file.relative.as_str()).collect();
    assert_eq!(names, ["ok/c.rs"]);
}

#[test]
#[cfg(windows)]
fn a_hit_in_a_file_named_like_a_drive_or_a_share_is_left_out_on_windows() {
    let runner = Canned::output(
        "C:\\Users\\me\\notes.txt\x001:hit\n\\\\attacker\\share\\x\x001:hit\nok.rs\x001:hit\n",
        0,
    );
    let (_, files) = run(
        &searcher(runner, Tool::Ripgrep),
        &query("hit"),
        &SearchOptions::default(),
    );
    assert_eq!(files.len(), 1);
    assert!(files[0].path.starts_with(root()));
}
