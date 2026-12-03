//! Debugging the tests that the Test Explorer lists, as one run: the executables that hold them
//! are debugged one after the other, and what the program prints is read as the tool's own
//! output, so that the tree shows which tests passed and which failed.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use vireo_ui::gpui::Context;

use super::explorer::TestSession;
use crate::testing::model::Event;
use crate::testing::runner::{self, Debugger, OutputParser, TestRunner};
use crate::testing_panel::TestPanel;
use crate::workspace::Workspace;

/// The tests of a run that are debugged, as far as the window follows them.
pub(super) struct TestDebug {
    /// The sessions that wait for their turn.
    pub queue: VecDeque<TestSession>,
    root: PathBuf,
    runner: &'static str,
    project: String,
    /// Reads what the program prints, when the tool's output tells how each test went.
    reader: Option<Reader>,
}

impl TestDebug {
    /// Whether the outcomes are read from what the program prints.
    pub(super) fn reads_output(&self) -> bool {
        self.reader.is_some()
    }
}

/// What a run that is debugged still has to do, once its session has ended.
pub(in crate::workspace) struct Remaining {
    pub root: PathBuf,
    pub runner: &'static str,
    pub project: String,
    pub queue: VecDeque<TestSession>,
}

/// Reads the lines of a program's output with the parser of the tool's own run.
struct Reader {
    parser: Box<dyn OutputParser>,
    /// The end of what was printed, which is not a whole line yet.
    partial: String,
    /// The line the tool's own run ends with, which the program does not print.
    closing: Option<String>,
}

impl Reader {
    /// Takes in what the program printed, which comes in pieces, and says what its lines tell.
    fn feed(&mut self, text: &str) -> Vec<Event> {
        self.partial.push_str(text);
        let mut events = Vec::new();
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            events.extend(self.parser.feed(line.trim_end_matches(['\r', '\n'])));
        }
        events
    }

    /// The program ended: what is left of its output, the line the tool's run would have ended
    /// with, and what the parser held back.
    fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        if !self.partial.is_empty() {
            let rest = std::mem::take(&mut self.partial);
            events.extend(self.parser.feed(&rest));
        }
        if let Some(closing) = self.closing.take() {
            events.extend(self.parser.feed(&closing));
        }
        events.extend(self.parser.finish());
        events
    }
}

impl Workspace {
    /// Debugs the sessions of a run of the tests of `runner` in `project` of the folder `root`,
    /// one after the other, the first now. The tests of the tools whose output tells the outcomes
    /// are shown as running, and as passed or failed as the program prints them.
    pub(in crate::workspace) fn debug_test_sessions(
        &mut self,
        remaining: Remaining,
        window: &mut vireo_ui::gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Remaining {
            root,
            runner: id,
            project,
            mut queue,
        } = remaining;
        let Some(first) = queue.pop_front() else {
            return;
        };
        let runner = runner::by_id(id);
        let reports = runner
            .and_then(TestRunner::debugger)
            .is_some_and(Debugger::reports);
        let panel = self.test_panel_of(&root).filter(|_| reports);
        if let Some(panel) = &panel {
            self.testing.running_in = Some(root.clone());
            panel.update(cx, |panel, cx| {
                panel.run_started(&first.indices, cx);
                panel.focus_run(id, &project);
            });
            self.sync_run_states(cx);
        }
        self.begin_debug(&first.launch, &root, window, cx);
        // Beginning ended what was debugged before, which is not part of this run.
        let dir = if project.is_empty() {
            root.clone()
        } else {
            root.join(&project)
        };
        self.debug.tests = Some(TestDebug {
            queue,
            root,
            runner: id,
            project,
            reader: panel.and(runner).map(|runner| Reader {
                parser: runner.parser(&dir),
                partial: String::new(),
                closing: first.closing,
            }),
        });
    }

    /// What the program printed, which the run reads when the tool's output tells the outcomes.
    pub(super) fn debug_test_output(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(tests) = self.debug.tests.as_mut() else {
            return;
        };
        let root = tests.root.clone();
        let Some(reader) = tests.reader.as_mut() else {
            return;
        };
        let events = reader.feed(text);
        self.apply_debug_test_events(&root, &events, cx);
    }

    /// The executable that is debugged is `path`, which the lines it prints are of.
    pub(super) fn debug_test_executable(&mut self, path: &Path) {
        if let Some(reader) = self
            .debug
            .tests
            .as_mut()
            .and_then(|tests| tests.reader.as_mut())
        {
            // The line `cargo test` prints before it runs an executable, which names the
            // executable the outcomes that follow are of.
            let _ = reader.feed(&format!("Running tests ({})\n", path.display()));
        }
    }

