//! What scripts ask of the workspace beyond the editor: edits across files, terminals, tests, and
//! the marks the explorer draws on files. The types are plain data; [`Request`](crate::Request)
//! carries them to the interface and [`Host`](crate::Host) carries what comes back.

use crate::decoration::Tone;
use crate::host::TextEdit;

/// The edits to one file of a workspace edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdits {
    /// Path of the file, as the script wrote it: relative to the first folder, or absolute.
    pub path: String,
    /// The edits, in positions of the file as it is on disk; they do not overlap.
    pub edits: Vec<TextEdit>,
}

/// A terminal a script asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpec {
    /// Name of the terminal's tab.
    pub name: String,
    /// The program, or a command line for the shell; `None` starts the shell itself.
    pub command: Option<String>,
    /// Words added after the command, quoted for the shell.
    pub args: Vec<String>,
    /// Where it starts; the first folder when `None`.
    pub cwd: Option<String>,
    /// Environment variables for the program.
    pub env: Vec<(String, String)>,
    /// Whether to bring the terminal panel to the front.
    pub show: bool,
}

/// What happened in a terminal a script started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// Lines the program printed, without escape sequences, as the screen shows them.
    Output(Vec<String>),
    /// The program ended, with its exit code when known.
    Exited(Option<i32>),
}

/// How a test ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStatus {
    /// It started.
    Running,
    /// It passed.
    Passed,
    /// It failed.
    Failed,
    /// It was skipped.
    Skipped,
}

/// A test a provider lists, with the groups above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestItem {
    /// Names the test in runs and results; unique within the provider.
    pub id: String,
    /// What the tree shows.
    pub name: String,
    /// The groups above it, outermost first.
    pub groups: Vec<String>,
    /// Where it is declared.
    pub file: Option<String>,
    /// Line of the declaration, from 1.
    pub line: Option<u32>,
}

/// What a run says about a test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestOutcome {
    /// The test's [`TestItem::id`].
    pub id: String,
    /// How it went.
    pub status: TestStatus,
    /// How long it took, in milliseconds.
    pub took_ms: Option<u64>,
    /// Why it failed, or what it printed.
    pub message: Option<String>,
    /// Where it failed.
    pub file: Option<String>,
    /// Line of the failure, from 1.
    pub line: Option<u32>,
}

/// A run the Testing view asks a provider for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRunRequest {
    /// Number the run is reported under.
    pub run: u64,
    /// The tests to run; all of them when empty.
    pub ids: Vec<String>,
    /// Whether the person asked to debug them.
    pub debug: bool,
}

/// What the Testing view asks of a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestRequest {
    /// List the tests.
    Discover,
    /// Run some of them.
    Run(TestRunRequest),
    /// End the run with this number.
    Stop(u64),
}

/// Which of a provider's jobs ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestJob {
    /// A listing.
    Discover,
    /// The run with this number.
    Run(u64),
}

/// What the explorer draws on a file or folder for an extension: a short badge after the name,
/// tinted by `tone`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMark {
    /// Absolute path of the file or folder.
    pub path: String,
    /// One or two characters; none draws only the tone.
    pub badge: Option<String>,
    /// The color of the badge and the name.
    pub tone: Tone,
    /// Shown while the pointer rests on the row.
    pub tooltip: Option<String>,
}
