//! The four sections of the Run and Debug view: variables, watched expressions, call stacks
//! and breakpoints.

use vireo_dap::protocol::Variable;
use vireo_dap::{Kind, Verification};
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, ClickEvent, Context, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
};
use vireo_ui::list::{CountBadge, Disclosure, ListRow};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{BreakpointRow, DebugEvent, DebugPanel, ExceptionRow, Section, note, watch_field};
use crate::debug::model::{
    FrameInfo, Phase, Row, TargetRow, ThreadInfo, ValueKind, Watched, clamp_to_line, is_group,
};
use crate::scm_panel::section_title;

/// How far each level of the variables is set in.
const INDENT: f32 = 12.0;

/// How far the middle of the arrow of a row is from the row's own start, which is where the
/// guide of the level below it runs.
const ARROW_MIDDLE: f32 = 13.0;

fn row_button(id: &'static str, icon: IconName, tip: &'static str) -> IconButton {
    IconButton::new(id, icon).row().tooltip(tip)
}

/// How far a level of a tree is set in.
fn indent(depth: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a tree is a few levels deep")]
    let depth = depth as f32;
    depth * INDENT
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

/// `row` with a faint line down each level it is set in, which join those of the rows around it
/// into the line of the branch they belong to.
fn guided(row: AnyElement, depth: usize, theme: &Theme) -> AnyElement {
    if depth == 0 {
        return row;
    }
    // A line runs under the arrow of each branch the row is in.
    let guides = (0..depth).map(|level| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(zoomed(ARROW_MIDDLE + indent(level)))
            .w(zoomed(1.0))
            .bg(theme.border.opacity(0.8))
    });
    div()
        .relative()
        .w_full()
        .child(row)
        .children(guides)
        .into_any_element()
}

/// The name of a variable and its value, which gives way first. A value of several lines shows
/// its first, and all of it when the pointer rests on it.
fn name_and_value(
    id: ElementId,
    name: &str,
    value: &str,
    name_color: Hsla,
    value_color: Hsla,
) -> impl IntoElement + use<> {
    let clamped = clamp_to_line(value);
    let shown = clamped.as_deref().unwrap_or(value).to_owned();
    let text = div()
        .id(id.clone())
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_color(value_color)
        .child(shown);
    let text = if clamped.is_some() {
        Tipped::new(id, Tip::new(value.to_owned()).monospace().copyable(), text).into_any_element()
    } else {
        text.into_any_element()
    };
    h_flex()
        .gap_1p5()
        .min_w_0()
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(name_color)
                .child(name.to_owned()),
        )
        .child(text)
}

