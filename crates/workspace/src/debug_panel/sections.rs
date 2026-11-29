//! The four sections of the Run and Debug view: variables, watched expressions, call stacks
//! and breakpoints.

use vireo_dap::protocol::Variable;
use vireo_dap::{Kind, Verification};
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Font, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window, div, font, px,
};
use vireo_ui::list::{Disclosure, Guides, ListRow, Scope, TREE_GROUP};
use vireo_ui::loading::Loading;
use vireo_ui::sidebar::SectionHeader;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::fit::{Fit, NAME_SHRINK, Widths};
use super::{BreakpointRow, DebugEvent, DebugPanel, ExceptionRow, Section, note, watch_field};
use crate::debug::model::{
    FrameInfo, Phase, Row, TargetRow, ThreadInfo, ValueKind, Watched, clamp_to_line, is_group,
};
use crate::debug::stack::{Entry, fold};
use crate::tree_guides::{self, indent};

fn row_button(id: &'static str, icon: IconName, tip: &'static str) -> IconButton {
    IconButton::new(id, icon).row().tooltip(tip)
}

/// The color a value is drawn in: the editor's own for text, numbers and the words a language
/// reserves, and the muted one for the rest.
fn value_color(value: &str, theme: &Theme, cx: &Context<DebugPanel>) -> Hsla {
    let key = match ValueKind::of(value) {
        ValueKind::Text => "string",
        ValueKind::Number => "number",
        ValueKind::Keyword => "constant",
        ValueKind::Plain => return theme.muted_foreground,
    };
    cx.vireo_theme()
        .syntax
        .get(key)
        .and_then(|style| style.color)
        .map_or(theme.muted_foreground, |ink| Hsla::from(color(ink)))
}

/// `note`, which stands among the rows of a tree, `depth` levels in, with the guides run through
/// it when the trees have them.
fn guided(note: impl IntoElement, guides: Option<Guides>, cx: &Context<DebugPanel>) -> AnyElement {
    match guides {
        Some(guides) => guides
            .through(note, FieldSize::Small, cx)
            .into_any_element(),
        None => note.into_any_element(),
    }
}

/// A row of a tree that stands in it as the guides see it: how deep it is, and the lines to
/// draw through it, if any.
#[derive(Clone, Copy)]
struct Level {
    depth: usize,
    guides: Option<Guides>,
}

impl Level {
    /// The level of the row `at` of a tree that is `depth` deep, in the `scope` of the selected
    /// row.
    fn of(at: usize, depth: usize, scope: Option<&Scope>, cx: &Context<DebugPanel>) -> Self {
        Self {
            depth,
            guides: tree_guides::guides(at, depth, scope, cx),
        }
    }
}

/// What a row of the call stack shows.
enum Line<'a> {
    Target(&'a TargetRow),
    Thread(&'a ThreadInfo),
    Frame {
        thread: i64,
        at: usize,
        frame: &'a FrameInfo,
    },
    /// A run of frames of libraries, folded into one row or the row they stand under.
    Library {
        run: i64,
        len: usize,
        open: bool,
    },
    /// Words that tell why there are no threads.
    Paused,
}

/// A row of the call stack, and how deep it is.
struct StackLine<'a> {
    depth: usize,
    line: Line<'a>,
}
/// The width `text` takes in a row of a tree, drawn in `weight`.
fn text_width(text: &str, weight: FontWeight, window: &Window, cx: &App) -> f32 {
    // A shaped line is one line.
    let text: SharedString = text.replace(['\n', '\r'], " ").into();
    let run = TextRun {
        len: text.len(),
        font: Font {
            weight,
            ..font(cx.theme().font_family.clone())
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, zoomed(FieldSize::Small.text()), &[run], None)
        .width
        .as_f32()
}

/// How much smaller the type at the end of a row is drawn than the text of the row, which
/// [`ListRow`] sets, as a share of it.
const TYPE_SCALE: f32 = 11.5 / 12.5;

/// What a row of variables or of watches says.
struct Say<'a> {
    name: &'a str,
    value: &'a str,
    type_name: Option<&'a str>,
}

