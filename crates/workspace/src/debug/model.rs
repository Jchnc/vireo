//! What the window knows of a debugging session: where the program is, its threads and call
//! stacks, and the variables of the frame being looked at, as a tree that is read as it opens.
//!
//! Plain data and the rules that arrange it; the panels draw it and the workspace fills it
//! from what the adapter says.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use vireo_dap::protocol::{Scope, StackFrame, Variable};

/// How far a session has come.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Nothing is debugged.
    #[default]
    Idle,
    /// The adapter is starting, or the program is being built.
    Starting,
    /// The program runs.
    Running,
    /// The program is stopped, and its state can be looked at.
    Stopped,
}

impl Phase {
    /// Whether there is a session.
    pub(crate) fn is_active(self) -> bool {
        self != Self::Idle
    }
}

/// A place in a file; lines and columns count from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// One frame of a call stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FrameInfo {
    pub id: i64,
    pub name: String,
    /// Where it is in the code, when the code is a file.
    pub place: Option<Place>,
    /// Whether it is a frame of a library, which is drawn dimmer.
    pub subtle: bool,
}

impl FrameInfo {
    pub(crate) fn of(frame: &StackFrame) -> Self {
        let place = frame
            .source
            .as_ref()
            .and_then(|source| source.path.clone())
            .map(|path| Place {
                path,
                line: frame.line,
                column: frame.column,
            });
        Self {
            id: frame.id,
            name: frame.name.clone(),
            place,
            subtle: frame.presentation_hint.as_deref() == Some("subtle"),
        }
    }
}

/// A thread of the program, with its call stack when it is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadInfo {
    pub id: i64,
    pub name: String,
    pub frames: Vec<FrameInfo>,
}

/// The variables of one kind of a frame, such as its locals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScopeInfo {
    pub name: String,
    pub reference: i64,
    /// Whether reading it is slow, so it opens only when asked to.
    pub expensive: bool,
}

impl ScopeInfo {
    pub(crate) fn of(scope: &Scope) -> Self {
        Self {
            name: scope.name.clone(),
            reference: scope.variables_reference,
            expensive: scope.expensive,
        }
    }
}

/// What a watched expression is worth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Watched {
    /// Not looked up: the program is not stopped.
    Unknown,
    /// Waiting for the adapter.
    Pending,
    Value {
        text: String,
        type_name: Option<String>,
    },
    /// The adapter said why it has none.
    Failed(String),
}

/// An expression the user watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Watch {
    pub expression: String,
    pub value: Watched,
}

/// A row of the variables tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Row {
    /// A scope, which opens onto its variables.
    Scope {
        key: String,
        name: String,
        open: bool,
    },
    Variable {
        key: String,
        depth: usize,
        variable: Variable,
        /// `None` for a variable without children.
        open: Option<bool>,
    },
    /// The children of the row above are being read.
    Loading { depth: usize },
}

/// The variables of the frame looked at: what was read, and which of them are open.
#[derive(Debug, Default)]
pub(crate) struct Variables {
    scopes: Vec<ScopeInfo>,
    read: HashMap<i64, Vec<Variable>>,
    asked: HashSet<i64>,
    /// The keys of the variables that are open, which stay open when the program steps.
    open: HashSet<String>,
    /// The scopes the user opened or closed against their default.
    flipped: HashSet<String>,
}

impl Variables {
    /// The program moved: what was read is out of date, and what was open stays open.
    pub(crate) fn reset(&mut self) {
        self.scopes.clear();
        self.read.clear();
        self.asked.clear();
    }

    pub(crate) fn set_scopes(&mut self, scopes: Vec<ScopeInfo>) {
        self.scopes = scopes;
    }

    /// Takes the variables that `reference` stands for.
    pub(crate) fn set(&mut self, reference: i64, variables: Vec<Variable>) {
        self.asked.remove(&reference);
        self.read.insert(reference, variables);
    }

    /// A read that failed: what is there is empty, which is better than waiting for it.
    pub(crate) fn failed(&mut self, reference: i64) {
        self.set(reference, Vec::new());
    }

    fn scope_open(&self, scope: &ScopeInfo) -> bool {
        scope.expensive == self.flipped.contains(&scope.name)
    }

    /// Opens or closes the row `key`.
    pub(crate) fn toggle(&mut self, key: &str) {
        if let Some(name) = key.strip_prefix(SCOPE) {
            if !self.flipped.remove(name) {
                self.flipped.insert(name.to_owned());
            }
        } else if !self.open.remove(key) {
            self.open.insert(key.to_owned());
        }
    }

    /// The references that are open and have not been read or asked for, which are marked as
    /// asked.
    pub(crate) fn missing(&mut self) -> Vec<i64> {
        let mut wanted = Vec::new();
        for scope in self.scopes.clone() {
            if self.scope_open(&scope) {
                self.want(scope.reference, &variables_key(&scope.name), &mut wanted);
            }
        }
        wanted
    }

