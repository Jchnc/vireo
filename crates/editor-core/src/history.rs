use std::time::{Duration, Instant};

use crate::buffer::Edit;

const DEFAULT_GROUP_INTERVAL: Duration = Duration::from_millis(300);

/// Changes undone or redone together.
///
/// `changes` is ordered so that iterating it in reverse applies them in the
/// order that reverts the step. Each change holds ascending, non-overlapping
/// edits in the coordinates of the text it is applied to.
#[derive(Debug, Clone, Default)]
pub(crate) struct Step {
    pub(crate) changes: Vec<Vec<Edit>>,
}

#[derive(Debug, Clone)]
pub(crate) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    interval: Duration,
    last_change: Option<Instant>,
    group_open: bool,
    // Undo-stack depth at the last save; `None` once that state became unreachable.
    saved: Option<usize>,
}

impl History {
    pub(crate) fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            interval: DEFAULT_GROUP_INTERVAL,
            last_change: None,
            group_open: false,
            saved: Some(0),
        }
    }

    pub(crate) fn set_interval(&mut self, interval: Duration) {
        self.interval = interval;
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn break_group(&mut self) {
        self.group_open = false;
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.saved != Some(self.undo.len())
    }

    pub(crate) fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
        // Merging into the saved step would change content without changing depth.
        self.group_open = false;
    }

    pub(crate) fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    /// Records the inverse of a fresh change, merging it into the open group
    /// when it follows the previous change closely enough.
    pub(crate) fn record(&mut self, inverse: Vec<Edit>, now: Instant) {
        self.redo.clear();
        let mergeable = self.group_open
            && self
                .last_change
                .is_some_and(|last| now.saturating_duration_since(last) <= self.interval);
        match self.undo.last_mut() {
            Some(step) if mergeable => step.changes.push(inverse),
            _ => {
                // A state that lived in the discarded redo branch can never be reached again.
                if self.saved.is_some_and(|saved| saved > self.undo.len()) {
                    self.saved = None;
                }
                self.undo.push(Step {
                    changes: vec![inverse],
                });
            }
        }
        self.last_change = Some(now);
        self.group_open = true;
    }

    /// Records the inverse of a fresh change as part of the last step, whatever the time between,
    /// so that undoing reverts it along with what the step held. A buffer at its saved state, or
    /// one without steps, gets a step of its own, as merging would change what is saved without
    /// showing it.
    pub(crate) fn record_joined(&mut self, inverse: Vec<Edit>, now: Instant) {
        self.redo.clear();
        let joinable = !self.undo.is_empty() && self.saved != Some(self.undo.len());
        match self.undo.last_mut() {
            Some(step) if joinable => step.changes.push(inverse),
            _ => {
                if self.saved.is_some_and(|saved| saved > self.undo.len()) {
                    self.saved = None;
                }
                self.undo.push(Step {
                    changes: vec![inverse],
                });
            }
        }
        self.last_change = Some(now);
        self.group_open = false;
    }

    pub(crate) fn take_undo(&mut self) -> Option<Step> {
        self.group_open = false;
        self.undo.pop()
    }

    pub(crate) fn take_redo(&mut self) -> Option<Step> {
        self.group_open = false;
        self.redo.pop()
    }

    pub(crate) fn push_redo(&mut self, step: Step) {
        self.redo.push(step);
    }

    pub(crate) fn push_undo(&mut self, step: Step) {
        self.undo.push(step);
    }
}