/// The tip of a row that may not be seen whole: the name, in the code font, over the value and
/// the type when the row leaves it out; for a name that is short, and a type that is shown, only
/// the value.
fn whole_tip(say: &Say<'_>, name_cut: bool, type_left_out: bool) -> Tip {
    if !name_cut && !type_left_out {
        return Tip::new(say.value.to_owned()).monospace().copyable();
    }
    let detail = match say.type_name.filter(|_| type_left_out) {
        Some(type_name) => format!("{}\n{type_name}", say.value),
        None => say.value.to_owned(),
    };
    Tip::new(say.name.to_owned())
        .monospace()
        .detail(detail)
        .copyable_as(say.value.to_owned())
}

/// The name of a variable and its value, which keeps the room: a short name stays whole, a long
/// one shrinks with an ellipsis down to a floor ([`fit`]) once the two do not fit. A value of
/// several lines shows its first, and all of it, with a name that is cut, when the pointer rests
/// on the row's text. `view` is how wide the rows are and `indent` how far in this one is, in
/// pixels at the zoom now. The answer tells whether the row has room for its type.
fn name_and_value(
    id: ElementId,
    say: &Say<'_>,
    inks: (Hsla, Hsla),
    (view, indent): (f32, f32),
    window: &Window,
    cx: &App,
) -> (AnyElement, bool) {
    let (name_color, value_color) = inks;
    let clamped = clamp_to_line(say.value);
    let shown = clamped.as_deref().unwrap_or(say.value).to_owned();
    let widths = Widths {
        name: text_width(say.name, FontWeight::MEDIUM, window, cx),
        value: text_width(&shown, FontWeight::NORMAL, window, cx),
        type_name: say
            .type_name
            .map(|type_name| text_width(type_name, FontWeight::NORMAL, window, cx) * TYPE_SCALE),
        view,
        indent,
    };
    let fit = Fit::of(widths, zoomed(1.0).as_f32(), clamped.is_some());
    let value_text = div()
        .min_w(px(fit.value_min))
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_color(value_color)
        .child(shown);
    let name_text = div()
        .font_weight(FontWeight::MEDIUM)
        .text_color(name_color)
        .child(say.name.to_owned());
    let name_cut = widths.name > fit.name_min;
    let name_text = if name_cut {
        name_text
            .flex_shrink(NAME_SHRINK)
            .min_w(px(fit.name_min))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
    } else {
        name_text.flex_none()
    };
    let line = h_flex()
        .id(id.clone())
        .gap_1p5()
        .min_w_0()
        .child(name_text)
        .child(value_text);
    let left_out = say.type_name.is_some() && !fit.type_shown;
    let row = if fit.tipped {
        Tipped::new(id, whole_tip(say, name_cut, left_out), line).into_any_element()
    } else {
        line.into_any_element()
    };
    (row, fit.type_shown)
}

/// A variable of the tree, and where it is in it.
#[derive(Clone, Copy)]
struct Item<'a> {
    key: &'a str,
    level: Level,
    variable: &'a Variable,
    /// `None` for one without children.
    open: Option<bool>,
}

