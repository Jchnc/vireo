//! The card that records the keys for a command: the keys as they are
//! pressed, the commands that already use them, and where they apply.

use vireo_ui::Shortcut;
use vireo_ui::form::{Button, ButtonKind, FieldSize, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled, Subscription, Window,
    div, hsla,
};
use vireo_ui::zoom::zoomed;

use super::ShortcutsView;
use crate::keymap::{self, Change};
use crate::shortcuts::{self, Binding, Clash, Overlap, Recording, Row};

/// Width of the card.
const WIDTH: f32 = 480.0;

/// Clashes listed before the rest is counted.
const CLASHES_SHOWN: usize = 4;

/// Keys being recorded for a command.
pub(super) struct Capture {
    /// The action name of the command.
    pub command: String,
    pub title: String,
    /// The binding whose keys are being replaced; none when adding keys.
    pub replacing: Option<Binding>,
    pub recording: Recording,
    /// Where the keys apply.
    pub context: vireo_ui::gpui::Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl Capture {
    /// The context as typed: `None` when blank, an error when not valid.
    fn typed_context(&self, cx: &vireo_ui::gpui::App) -> Result<Option<String>, String> {
        keymap::parse_context(&self.context.read(cx).value())
    }
}

impl ShortcutsView {
    /// Starts recording keys to replace those of a binding: the first one
    /// when `binding` is none, or new keys for a command without any.
    pub(super) fn edit(
        &mut self,
        row: usize,
        binding: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let replacing = self
            .rows
            .get(row)
            .and_then(|row| row.bindings.get(binding.unwrap_or(0)))
            .cloned();
        self.open_capture(row, replacing, window, cx);
    }

    /// Starts recording keys to add to a command.
    pub(super) fn add(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_capture(row, None, window, cx);
    }

    fn open_capture(
        &mut self,
        row: usize,
        replacing: Option<Binding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.rows.get(row).filter(|row| !row.extension) else {
            return;
        };
        let (command, title) = (shown.command.clone(), shown.title.clone());
        let context = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Empty where the command normally works, or Editor, Workspace…")
        });
        if let Some(text) = replacing
            .as_ref()
            .and_then(|binding| binding.context.as_deref())
        {
            context.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        let events = cx.subscribe_in(
            &context,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                // Typing in the field is not recording.
                InputEvent::Focus => {
                    this.disarm();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.commit_capture(window, cx),
                InputEvent::Change => cx.notify(),
                InputEvent::Blur => {}
            },
        );
        self.capture = Some(Capture {
            command,
            title,
            replacing,
            recording: Recording::default(),
            context,
            _subscriptions: vec![events],
        });
        window.focus(&self.focus_handle, cx);
        self.arm(window, cx);
        cx.notify();
    }

    pub(super) fn close_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture = None;
        // Looking up keys goes on reading them.
        if self.finding.is_none() {
            self.disarm();
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Where keys for the command being recorded apply, for finding what
    /// they would clash with.
    fn capture_context(&self, capture: &Capture, cx: &vireo_ui::gpui::App) -> Option<String> {
        let typed = capture.typed_context(cx).ok().flatten();
        let row = self.rows.iter().find(|row| row.command == capture.command);
        typed
            .or_else(|| {
                capture
                    .replacing
                    .as_ref()
                    .and_then(|binding| binding.context.clone())
            })
            .or_else(|| row.and_then(|row| row.bindings.iter().find_map(|b| b.context.clone())))
            .or_else(|| keymap::default_context(&capture.command).map(str::to_owned))
    }

    /// The commands the keys being recorded would collide with.
    fn capture_clashes(&self, capture: &Capture, cx: &vireo_ui::gpui::App) -> Vec<Clash> {
        match capture.recording.keys() {
            Some(keys) => shortcuts::clashes(
                &self.rows,
                &keys,
                self.capture_context(capture, cx).as_deref(),
                &capture.command,
            ),
            None => Vec::new(),
        }
    }

    /// Takes the recorded keys for the command.
    pub(super) fn commit_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = &self.capture else {
            return;
        };
        let Some(keys) = capture.recording.keys() else {
            return;
        };
        let Ok(context) = capture.typed_context(cx) else {
            return;
        };
        let command = capture.command.clone();
        let mut changes = Vec::new();
        if let Some(old) = &capture.replacing {
            if old.keys == keys && old.context == context {
                self.close_capture(window, cx);
                return;
            }
            changes.push(Change::Unbind {
                command: command.clone(),
                keys: old.keys.clone(),
                context: old.context.clone(),
                user: old.source == shortcuts::Source::User,
            });
        }
        changes.push(Change::Bind {
            command,
            keys,
            context,
        });
        self.close_capture(window, cx);
        Self::ask(changes, cx);
    }

