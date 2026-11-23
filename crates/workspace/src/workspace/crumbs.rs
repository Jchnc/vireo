//! The keyboard focus of the breadcrumbs: which segment the keys act on, and
//! the commands that move into and out of the bar.

use std::rc::Rc;

use vireo_ui::gpui::{
    Context, FocusHandle, Hsla, SharedString, Subscription, TextRun, Window, WindowTextSystem,
    font, px,
};

use super::Workspace;
use crate::actions::{BreadcrumbExit, FocusBreadcrumbs};
use crate::settings::settings;

/// Width of one character when the text cannot be shaped yet, on average,
/// with a margin for wide letters.
const FALLBACK_CHAR_WIDTH: f32 = 6.6;

/// The focus of the breadcrumbs bar and the segment its keys act on.
pub(crate) struct Crumbs {
    /// Held by the bar of the focused group while it is on show.
    pub(crate) handle: FocusHandle,
    /// The segment Enter opens and the arrows move from; past the last
    /// segment stands for the last.
    pub(crate) active: usize,
    /// Whether the focus is in the bar, which lights the active segment.
    pub(crate) focused: bool,
    /// Shapes the labels to measure them.
    text: Option<Rc<WindowTextSystem>>,
    _subscriptions: [Subscription; 2],
}

impl Crumbs {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let handle = cx.focus_handle();
        let subscriptions = [
            cx.on_focus_in(&handle, window, |this, _, cx| {
                this.crumbs.focused = true;
                cx.notify();
            }),
            cx.on_focus_out(&handle, window, |this, _, _, cx| {
                this.crumbs.focused = false;
                cx.notify();
            }),
        ];
        Self {
            handle,
            active: usize::MAX,
            focused: false,
            text: None,
            _subscriptions: subscriptions,
        }
    }

    /// Takes the text system of the window being drawn.
    pub(super) fn measure_with(&mut self, window: &Window) {
        if self.text.is_none() {
            self.text = Some(Rc::clone(window.text_system()));
        }
    }

    /// The width `label` takes at `size` pixels in `family`, as shaped.
    pub(crate) fn text_width(&self, label: &str, size: f32, family: &SharedString) -> f32 {
        let Some(system) = &self.text else {
            let chars = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
            return f32::from(chars) * FALLBACK_CHAR_WIDTH;
        };
        // A shaped line is one line.
        let text: SharedString = label.replace(['\n', '\r'], " ").into();
        let run = TextRun {
            len: text.len(),
            font: font(family.clone()),
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        system
            .shape_line(text, px(size), &[run], None)
            .width
            .as_f32()
    }
}

impl Workspace {
    /// Moves the focus into the breadcrumbs, onto their last segment.
    pub(super) fn focus_breadcrumbs(
        &mut self,
        _: &FocusBreadcrumbs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !settings(cx).editor.breadcrumbs || self.active_editor().is_none() {
            return;
        }
        self.reveal_editor_area(cx);
        self.crumbs.active = usize::MAX;
        window.focus(&self.crumbs.handle, cx);
        cx.notify();
    }

    /// Hands the focus back to the editor.
    pub(crate) fn exit_breadcrumbs(
        &mut self,
        _: &BreadcrumbExit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_active(window, cx);
    }

    /// The state of the breadcrumbs.
    pub(crate) fn crumbs_mut(&mut self) -> &mut Crumbs {
        &mut self.crumbs
    }

    /// The state of the breadcrumbs, for drawing them.
    pub(crate) fn crumbs(&self) -> &Crumbs {
        &self.crumbs
    }
}