    fn want(&mut self, reference: i64, key: &str, wanted: &mut Vec<i64>) {
        let Some(variables) = self.read.get(&reference).cloned() else {
            if self.asked.insert(reference) {
                wanted.push(reference);
            }
            return;
        };
        for variable in variables {
            let child = format!("{key}/{}", variable.name);
            if variable.variables_reference > 0 && self.open.contains(&child) {
                self.want(variable.variables_reference, &child, wanted);
            }
        }
    }

    /// The rows to draw, in order.
    pub(crate) fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for scope in &self.scopes {
            let open = self.scope_open(scope);
            rows.push(Row::Scope {
                key: scope_key(&scope.name),
                name: scope.name.clone(),
                open,
            });
            if open {
                self.children(scope.reference, &variables_key(&scope.name), 1, &mut rows);
            }
        }
        rows
    }

    fn children(&self, reference: i64, key: &str, depth: usize, rows: &mut Vec<Row>) {
        let Some(variables) = self.read.get(&reference) else {
            rows.push(Row::Loading { depth });
            return;
        };
        for variable in variables {
            let child = format!("{key}/{}", variable.name);
            let open = (variable.variables_reference > 0).then(|| self.open.contains(&child));
            rows.push(Row::Variable {
                key: child.clone(),
                depth,
                variable: variable.clone(),
                open,
            });
            if open == Some(true) {
                self.children(variable.variables_reference, &child, depth + 1, rows);
            }
        }
    }
}

/// Starts the key of a scope's row.
const SCOPE: &str = "scope:";

/// Starts the keys of the variables of a scope, which must not read as a scope's.
const VARIABLES: &str = "variables:";

fn scope_key(name: &str) -> String {
    format!("{SCOPE}{name}")
}

fn variables_key(scope: &str) -> String {
    format!("{VARIABLES}{scope}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, reference: i64) -> Variable {
        Variable {
            name: name.to_owned(),
            value: "1".to_owned(),
            type_name: None,
            variables_reference: reference,
            evaluate_name: None,
        }
    }

    fn locals() -> ScopeInfo {
        ScopeInfo {
            name: "Locals".to_owned(),
            reference: 100,
            expensive: false,
        }
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Scope { name, .. } => name.clone(),
                Row::Variable {
                    depth, variable, ..
                } => format!("{}{}", " ".repeat(*depth), variable.name),
                Row::Loading { depth } => format!("{}...", " ".repeat(*depth)),
            })
            .collect()
    }

    #[test]
    fn the_first_scope_opens_by_itself_and_asks_for_its_variables() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![
            locals(),
            ScopeInfo {
                name: "Registers".to_owned(),
                reference: 200,
                expensive: true,
            },
        ]);

        assert_eq!(variables.missing(), [100]);
        // Asked for once, not on every frame drawn.
        assert_eq!(variables.missing().len(), 0);
        assert_eq!(names(&variables.rows()), ["Locals", " ...", "Registers"]);

        variables.set(100, vec![variable("x", 0), variable("point", 101)]);
        assert_eq!(
            names(&variables.rows()),
            ["Locals", " x", " point", "Registers"]
        );
    }

    #[test]
    fn opening_a_variable_asks_for_its_children_once() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();
        variables.set(100, vec![variable("point", 101)]);

        variables.toggle("variables:Locals/point");
        assert_eq!(variables.missing(), [101]);
        variables.set(101, vec![variable("x", 0), variable("y", 0)]);

        assert_eq!(names(&variables.rows()), ["Locals", " point", "  x", "  y"]);
        assert_eq!(variables.missing().len(), 0);
        variables.toggle("variables:Locals/point");
        assert_eq!(names(&variables.rows()), ["Locals", " point"]);
    }

    #[test]
    fn what_was_open_stays_open_when_the_program_steps() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();
        variables.set(100, vec![variable("point", 101)]);
        variables.toggle("variables:Locals/point");
        variables.missing();
        variables.set(101, vec![variable("x", 0)]);

        // The program steps: the references mean something else now.
        variables.reset();
        variables.set_scopes(vec![locals()]);
        assert_eq!(variables.missing(), [100]);
        variables.set(100, vec![variable("point", 205)]);

        assert_eq!(variables.missing(), [205]);
    }

    #[test]
    fn a_scope_the_user_closed_stays_closed_and_an_expensive_one_opens_on_request() {
        let mut variables = Variables::default();
        let registers = ScopeInfo {
            name: "Registers".to_owned(),
            reference: 200,
            expensive: true,
        };
        variables.set_scopes(vec![locals(), registers]);
        variables.toggle("scope:Locals");
        variables.toggle("scope:Registers");

        assert_eq!(variables.missing(), [200]);
        assert_eq!(names(&variables.rows()), ["Locals", "Registers", " ..."]);
    }

    #[test]
    fn a_read_that_failed_leaves_an_empty_list_rather_than_waiting() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();

        variables.failed(100);

        assert_eq!(names(&variables.rows()), ["Locals"]);
    }
}
