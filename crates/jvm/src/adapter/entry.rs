//! Stopping at the first line of the program, which a launch asks for with `stopOnEntry`: the
//! machine is told to say when the class is loaded, and a breakpoint goes on the first line of
//! its `main`.

use super::Adapter;
use crate::jdwp::{Location, Modifier, Suspend, TypeId, kind};

/// Where the program is waited for.
#[derive(Debug, Default)]
pub struct Entry {
    /// The request that says when the class is loaded.
    prepare: Option<i32>,
    /// The breakpoint on the first line of `main`.
    breakpoint: Option<i32>,
}

impl Adapter {
    /// The program is to stop in `main` of `class` before it does anything.
    pub(super) fn stop_on_entry(&mut self, class: &str) -> Result<(), String> {
        let vm = self.vm_ref()?;
        let request = vm
            .conn
            .request_events(
                kind::CLASS_PREPARE,
                Suspend::Thread,
                &[Modifier::ClassMatch(class.to_owned())],
            )
            .map_err(|error| error.to_string())?;
        self.entry = Some(Entry {
            prepare: Some(request),
            breakpoint: None,
        });
        Ok(())
    }

    /// A class was loaded for `request`: when it is the one that was waited for, the first line
    /// of its `main` gets a breakpoint.
    pub(super) fn entry_prepared(&mut self, request: i32, class: TypeId) {
        let Some(entry) = self
            .entry
            .as_mut()
            .filter(|entry| entry.prepare == Some(request))
        else {
            return;
        };
        entry.prepare = None;
        let Some(at) = self.first_line_of_main(class) else {
            return;
        };
        let Some(vm) = &self.vm else {
            return;
        };
        let _ = vm.conn.clear_event(kind::CLASS_PREPARE, request);
        let placed = vm
            .conn
            .request_events(kind::BREAKPOINT, Suspend::All, &[Modifier::Location(at)])
            .ok();
        if let Some(entry) = self.entry.as_mut() {
            entry.breakpoint = placed;
        }
    }

    /// Where `main` begins in `class`: its first instruction that has a line.
    fn first_line_of_main(&mut self, class: TypeId) -> Option<Location> {
        let vm = self.vm.as_mut()?;
        let methods = vm.methods(class).ok()?;
        let method = methods
            .iter()
            .filter(|method| method.name == "main" && method.is_static())
            .find(|method| !vm.lines(class, method.id).lines.is_empty())?;
        let lines = vm.lines(class, method.id);
        let (index, _) = lines.lines.iter().min_by_key(|(index, _)| *index)?;
        Some(Location {
            type_tag: 1,
            type_id: class,
            method: method.id,
            index: *index,
        })
    }

    /// Whether the breakpoint of `request` is the one on the first line, which is then taken
    /// away: the program stops there once.
    pub(super) fn entry_hit(&mut self, request: i32) -> bool {
        let hit = self
            .entry
            .as_ref()
            .is_some_and(|entry| entry.breakpoint == Some(request));
        if hit {
            if let Some(vm) = &self.vm {
                let _ = vm.conn.clear_event(kind::BREAKPOINT, request);
            }
            self.entry = None;
        }
        hit
    }
}
