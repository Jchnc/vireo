//! Project search on the host.
//!
//! A connection that only transfers files cannot run anything, so there the files are read
//! and searched here instead (see [`read_search`](crate::read_search)).
//!
//! The search runs where the files are: ripgrep when the host has it, else
//! `git grep` inside a work tree (which honours `.gitignore` too), else plain
//! `grep -r`. The program's output is read while it runs, turned into the
//! same [`FileMatches`] a local search produces, and cut short when the
//! result limit is reached or the search is cancelled; dropping the output
//! stream ends the program.
//!
//! All three print `path`, a NUL byte, the line number, a separator and the
//! line, which this module parses without ambiguity even for odd file names.
//! The matches within a line are found again here with the
//! [`LineMatcher`] a local search uses, so highlighting, regular expression
//! syntax and the shortening of long lines are the same everywhere.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use vireo_fs::Fs;
use vireo_search::{
    FileMatches, LineMatch, LineMatcher, PathFilter, SearchError, SearchOptions, SearchQuery,
    SearchSummary, TextSearch,
};

use crate::exec::{CommandRunner, ExecEvent, Wait};
use crate::paths;
use crate::read_search;
use crate::shell::{posix, quote};

/// How long the probe for installed tools may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
/// How often a running search looks at the cancel flag.
const POLL: Duration = Duration::from_millis(50);
/// How much of a search program's complaints are kept.
const MAX_STDERR: usize = 8 * 1024;
/// Exit code the scripts use when the folder cannot be entered.
const NO_SUCH_FOLDER: u32 = 3;

/// The program a search runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Ripgrep,
    GitGrep,
    Grep,
}

impl Tool {
    /// Whether the program cannot apply every filter of the search itself,
    /// so its results are checked and its regular expressions verified here.
    fn needs_checking(self) -> bool {
        self != Self::Ripgrep
    }
}

/// Searches a folder of a host with the programs installed there.
pub struct RemoteSearch {
    runner: Arc<dyn CommandRunner>,
    /// The virtual directory standing for the host's `/`.
    fs_root: PathBuf,
    /// The folder searched, as a path on the host.
    root: String,
    tool: OnceLock<Tool>,
    /// The files of the host, to search by reading them where no program may be run.
    fs: Option<Arc<dyn Fs>>,
}

impl RemoteSearch {
    /// Searches `root`, a path on the host whose files appear under the
    /// virtual directory `fs_root`, with commands run by `runner`.
    pub fn new(runner: Arc<dyn CommandRunner>, fs_root: PathBuf, root: String) -> Self {
        Self {
            runner,
            fs_root,
            root,
            tool: OnceLock::new(),
            fs: None,
        }
    }

    /// Searches by reading the files through `fs` where the host may not run programs, instead of
    /// failing.
    #[must_use]
    pub fn reading_files_through(mut self, fs: Arc<dyn Fs>) -> Self {
        self.fs = Some(fs);
        self
    }

    #[cfg(test)]
    fn using(self, tool: Tool) -> Self {
        let _ = self.tool.set(tool);
        self
    }

