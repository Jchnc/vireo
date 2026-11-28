//! Breakpoints: which classes a source file is, where each line is in them, and the
//! conditions that decide whether a hit stops the program.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::Adapter;
use crate::jdwp::{Connection, Location, Modifier, Suspend, TypeId, kind};
use crate::signature::package_of;
use crate::sources::{package_of_file, same_file};

/// When the hits of a breakpoint count, as the editor writes it: `5`, `>=3`, `%2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitCondition {
    /// Only the hit with this number.
    Equals(u64),
    /// Every hit from this number on.
    AtLeast(u64),
    /// Every hit after this number.
    After(u64),
    /// The hits before this number.
    Before(u64),
    /// The hits up to this number.
    UpTo(u64),
    /// Every nth hit.
    Every(u64),
}

impl HitCondition {
    /// Reads the text; `None` when it is none of these.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let number = |rest: &str| rest.trim().parse::<u64>().ok();
        if let Some(rest) = text.strip_prefix(">=") {
            return number(rest).map(Self::AtLeast);
        }
        if let Some(rest) = text.strip_prefix("<=") {
            return number(rest).map(Self::UpTo);
        }
        if let Some(rest) = text.strip_prefix("==") {
            return number(rest).map(Self::Equals);
        }
        if let Some(rest) = text.strip_prefix('>') {
            return number(rest).map(Self::After);
        }
        if let Some(rest) = text.strip_prefix('<') {
            return number(rest).map(Self::Before);
        }
        if let Some(rest) = text.strip_prefix('%') {
            return number(rest).filter(|every| *every > 0).map(Self::Every);
        }
        number(text).map(Self::Equals)
    }

    /// Whether the hit that makes `hits` counts.
    pub fn counts(self, hits: u64) -> bool {
        match self {
            Self::Equals(n) => hits == n,
            Self::AtLeast(n) => hits >= n,
            Self::After(n) => hits > n,
            Self::Before(n) => hits < n,
            Self::UpTo(n) => hits <= n,
            Self::Every(n) => hits.is_multiple_of(n),
        }
    }
}

/// A breakpoint of the editor.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: i64,
    pub line: usize,
    pub condition: Option<String>,
    pub hit: Option<HitCondition>,
    pub log: Option<String>,
    pub hits: u64,
    /// The requests of the machine that stand for it, one for each place it is.
    pub requests: Vec<i32>,
    /// The line it is on, which is the next one with code when its own has none.
    pub placed: Option<usize>,
}

/// The breakpoints of one file.
#[derive(Debug)]
pub struct File {
    pub path: PathBuf,
    /// The name the compiler records of it, which the machine reports.
    pub name: String,
    pub package: String,
    pub items: Vec<Item>,
}

/// A loaded class of a file that has breakpoints.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub id: TypeId,
    pub tag: u8,
    pub name: String,
    pub package: String,
}

/// Every breakpoint, and the classes they are placed in.
#[derive(Default)]
pub struct Breakpoints {
    pub files: Vec<File>,
    next_id: i64,
    prepare: HashMap<String, i32>,
    scanned: HashSet<String>,
    classes: Vec<Loaded>,
}

impl Breakpoints {
    /// Cancels every request of the machine, which leaves the program as it was.
    pub fn clear_all(&self, conn: &Connection) {
        for file in &self.files {
            for item in &file.items {
                for request in &item.requests {
                    let _ = conn.clear_event(kind::BREAKPOINT, *request);
                }
            }
        }
        for request in self.prepare.values() {
            let _ = conn.clear_event(kind::CLASS_PREPARE, *request);
        }
    }

    /// Which breakpoint a request of the machine stands for: its file and its place in it.
    pub fn by_request(&self, request: i32) -> Option<(usize, usize)> {
        self.files.iter().enumerate().find_map(|(at, file)| {
            file.items
                .iter()
                .position(|item| item.requests.contains(&request))
                .map(|index| (at, index))
        })
    }
}

/// The lines of a class that have code, and where.
fn locations(adapter: &mut Adapter, class: &Loaded) -> Vec<(i32, Location)> {
    let Some(vm) = adapter.vm.as_mut() else {
        return Vec::new();
    };
    let Ok(methods) = vm.methods(class.id) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for method in methods.iter() {
        let table = vm.lines(class.id, method.id);
        let mut first: HashMap<i32, u64> = HashMap::new();
        for (index, line) in &table.lines {
            first
                .entry(*line)
                .and_modify(|known| *known = (*known).min(*index))
                .or_insert(*index);
        }
        found.extend(first.into_iter().map(|(line, index)| {
            (
                line,
                Location {
                    type_tag: class.tag,
                    type_id: class.id,
                    method: method.id,
                    index,
                },
            )
        }));
    }
    found
}