impl DebugPanel {
    /// The header of a section: its name, a count, and the buttons that act on all of it.
    fn header(
        &self,
        section: Section,
        title: &'static str,
        count: Option<usize>,
        actions: Vec<IconButton>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        SectionHeader::new(("debug-header", section as usize), title)
            .open(self.is_open(section))
            .count(count.unwrap_or_default())
            .actions(actions)
            .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx)))
            .into_any_element()
    }

    pub(super) fn render_variables(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = self.variables.rows();
        let scope = tree_guides::scope(
            rows.len(),
            self.selected_variable
                .as_deref()
                .and_then(|selected| rows.iter().position(|row| row.is_variable(selected))),
            rows.len(),
            |row| rows[row].depth(),
            cx,
        );
        let open = self.is_open(Section::Variables);
        let body = if !open {
            Vec::new()
        } else if self.phase != Phase::Stopped {
            vec![note("Shown while the program is paused.").into_any_element()]
        } else if rows.is_empty() {
            vec![note("No variables in this frame.").into_any_element()]
        } else {
            rows.iter()
                .enumerate()
                .map(|(at, row)| {
                    let level = Level::of(at, row.depth(), scope.as_ref(), cx);
                    self.variable_row(at, row, level, &theme, window, cx)
                })
                .collect()
        };
        v_flex()
            .child(self.header(Section::Variables, "Variables", None, Vec::new(), cx))
            .children(body)
            .group(TREE_GROUP)
            .into_any_element()
    }

    fn variable_row(
        &self,
        at: usize,
        row: &Row,
        level: Level,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            Row::Scope { key, name, open } => {
                let key = key.clone();
                ListRow::new(("debug-var", at))
                    .w_full()
                    .disclosure(if *open {
                        Disclosure::Expanded
                    } else {
                        Disclosure::Collapsed
                    })
                    .label(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_row(&key, cx)))
                    .into_any_element()
            }
            Row::Variable {
                key,
                variable,
                open,
                ..
            } => {
                let item = Item {
                    key,
                    level,
                    variable,
                    open: *open,
                };
                self.variable_item(at, &item, theme, window, cx)
            }
            Row::Loading { depth } => guided(
                div()
                    .pl(zoomed(indent(*depth) + 28.0))
                    .py_0p5()
                    .child(Loading::new("Reading").text_size(zoomed(12.0))),
                level.guides,
                cx,
            ),
        }
    }

    /// A variable of the tree, in the box that takes its new value while that is typed.
    fn variable_item(
        &self,
        at: usize,
        item: &Item<'_>,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Item {
            key,
            level: Level { depth, guides },
            variable,
            open,
        } = *item;
        let can_edit = self.can_edit;
        let editing = self.editing.as_ref().is_some_and(|edit| edit.key == key);
        let selected = self.selected_variable.as_deref() == Some(key);
        let refused = self
            .refused
            .as_ref()
            .filter(|(refused, _)| refused == key)
            .map(|(_, reason)| reason.clone());
        let expandable = open.is_some();
        let disclosure = match open {
            None => Disclosure::Leaf,
            Some(true) => Disclosure::Expanded,
            Some(false) => Disclosure::Collapsed,
        };
        let base = ListRow::new(("debug-var", at))
            .w_full()
            .indent(indent(depth))
            .when_some(guides, ListRow::guides)
            .disclosure(disclosure)
            .selected(selected)
            .focused(true);
        if editing {
            // A click inside the box is not a click on the row.
            let field = self.value_field(&variable.name);
            return base.passive().field(field).into_any_element();
        }
        let say = Say {
            name: &variable.name,
            value: &variable.value,
            type_name: variable.type_name.as_deref(),
        };
        let (label, type_shown) = name_and_value(
            ("debug-var-value", at).into(),
            &say,
            (
                if is_group(variable) {
                    theme.muted_foreground
                } else {
                    theme.foreground
                },
                value_color(&variable.value, theme, cx),
            ),
            (self.view.get(), zoomed(indent(depth)).as_f32()),
            window,
            cx,
        );
        let mut listed = base.label(label);
        if let Some(type_name) = variable.type_name.as_ref().filter(|_| type_shown) {
            listed = listed.detail(type_name.clone()).detail_end();
        }
        let expression = variable
            .evaluate_name
            .clone()
            .unwrap_or_else(|| variable.name.clone());
        let mut actions = vec![
            row_button("debug-watch-variable", IconName::Eye, "Watch").on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.emit(DebugEvent::AddWatch(expression.clone()));
                },
            )),
        ];
        // What only groups others has no value to change.
        if can_edit && !is_group(variable) {
            let edit_key = key.to_owned();
            actions.insert(
                0,
                row_button("debug-edit-variable", IconName::Pencil, "Edit Value").on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.begin_edit(&edit_key, window, cx);
                    }),
                ),
            );
        }
        let key = key.to_owned();
        let listed = listed
            .actions(actions)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_variable(&key, expandable, event.click_count(), window, cx);
            }))
            .into_any_element();
        match refused {
            Some(reason) => v_flex()
                .child(listed)
                .child(guided(Self::refusal(&reason, depth, theme), guides, cx))
                .into_any_element(),
            None => listed,
        }
    }

    /// The box that takes the new value of the variable `name`, after its name.
    fn value_field(&self, name: &str) -> impl IntoElement + use<> {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.to_owned()),
            )
            .child(
                div().flex_1().min_w_0().child(
                    TextField::new("debug-variable-value", &self.value_input)
                        .size(FieldSize::Small)
                        .text_size(zoomed(12.5)),
                ),
            )
    }

    /// Why the adapter did not change a value, under the row of the variable.
    fn refusal(reason: &str, depth: usize, theme: &Theme) -> impl IntoElement + use<> {
        div()
            .pl(zoomed(indent(depth) + 28.0))
            .pr_2()
            .pb_0p5()
            .text_size(zoomed(12.0))
            .text_color(theme.danger)
            .child(reason.to_owned())
    }

    pub(super) fn render_watch(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let actions = vec![
            row_button("debug-add-watch", IconName::Plus, "Add Expression")
                .on_click(cx.listener(|this, _, window, cx| this.begin_watch(window, cx))),
            row_button(
                "debug-remove-watches",
                IconName::ListX,
                "Remove All Expressions",
            )
            .on_click(cx.listener(|this, _, _, cx| this.remove_all_watches(cx))),
        ];
        let open = self.is_open(Section::Watch);
        let mut body: Vec<AnyElement> = Vec::new();
        if open {
            if self.adding_watch && self.editing_watch.is_none() {
                body.push(
                    div()
                        .px_2()
                        .py_0p5()
                        .child(watch_field(&self.watch_input))
                        .into_any_element(),
                );
            }
            body.extend(
                self.watches
                    .iter()
                    .enumerate()
                    .map(|(at, watch)| self.watch_row(at, watch, &theme, window, cx)),
            );
            if self.watches.is_empty() && !self.adding_watch {
                body.push(note("Add an expression to track it at every stop.").into_any_element());
            }
        }
        v_flex()
            .child(self.header(
                Section::Watch,
                "Watch",
                Some(self.watches.len()),
                actions,
                cx,
            ))
            .children(body)
            .into_any_element()
    }

    fn watch_row(
        &self,
        at: usize,
        watch: &crate::debug::model::Watch,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (value, error) = match &watch.value {
            Watched::Unknown => ("not available".to_owned(), false),
            Watched::Pending => ("\u{2026}".to_owned(), false),
            Watched::Value { text, .. } => (text.clone(), false),
            Watched::Failed(message) => (message.clone(), true),
        };
        let value_ink = if error {
            theme.danger
        } else {
            value_color(&value, theme, cx)
        };
        let base = ListRow::new(("debug-watch", at))
            .w_full()
            .disclosure(Disclosure::Leaf)
            .selected(self.selected_watch == Some(at))
            .focused(true);
        if self.editing_watch == Some(at) {
            // A click inside the box is not a click on the row.
            return base
                .passive()
                .field(watch_field(&self.watch_input))
                .into_any_element();
        }
        let type_name = match &watch.value {
            Watched::Value { type_name, .. } => type_name.as_deref(),
            _ => None,
        };
        let say = Say {
            name: &watch.expression,
            value: &value,
            type_name,
        };
        let (label, type_shown) = name_and_value(
            ("debug-watch-value", at).into(),
            &say,
            (theme.foreground, value_ink),
            (self.view.get(), 0.0),
            window,
            cx,
        );
        let mut listed = base
            .label(label)
            .actions([row_button("debug-remove-watch", IconName::X, "Remove")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(DebugEvent::RemoveWatch(at))))])
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_watch(at, event.click_count(), window, cx);
            }));
        if let Some(type_name) = type_name.filter(|_| type_shown) {
            listed = listed.detail(type_name.to_owned()).detail_end();
        }
        listed.into_any_element()
    }

    pub(super) fn render_call_stack(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.is_open(Section::CallStack);
        let lines = if open { self.stack_lines() } else { Vec::new() };
        let scope = tree_guides::scope(
            lines.len(),
            lines.iter().position(|row| {
                matches!(row.line, Line::Frame { frame, .. } if self.selected_frame == Some(frame.id))
            }),
            lines.len(),
            |row| lines[row].depth,
            cx,
        );
        let body: Vec<AnyElement> = lines
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let level = Level::of(at, row.depth, scope.as_ref(), cx);
                match row.line {
                    Line::Target(target) => self.target_row(target, &theme, cx),
                    Line::Thread(thread) => self.thread_row(thread, level, &theme, cx),
                    Line::Frame { thread, at, frame } => {
                        self.frame_row(thread, at, level, frame, &theme, cx)
                    }
                    Line::Library { run, len, open } => {
                        Self::library_row(run, at, len, open, level, &theme, cx)
                    }
                    Line::Paused => note("Shown while the program is paused.").into_any_element(),
                }
            })
            .collect();
        v_flex()
            .child(self.header(Section::CallStack, "Call stack", None, Vec::new(), cx))
            .children(body)
            .group(TREE_GROUP)
            .into_any_element()
    }

    /// The rows of the call stack, top to bottom. With several programs each has a row, and the
    /// one looked at lists its threads, one level in.
    fn stack_lines(&self) -> Vec<StackLine<'_>> {
        if self.targets.len() <= 1 {
            return self.thread_lines(0, false);
        }
        let mut lines = Vec::new();
        for target in &self.targets {
            lines.push(StackLine {
                depth: 0,
                line: Line::Target(target),
            });
            if target.id == self.focused_target {
                lines.extend(self.thread_lines(1, true));
            }
        }
        lines
    }

    /// The threads of the program looked at, and the frames of the one that is open, `depth`
    /// levels in. Under a row for the program, a thread that is alone has no row: it would have
    /// the name of the program, and its frames follow the program's own row.
    fn thread_lines(&self, depth: usize, under_target: bool) -> Vec<StackLine<'_>> {
        let mut lines = Vec::new();
        let alone = under_target && self.threads.len() == 1;
        if self.threads.is_empty() {
            lines.push(StackLine {
                depth,
                line: Line::Paused,
            });
        }
        for thread in &self.threads {
            if !alone {
                lines.push(StackLine {
                    depth,
                    line: Line::Thread(thread),
                });
            }
            if alone || self.selected_thread == Some(thread.id) {
                // The frames are one level in from the row they belong to.
                let frames = if alone { depth } else { depth + 1 };
                lines.extend(
                    fold(&thread.frames, self.selected_frame, &self.open_runs)
                        .into_iter()
                        .map(|entry| match entry {
                            Entry::Frame { at, in_run } => StackLine {
                                depth: frames + usize::from(in_run),
                                line: Line::Frame {
                                    thread: thread.id,
                                    at,
                                    frame: &thread.frames[at],
                                },
                            },
                            Entry::Library { run, len, open, .. } => StackLine {
                                depth: frames,
                                line: Line::Library { run, len, open },
                            },
                        }),
                );
            }
        }
        lines
    }

    /// A program of the session, which a click looks at.
    fn target_row(&self, target: &TargetRow, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let id = target.id;
        let current = id == self.focused_target;
        let (word, color) = match target.phase {
            Phase::Stopped => ("paused", theme.warning),
            Phase::Running => ("running", theme.success),
            Phase::Starting | Phase::Idle => ("starting", theme.primary),
        };
        ListRow::new(("debug-target", usize::try_from(id).unwrap_or_default()))
            .w_full()
            .selected(current)
            .focused(true)
            .disclosure(if current {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .icon(IconName::Bug)
            .icon_color(if current {
                theme.primary
            } else {
                theme.muted_foreground
            })
            .label(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(target.name.clone()),
            )
            .trailing(div().text_size(zoomed(11.0)).text_color(color).child(word))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(DebugEvent::SelectTarget(id))))
            .into_any_element()
    }

    fn thread_row(
        &self,
        thread: &ThreadInfo,
        level: Level,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = thread.id;
        let current = self.selected_thread == Some(id);
        ListRow::new(("debug-thread", usize::try_from(id).unwrap_or_default()))
            .w_full()
            .indent(indent(level.depth))
            .when_some(level.guides, ListRow::guides)
            .disclosure(if current {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .icon(IconName::Layers)
            .icon_color(theme.muted_foreground)
            .label(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(thread.name.clone()),
            )
            .trailing(
                div()
                    .text_size(zoomed(11.0))
                    .text_color(theme.warning)
                    .child("paused"),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(DebugEvent::SelectThread(id))))
            .into_any_element()
    }

    /// The row of a run of frames of libraries, quiet as they are, which a click folds or opens.
    fn library_row(
        run: i64,
        at: usize,
        len: usize,
        open: bool,
        level: Level,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ListRow::new(("debug-library", at))
            .w_full()
            .indent(indent(level.depth))
            .when_some(level.guides, ListRow::guides)
            .focused(true)
            .disclosure(if open {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .label(
                div()
                    .text_color(theme.muted_foreground)
                    .child(format!("{len} library frames")),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_run(run, cx)))
            .into_any_element()
    }

    fn frame_row(
        &self,
        thread: i64,
        at: usize,
        level: Level,
        frame: &FrameInfo,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = frame.id;
        let selected = self.selected_frame == Some(id);
        let place = frame.place.as_ref().map(|place| {
            let name = place
                .path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            format!("{name}:{}", place.line)
        });
        let mut row = ListRow::new(("debug-frame", at))
            .w_full()
            .indent(indent(level.depth))
            .when_some(level.guides, ListRow::guides)
            .selected(selected)
            .focused(true)
            .disclosure(Disclosure::Leaf)
            .label(
                div()
                    .text_color(if frame.subtle {
                        theme.muted_foreground
                    } else {
                        theme.foreground
                    })
                    .child(frame.name.clone()),
            );
        if at == 0 {
            row = row.icon(IconName::ArrowRight).icon_color(theme.warning);
        }
        if let Some(place) = place {
            row = row.detail(place).detail_end().keep_detail();
        }
        row.on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(DebugEvent::SelectFrame { thread, frame: id });
        }))
        .into_any_element()
    }

    pub(super) fn render_breakpoints(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let any_enabled = self.breakpoints.iter().any(|row| row.enabled);
        let actions = vec![
            row_button(
                "debug-toggle-breakpoints",
                if any_enabled {
                    IconName::EyeOff
                } else {
                    IconName::Eye
                },
                if any_enabled {
                    "Disable All Breakpoints"
                } else {
                    "Enable All Breakpoints"
                },
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(DebugEvent::EnableAllBreakpoints(!any_enabled));
            })),
            row_button(
                "debug-remove-breakpoints",
                IconName::ListX,
                "Remove All Breakpoints",
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::RemoveAllBreakpoints))),
        ];
        let open = self.is_open(Section::Breakpoints);
        let mut body: Vec<AnyElement> = Vec::new();
        if open {
            if self.breakpoints.is_empty() && self.exceptions.is_empty() {
                body.push(note("Click beside a line number to add one.").into_any_element());
            }
            body.extend(
                self.exceptions
                    .iter()
                    .enumerate()
                    .map(|(at, row)| Self::exception_row(at, row, &theme, cx)),
            );
            if !self.exceptions.is_empty() && !self.breakpoints.is_empty() {
                body.push(
                    div()
                        .h(zoomed(1.0))
                        .mx_3()
                        .my_1()
                        .bg(theme.border.opacity(0.6))
                        .into_any_element(),
                );
            }
            body.extend(
                self.breakpoints
                    .iter()
                    .enumerate()
                    .map(|(at, row)| Self::breakpoint_row(at, row, &theme, cx)),
            );
        }
        v_flex()
            .child(self.header(
                Section::Breakpoints,
                "Breakpoints",
                Some(self.breakpoints.len()),
                actions,
                cx,
            ))
            .children(body)
            .into_any_element()
    }

    /// A kind of exception the program can stop on, which a click turns on or off.
    fn exception_row(
        at: usize,
        row: &ExceptionRow,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filter = row.filter.clone();
        let (icon, color) = if row.enabled {
            (IconName::TriangleAlert, theme.warning)
        } else {
            (IconName::CircleDashed, theme.muted_foreground)
        };
        ListRow::new(("debug-exception", at))
            .w_full()
            .disclosure(Disclosure::Leaf)
            .icon(icon)
            .icon_color(color)
            .label(
                div()
                    .text_color(if row.enabled {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(row.label.clone()),
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(DebugEvent::ToggleException(filter.clone()));
            }))
            .into_any_element()
    }

    fn breakpoint_row(
        at: usize,
        row: &BreakpointRow,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = row
            .path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let (icon, color) = breakpoint_look(row, theme);
        let (path, line, enabled) = (row.path.clone(), row.line, row.enabled);
        let (open, remove, toggle) = (path.clone(), path.clone(), path);
        let place = format!("{name}:{line}");
        let label = h_flex()
            .gap_1p5()
            .min_w_0()
            .child(
                div()
                    // A long file name is cut off with an ellipsis, as the detail is.
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(if enabled {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(place),
            )
            .children(row.detail.as_ref().map(|detail| {
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.muted_foreground)
                    .child(detail.clone())
            }));
        ListRow::new(("debug-breakpoint", at))
            .w_full()
            .disclosure(Disclosure::Leaf)
            .icon(icon)
            .icon_color(color)
            .label(label)
            .actions([
                row_button(
                    "debug-breakpoint-enabled",
                    if enabled {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    },
                    if enabled { "Disable" } else { "Enable" },
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(DebugEvent::EnableBreakpoint {
                        path: toggle.clone(),
                        line,
                        enabled: !enabled,
                    });
                })),
                row_button("debug-breakpoint-remove", IconName::X, "Remove").on_click(cx.listener(
                    move |_, _, _, cx| {
                        cx.emit(DebugEvent::RemoveBreakpoint {
                            path: remove.clone(),
                            line,
                        });
                    },
                )),
            ])
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(DebugEvent::Open(crate::debug::model::Place {
                    path: open.clone(),
                    line,
                    column: 1,
                }));
            }))
            .into_any_element()
    }
}

/// The icon and color of a breakpoint's row: a red dot, hollow when it is turned off, grey
/// when the debugger could not place it, a diamond for a logpoint.
fn breakpoint_look(row: &BreakpointRow, theme: &Theme) -> (IconName, Hsla) {
    let icon = match (row.kind, row.enabled) {
        (_, false) => IconName::CircleDashed,
        (Kind::Log, true) => IconName::Diamond,
        (_, true) => IconName::CircleDot,
    };
    let color = match (&row.verification, row.enabled, row.kind) {
        (_, false, _) => theme.muted_foreground,
        (Verification::Unverified(_), ..) => theme.muted_foreground.opacity(0.8),
        (_, true, Kind::Log) => theme.info,
        _ => theme.danger,
    };
    (icon, color)
}
