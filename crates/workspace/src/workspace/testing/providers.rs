//! The Test Explorer and the test providers of extensions: asking them for their tests, running
//! some of them, and taking in what they report as it comes.
//!
//! The tests of providers are listed in the section of the folder that holds their file, and in
//! the first folder's when they have none or it is elsewhere; remote folders have sections too,
//! with the provider tests alone. A run of provider tests is a request to the extension, not a
//! command in a terminal; its results arrive one by one and go the way the output of a command
//! goes.

use std::path::PathBuf;

use vireo_extensions::{Permission, TestItem, TestJob, TestOutcome, TestRequest, TestRunRequest};
use vireo_terminal::Feeder;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Window};
use vireo_ui::toast::Toast;

use super::super::Workspace;
use super::ProviderRun;
use crate::bottom_tabs::Tab;
use crate::extensions::{self, system};
use crate::terminal_panel::printable;
use crate::testing::model::TestCase;
use crate::testing::provider;
use crate::testing::runner::Batch;
use crate::testing_panel::TestPanel;

/// The most a run's printed text keeps, in bytes; the oldest is dropped.
const MAX_LOG_BYTES: usize = 1 << 20;

/// What a run of a provider printed, and the terminal it is shown in once it is opened.
pub(in crate::workspace) struct ProviderLog {
    /// The id of the provider.
    provider: String,
    text: String,
    /// The way to print into the terminal of the log, once there is one.
    feeder: Option<Feeder>,
}

impl ProviderLog {
    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        if self.text.len() > MAX_LOG_BYTES {
            let mut cut = self.text.len() - MAX_LOG_BYTES;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            self.text.drain(..cut);
        }
        if let Some(feeder) = &self.feeder {
            feeder.feed(printable(text).as_bytes());
        }
    }
}

impl Workspace {
    /// A run of a provider printed `text`.
    pub(in crate::workspace) fn provider_output(&mut self, id: &str, run: u64, text: &str) {
        let current = self
            .testing
            .provider_run
            .as_ref()
            .is_some_and(|current| current.provider == id && current.run == run);
        if let Some(log) = self.testing.provider_log.as_mut().filter(|_| current) {
            log.push(text);
        }
    }

    /// Shows what the last run of a provider printed in a terminal of the panel, which cannot
    /// be written in and takes what is printed after.
    pub(in crate::workspace) fn show_provider_log(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.testing.provider_log.is_none() {
            return;
        }
        // A window that never ran a task has no terminal yet.
        self.ensure_terminal(window, cx);
        let (Some(log), Some((terminal, _))) = (self.testing.provider_log.as_mut(), &self.terminal)
        else {
            return;
        };
        let key = format!("test-output:{}", log.provider);
        let label = provider::label_of(&log.provider).unwrap_or("Tests");
        let title = format!("{label} output");
        let shown = log.feeder.is_some()
            && terminal.update(cx, |panel, cx| panel.show_log(&key, window, cx));
        if !shown {
            let feeder =
                terminal.update(cx, |panel, cx| panel.open_log(&key, &title, &log.text, cx));
            log.feeder = Some(feeder);
        }
        self.bottom = Some(Tab::Terminal);
        cx.notify();
    }

    /// The folder the providers' tests are listed under.
    fn provider_root(&self) -> Option<PathBuf> {
        self.projects.first().map(|project| project.root.clone())
    }

    /// Keeps the registry of providers in line with the extensions, and asks them for their
    /// tests again when the listing is on screen.
    pub(in crate::workspace) fn refresh_providers(&mut self, cx: &mut Context<Self>) {
        let declared = system::test_providers(cx);
        provider::sync(
            &declared
                .iter()
                .map(|decl| (decl.id.clone(), decl.name.clone(), decl.debug))
                .collect::<Vec<_>>(),
        );
        let Some(panel) = self
            .provider_root()
            .and_then(|root| self.test_panel_of(&root))
        else {
            return;
        };
        panel.update(cx, TestPanel::drop_stale_providers);
        if panel.read(cx).is_ready() {
            self.request_provider_listings(cx);
        }
    }

    /// Asks every provider to list its tests; they answer when they have them.
    pub(in crate::workspace) fn request_provider_listings(&mut self, cx: &mut Context<Self>) {
        for decl in system::test_providers(cx) {
            if let Err(message) = system::test_request(&decl.id, TestRequest::Discover, cx) {
                tracing::warn!(provider = %decl.id, "cannot list tests: {message}");
                self.provider_failed(&decl.id, message, cx);
            }
        }
    }

    fn provider_failed(&mut self, provider: &str, message: String, cx: &mut Context<Self>) {
        let Some(panel) = self
            .provider_root()
            .and_then(|root| self.test_panel_of(&root))
        else {
            return;
        };
        let name = provider::label_of(provider).unwrap_or(provider);
        panel.update(cx, |panel, cx| {
            panel.provider_failed(name, message, cx);
        });
    }

