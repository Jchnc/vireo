//! What the window knows of a debugging session: where the program is, its threads and call
//! stacks, and the variables of the frame being looked at, as a tree that is read as it opens.
//!
//! Plain data and the rules that arrange it; the panels draw it and the workspace fills it
//! from what the adapter says.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use vireo_dap::protocol::{Scope, SetVariableBody, StackFrame, Variable};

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
    /// Whether it is a frame of a library or of code without a file to show, which is drawn
    /// dimmer.
    pub subtle: bool,
}

impl FrameInfo {
    pub(crate) fn of(frame: &StackFrame) -> Self {
        let place_is_none = frame
            .source
            .as_ref()
            .and_then(|source| source.path.as_ref())
            .is_none();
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
            subtle: frame.presentation_hint.as_deref() == Some("subtle") || place_is_none,
        }
    }
}

/// One connection of a session as the call stack lists it: a session may be several, when an
/// adapter opens one for each program it starts, and each is stopped or running by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetRow {
    pub id: u64,
    pub name: String,
    pub phase: Phase,
}

/// What happened to the connections of a session, which may change the one that is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// A connection was added.
    Added(u64),
    /// A connection ended.
    Removed(u64),
    /// A connection stopped.
    Stopped(u64),
}

/// The connection that is looked at once `change` happened to the connections `targets`, which
/// are those there are, with their ids and phases, oldest first, and `current` is the one that
/// was looked at: the one that stops is looked at, unless a stopped one is, which is not left
/// while it is being read; a new one is looked at unless something is; and when the one that
/// was looked at ends, a stopped one is, else the newest.
pub(crate) fn focus_after(targets: &[(u64, Phase)], current: u64, change: Change) -> u64 {
    let phase_of = |id: u64| {
        targets
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, phase)| *phase)
    };
    match change {
        Change::Added(id) | Change::Stopped(id) => match phase_of(current) {
            Some(Phase::Stopped) if current != id => current,
            _ => id,
        },
        Change::Removed(id) if id != current => current,
        Change::Removed(_) => targets
            .iter()
            .rev()
            .find(|(_, phase)| *phase == Phase::Stopped)
            .or_else(|| targets.last())
            .map_or(0, |(id, _)| *id),
    }
}

/// A thread of the program, with its call stack when it is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadInfo {
    pub id: i64,
    pub name: String,
    pub frames: Vec<FrameInfo>,
}

impl ThreadInfo {
    /// The name an adapter gave a thread, without the empty pair of quotes that LLDB writes after
    /// the id of a thread that has no name of its own.
    pub(crate) fn tidy_name(name: &str) -> String {
        let name = name.trim();
        name.strip_suffix("\"\"")
            .map_or(name, str::trim_end)
            .to_owned()
    }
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
        /// The scope or variable it is a child of, which a change of its value names.
        parent: i64,
        /// `None` for a variable without children.
        open: Option<bool>,
    },
    /// The children of the row above are being read.
    Loading { depth: usize },
}

impl Row {
    /// How many levels the row is in: the scopes are at the top, and what they hold is set in
    /// from them.
    pub(crate) fn depth(&self) -> usize {
        match self {
            Self::Scope { .. } => 0,
            Self::Variable { depth, .. } | Self::Loading { depth } => *depth,
        }
    }

    /// Whether the row is the variable with the `key`.
    pub(crate) fn is_variable(&self, key: &str) -> bool {
        matches!(self, Self::Variable { key: own, .. } if own == key)
    }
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
    /// What the adapter said the variables the user changed are now, by what holds them and
    /// their names. Some adapters go on giving the old value for what they hold until the
    /// program moves, so it is what is shown of them until then.
    changed: HashMap<(i64, String), SetVariableBody>,
}

impl Variables {
    /// The program moved: what was read is out of date, and what was open stays open.
    pub(crate) fn reset(&mut self) {
        self.scopes.clear();
        self.read.clear();
        self.asked.clear();
        self.changed.clear();
    }

    pub(crate) fn set_scopes(&mut self, scopes: Vec<ScopeInfo>) {
        self.scopes = scopes;
    }

    /// Takes the variables that `reference` stands for.
    pub(crate) fn set(&mut self, reference: i64, mut variables: Vec<Variable>) {
        self.asked.remove(&reference);
        // The groups of what the language adds to a value, which come first, are a footnote.
        variables.sort_by_key(is_group);
        for variable in &mut variables {
            if let Some(body) = self.changed.get(&(reference, variable.name.clone())) {
                show_changed(variable, body);
            }
        }
        self.read.insert(reference, variables);
    }