    /// The card over the tab, while keys are being recorded.
    pub(super) fn render_capture(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let capture = self.capture.as_ref()?;
        let theme = cx.theme().clone();
        let clashes = self.capture_clashes(capture, cx);
        let context = capture.typed_context(cx);
        let can_save = capture.recording.keys().is_some() && context.is_ok();
        let same = clashes.iter().any(|clash| clash.overlap == Overlap::Same);
        let card = v_flex()
            .id("shortcut-capture")
            .w(zoomed(WIDTH))
            .p_5()
            .gap_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Self::capture_header(capture, &theme))
            .child(self.capture_recorder(capture, &theme, cx))
            .children(self.capture_warning(&clashes, &theme))
            .child(Self::capture_context_field(
                capture,
                context.as_ref().err(),
                cx,
            ))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("capture-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_capture(window, cx);
                            })),
                    )
                    .child(
                        Button::new(
                            "capture-save",
                            if same { "Save anyway" } else { "Save shortcut" },
                        )
                        .kind(ButtonKind::Primary)
                        .disabled(!can_save)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.commit_capture(window, cx);
                        })),
                    ),
            );
        Some(
            div()
                .id("shortcut-capture-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0.0, 0.0, 0.0, 0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_capture(window, cx)),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn capture_header(capture: &Capture, theme: &Theme) -> AnyElement {
        let verb = if capture.replacing.is_some() {
            "Change shortcut"
        } else {
            "Add shortcut"
        };
        h_flex()
            .gap_3()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .size(zoomed(38.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme.primary.opacity(0.15))
                    .border_1()
                    .border_color(theme.primary.opacity(0.34))
                    .child(
                        Icon::new(Lucide::Keyboard)
                            .size(zoomed(16.0))
                            .text_color(theme.primary),
                    ),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(zoomed(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(verb),
                    )
                    .child(
                        div()
                            .text_size(zoomed(12.5))
                            .text_color(theme.muted_foreground)
                            .child(capture.title.clone()),
                    ),
            )
            .into_any_element()
    }

    /// The keys typed so far, large, and how to finish.
    fn capture_recorder(
        &self,
        capture: &Capture,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let armed = self.interceptor.is_some();
        let label = capture.recording.label();
        let hint = |keys: &'static str, text: &'static str| {
            h_flex()
                .gap_1p5()
                .items_center()
                .child(Shortcut::new(keys).small())
                .child(
                    div()
                        .text_size(zoomed(11.5))
                        .text_color(theme.muted_foreground)
                        .child(text),
                )
        };
        v_flex()
            .gap_2p5()
            .child(
                v_flex()
                    .id("capture-recorder")
                    .h(zoomed(92.0))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded(zoomed(10.0))
                    .border_1()
                    .border_color(if armed { theme.primary } else { theme.border })
                    .bg(if armed {
                        theme.primary.opacity(0.07)
                    } else {
                        theme.secondary
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.arm(window, cx);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(if label.is_empty() {
                        div()
                            .text_size(zoomed(14.0))
                            .text_color(theme.muted_foreground)
                            .child("Press the keys you want to use")
                            .into_any_element()
                    } else {
                        Shortcut::new(&label).into_any_element()
                    })
                    .child(
                        div()
                            .text_size(zoomed(11.0))
                            .text_color(theme.muted_foreground.opacity(0.8))
                            .child(if armed {
                                "Recording\u{2026}"
                            } else {
                                "Click here to record again"
                            }),
                    ),
            )
            .child(
                h_flex()
                    .justify_center()
                    .gap_4()
                    .child(hint("Enter", "to save"))
                    .child(hint("Esc", "to cancel"))
                    .child(hint("Backspace", "removes the last key")),
            )
            .into_any_element()
    }

    /// The commands that already use the keys, when some do.
    fn capture_warning(&self, clashes: &[Clash], theme: &Theme) -> Option<AnyElement> {
        if clashes.is_empty() {
            return None;
        }
        let warning: Hsla = theme.warning;
        let mut lines: Vec<AnyElement> = clashes
            .iter()
            .take(CLASHES_SHOWN)
            .map(|clash| {
                let row: &Row = &self.rows[clash.row];
                let binding = &row.bindings[clash.binding];
                let note = match clash.overlap {
                    Overlap::Same => "uses these keys",
                    Overlap::Prefix => "has a chord that starts the same way",
                };
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(zoomed(12.5))
                            .text_color(theme.foreground)
                            .child(format!("{} \u{b7} {}", row.title, row.category.title())),
                    )
                    .child(
                        div()
                            .text_size(zoomed(11.5))
                            .text_color(theme.muted_foreground)
                            .child(note),
                    )
                    .child(Shortcut::new(&binding.label).small())
                    .into_any_element()
            })
            .collect();
        if clashes.len() > CLASHES_SHOWN {
            lines.push(
                div()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(format!("and {} more", clashes.len() - CLASHES_SHOWN))
                    .into_any_element(),
            );
        }
        Some(
            v_flex()
                .gap_2()
                .p_3()
                .rounded(zoomed(8.0))
                .border_1()
                .border_color(warning.opacity(0.4))
                .bg(warning.opacity(0.09))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_size(zoomed(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(warning)
                        .child(Icon::new(Lucide::TriangleAlert).size(zoomed(14.0)))
                        .child("Other commands would get in the way"),
                )
                .children(lines)
                .into_any_element(),
        )
    }

    fn capture_context_field(
        capture: &Capture,
        error: Option<&String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child("Applies in (optional)"),
            )
            .child(
                TextField::new("capture-context", &capture.context)
                    .size(FieldSize::Medium)
                    .invalid(error.is_some()),
            )
            .children(error.map(|error| {
                div()
                    .text_size(zoomed(12.0))
                    .text_color(theme.danger)
                    .child(error.clone())
            }))
            .into_any_element()
    }
}