impl Adapter {
    pub(super) fn set_breakpoints(&mut self, arguments: &Value) -> Result<Value, String> {
        let path = arguments["source"]["path"]
            .as_str()
            .map(PathBuf::from)
            .ok_or("The breakpoints are of a file with no path.")?;
        let requested: Vec<Value> = match arguments.get("breakpoints").and_then(Value::as_array) {
            Some(list) => list.clone(),
            None => arguments
                .get("lines")
                .and_then(Value::as_array)
                .map(|lines| lines.iter().map(|line| json!({"line": line})).collect())
                .unwrap_or_default(),
        };
        let at = self.file_index(&path);
        self.drop_requests(at);
        let items: Vec<_> = requested
            .iter()
            .map(|breakpoint| {
                self.breakpoints.next_id += 1;
                let text = |name: &str| {
                    breakpoint
                        .get(name)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                };
                Item {
                    id: self.breakpoints.next_id,
                    line: breakpoint["line"]
                        .as_u64()
                        .and_then(|line| usize::try_from(line).ok())
                        .unwrap_or(1),
                    condition: text("condition"),
                    hit: text("hitCondition").and_then(|text| HitCondition::parse(&text)),
                    log: text("logMessage"),
                    hits: 0,
                    requests: Vec::new(),
                    placed: None,
                }
            })
            .collect();
        self.breakpoints.files[at].items = items;
        if self.vm.is_some() {
            self.watch_source(at)?;
            self.place_file(at);
        }
        let answers: Vec<Value> = self.breakpoints.files[at]
            .items
            .iter()
            .map(answer)
            .collect();
        Ok(json!({"breakpoints": answers}))
    }