    /// The variable `name` of `parent` was changed, and the adapter says it is `body` now.
    pub(crate) fn change(&mut self, parent: i64, name: &str, body: SetVariableBody) {
        if let Some(variable) = self
            .read
            .get_mut(&parent)
            .and_then(|variables| variables.iter_mut().find(|variable| variable.name == name))
        {
            show_changed(variable, &body);
        }
        self.changed.insert((parent, name.to_owned()), body);
    }

    /// Every list of variables that is shown, which are to be read again, and marked as asked
    /// for. What is shown stays until the answer comes.
    pub(crate) fn reread(&mut self) -> Vec<i64> {
        let mut wanted = Vec::new();
        for scope in self.scopes.clone() {
            if self.scope_open(&scope) {
                self.visit(scope.reference, &variables_key(&scope.name), &mut wanted);
            }
        }
        self.asked.extend(wanted.iter().copied());
        wanted
    }

    fn visit(&self, reference: i64, key: &str, wanted: &mut Vec<i64>) {
        let Some(variables) = self.read.get(&reference) else {
            return;
        };
        wanted.push(reference);
        for variable in variables {
            let child = format!("{key}/{}", variable.name);
            if variable.variables_reference > 0 && self.open.contains(&child) {
                self.visit(variable.variables_reference, &child, wanted);
            }
        }
    }

    /// A read that failed: what is there is empty, which is better than waiting for it.
    pub(crate) fn failed(&mut self, reference: i64) {
        self.set(reference, Vec::new());
    }

    /// Whether the scope shows its variables: the first does, unless reading it is slow, and
    /// the others, such as globals and registers, are for those who look for them.
    /// What the user opened or closed against that is kept.
    fn scope_open(&self, scope: &ScopeInfo) -> bool {
        let by_default = !scope.expensive && self.scopes.first() == Some(scope);
        by_default != self.flipped.contains(&scope.name)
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
                parent: reference,
                open,
            });
            if open == Some(true) {
                self.children(variable.variables_reference, &child, depth + 1, rows);
            }
        }
    }
}

/// Shows the variable as the adapter says it is after it was changed.
fn show_changed(variable: &mut Variable, body: &SetVariableBody) {
    variable.value.clone_from(&body.value);
    variable.type_name.clone_from(&body.type_name);
    variable.variables_reference = body.variables_reference;
}

/// What the box that changes a variable starts with: an expression the adapter can read back, and
/// what to say while there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditSeed {
    /// The text to start with, which is selected.
    pub text: String,
    /// What the variable shows now, for the empty box to say.
    pub hint: String,
}

impl EditSeed {
    /// The seed for `variable`. What is written as a value, such as a number or a string, is an
    /// expression of its own, so it is what the box starts with. What shows a summary, such as
    /// `(4) [1, 2, 3, 4]` or `{x: 1}`, is not, and starts as what the variable is called in the
    /// program, if the adapter says, from which another expression is easy to make; otherwise the
    /// box is empty.
    pub(crate) fn of(variable: &Variable) -> Self {
        let value = variable.value.trim();
        let whole = !value.contains('\u{2026}');
        let text = match ValueKind::of(value) {
            ValueKind::Plain => variable.evaluate_name.clone().unwrap_or_default(),
            _ if whole => value.to_owned(),
            _ => String::new(),
        };
        Self {
            text,
            hint: value.to_owned(),
        }
    }
}

/// What a value looks like, which decides the color it is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValueKind {
    /// Text in quotes.
    Text,
    Number,
    /// A word the language reserves for a value, such as `true` or `None`.
    Keyword,
    /// Anything else: an object, a list, an address.
    Plain,
}

impl ValueKind {
    /// What `value`, as an adapter words it, is.
    pub(crate) fn of(value: &str) -> Self {
        let value = value.trim();
        if value.starts_with(['"', '\'']) {
            Self::Text
        } else if matches!(
            value,
            "true" | "false" | "True" | "False" | "None" | "null" | "nullptr" | "nil" | "undefined"
        ) {
            Self::Keyword
        } else if value.parse::<f64>().is_ok()
            || value.strip_prefix("0x").is_some_and(|digits| {
                !digits.is_empty() && digits.chars().all(|c| c.is_ascii_hexdigit())
            })
        {
            Self::Number
        } else {
            Self::Plain
        }
    }
}

/// What a row of the variables has room for of `value`: its first line, with an ellipsis when
/// more follows, as a function's source or a long string with line breaks does. `None` when the
/// value is a single line and shows as it is.
pub(crate) fn clamp_to_line(value: &str) -> Option<String> {
    let value = value.trim();
    let (first, _) = value.split_once(['\n', '\r'])?;
    Some(format!("{}\u{2026}", first.trim_end()))
}

