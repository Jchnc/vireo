//! The reading of a test tool's output while the task that runs it prints.

use std::path::{Path, PathBuf};

use crate::testing::model::Event;
use crate::testing::runner::{self, OutputParser};

/// A run the Test Explorer started.
pub(super) struct TestRun {
    runner: &'static str,
    /// The folder of the project the tool runs in.
    dir: PathBuf,
    parser: Box<dyn OutputParser>,
}

impl TestRun {
    /// A run of the tool called `runner`, which must be one that exists, in
    /// the project at `dir`.
    pub fn new(runner: &'static str, dir: &Path) -> Option<Self> {
        Some(Self {
            runner,
            dir: dir.to_path_buf(),
            parser: runner::by_id(runner)?.parser(dir),
        })
    }

    pub fn runner(&self) -> &'static str {
        self.runner
    }

    /// Lines come again from the top.
    pub fn restart(&mut self) {
        if let Some(runner) = runner::by_id(self.runner) {
            self.parser = runner.parser(&self.dir);
        }
    }

    /// What the new `lines` of output tell.
    pub fn feed(&mut self, lines: &[String]) -> Vec<Event> {
        lines
            .iter()
            .flat_map(|line| self.parser.feed(line))
            .collect()
    }

    /// The output ended.
    pub fn finish(&mut self) -> Vec<Event> {
        self.parser.finish()
    }
}
