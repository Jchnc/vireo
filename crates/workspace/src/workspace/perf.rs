//! The performance overlay's place in the window.

use vireo_search::IndexStatus;
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::Workspace;
use crate::actions::TogglePerformanceOverlay;
use crate::perf_overlay::{PerfOverlay, Services};

impl Workspace {
    /// Shows the overlay in a corner of the window, or hides it. Hidden, it
    /// does not exist: nothing is measured and nothing is kept.
    pub(super) fn toggle_performance_overlay(
        &mut self,
        _: &TogglePerformanceOverlay,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.perf_overlay.take().is_none() {
            self.show_performance_overlay(cx);
        }
        cx.notify();
    }

    /// Shows the overlay from the start in a window opened with `VIREO_PERF`
    /// set, so that a run can be measured without a hand on the window.
    pub(super) fn show_overlay_if_asked(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("VIREO_PERF").is_some() {
            self.show_performance_overlay(cx);
        }
    }

    fn show_performance_overlay(&mut self, cx: &mut Context<Self>) {
        let (workspace, services) = (cx.entity().downgrade(), self.perf_services());
        self.perf_overlay = Some(cx.new(|cx| PerfOverlay::new(workspace, services, cx)));
    }

    /// What the overlay shows of the search index and the language servers.
    pub(crate) fn perf_services(&self) -> Services {
        Services {
            index: self
                .projects
                .first()
                .map_or(IndexStatus::Off, |project| project.search_index.status()),
            servers: self
                .running_servers()
                .iter()
                .map(|server| server.name().to_owned())
                .collect(),
        }
    }
}
