//! How a strip lays its tabs out: the widths they are drawn at, from the setting that sizes tabs,
//! and, in a strip that wraps, where its rows break. The arithmetic is [`sizing`](super::sizing)
//! and [`wrap`](super::wrap); this applies it to the names of the tabs and to how wide the strip
//! was drawn.

use vireo_ui::gpui::{App, Context, FontWeight, Window};
use vireo_ui::list::{HINT_SIZE, Pin, compact_width, label_size, natural_width};
use vireo_ui::measure::text_width;
use vireo_ui::zoom::{unscale, zoomed};

use super::sizing::{self, Sizing};
use super::strip::SLACK;
use super::wrap;
use super::{Look, Sources, TabStrip, pin_of, tab_name};
use crate::group::{Axis, Group};
use crate::settings::{self, TabOverflow, TabSizing, TabStyle};
use crate::workspace::{TabKey, Workspace};

/// How the tabs of a strip are laid out.
pub(super) struct Plan {
    /// For each tab, the width it is given in pixels at a zoom of one, or none for the width of
    /// its name.
    sizes: Vec<Option<f32>>,
    /// For each tab, whether its name is cut short.
    cut: Vec<bool>,
    /// In a strip that wraps, the height of a row in pixels at a zoom of one.
    row: Option<f32>,
    /// Where its rows begin after the first: the positions, among what the strip draws but the
    /// breaks, of the children that start them.
    breaks: Vec<usize>,
}

impl Plan {
    /// Every one of `tabs` tabs as wide as its name, in one row.
    pub(super) fn natural(tabs: usize) -> Self {
        Self {
            sizes: vec![None; tabs],
            cut: vec![false; tabs],
            row: None,
            breaks: Vec::new(),
        }
    }

    /// The layout of the tabs of `data` in `strip`, for the settings in effect. Tabs as wide as
    /// their names, in a row that scrolls, need no measuring, so they cost nothing.
    pub(super) fn of(
        workspace: &Workspace,
        data: &Group<TabKey>,
        sources: &Sources,
        (look, strip): (Look, Option<&TabStrip>),
        window: &Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let (kind, fixed, min) = settings::tab_widths(cx);
        let wrapping =
            look.axis == Axis::Horizontal && settings::tab_overflow(cx) == TabOverflow::Wrap;
        let mut plan = Self::natural(data.tabs.len());
        if kind == TabSizing::Fit && !wrapping {
            return plan;
        }
        // The width of the strip is known as it was last drawn, so a strip that has changed
        // width is drawn again with the layout that fits it.
        if strip.is_some_and(TabStrip::width_moved) {
            cx.notify();
        }
        if kind != TabSizing::Fit {
            let natural: Vec<f32> = (0..data.tabs.len())
                .map(|index| {
                    if pin_of(data, index, look, cx) == Some(Pin::Compact) {
                        return compact_width(look.style.shape());
                    }
                    let (name, hint) = tab_name(workspace, data, sources, index, cx);
                    natural_tab_width(look.style, &name, hint.as_deref(), window, cx)
                })
                .collect();
            // Until the strip has been drawn its width is not known, and tabs keep their names.
            let room = strip
                .and_then(|strip| strip.room(zoomed(look.metrics.lead).as_f32()))
                .map(unscale);
            plan.sizes = sizing::widths(
                Sizing { kind, fixed, min },
                &natural,
                look.metrics.gap,
                room,
            );
            plan.cut = natural
                .iter()
                .zip(&plan.sizes)
                .map(|(natural, size)| sizing::is_cut(*natural, *size))
                .collect();
        }
        if wrapping {
            plan.row = Some(look.metrics.row());
            plan.breaks = strip
                .and_then(|strip| {
                    let room = strip.width() - 2.0 * zoomed(look.metrics.lead).as_f32() - SLACK;
                    let gap = zoomed(look.metrics.gap).as_f32();
                    Some(wrap::row_starts(&strip.pieces()?, gap, room))
                })
                .unwrap_or_default();
            // The first frame in this mode has no widths to break rows by; the next one has.
            if strip.is_some_and(|strip| strip.pieces().is_none()) && !data.tabs.is_empty() {
                cx.notify();
            }
        }
        plan
    }

    /// The width given to the tab at `index`, if it has one of its own.
    pub(super) fn size(&self, index: usize) -> Option<f32> {
        self.sizes.get(index).copied().flatten()
    }

    /// Whether the name of the tab at `index` is cut short.
    pub(super) fn is_cut(&self, index: usize) -> bool {
        self.cut.get(index).copied().unwrap_or(false)
    }

    /// The height of a row, in pixels at a zoom of one, when the strip wraps.
    pub(super) fn row(&self) -> Option<f32> {
        self.row
    }

    /// Whether a row begins at the child at `position`, among what the strip draws but the
    /// breaks: the first child begins the first, which is no break.
    pub(super) fn breaks_before(&self, position: usize) -> bool {
        self.breaks.contains(&position)
    }
}

/// How wide a tab of `style` with the name `name`, and the note `hint` after it, is when the whole
/// name shows, at a zoom of one.
fn natural_tab_width(
    style: TabStyle,
    name: &str,
    hint: Option<&str>,
    window: &Window,
    cx: &App,
) -> f32 {
    let shape = style.shape();
    let measure = |text: &str, size: f32| {
        unscale(text_width(
            text,
            zoomed(size),
            FontWeight::NORMAL,
            window,
            cx,
        ))
    };
    natural_width(
        shape,
        measure(name, label_size(shape)),
        hint.map(|hint| measure(hint, HINT_SIZE)),
        settings::file_icons(cx) || style == TabStyle::Pills,
        true,
    )
}