/// A variable of the tree, and where it is in it.
struct Item<'a> {
    key: &'a str,
    depth: usize,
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
        let theme = cx.theme().clone();
        let open = self.is_open(section);
        ListRow::new(("debug-header", section as usize))
            .w_full()
            .disclosure(if open {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .label(section_title(title, &theme))
            .actions(actions)
            .when_some(count.filter(|count| *count > 0), |row, count| {
                row.trailing(CountBadge::new(count))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx)))
            .into_any_element()
    }

    pub(super) fn render_variables(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = self.variables.rows();
        let open = self.is_open(Section::Variables);
        let body = if !open {
            Vec::new()
        } else if self.phase != Phase::Stopped {
            vec![note(&theme, "The variables show while the program is paused.").into_any_element()]
        } else if rows.is_empty() {
            vec![note(&theme, "Nothing to show here.").into_any_element()]
        } else {
            rows.iter()
                .enumerate()
                .map(|(at, row)| self.variable_row(at, row, &theme, cx))
                .collect()
        };
        v_flex()
            .child(self.header(Section::Variables, "Variables", None, Vec::new(), cx))
            .children(body)
            .into_any_element()
    }

    fn variable_row(
        &self,
        at: usize,
        row: &Row,
        theme: &Theme,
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
                depth,
                variable,
                open,
                ..
            } => {
                let item = Item {
                    key,
                    depth: *depth,
                    variable,
                    open: *open,
                };
                self.variable_item(at, &item, theme, cx)
            }
            Row::Loading { depth } => guided(
                div()
                    .pl(zoomed(indent(*depth) + 28.0))
                    .py_0p5()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child("Loading\u{2026}")
                    .into_any_element(),
                *depth,
                theme,
            ),
        }
    }

    /// A variable of the tree, in the box that takes its new value while that is typed.
    fn variable_item(
        &self,
        at: usize,
        item: &Item<'_>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Item {
            key,
            depth,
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
            .disclosure(disclosure)
            .selected(selected)
            .focused(true);
        if editing {
            // A click inside the box is not a click on the row.
            let field = self.value_field(&variable.name);
            return guided(base.passive().field(field).into_any_element(), depth, theme);
        }
        let mut listed = base.label(name_and_value(
            ("debug-var-value", at).into(),
            &variable.name,
            &variable.value,
            if is_group(variable) {
                theme.muted_foreground
            } else {
                theme.foreground
            },
            value_color(&variable.value, theme, cx),
        ));
        if let Some(type_name) = &variable.type_name {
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
        let listed = guided(listed, depth, theme);
        match refused {
            Some(reason) => v_flex()
                .child(listed)
                .child(Self::refusal(&reason, depth, theme))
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

    pub(super) fn render_watch(&self, cx: &mut Context<Self>) -> AnyElement {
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
                    .map(|(at, watch)| self.watch_row(at, watch, &theme, cx)),
            );
            if self.watches.is_empty() && !self.adding_watch {
                body.push(
                    note(&theme, "Add an expression to see its value at every stop.")
                        .into_any_element(),
                );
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
        let listed = base
            .label(name_and_value(
                ("debug-watch-value", at).into(),
                &watch.expression,
                &value,
                theme.foreground,
                value_ink,
            ))
            .actions([row_button("debug-remove-watch", IconName::X, "Remove")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(DebugEvent::RemoveWatch(at))))])
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_watch(at, event.click_count(), window, cx);
            }));
        match &watch.value {
            Watched::Value {
                type_name: Some(type_name),
                ..
            } => listed
                .detail(type_name.clone())
                .detail_end()
                .into_any_element(),
            _ => listed.into_any_element(),
        }
    }

    pub(super) fn render_call_stack(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.is_open(Section::CallStack);
        let mut body: Vec<AnyElement> = Vec::new();
        if open {
            if self.targets.len() > 1 {
                // Each program of the session has a row, and the one looked at lists its threads.
                for target in &self.targets {
                    body.push(self.target_row(target, &theme, cx));
                    if target.id == self.focused_target {
                        body.extend(self.stack_rows(INDENT, true, &theme, cx));
                    }
                }
            } else {
                body.extend(self.stack_rows(0.0, false, &theme, cx));
            }
        }
        v_flex()
            .child(self.header(Section::CallStack, "Call Stack", None, Vec::new(), cx))
            .children(body)
            .into_any_element()
    }

    /// The threads of the program looked at, and the frames of the one that is open, set in by
    /// `base`. Under a row for the program, a thread that is alone has no row: it would have the
    /// name of the program, and its frames follow the program's own row.
    fn stack_rows(
        &self,
        base: f32,
        under_target: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let alone = under_target && self.threads.len() == 1;
        if self.threads.is_empty() {
            rows.push(
                note(theme, "The call stack shows while the program is paused.").into_any_element(),
            );
        }
        for thread in &self.threads {
            if !alone {
                rows.push(self.thread_row(thread, base, theme, cx));
            }
            if alone || self.selected_thread == Some(thread.id) {
                // The frames are one step in from the row they belong to.
                let frames_base = if alone { base - INDENT } else { base };
                rows.extend(thread.frames.iter().enumerate().map(|(at, frame)| {
                    self.frame_row(thread.id, at, frames_base, frame, theme, cx)
                }));
            }
        }
        rows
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
        base: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = thread.id;
        let current = self.selected_thread == Some(id);
        ListRow::new(("debug-thread", usize::try_from(id).unwrap_or_default()))
            .w_full()
            .indent(base)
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

    fn frame_row(
        &self,
        thread: i64,
        at: usize,
        base: f32,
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
            .indent(base + INDENT)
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
                body.push(
                    note(
                        &theme,
                        "Click in the gutter beside a line number to add one.",
                    )
                    .into_any_element(),
                );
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
                    .flex_none()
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