    /// What git is given before its command: nothing in a folder that is trusted. In one that
    /// is not, a repository can name programs git starts when it reads its index.
    fn git_guard(&self) -> Vec<String> {
        let folder = paths::to_local(&self.fs_root, &self.root);
        vireo_git::guard_arguments(&folder, vireo_git::Place::Host)
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    /// The program to search with, found out on first use.
    fn tool(&self) -> Result<Tool, SearchError> {
        if let Some(tool) = self.tool.get() {
            return Ok(*tool);
        }
        if !self.runner.allows_exec() {
            // Short, since it is read in a narrow line under the search box.
            return Err(failed("search needs an SSH connection"));
        }
        let output = self
            .runner
            .stream(&probe_command(&self.root, &self.git_guard()))
            .collect(PROBE_TIMEOUT)
            .ok_or_else(|| failed("the host did not answer"))?;
        if output.status == Some(NO_SUCH_FOLDER) {
            return Err(failed(&format!("cannot open {}", self.root)));
        }
        let tool = match output.stdout_text().trim() {
            "rg" => Tool::Ripgrep,
            "git" => Tool::GitGrep,
            "grep" => Tool::Grep,
            "" if !output.stderr.is_empty() => return Err(failed(&output.stderr_text())),
            _ => {
                return Err(failed(
                    "the host has neither ripgrep, git nor grep installed",
                ));
            }
        };
        Ok(*self.tool.get_or_init(|| tool))
    }
}

fn failed(message: &str) -> SearchError {
    SearchError::Failed(message.to_owned())
}

impl TextSearch for RemoteSearch {
    fn search(
        &self,
        query: &SearchQuery,
        options: &SearchOptions,
        cancel: &AtomicBool,
        on_file: &(dyn Fn(FileMatches) + Sync),
    ) -> Result<SearchSummary, SearchError> {
        // Checked before anything is sent, with the messages a local search
        // gives for the same mistakes.
        if !self.runner.allows_exec()
            && let Some(fs) = &self.fs
        {
            let root = paths::to_local(&self.fs_root, &self.root);
            return read_search::search(&**fs, &root, query, options, cancel, on_file);
        }
        let matcher = LineMatcher::new(query)?;
        let filter = PathFilter::new(options)?;
        let tool = self.tool()?;

        let command = search_command(tool, &self.root, query, options, &self.git_guard());
        let stream = self.runner.stream(&command);
        let mut results = Results {
            matcher: &matcher,
            filter: tool.needs_checking().then_some(&filter),
            fs_root: &self.fs_root,
            root: &self.root,
            max: options.max_results,
            on_file,
            current: None,
            torn: false,
            summary: SearchSummary::default(),
        };
        let mut lines = LineSplitter::default();
        let (mut status, mut stderr) = (None, Vec::new());
        let mut full = false;

        'running: loop {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            match stream.next(POLL) {
                Ok(ExecEvent::Stdout(data)) => {
                    for line in lines.push(&data) {
                        if !results.take(&line) {
                            full = true;
                            break 'running;
                        }
                    }
                }
                Ok(ExecEvent::Stderr(data)) => {
                    let room = MAX_STDERR.saturating_sub(stderr.len());
                    stderr.extend_from_slice(&data[..data.len().min(room)]);
                }
                Ok(ExecEvent::Exit(code)) => status = code,
                Err(Wait::Quiet) => {}
                Err(Wait::Finished) => {
                    if let Some(line) = lines.finish() {
                        full = !results.take(&line);
                    }
                    break;
                }
            }
        }
        // The program's work is of no interest any more.
        drop(stream);

        let cancelled = cancel.load(Ordering::Relaxed);
        let mut summary = results.finish();
        summary.truncated = full;
        if !full && !cancelled {
            check_exit(status, &stderr, summary.matches)?;
        }
        Ok(summary)
    }
}

/// Turns the exit status into an error when the program did not manage to
/// search. grep and ripgrep end with 1 when nothing matched, and with 2 when
/// something could not be read, which only matters if nothing was found.
fn check_exit(status: Option<u32>, stderr: &[u8], found: usize) -> Result<(), SearchError> {
    let complaint = String::from_utf8_lossy(stderr).trim().to_owned();
    match status {
        Some(0 | 1) => Ok(()),
        Some(NO_SUCH_FOLDER) => Err(failed(&complaint)),
        _ if found > 0 => Ok(()),
        Some(code) if complaint.is_empty() => Err(failed(&format!("the search failed ({code})"))),
        None if complaint.is_empty() => Err(failed("the connection ended during the search")),
        _ => Err(failed(&complaint)),
    }
}

/// Finds the search program installed on the host: a word on standard
/// output, `rg`, `git` (a work tree and `git grep`), `grep` or `none`.
fn probe_command(root: &str, guard: &[String]) -> String {
    let git = guard.iter().fold(String::from("git"), |mut line, arg| {
        line.push(' ');
        line.push_str(&quote(arg));
        line
    });
    let script = format!(
        "cd {root} || exit {NO_SUCH_FOLDER}; \
         if command -v rg >/dev/null 2>&1; then echo rg; \
         elif command -v git >/dev/null 2>&1 && {git} rev-parse --is-inside-work-tree >/dev/null 2>&1; then echo git; \
         elif command -v grep >/dev/null 2>&1; then echo grep; \
         else echo none; fi",
        root = quote(root),
    );
    posix(&script)
}

