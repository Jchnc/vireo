//! The Debug Console in the bottom panel: what the program and the adapter print, the
//! expressions typed and what they came to, and the protocol traffic on a second page.

use std::collections::VecDeque;
use std::ops::Range;

use vireo_dap::Direction;
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    IntoElement, ParentElement as _, Render, ScrollStrategy, Styled as _, Subscription,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use vireo_ui::scrolled;
use vireo_ui::zoom::zoomed;

use crate::bottom_tabs;

/// How many lines the console keeps; the oldest give way.
const MAX_LINES: usize = 5000;

/// How many lines of protocol traffic are kept.
const MAX_TRAFFIC: usize = 2000;

/// The height of a line.
const LINE_HEIGHT: f32 = 20.0;

/// What the console asks of the workspace.
pub(crate) enum ConsoleEvent {
    /// Evaluate an expression typed in the console.
    Evaluate(String),
}

/// What a line of the console is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Printed by the program.
    Output,
    /// Printed by the program on its error output.
    Error,
    /// Said by the debugger: the session starting and ending.
    Note,
    /// An expression the user typed.
    Input,
    /// What an expression came to.
    Result,
    /// Why an expression has no value.
    Failure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    text: String,
    tone: Tone,
}

/// Which page the console shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Console,
    Protocol,
}

pub(crate) struct DebugConsole {
    lines: VecDeque<Line>,
    traffic: VecDeque<String>,
    page: Page,
    input: Entity<InputState>,
    /// What was typed before, newest last, which the arrow keys walk through.
    history: Vec<String>,
    scroll: UniformListScrollHandle,
    problem_count: usize,
    maximized: bool,
    _input_events: Subscription,
}

impl EventEmitter<ConsoleEvent> for DebugConsole {}

