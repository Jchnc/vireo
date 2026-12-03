//! The widths a strip draws its tabs at: the setting that sizes tabs, applied to the names of the
//! tabs and the room the strip has, which [`sizing`](super::sizing) works out as plain arithmetic.

use vireo_ui::gpui::{App, Context, FontWeight, Window};
use vireo_ui::list::{HINT_SIZE, label_size, natural_width};
use vireo_ui::measure::text_width;
use vireo_ui::zoom::{unscale, zoomed};

use super::sizing::{self, Sizing};
use super::{Look, Sources, TabStrip, tab_name};
use crate::group::Group;
use crate::settings::{self, TabSizing, TabStyle};
use crate::workspace::{TabKey, Workspace};

/// What the tabs of a strip are drawn at, in pixels at a zoom of one.
pub(super) struct Widths {
    /// For each tab, the width it is given, or none for the width of its name.
    sizes: Vec<Option<f32>>,
    /// For each tab, whether its name is cut short.
    cut: Vec<bool>,
}

impl Widths {
    /// Every one of `tabs` tabs as wide as its name.
    pub(super) fn natural(tabs: usize) -> Self {
        Self {
            sizes: vec![None; tabs],
            cut: vec![false; tabs],
        }
    }

    /// The widths of the tabs of `data` in `strip`, for the setting in effect. Tabs as wide as
    /// their names need no measuring, so they cost nothing.
    pub(super) fn of(
        workspace: &Workspace,
        data: &Group<TabKey>,
        sources: &Sources,
        (look, strip): (Look, Option<&TabStrip>),
        window: &Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let (kind, fixed, min) = settings::tab_widths(cx);
        if kind == TabSizing::Fit {
            return Self::natural(data.tabs.len());
        }
        let natural: Vec<f32> = (0..data.tabs.len())
            .map(|index| {
                let (name, hint) = tab_name(workspace, data, sources, index, cx);
                natural_tab_width(look.style, &name, hint.as_deref(), window, cx)
            })
            .collect();
        // The width of the strip is known as it was last drawn, so a strip that has changed
        // width is drawn again with the widths that fit it.
        if strip.is_some_and(TabStrip::width_moved) {
            cx.notify();
        }
        // Until the strip has been drawn its width is not known, and tabs keep their names.
        let room = strip
            .and_then(|strip| strip.room(zoomed(look.metrics.lead).as_f32()))
            .map(unscale);
        let sizes = sizing::widths(
            Sizing { kind, fixed, min },
            &natural,
            look.metrics.gap,
            room,
        );
        let cut = natural
            .iter()
            .zip(&sizes)
            .map(|(natural, size)| sizing::is_cut(*natural, *size))
            .collect();
        Self { sizes, cut }
    }

    /// The width given to the tab at `index`, if it has one of its own.
    pub(super) fn size(&self, index: usize) -> Option<f32> {
        self.sizes.get(index).copied().flatten()
    }

    /// Whether the name of the tab at `index` is cut short.
    pub(super) fn is_cut(&self, index: usize) -> bool {
        self.cut.get(index).copied().unwrap_or(false)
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
