//! What an extension declares for the work around a project: tasks it adds to the task list and
//! providers for the Testing view. Vireo reads them without running any script.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

/// The names of the problem matchers a task may use. The workspace maps each to the parser that
/// reads the task's output; a test there keeps the two lists equal.
pub const PROBLEM_MATCHERS: [&str; 9] = [
    "rustc", "cargo", "tsc", "eslint", "gcc", "python", "generic", "auto", "none",
];

/// What a task is for, which picks the one `Ctrl+Shift+B` and the test command run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TaskGroup {
    /// Builds the project.
    Build,
    /// Runs its tests.
    Test,
}

/// A task the extension adds to `Tasks: Run Task…`, run in a terminal of the panel with its
/// output read for problems.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskContribution {
    /// Name shown in the list, after the name of the extension; unique among the extension's tasks.
    pub name: String,
    /// The program, or a whole command line for the shell. `${workspaceFolder}` stands for the
    /// project's folder.
    pub command: String,
    /// Words added after the command, quoted for the shell.
    #[serde(default)]
    pub args: Vec<String>,
    /// The folder to run in, relative to the project's; the project's when left out.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Environment variables for the program.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Makes the task one that build or test shortcuts can run.
    #[serde(default)]
    pub group: Option<TaskGroup>,
    /// Whether it is the task its group runs without asking.
    #[serde(default)]
    pub default: bool,
    /// How the output is read for errors and warnings: `rustc`, `cargo`, `tsc`, `eslint`, `gcc`,
    /// `python`, `generic`, `auto` (the default) or `none`.
    #[serde(default)]
    pub problem_matcher: Option<String>,
}

/// A source of tests the extension lists and runs, for tools Vireo does not know. Its tests are
/// shown in the Testing view beside Vireo's own, under the provider's name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestProviderContribution {
    /// Provider id; starts with the extension id followed by `.`.
    pub id: String,
    /// What the provider's tests are grouped under, such as the name of the tool.
    pub name: String,
    /// Whether the extension handles requests to debug tests: the Testing view then offers
    /// Debug, and the provider's `run` function is called with `request.debug` set.
    #[serde(default)]
    pub debug: bool,
}