    /// Takes what is left of the run out of the way of the session that ends, when there is.
    pub(super) fn take_remaining_tests(&mut self) -> Option<Remaining> {
        let tests = self.debug.tests.as_mut()?;
        (!tests.queue.is_empty()).then(|| Remaining {
            root: tests.root.clone(),
            runner: tests.runner,
            project: tests.project.clone(),
            queue: std::mem::take(&mut tests.queue),
        })
    }

    /// The session ended: what it printed and held back is read, and the tests that did not
    /// report are left as they are. Sessions that were to follow are given up.
    pub(super) fn finish_test_debugging(&mut self, cx: &mut Context<Self>) {
        let Some(mut tests) = self.debug.tests.take() else {
            return;
        };
        if let Some(reader) = tests.reader.as_mut() {
            let events = reader.finish();
            self.apply_debug_test_events(&tests.root, &events, cx);
            if let Some(panel) = self.test_panel_of(&tests.root) {
                panel.update(cx, TestPanel::run_ended);
            }
            self.sync_run_states(cx);
        }
    }

    /// Shows in the tree of the folder `root` what the output of the program told.
    fn apply_debug_test_events(&mut self, root: &Path, events: &[Event], cx: &mut Context<Self>) {
        if events.is_empty() {
            return;
        }
        if let Some(panel) = self.test_panel_of(root)
            && panel.update(cx, |panel, cx| panel.apply(events, cx))
        {
            self.sync_run_states(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::{Status, What};
    use crate::testing::rust::Libtest;

    fn reader() -> Reader {
        Reader {
            parser: Box::new(Libtest::default()),
            partial: String::new(),
            closing: None,
        }
    }

    fn outcomes(events: &[Event]) -> Vec<(String, Option<String>, Status)> {
        events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.clone(), event.scope.clone(), *status)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn what_a_program_prints_in_pieces_is_read_a_line_at_a_time() {
        let mut reader = reader();

        assert_eq!(
            reader.feed("running 2 tests\ntest util::adds ... o"),
            Vec::new()
        );
        let mut events = reader.feed("k\r\ntest util::subs ... FAILED\r\n");
        // A last line that no line end came after is read when the program is over.
        events.extend(reader.feed("test util::skipped ... ignored"));
        events.extend(reader.finish());

        assert_eq!(
            outcomes(&events),
            [
                ("util::adds".to_owned(), None, Status::Passed),
                ("util::subs".to_owned(), None, Status::Failed),
                ("util::skipped".to_owned(), None, Status::Skipped),
            ]
        );
    }

    #[test]
    fn the_executable_that_is_debugged_is_the_scope_of_the_outcomes_it_prints() {
        let mut reader = reader();

        let _ = reader.feed("Running tests (C:\\work\\target\\debug\\deps\\demo-1a2b.exe)\n");
        let events = reader.feed("test util::adds ... ok\n");

        assert_eq!(
            outcomes(&events),
            [(
                "util::adds".to_owned(),
                Some("demo-1a2b".to_owned()),
                Status::Passed
            )]
        );
    }

    #[test]
    fn a_go_test_binary_run_by_itself_reports_for_the_package_that_closes_it() {
        let runner = runner::by_id("go").expect("a runner");
        let mut reader = Reader {
            parser: runner.parser(Path::new("/work")),
            partial: String::new(),
            closing: Some("ok  example.com/demo  0s".to_owned()),
        };

        // What Delve says while it builds and what the test binary prints, as they come.
        let mut events = reader.feed(
            "Building tests of /work
=== RUN   TestAdd
",
        );
        events.extend(reader.feed(
            "--- PASS: TestAdd (0.00s)
=== RUN   TestSub
",
        ));
        events.extend(reader.feed(
            "    sub_test.go:9: got 1, want 2
--- FAIL: TestSub (0.01s)
FAIL
",
        ));
        // Nothing is known of the package before the line that closes it.
        assert_eq!(outcomes(&events), Vec::new());
        events.extend(reader.finish());

        assert_eq!(
            outcomes(&events),
            [
                ("example.com/demo::TestAdd".to_owned(), None, Status::Passed),
                ("example.com/demo::TestSub".to_owned(), None, Status::Failed),
            ]
        );
    }
}
