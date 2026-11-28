//! The chip of a reference: the icon of the file, its name and the line, which opens the file
//! there. A file that is gone is struck through, and one in a folder that is not open is dimmed
//! and says so.

use std::rc::Rc;

// The derive of `IntoElement` expands to `gpui::...` paths.
use vireo_scratchpad::{
    CHIP_ALPHA, CHIP_HEIGHT, CHIP_ICON, CHIP_LABEL, CHIP_PAD, CHIP_ROUND, FileRef, LINE_HEIGHT,
};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, Stateful, StatefulInteractiveElement as _, Styled,
    Window, div, px,
};
use vireo_ui::menu::{ContextMenuExt as _, Menu};
use vireo_ui::tip::{self, Tip};
use vireo_ui::zoom::{crisp, zoomed};

use super::tracker::State;
use crate::file_icons;

/// How tall a chip is, at a zoom of one.
pub(crate) const HEIGHT: f32 = 22.0;
/// The widest the name of a chip grows before it is cut off, at a zoom of one.
const NAME_WIDTH: f32 = 220.0;
/// How faint a chip is whose folder is not open.
const DIMMED: f32 = 0.55;

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type MenuOf = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

/// What a chip says on hover: a title, and what more there is to know of the place.
pub(crate) fn tip_lines(reference: &FileRef, state: &State) -> (String, String) {
    let lines = match (reference.line, reference.end_line) {
        (Some(line), Some(end)) => format!("Lines {line} to {end}"),
        (Some(line), None) => format!("Line {line}"),
        _ => String::new(),
    };
    let place = match (&reference.root, lines.is_empty()) {
        (Some(root), false) => format!("{root}\n{lines}"),
        (Some(root), true) => root.clone(),
        (None, _) => lines,
    };
    match state {
        State::Fine => (reference.path.clone(), place),
        State::Renamed(name) => (
            reference.path.clone(),
            format!("Renamed in Vireo to {name}: the reference follows the file."),
        ),
        State::Missing => (
            format!("{} is not there", reference.path),
            "Deleted or moved away. Click to choose where it is.".to_owned(),
        ),
        State::Closed => (
            reference.path.clone(),
            format!(
                "{}\nIts folder is not open. Click to open it.",
                reference.root.clone().unwrap_or_default()
            ),
        ),
    }
}

/// What a chip says on hover.
fn tip_of(reference: &FileRef, state: &State) -> Tip {
    let (label, detail) = tip_lines(reference, state);
    let tip = Tip::new(label);
    if detail.is_empty() {
        tip
    } else {
        tip.detail(detail)
    }
}

/// The chip for a reference whose file is in a state. What a click and a right click do is for
/// the caller to say.
#[derive(IntoElement)]
pub(crate) struct Chip {
    id: ElementId,
    reference: FileRef,
    state: State,
    on_click: Option<Click>,
    menu: Option<MenuOf>,
    /// The size of the letters the chip is made to fit, when it is drawn as the canvas draws one.
    fitted: Option<Pixels>,
}

/// The chip for `reference`, whose file is in `state`.
pub(crate) fn chip(id: impl Into<ElementId>, reference: &FileRef, state: State) -> Chip {
    Chip {
        id: id.into(),
        reference: reference.clone(),
        state,
        on_click: None,
        menu: None,
        fitted: None,
    }
}

impl Chip {
    /// The chip as the canvas draws one in letters `size` high, which is what it is while the
    /// words it is in are typed: the same size and the same pill.
    #[must_use]
    pub(crate) fn fitted(mut self, size: Pixels) -> Self {
        self.fitted = Some(size);
        self
    }

    /// What a click does.
    #[must_use]
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// The menu of a right click, made anew each time it opens.
    #[must_use]
    pub(crate) fn menu(mut self, build: impl Fn(&mut Window, &mut App) -> Menu + 'static) -> Self {
        self.menu = Some(Rc::new(build));
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            reference,
            state,
            on_click,
            menu,
            fitted,
        } = self;
        let theme = cx.theme().clone();
        // A file that Vireo renamed is shown by the name it has now.
        let name: String = match &state {
            State::Renamed(name) => name.to_string(),
            _ => reference.name().to_owned(),
        };
        let icon = file_icons::of_name(&name, IconName::File, cx);
        let tint = match state {
            State::Missing => theme.danger,
            _ => icon.color(cx).unwrap_or(theme.muted_foreground),
        };
        let (missing, closed) = (state == State::Missing, state == State::Closed);
        if let Some(size) = fitted {
            let element = fitted_chip(id.clone(), &reference, (icon.glyph(), tint), size, &theme)
                .when(closed, |chip| chip.opacity(DIMMED))
                .when_some(on_click, |chip, handler| {
                    chip.on_click(move |event, window, cx| handler(event, window, cx))
                });
            let element = tip::attach(element, &id, tip_of(&reference, &state), window, cx);
            return match menu {
                Some(build) => element
                    .context_menu(move |window, cx| build(window, cx))
                    .into_any_element(),
                None => element.into_any_element(),
            };
        }
        let element = div()
            .id(id.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(crisp(HEIGHT))
            .px_1p5()
            .rounded(theme.radius)
            .bg(theme.list_hover)
            .text_size(zoomed(11.5))
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(|style| style.bg(theme.list_active).text_color(theme.foreground))
            .when(closed, |chip| chip.opacity(DIMMED))
            .child(icon.glyph().with_size(zoomed(13.0)).text_color(tint))
            .child(
                div()
                    .max_w(zoomed(NAME_WIDTH))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .when(missing, Styled::line_through)
                    .child(name),
            )
            .when_some(reference.line, |chip, line| {
                let shown = reference
                    .end_line
                    .map_or_else(|| format!(":{line}"), |end| format!(":{line}-{end}"));
                chip.child(
                    div()
                        .flex_none()
                        .text_size(zoomed(10.5))
                        .opacity(0.8)
                        .child(shown),
                )
            })
            .when(closed, |chip| {
                chip.child(
                    div()
                        .flex_none()
                        .pl_1()
                        .border_l_1()
                        .border_color(theme.border)
                        .text_size(zoomed(10.5))
                        .child("Open project"),
                )
            })
            .when_some(on_click, |chip, handler| {
                chip.on_click(move |event, window, cx| handler(event, window, cx))
            });
        let element = tip::attach(element, &id, tip_of(&reference, &state), window, cx);
        match menu {
            Some(build) => element
                .context_menu(move |window, cx| build(window, cx))
                .into_any_element(),
            None => element.into_any_element(),
        }
    }
}

/// The chip as the canvas draws it in letters `size` high: a faint pill with the icon of the file
/// and its label, all in proportion to the letters, with the room after it that the canvas leaves.
fn fitted_chip(
    id: ElementId,
    reference: &FileRef,
    (glyph, tint): (Icon, Hsla),
    size: Pixels,
    theme: &Theme,
) -> Stateful<Div> {
    let size = size.as_f32();
    let pad = px(size * CHIP_PAD);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(pad)
        .h(px(size * LINE_HEIGHT * CHIP_HEIGHT))
        .px(pad)
        .mr(pad)
        .rounded(px(size * CHIP_ROUND))
        .bg(theme.muted_foreground.opacity(CHIP_ALPHA))
        .text_size(px(size * CHIP_LABEL))
        .cursor_pointer()
        .child(glyph.with_size(px(size * CHIP_ICON)).text_color(tint))
        .child(div().whitespace_nowrap().child(reference.label()))
}