/// Whether `variable` only groups others, as `debugpy`'s "special variables" do: it has no
/// value of its own, only children.
pub(crate) fn is_group(variable: &Variable) -> bool {
    variable.variables_reference > 0
        && variable.value.is_empty()
        && variable.type_name.as_deref().is_none_or(str::is_empty)
        && variable.name.ends_with(" variables")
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

    #[test]
    fn a_value_of_several_lines_is_clamped_to_its_first() {
        assert_eq!(clamp_to_line("42"), None);
        assert_eq!(clamp_to_line("'one line'"), None);
        assert_eq!(
            clamp_to_line("function f(a) {\n  return a;\n}").as_deref(),
            Some("function f(a) {\u{2026}")
        );
        assert_eq!(
            clamp_to_line("g()  \r\n  body").as_deref(),
            Some("g()\u{2026}")
        );
        // A line break at the end is not more text.
        assert_eq!(clamp_to_line("x\n"), None);
    }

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
    fn only_the_first_scope_is_open_until_another_is_asked_for() {
        let mut variables = Variables::default();
        let scope = |name: &str, reference| ScopeInfo {
            name: name.to_owned(),
            reference,
            expensive: false,
        };
        // What CodeLLDB lists, none of it marked as slow to read.
        variables.set_scopes(vec![
            scope("Local", 1),
            scope("Static", 2),
            scope("Registers", 3),
        ]);

        assert_eq!(variables.missing(), [1]);
        variables.toggle("scope:Static");
        assert_eq!(variables.missing(), [2]);
    }

    #[test]
    fn a_changed_variable_shows_what_the_adapter_said_even_when_it_reads_the_old_value_again() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();
        variables.set(100, vec![variable("i", 0), variable("point", 101)]);
        let body = SetVariableBody {
            value: "3".to_owned(),
            type_name: Some("number".to_owned()),
            variables_reference: 0,
        };

        variables.change(100, "i", body);
        let shown = |variables: &Variables| {
            variables
                .rows()
                .into_iter()
                .filter_map(|row| match row {
                    Row::Variable { variable, .. } => Some((variable.name, variable.value)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&variables)[0], ("i".to_owned(), "3".to_owned()));
        // The adapter still has the old value for it, and the others are as they were read.
        assert_eq!(variables.reread(), [100]);
        variables.set(100, vec![variable("i", 0), variable("point", 205)]);
        assert_eq!(shown(&variables)[0], ("i".to_owned(), "3".to_owned()));
        assert_eq!(variables.rows().len(), 3);
        // Once the program moves, what the adapter says is what shows.
        variables.reset();
        variables.set_scopes(vec![locals()]);
        variables.set(100, vec![variable("i", 0)]);
        assert_eq!(shown(&variables)[0], ("i".to_owned(), "1".to_owned()));
    }

    #[test]
    fn what_is_read_again_is_what_is_open_and_stays_shown_meanwhile() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();
        variables.set(100, vec![variable("point", 101), variable("list", 102)]);
        variables.toggle("variables:Locals/point");
        variables.missing();
        variables.set(101, vec![variable("x", 0)]);

        assert_eq!(variables.reread(), [100, 101]);

        assert_eq!(
            names(&variables.rows()),
            ["Locals", " point", "  x", " list"]
        );
        // Not asked twice while the answers are on their way.
        assert_eq!(variables.missing().len(), 0);
    }

    #[test]
    fn a_value_that_is_written_out_starts_the_box_a_summary_does_not() {
        let seed = |value: &str, evaluate_name: Option<&str>| {
            let mut variable = variable("v", 0);
            variable.value = value.to_owned();
            variable.evaluate_name = evaluate_name.map(str::to_owned);
            EditSeed::of(&variable)
        };

        assert_eq!(seed("4", Some("i")).text, "4");
        assert_eq!(seed("'demo'", None).text, "'demo'");
        assert_eq!(seed("true", None).text, "true");
        // A string the adapter cut short is not what the program holds.
        assert_eq!(seed("'a very lo\u{2026}", None).text, "");
        // A summary is not an expression: the name of the variable is a start, or nothing is.
        let list = seed("(4) [1, 2, 3, 4]", Some("values"));
        assert_eq!(list.text, "values");
        assert_eq!(list.hint, "(4) [1, 2, 3, 4]");
        assert_eq!(seed("{x: 1}", None).text, "");
    }

    #[test]
    fn a_variable_knows_what_holds_it() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();
        variables.set(100, vec![variable("point", 101)]);
        variables.toggle("variables:Locals/point");
        variables.missing();
        variables.set(101, vec![variable("x", 0)]);

        let parents: Vec<i64> = variables
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Variable { parent, .. } => Some(*parent),
                _ => None,
            })
            .collect();

        assert_eq!(parents, [100, 101]);
    }

    #[test]
    fn the_connection_that_stops_is_looked_at_unless_a_stopped_one_is() {
        let running = |id| (id, Phase::Running);
        let stopped = |id| (id, Phase::Stopped);

        // The session's own connection is looked at until something better comes.
        assert_eq!(focus_after(&[running(0)], 0, Change::Added(0)), 0);
        assert_eq!(
            focus_after(&[running(0), running(1)], 0, Change::Added(1)),
            1
        );
        // A child that stops is looked at; a second one waits for the first to go on.
        assert_eq!(
            focus_after(&[running(0), stopped(1)], 1, Change::Stopped(1)),
            1
        );
        assert_eq!(
            focus_after(&[running(0), stopped(1), stopped(2)], 1, Change::Stopped(2)),
            1
        );
        assert_eq!(
            focus_after(&[running(0), running(1), stopped(2)], 1, Change::Stopped(2)),
            2
        );
        // One that is added while another is looked at in a stop does not take its place.
        assert_eq!(
            focus_after(&[running(0), stopped(1), running(2)], 1, Change::Added(2)),
            1
        );
    }

    #[test]
    fn when_the_connection_looked_at_ends_a_stopped_one_is_looked_at_or_else_the_newest() {
        let running = |id| (id, Phase::Running);
        let stopped = |id| (id, Phase::Stopped);

        assert_eq!(
            focus_after(&[running(0), stopped(1), running(2)], 3, Change::Removed(3)),
            1
        );
        assert_eq!(
            focus_after(&[running(0), running(1), running(2)], 3, Change::Removed(3)),
            2
        );
        assert_eq!(focus_after(&[running(0)], 1, Change::Removed(1)), 0);
        // Another one ending changes nothing.
        assert_eq!(
            focus_after(&[running(0), running(2)], 2, Change::Removed(1)),
            2
        );
    }

    #[test]
    fn a_frame_without_a_file_is_dimmed_like_those_of_libraries() {
        let frame = |source: Option<&str>, hint: Option<&str>| StackFrame {
            id: 1,
            name: "f".to_owned(),
            source: source.map(|path| vireo_dap::protocol::Source::file(PathBuf::from(path))),
            line: 3,
            column: 1,
            presentation_hint: hint.map(str::to_owned),
        };

        assert!(!FrameInfo::of(&frame(Some("/p/main.rs"), None)).subtle);
        assert!(FrameInfo::of(&frame(None, None)).subtle);
        assert!(FrameInfo::of(&frame(Some("/p/lib.rs"), Some("subtle"))).subtle);
    }

    #[test]
    fn a_value_is_told_by_how_it_is_written() {
        let kind = ValueKind::of;

        assert_eq!(kind("'demo'"), ValueKind::Text);
        assert_eq!(kind("\"square\""), ValueKind::Text);
        assert_eq!(kind("42"), ValueKind::Number);
        assert_eq!(kind("-1.5e3"), ValueKind::Number);
        assert_eq!(kind("0x7ff6"), ValueKind::Number);
        assert_eq!(kind("None"), ValueKind::Keyword);
        assert_eq!(kind("true"), ValueKind::Keyword);
        assert_eq!(kind("{x:0, y:0}"), ValueKind::Plain);
        assert_eq!(kind("[1, 2, 3]"), ValueKind::Plain);
        assert_eq!(kind(""), ValueKind::Plain);
    }

    #[test]
    fn a_thread_without_a_name_has_no_empty_quotes_after_its_id() {
        assert_eq!(ThreadInfo::tidy_name("4: tid=12188 \"\""), "4: tid=12188");
        assert_eq!(
            ThreadInfo::tidy_name("1: tid=35304 \"main\""),
            "1: tid=35304 \"main\""
        );
        assert_eq!(ThreadInfo::tidy_name("Thread-0"), "Thread-0");
        assert_eq!(ThreadInfo::tidy_name(""), "");
    }

    #[test]
    fn the_groups_a_language_adds_go_after_the_variables() {
        let mut variables = Variables::default();
        variables.set_scopes(vec![locals()]);
        variables.missing();
        let mut group = variable("special variables", 7);
        group.value = String::new();

        variables.set(100, vec![group, variable("x", 0), variable("y", 0)]);

        assert_eq!(
            names(&variables.rows()),
            ["Locals", " x", " y", " special variables"]
        );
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