/// The command that searches `root` for `query`. `guard` is what git is given before its command.
pub(crate) fn search_command(
    tool: Tool,
    root: &str,
    query: &SearchQuery,
    options: &SearchOptions,
    guard: &[String],
) -> String {
    let words = match tool {
        Tool::Ripgrep => ripgrep_words(query, options),
        Tool::GitGrep => git_grep_words(query, guard),
        Tool::Grep => grep_words(query),
    };
    let command = words.iter().map(|word| quote(word)).collect::<Vec<_>>();
    posix(&format!(
        "cd {} || exit {NO_SUCH_FOLDER}; exec {}",
        quote(root),
        command.join(" ")
    ))
}

/// What a tool is told about the query: letter case (`None` where
/// sensitive is the default), whole words, and which of literal text and
/// regular expressions needs a flag (`None` where regular expressions are
/// the default).
struct Dialect {
    case_sensitive: Option<&'static str>,
    case_insensitive: &'static str,
    regex: Option<&'static str>,
    literal: &'static str,
}

fn matching_flags(query: &SearchQuery, words: &mut Vec<String>, dialect: &Dialect) {
    let case = if query.case_sensitive {
        dialect.case_sensitive
    } else {
        Some(dialect.case_insensitive)
    };
    words.extend(case.map(str::to_owned));
    if query.whole_word {
        words.push("-w".to_owned());
    }
    let mode = if query.regex {
        dialect.regex
    } else {
        Some(dialect.literal)
    };
    words.extend(mode.map(str::to_owned));
}

fn ripgrep_words(query: &SearchQuery, options: &SearchOptions) -> Vec<String> {
    let mut words: Vec<String> = [
        "rg",
        // A user's configuration file would change what the flags mean.
        "--no-config",
        "--null",
        "--line-number",
        "--with-filename",
        "--no-heading",
        "--color",
        "never",
        // Projects are opened before `git init`, and ignore files should
        // still count there, as in the local search.
        "--no-require-git",
        "--crlf",
        "--max-filesize",
    ]
    .map(str::to_owned)
    .into();
    words.push(options.max_file_size.to_string());
    if options.include_hidden {
        words.push("--hidden".to_owned());
    }
    // The same globs, in the same order, the local walk adds as overrides.
    words.extend(["-g".to_owned(), "!.git".to_owned()]);
    for glob in &options.include {
        words.extend(["-g".to_owned(), glob.clone()]);
    }
    for glob in &options.exclude {
        words.extend(["-g".to_owned(), format!("!{glob}")]);
    }
    let ripgrep = Dialect {
        case_sensitive: Some("-s"),
        case_insensitive: "-i",
        regex: None,
        literal: "-F",
    };
    matching_flags(query, &mut words, &ripgrep);
    words.extend(["-e".to_owned(), query.text.clone()]);
    words.extend(["--".to_owned(), ".".to_owned()]);
    words
}

fn git_grep_words(query: &SearchQuery, guard: &[String]) -> Vec<String> {
    let mut words = vec!["git".to_owned()];
    words.extend(guard.iter().cloned());
    words.extend(
        [
            "grep",
            "-n",
            "-I",
            "--null",
            "--no-color",
            "--untracked",
            "--exclude-standard",
        ]
        .map(str::to_owned),
    );
    let git = Dialect {
        case_sensitive: None,
        case_insensitive: "-i",
        regex: Some("-E"),
        literal: "-F",
    };
    matching_flags(query, &mut words, &git);
    words.extend(["-e".to_owned(), query.text.clone()]);
    words.extend(["--".to_owned(), ".".to_owned()]);
    words
}

fn grep_words(query: &SearchQuery) -> Vec<String> {
    let mut words: Vec<String> = [
        "grep",
        "-r",
        "-n",
        "-I",
        "-H",
        "--null",
        "--color=never",
        "--exclude-dir=.git",
    ]
    .map(str::to_owned)
    .into();
    let grep = Dialect {
        case_sensitive: None,
        case_insensitive: "-i",
        regex: Some("-E"),
        literal: "-F",
    };
    matching_flags(query, &mut words, &grep);
    words.extend(["-e".to_owned(), query.text.clone()]);
    words.extend(["--".to_owned(), ".".to_owned()]);
    words
}

