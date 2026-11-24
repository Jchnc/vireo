//! The reading of a test tool's output while the task that runs it prints.

use crate::testing::model::Event;
use crate::testing::runner::{self, OutputParser};

/// A run the Test Explorer started.
pub(super) struct TestRun {
    runner: &'static str,
    parser: Box<dyn OutputParser>,
}

impl TestRun {
    /// A run of the tool called `runner`, which must be one that exists.
    pub fn new(runner: &'static str) -> Option<Self> {
        Some(Self {
            runner,
            parser: runner::by_id(runner)?.parser(),
        })
    }

    pub fn runner(&self) -> &'static str {
        self.runner
    }

    /// Lines come again from the top.
    pub fn restart(&mut self) {
        if let Some(runner) = runner::by_id(self.runner) {
            self.parser = runner.parser();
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