    /// The index of the file `path` in the list, which is added when it is not there.
    fn file_index(&mut self, path: &Path) -> usize {
        if let Some(at) = self
            .breakpoints
            .files
            .iter()
            .position(|file| same_file(&file.path, path))
        {
            return at;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.breakpoints.files.push(File {
            path: path.to_path_buf(),
            name,
            package: package_of_file(path),
            items: Vec::new(),
        });
        self.breakpoints.files.len() - 1
    }

    /// Cancels the requests that stand for the breakpoints of a file.
    pub(super) fn drop_requests(&mut self, at: usize) {
        let Some(vm) = &self.vm else {
            return;
        };
        for item in &mut self.breakpoints.files[at].items {
            for request in item.requests.drain(..) {
                let _ = vm.conn.clear_event(kind::BREAKPOINT, request);
            }
        }
    }

    /// Asks the machine to say when a class of the file is loaded, and looks at the ones that
    /// are loaded already.
    fn watch_source(&mut self, at: usize) -> Result<(), String> {
        let name = self.breakpoints.files[at].name.clone();
        let package = self.breakpoints.files[at].package.clone();
        let Some(vm) = &self.vm else {
            return Ok(());
        };
        if !self.breakpoints.prepare.contains_key(&name) {
            let request = vm
                .conn
                .request_events(
                    kind::CLASS_PREPARE,
                    Suspend::Thread,
                    &[Modifier::SourceName(name.clone())],
                )
                .map_err(|error| error.to_string())?;
            self.breakpoints.prepare.insert(name.clone(), request);
        }
        if self.breakpoints.scanned.insert(name.clone()) {
            let entries = vm.conn.all_classes().map_err(|error| error.to_string())?;
            for entry in entries {
                if entry.prepared && package_of(&entry.signature) == package {
                    self.class_loaded(&entry.signature, entry.id, entry.type_tag, false);
                }
            }
        }
        Ok(())
    }

    /// A class was loaded, or found loaded: remembers it when its source is a file with
    /// breakpoints. Whether the breakpoints were placed again is `place`.
    pub(super) fn class_loaded(
        &mut self,
        signature: &str,
        id: TypeId,
        tag: u8,
        place: bool,
    ) -> bool {
        let Some(vm) = self.vm.as_mut() else {
            return false;
        };
        vm.learn(&crate::jdwp::ClassEntry {
            type_tag: tag,
            id,
            signature: signature.to_owned(),
            prepared: true,
        });
        let Ok(Some(source)) = vm.source_file(id) else {
            return false;
        };
        let package = package_of(signature);
        let wanted = self
            .breakpoints
            .files
            .iter()
            .any(|file| file.name == *source && file.package == package);
        if !wanted || self.breakpoints.classes.iter().any(|class| class.id == id) {
            return false;
        }
        self.breakpoints.classes.push(Loaded {
            id,
            tag,
            name: source.to_string(),
            package,
        });
        if place {
            let touched: Vec<usize> = (0..self.breakpoints.files.len())
                .filter(|at| {
                    let file = &self.breakpoints.files[*at];
                    file.name == *source && file.package == package_of(signature)
                })
                .collect();
            for at in touched {
                self.drop_requests(at);
                self.place_file(at);
                self.announce(at);
            }
        }
        true
    }

    /// Tells the editor which breakpoints of a file are placed now.
    fn announce(&self, at: usize) {
        for item in &self.breakpoints.files[at].items {
            if item.placed.is_some() {
                self.out.event(
                    "breakpoint",
                    json!({"reason": "changed", "breakpoint": answer(item)}),
                );
            }
        }
    }

    /// Places the breakpoints of a file in the classes that are loaded.
    pub(super) fn place_file(&mut self, at: usize) {
        let (name, package) = {
            let file = &self.breakpoints.files[at];
            (file.name.clone(), file.package.clone())
        };
        let classes: Vec<Loaded> = self
            .breakpoints
            .classes
            .iter()
            .filter(|class| class.name == name && class.package == package)
            .cloned()
            .collect();
        let mut by_line: HashMap<i32, Vec<Location>> = HashMap::new();
        for class in &classes {
            for (line, location) in locations(self, class) {
                by_line.entry(line).or_default().push(location);
            }
        }
        let lines: BTreeSet<i32> = by_line.keys().copied().collect();
        let Some(vm) = &self.vm else {
            return;
        };
        for item in &mut self.breakpoints.files[at].items {
            let wanted = i32::try_from(item.line).unwrap_or(i32::MAX);
            let line = lines.range(wanted..).next().copied();
            item.placed = None;
            let Some(line) = line else {
                continue;
            };
            for location in by_line.get(&line).into_iter().flatten() {
                match vm.conn.request_events(
                    kind::BREAKPOINT,
                    Suspend::All,
                    &[Modifier::Location(*location)],
                ) {
                    Ok(request) => item.requests.push(request),
                    Err(error) => tracing::debug!(%error, "a breakpoint was not placed"),
                }
            }
            if !item.requests.is_empty() {
                item.placed = usize::try_from(line).ok();
            }
        }
    }

    pub(super) fn set_exception_breakpoints(&mut self, arguments: &Value) -> Result<Value, String> {
        self.exception_filters = arguments
            .get("filters")
            .and_then(Value::as_array)
            .map(|filters| {
                filters
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        self.apply_exception_filters()?;
        Ok(Value::Null)
    }

    /// Asks the machine to stop on the kinds of exceptions that are on.
    pub(super) fn apply_exception_filters(&mut self) -> Result<(), String> {
        let Some(vm) = &self.vm else {
            return Ok(());
        };
        if let Some(request) = self.exception_request.take() {
            let _ = vm.conn.clear_event(kind::EXCEPTION, request);
        }
        let caught = self
            .exception_filters
            .iter()
            .any(|filter| filter == "caught");
        let uncaught = self
            .exception_filters
            .iter()
            .any(|filter| filter == "uncaught");
        if caught || uncaught {
            let request = vm
                .conn
                .request_events(
                    kind::EXCEPTION,
                    Suspend::All,
                    &[Modifier::Exception {
                        class: 0,
                        caught,
                        uncaught,
                    }],
                )
                .map_err(|error| error.to_string())?;
            self.exception_request = Some(request);
        }
        Ok(())
    }
}

/// How the editor is told of a breakpoint.
fn answer(item: &Item) -> Value {
    match item.placed {
        Some(line) => json!({"id": item.id, "verified": true, "line": line}),
        None => json!({"id": item.id, "verified": false, "line": item.line}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_condition_is_a_number_a_comparison_or_a_multiple() {
        assert_eq!(HitCondition::parse("3"), Some(HitCondition::Equals(3)));
        assert_eq!(
            HitCondition::parse(" >= 4 "),
            Some(HitCondition::AtLeast(4))
        );
        assert_eq!(HitCondition::parse(">2"), Some(HitCondition::After(2)));
        assert_eq!(HitCondition::parse("%5"), Some(HitCondition::Every(5)));
        assert_eq!(HitCondition::parse("%0"), None);
        assert_eq!(HitCondition::parse("often"), None);
    }

    #[test]
    fn hits_count_by_the_condition() {
        assert!(HitCondition::Equals(3).counts(3));
        assert!(!HitCondition::Equals(3).counts(4));
        assert!(HitCondition::AtLeast(3).counts(9));
        assert!(!HitCondition::After(3).counts(3));
        assert!(HitCondition::Before(3).counts(2));
        assert!(HitCondition::UpTo(3).counts(3));
        assert!(HitCondition::Every(2).counts(4));
        assert!(!HitCondition::Every(2).counts(5));
    }

    #[test]
    fn a_breakpoint_is_unverified_until_it_has_a_place() {
        let mut item = Item {
            id: 1,
            line: 7,
            condition: None,
            hit: None,
            log: None,
            hits: 0,
            requests: Vec::new(),
            placed: None,
        };
        assert_eq!(
            answer(&item),
            json!({"id": 1, "verified": false, "line": 7})
        );
        item.placed = Some(8);
        assert_eq!(answer(&item), json!({"id": 1, "verified": true, "line": 8}));
    }
}