/// One line of a search program's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    /// The file, relative to the searched folder, `/` separated.
    pub path: String,
    /// One-based line number.
    pub number: u32,
    /// The line without its terminator.
    pub text: String,
}

/// Parses `path NUL number (':' | NUL) text`. Lines of other shapes, such
/// as a program's notes about binary files, are ignored.
pub(crate) fn parse_hit(line: &[u8]) -> Option<Hit> {
    let nul = line.iter().position(|byte| *byte == 0)?;
    let (path, rest) = (&line[..nul], &line[nul + 1..]);
    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 || !matches!(rest.get(digits), Some(b':' | 0)) {
        return None;
    }
    let number = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
    let text = String::from_utf8_lossy(&rest[digits + 1..]);
    let path = String::from_utf8_lossy(path);
    Some(Hit {
        path: path.strip_prefix("./").unwrap_or(&path).to_owned(),
        number,
        text: text.trim_end_matches('\r').to_owned(),
    })
}

/// Cuts a byte stream into lines, whatever the chunks look like.
#[derive(Default)]
struct LineSplitter {
    pending: Vec<u8>,
}

impl LineSplitter {
    fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.pending.extend_from_slice(data);
        let mut lines = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let rest = self.pending.split_off(end + 1);
            self.pending.pop();
            lines.push(std::mem::replace(&mut self.pending, rest));
        }
        lines
    }

    /// The last line, when the output did not end with a newline.
    fn finish(&mut self) -> Option<Vec<u8>> {
        (!self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }
}

/// The matches of the file being read.
struct Current {
    relative: String,
    allowed: bool,
    lines: Vec<LineMatch>,
}

/// Collects hits into per-file results and hands them on.
struct Results<'a> {
    matcher: &'a LineMatcher,
    /// Set for programs that cannot apply the globs themselves.
    filter: Option<&'a PathFilter>,
    fs_root: &'a std::path::Path,
    root: &'a str,
    max: usize,
    on_file: &'a (dyn Fn(FileMatches) + Sync),
    current: Option<Current>,
    /// Whether the line before had no NUL, so it is the start of a file name that has a newline
    /// in it, whose end is the next line.
    torn: bool,
    summary: SearchSummary,
}

impl Results<'_> {
    /// Takes one output line. Returns `false` once more matches exist than
    /// the limit allows.
    fn take(&mut self, line: &[u8]) -> bool {
        // A name with a newline in it is cut in two by the lines, and its second half would be
        // taken for the path of another file. Such a file is left out.
        let torn = std::mem::replace(&mut self.torn, !line.contains(&0));
        if torn {
            return true;
        }
        let Some(hit) = parse_hit(line) else {
            return true;
        };
        if !paths::is_relative_path(&hit.path) {
            return true;
        }
        if self
            .current
            .as_ref()
            .is_none_or(|current| current.relative != hit.path)
        {
            self.flush();
            let allowed = self.filter.is_none_or(|filter| filter.allows(&hit.path));
            self.current = Some(Current {
                relative: hit.path.clone(),
                allowed,
                lines: Vec::new(),
            });
        }
        let Some(current) = self.current.as_mut().filter(|current| current.allowed) else {
            return true;
        };
        let found = self.matcher.line(hit.number.saturating_sub(1), &hit.text);
        // A program with another idea of regular expressions can report
        // lines the query does not match; showing them unmarked would only
        // confuse.
        if self.filter.is_some() && found.ranges.is_empty() {
            return true;
        }
        if self.summary.matches >= self.max {
            return false;
        }
        self.summary.matches += 1;
        current.lines.push(found);
        true
    }

    fn flush(&mut self) {
        let Some(current) = self.current.take() else {
            return;
        };
        if current.lines.is_empty() {
            return;
        }
        self.summary.files_searched += 1;
        let remote = if self.root.ends_with('/') {
            format!("{}{}", self.root, current.relative)
        } else {
            format!("{}/{}", self.root, current.relative)
        };
        (self.on_file)(FileMatches {
            path: paths::to_local(self.fs_root, &remote),
            relative: current.relative,
            lines: current.lines,
        });
    }

    fn finish(mut self) -> SearchSummary {
        self.flush();
        self.summary
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