    /// The files the tests of the provider `provider` may point at.
    fn provider_reach(&self, provider: &str, cx: &Context<Self>) -> provider::Reach {
        let anywhere = system::test_providers(cx)
            .iter()
            .find(|decl| decl.id == provider)
            .is_some_and(|decl| {
                extensions::has_permission(&decl.extension, Permission::FilesOutsideProject, cx)
            });
        provider::Reach {
            roots: self
                .projects
                .iter()
                .map(|project| project.root.clone())
                .collect(),
            anywhere,
        }
    }

    /// A provider listed its tests.
    pub(in crate::workspace) fn provider_listed(
        &mut self,
        id: &str,
        tests: &[TestItem],
        cx: &mut Context<Self>,
    ) {
        let (Some(first), Some(runner)) = (self.provider_root(), provider::runner_of(id)) else {
            return;
        };
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        let reach = self.provider_reach(id, cx);
        // Each test goes to the folder that holds its file; a relative path is the first
        // folder's, as it always was.
        let mut by_folder: Vec<Vec<TestCase>> = vec![Vec::new(); roots.len()];
        for item in tests {
            let at = provider::folder_of(item, &roots);
            by_folder[at].push(provider::case_of(runner, item, &first, &reach));
        }
        for (root, cases) in roots.iter().zip(by_folder) {
            if let Some(panel) = self.test_panel_of(root) {
                panel.update(cx, |panel, cx| panel.set_provider_cases(runner, cases, cx));
            }
        }
        self.sync_run_states(cx);
    }

    /// A run of a provider reported results.
    pub(in crate::workspace) fn provider_results(
        &mut self,
        id: &str,
        run: u64,
        results: &[TestOutcome],
        cx: &mut Context<Self>,
    ) {
        let (Some(root), Some(current)) = (self.provider_root(), &self.testing.provider_run) else {
            return;
        };
        if current.provider != id || current.run != run {
            return;
        }
        let reach = self.provider_reach(id, cx);
        let events: Vec<_> = results
            .iter()
            .flat_map(|outcome| provider::events_of(outcome, &root, &reach))
            .collect();
        self.test_output(&events, cx);
    }

    /// A listing or a run of a provider ended.
    pub(in crate::workspace) fn provider_job_ended(
        &mut self,
        id: &str,
        job: TestJob,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match job {
            TestJob::Discover => {
                if let Some(message) = error {
                    self.provider_failed(id, message, cx);
                }
            }
            TestJob::Run(run) => {
                let current = self
                    .testing
                    .provider_run
                    .as_ref()
                    .is_some_and(|current| current.provider == id && current.run == run);
                if !current {
                    return;
                }
                self.testing.provider_run = None;
                if let Some(message) = error {
                    let name = provider::label_of(id).unwrap_or(id);
                    window.push_notification(Toast::error(message).title(name), cx);
                }
                self.start_next_batch(window, cx);
            }
        }
    }

    /// Runs the batch of cases of a provider by asking its extension.
    pub(in crate::workspace) fn start_provider_batch(
        &mut self,
        batch: &Batch,
        debug: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.running_test_panel() else {
            self.end_test_run(cx);
            return;
        };
        let ids: Vec<String> = if batch.everything && !debug {
            Vec::new()
        } else {
            let panel = panel.read(cx);
            batch
                .cases
                .iter()
                .map(|index| panel.suite().cases()[*index].filter.clone())
                .collect()
        };
        self.testing.next_run += 1;
        let run = self.testing.next_run;
        panel.update(cx, |panel, _| panel.focus_run(batch.runner, ""));
        self.testing.provider_run = Some(ProviderRun {
            provider: batch.runner.to_owned(),
            run,
        });
        self.testing.provider_log = Some(ProviderLog {
            provider: batch.runner.to_owned(),
            text: String::new(),
            feeder: None,
        });
        let request = TestRequest::Run(TestRunRequest { run, ids, debug });
        if let Err(message) = system::test_request(batch.runner, request, cx) {
            self.testing.provider_run = None;
            window.push_notification(
                Toast::error(message).title(provider::label_of(batch.runner).unwrap_or("Tests")),
                cx,
            );
            self.start_next_batch(window, cx);
        }
    }

    /// Ends the run of a provider that is going on; whether there was one.
    pub(in crate::workspace) fn stop_provider_run(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(run) = self.testing.provider_run.take() else {
            return false;
        };
        // The extension is told; what it still reports of the run is no longer heard.
        let _ = system::test_request(&run.provider, TestRequest::Stop(run.run), cx);
        self.testing.queue.clear();
        self.end_test_run(cx);
        true
    }
}