impl Focusable for DebugConsole {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl DebugConsole {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Evaluate an expression in the paused frame")
        });
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        });
        Self {
            lines: VecDeque::new(),
            traffic: VecDeque::new(),
            page: Page::Console,
            input,
            history: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            problem_count: 0,
            maximized: false,
            _input_events: events,
        }
    }

    /// Prints `text`, which may be several lines or the part of one, as `tone`.
    pub(crate) fn print(&mut self, text: &str, tone: Tone, cx: &mut Context<Self>) {
        // An adapter ends its text with the line break, which is not a line of its own.
        for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if self.lines.len() == MAX_LINES {
                self.lines.pop_front();
            }
            self.lines.push_back(Line {
                text: line.to_owned(),
                tone,
            });
        }
        self.follow_end();
        cx.notify();
    }

    /// Notes one line of the protocol traffic.
    pub(crate) fn log_traffic(&mut self, direction: Direction, text: &str, cx: &mut Context<Self>) {
        let arrow = match direction {
            Direction::Sent => "\u{2192}",
            Direction::Received => "\u{2190}",
            Direction::AdapterError => "!",
        };
        if self.traffic.len() == MAX_TRAFFIC {
            self.traffic.pop_front();
        }
        self.traffic.push_back(format!("{arrow} {text}"));
        if self.page == Page::Protocol {
            self.follow_end();
            cx.notify();
        }
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        match self.page {
            Page::Console => self.lines.clear(),
            Page::Protocol => self.traffic.clear(),
        }
        cx.notify();
    }

    /// Whether the panel fills the body, which the header's button shows.
    pub(crate) fn set_maximized(&mut self, maximized: bool, cx: &mut Context<Self>) {
        if self.maximized != maximized {
            self.maximized = maximized;
            cx.notify();
        }
    }

    /// The number shown on the Problems tab.
    pub(crate) fn set_problem_count(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.problem_count != count {
            self.problem_count = count;
            cx.notify();
        }
    }

    fn follow_end(&self) {
        let count = match self.page {
            Page::Console => self.lines.len(),
            Page::Protocol => self.traffic.len(),
        };
        if count > 0 {
            self.scroll
                .scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.follow_end();
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.print(&text, Tone::Input, cx);
        self.history.retain(|known| *known != text);
        self.history.push(text.clone());
        cx.emit(ConsoleEvent::Evaluate(text));
    }

    fn tone_color(tone: Tone, theme: &Theme) -> Hsla {
        match tone {
            Tone::Output | Tone::Input => theme.foreground,
            Tone::Error | Tone::Failure => theme.danger,
            Tone::Note => theme.muted_foreground,
            Tone::Result => theme.info,
        }
    }

    fn render_lines(&self, range: Range<usize>, theme: &Theme) -> Vec<AnyElement> {
        let mono = theme.mono_font_family.clone();
        range
            .filter_map(|at| {
                let (text, color, mark) = match self.page {
                    Page::Console => {
                        let line = self.lines.get(at)?;
                        let mark = match line.tone {
                            Tone::Input => Some(IconName::ChevronRight),
                            Tone::Result => Some(IconName::ArrowLeft),
                            _ => None,
                        };
                        (line.text.clone(), Self::tone_color(line.tone, theme), mark)
                    }
                    Page::Protocol => {
                        let text = self.traffic.get(at)?;
                        let sent = text.starts_with('\u{2192}');
                        let color = if sent {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        };
                        (text.clone(), color, None)
                    }
                };
                Some(
                    h_flex()
                        .h(zoomed(LINE_HEIGHT))
                        .px_3()
                        .gap_1p5()
                        .items_center()
                        .font_family(mono.clone())
                        .text_size(zoomed(12.0))
                        .text_color(color)
                        .child(div().w(zoomed(12.0)).flex_none().children(
                            mark.map(|icon| {
                                Icon::new(icon).with_size(zoomed(12.0)).text_color(color)
                            }),
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(text),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// The tabs of the panel, and the buttons of the console.
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let protocol = self.page == Page::Protocol;
        let extra = h_flex()
            .gap_0p5()
            .child(
                IconButton::new("console-protocol", IconName::Server)
                    .size(FieldSize::Small)
                    .toggled(protocol)
                    .tooltip(if protocol {
                        "Show the Console"
                    } else {
                        "Show the Protocol Traffic"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show(
                            if protocol {
                                Page::Console
                            } else {
                                Page::Protocol
                            },
                            cx,
                        );
                    })),
            )
            .child(
                IconButton::new("console-clear", IconName::Eraser)
                    .size(FieldSize::Small)
                    .tooltip("Clear")
                    .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
            )
            .into_any_element();
        bottom_tabs::header(
            bottom_tabs::Tab::DebugConsole,
            self.problem_count,
            Some(extra),
            self.maximized,
            cx,
        )
        .into_any_element()
    }
}

impl Render for DebugConsole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = match self.page {
            Page::Console => self.lines.len(),
            Page::Protocol => self.traffic.len(),
        };
        let body: AnyElement = if count == 0 {
            let text = match self.page {
                Page::Console => {
                    "The output of the program and the expressions you evaluate show here."
                }
                Page::Protocol => "The messages between Vireo and the debug adapter show here.",
            };
            div()
                .p_3()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        } else {
            let colors = theme.clone();
            scrolled(
                uniform_list(
                    "debug-console-lines",
                    count,
                    cx.processor(move |this, range, _, _| this.render_lines(range, &colors)),
                )
                .track_scroll(&self.scroll)
                .size_full(),
                &self.scroll,
            )
            .into_any_element()
        };
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_size(zoomed(12.5))
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().py_1().child(body))
            .when(self.page == Page::Console, |el| {
                el.child(
                    h_flex()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .gap_1p5()
                        .items_center()
                        .border_t_1()
                        .border_color(theme.border)
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .with_size(px(14.0))
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div().flex_1().child(
                                TextField::new("debug-console-input", &self.input)
                                    .size(FieldSize::Small)
                                    .bare(true),
                            ),
                        ),
                )
            })
    }
}
