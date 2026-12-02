//! The row of a list.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement, Pixels, RenderOnce, Stateful, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Window, div, relative,
};

use super::actions::{RowActions, follow_pointer, give_way_at_end};
use super::delegate_element;
use super::guides::Guides;
use crate::FileIcon;
use crate::focus::FocusRing as _;
use crate::form::{FieldSize, IconButton};
use crate::loading::Spinner;
use crate::swatch;
use crate::zoom::{self, crisp, zoomed};

/// Name of the group the actions of a row appear with.
const GROUP: &str = "vireo-list-row";

/// How much of its tint the selected row of a list that does not have the focus keeps: the
/// selection stays in view, and the list that takes the keyboard is the one that is stronger.
const UNFOCUSED_STRENGTH: f32 = 0.72;

/// The chevron slot at the start of a row of a tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disclosure {
    /// A branch showing its children.
    Expanded,
    /// A branch hiding its children.
    Collapsed,
    /// A branch showing a spinner, because its children are being read.
    Loading,
    /// A leaf: an empty slot that keeps its label level with its siblings'.
    Leaf,
}

/// What a row is for, which decides how it reacts to the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Can be opened: tints and shows a hand.
    Item,
    /// Tints but shows no hand.
    Display,
    /// A section header: does not react.
    Header,
    /// Cannot be chosen: faded, and does not react.
    Disabled,
}

/// Where the detail of a row is aligned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Align {
    Start,
    End,
}

/// The colors a row is drawn from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tones {
    pub hover: Hsla,
    pub active: Hsla,
}

/// What a row looks like at rest and under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub background: Hsla,
    pub hover_background: Hsla,
}

impl Look {
    /// A selected row is told by its tint alone, never by an outline, which is stronger while
    /// its list has the focus; it keeps the tint under the pointer. A passive row never reacts
    /// to the pointer.
    pub(crate) fn resolve(tones: Tones, selected: bool, focused: bool, passive: bool) -> Self {
        let clear = Hsla::transparent_black();
        if selected {
            let tint = if focused {
                tones.active
            } else {
                tones.active.opacity(UNFOCUSED_STRENGTH)
            };
            Self {
                background: tint,
                hover_background: tint,
            }
        } else {
            Self {
                background: clear,
                hover_background: if passive { clear } else { tones.hover },
            }
        }
    }
}

/// Whether a row without an icon keeps the room of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IconRoom {
    /// The label starts where the row does.
    Fitted,
    /// The room is left empty, so the label lines up with those of rows that
    /// have an icon.
    Reserved,
}

/// What gives way first in a row that has a label and a detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Priority {
    /// The label keeps its width; the detail is cut off.
    Label,
    /// The detail keeps its width, up to [`DETAIL_SHARE`]; the label is cut off.
    Detail,
}

/// The most of a row a detail that [keeps its width](ListRow::keep_detail)
/// can take, so a long one still leaves room for the label.
const DETAIL_SHARE: f32 = 0.5;

/// The narrowest a label is cut down to before the detail starts to give way.
const LABEL_MIN_WIDTH: f32 = 96.0;

/// How much more readily than a detail that keeps its width a label shrinks: the detail loses
/// next to nothing until the label is at its narrowest, and then it gives way in its turn, to
/// end in an ellipsis instead of past the end of the row.
const LABEL_SHRINK: f32 = 64.0;

/// How much taller a row with a [subtitle](ListRow::subtitle) is than one line of its size.
const SUBTITLE_EXTRA: f32 = 16.0;

/// How much of itself a row that cannot be chosen keeps.
const DISABLED_OPACITY: f32 = 0.5;

/// The width of the dot of a row marked with a swatch, at a zoom of one.
const SWATCH_SIDE: f32 = 9.0;

/// Gap between the parts of a row.
const fn gap(size: FieldSize) -> f32 {
    size.gap() + 2.0
}

/// A row of a tree, a result list, a list of changes or a picker: a chevron
/// slot, an icon, a label, a detail, a trailing part, and buttons that show
/// while the pointer is on the row, which take their own room in it.
///
/// ```ignore
/// ListRow::new(("row", index))
///     .indent(depth as f32 * 12.0)
///     .disclosure(Disclosure::Collapsed)
///     .icon(IconName::Folder)
///     .label(name)
///     .selected(selected)
///     .focused(list_has_focus)
///     .on_click(cx.listener(move |this, _, _, cx| this.open(index, cx)))
/// ```
///
/// Rows are 24 px (the default) or 28 px tall, see [`FieldSize`], with the
/// radius of the theme. With a [`detail`](Self::detail) the label keeps its
/// width and the detail gives way, or the other way round with
/// [`keep_detail`](Self::keep_detail); without one the label is truncated. Style
/// calls such as `w_full` are for the layout; the colors belong to the row.
#[derive(IntoElement)]
pub struct ListRow {
    base: Stateful<Div>,
    size: FieldSize,
    indent: f32,
    guides: Option<Guides>,
    selected: bool,
    focused: bool,
    role: Role,
    focusable: bool,
    disclosure: Option<Disclosure>,
    on_disclose: Option<DiscloseHandler>,
    icon: Option<Icon>,
    icon_color: Option<Hsla>,
    swatch: Option<Hsla>,
    file_icon: Option<FileIcon>,
    icon_opacity: f32,
    icon_room: IconRoom,
    leading: Option<AnyElement>,
    label: Option<AnyElement>,
    subtitle: Option<AnyElement>,
    field: Option<AnyElement>,
    detail: Option<AnyElement>,
    detail_align: Align,
    priority: Priority,
    trailing: Option<AnyElement>,
    actions: Vec<IconButton>,
}

delegate_element!(ListRow);

impl ListRow {
    /// A row; `id` must be unique among the rows of a window.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            size: FieldSize::Small,
            indent: 0.0,
            guides: None,
            selected: false,
            focused: false,
            role: Role::Item,
            focusable: false,
            disclosure: None,
            on_disclose: None,
            icon: None,
            icon_color: None,
            swatch: None,
            file_icon: None,
            icon_opacity: 1.0,
            icon_room: IconRoom::Fitted,
            leading: None,
            label: None,
            subtitle: None,
            field: None,
            detail: None,
            detail_align: Align::Start,
            priority: Priority::Label,
            trailing: None,
            actions: Vec::new(),
        }
    }

    /// 24 px (`Small`, the default) or 28 px (`Medium`) tall.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Space added before the content, as the depth of a tree asks.
    #[must_use]
    pub fn indent(mut self, indent: f32) -> Self {
        self.indent = indent;
        self
    }

    /// Draws the indent guides of a tree through the row, one for each level
    /// it is in, which join with those of the rows around it. The element that
    /// holds the rows takes part in making them stand out under the pointer by
    /// joining the group [`TREE_GROUP`](super::TREE_GROUP).
    #[must_use]
    pub fn guides(mut self, guides: Guides) -> Self {
        self.guides = Some(guides);
        self
    }

    /// Tints the row as the selected one.
    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Tells the selected row apart as the one of the list that has the keyboard focus, by a
    /// stronger tint.
    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// A row that is not an item: it neither tints nor shows a pointer under
    /// the pointer, and what it ends with stays beside its buttons instead
    /// of giving way to them. For headings.
    #[must_use]
    pub fn passive(mut self) -> Self {
        self.role = Role::Header;
        self
    }

    /// Whether the pointer shows a hand over the row. Rows that cannot be
    /// opened still tint under the pointer.
    #[must_use]
    pub fn clickable(mut self, clickable: bool) -> Self {
        if self.role == Role::Item && !clickable {
            self.role = Role::Display;
        }
        self
    }

    /// A row that is shown but cannot be chosen: its content is faded, and it neither tints nor
    /// shows a hand under the pointer. Say why with a tip over the row, and, where the keys can
    /// highlight it, in a line of the list that tells it for the row that is highlighted, since
    /// a tip is only for the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        if disabled && self.role != Role::Header {
            self.role = Role::Disabled;
        }
        self
    }

    /// Lets Tab reach the row, which then rings when focused from the
    /// keyboard.
    #[must_use]
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// The chevron slot of a tree.
    #[must_use]
    pub fn disclosure(mut self, disclosure: Disclosure) -> Self {
        self.disclosure = Some(disclosure);
        self
    }

    /// Makes the chevron of the row a button of its own, which `handler` answers instead of the
    /// row's own click, so that a branch can be opened without taking what its row does.
    #[must_use]
    pub fn on_disclose(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_disclose = Some(Rc::new(handler));
        self
    }

    /// The icon before the label, muted.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Draws the icon in `color` instead of the muted one.
    #[must_use]
    pub fn icon_color(mut self, color: Hsla) -> Self {
        self.icon_color = Some(color);
        self
    }

    /// A filled dot of `color` in place of the icon, which marks the row with it.
    #[must_use]
    pub fn swatch(mut self, color: Hsla) -> Self {
        self.swatch = Some(color);
        self
    }

    /// The icon of a file or folder, in its hue. An [`icon_color`](Self::icon_color)
    /// set as well wins.
    #[must_use]
    pub fn file_icon(mut self, icon: FileIcon) -> Self {
        self.icon = Some(icon.glyph());
        self.file_icon = Some(icon);
        self
    }

    /// Leaves the room of an icon empty, so that the label of a row that has
    /// none lines up with the labels of the rows around it that do.
    #[must_use]
    pub fn blank_icon(mut self) -> Self {
        self.icon_room = IconRoom::Reserved;
        self
    }

    /// Fades the icon, as a row of an ignored file is faded.
    #[must_use]
    pub fn icon_opacity(mut self, opacity: f32) -> Self {
        self.icon_opacity = opacity;
        self
    }

    /// Anything in place of the icon, such as a picture, which makes its own room. The row is as
    /// tall as its [`size`](Self::size) says; a leading element taller than that wants a
    /// [`subtitle`](Self::subtitle) to make the row taller.
    #[must_use]
    pub fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    /// A second line under the label and its detail, in smaller muted text that is cut off, such
    /// as who made something and what it does. The row is taller by it.
    #[must_use]
    pub fn subtitle(mut self, subtitle: impl IntoElement) -> Self {
        self.subtitle = Some(subtitle.into_any_element());
        self
    }

    /// The main text. Anything that draws as text will do, such as a
    /// string or a `StyledText` with highlights.
    #[must_use]
    pub fn label(mut self, label: impl IntoElement) -> Self {
        self.label = Some(label.into_any_element());
        self
    }

    /// An inline field, such as the box a name is typed into, in place of
    /// the label. It is not cut off, so what it opens below it shows.
    #[must_use]
    pub fn field(mut self, field: impl IntoElement) -> Self {
        self.field = Some(field.into_any_element());
        self
    }

    /// Smaller, muted text after the label that is cut off before the rest
    /// gives way, such as the folder of a file.
    #[must_use]
    pub fn detail(mut self, detail: impl IntoElement) -> Self {
        self.detail = Some(detail.into_any_element());
        self
    }

    /// Keeps the detail whole and cuts the label off with an ellipsis when
    /// they do not both fit, as a long commit subject should leave its
    /// author in view. The detail is cut off only past half the row.
    #[must_use]
    pub fn keep_detail(mut self) -> Self {
        self.priority = Priority::Detail;
        self
    }

    /// Aligns the detail to the end of the row instead of to the label.
    #[must_use]
    pub fn detail_end(mut self) -> Self {
        self.detail_align = Align::End;
        self
    }

    /// What stays at the end of the row: a count, a status letter, a
    /// shortcut. The [buttons](Self::actions) take its place while the
    /// pointer is on the row.
    #[must_use]
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    /// Buttons shown while the pointer is on the row, at its end, where the trailing part gives
    /// way to them. The label and the detail are cut off to make room, so the buttons never
    /// lie over the text; see [`RowActions`].
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = IconButton>) -> Self {
        self.actions.extend(actions);
        self
    }
}

impl ListRow {
    /// Whether the pointer is on the row, for a row whose buttons take its room, which the row
    /// is laid out by; see [`follow_pointer`].
    fn pointer_state(&mut self, window: &mut Window, cx: &mut App) -> Option<Entity<bool>> {
        (self.role != Role::Header && !self.actions.is_empty()).then(|| {
            let id = self.base.interactivity().element_id.clone();
            window.use_keyed_state(
                (id.unwrap_or_else(|| GROUP.into()), "hovered"),
                cx,
                |_, _| false,
            )
        })
    }
}

impl RenderOnce for ListRow {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let passive = self.role == Role::Header;
        let hovered = self.pointer_state(window, cx);
        let theme = cx.theme();
        let tones = Tones {
            hover: theme.list_hover,
            active: theme.list_active,
        };
        let disabled = self.role == Role::Disabled;
        let look = Look::resolve(tones, self.selected, self.focused, passive || disabled);
        let (size, radius) = (self.size, theme.radius);
        let (muted, ring) = (theme.muted_foreground, theme.ring);
        let icon_color = self
            .icon_color
            .or_else(|| self.file_icon.as_ref().and_then(|icon| icon.color(cx)))
            .unwrap_or(muted)
            .opacity(self.icon_opacity);
        let icon_side = zoomed(size.icon());
        let blank_icon = self.icon_room == IconRoom::Reserved && self.icon.is_none();
        let has_detail = self.detail.is_some();
        let detail_first = has_detail && self.priority == Priority::Detail;
        let height = size.height()
            + if self.subtitle.is_some() {
                SUBTITLE_EXTRA
            } else {
                0.0
            };
        let hover = look.hover_background;
        // The buttons take the place of the trailing part of a row that reacts to the pointer.
        let shown = hovered.as_ref().is_some_and(|hovered| *hovered.read(cx));
        let buttons = RowActions::new(shown, zoomed(size.inset()), self.actions);
        let buttons = (!buttons.is_empty()).then_some(buttons);
        let guides = self
            .guides
            .map(|guides| guides.lines(size.inset(), size.icon(), cx));

        let detail_align = self.detail_align;
        let text = text_cells(
            self.label.take(),
            self.detail.take(),
            self.subtitle.take(),
            TextLayout {
                detail_first,
                detail_align,
                size,
                muted,
            },
        );

        self.base
            .group(GROUP)
            .relative()
            .flex()
            .items_center()
            .h(crisp(height))
            .pl(zoomed(size.inset() + self.indent))
            .pr(zoomed(size.inset()))
            .gap(zoomed(gap(size)))
            .rounded(radius)
            .border_1()
            .border_color(Hsla::transparent_black())
            .bg(look.background)
            .text_size(zoomed(size.text()))
            .when(!passive, |el| el.hover(move |style| style.bg(hover)))
            .when(self.role == Role::Item, Styled::cursor_pointer)
            .when(disabled, |el| {
                el.cursor_not_allowed().opacity(DISABLED_OPACITY)
            })
            .when(self.focusable, |el| el.tab_index(0).focus_ring(ring))
            .children(guides.into_iter().flatten())
            .when_some(self.disclosure, |el, disclosure| {
                let slot = Chevron {
                    disclosure,
                    side: icon_side,
                    color: muted,
                    hover: theme.foreground,
                    on_click: self.on_disclose,
                };
                el.child(disclosure_slot(slot))
            })
            .when_some(self.icon, |el, icon| {
                el.child(icon.with_size(icon_side).flex_none().text_color(icon_color))
            })
            .when_some(self.swatch, |el, color| {
                el.child(swatch::dot_in(size.icon(), SWATCH_SIDE, color))
            })
            .when(blank_icon, |el| el.child(div().flex_none().size(icon_side)))
            .when_some(self.leading, ParentElement::child)
            .when_some(self.field, ParentElement::child)
            .children(text)
            .when_some(hovered, |el, hovered| el.child(follow_pointer(hovered)))
            .when_some(buttons, ParentElement::child)
            .when_some(self.trailing, |el, trailing| {
                el.child(trailing_cell(trailing, shown, zoomed(size.inset())))
            })
    }
}

/// The trailing part of a row, which gives way to the row's buttons when they are shown, leaving
/// the flow of the row to wait `inset` from its end.
///
/// It has an id, though nothing asks for it: an element without one has no state to keep whether
/// the pointer is on its row, and so is never laid out as giving way, only drawn as such, which
/// left the room of the part, with nothing in it, between the buttons and the end of the row.
fn trailing_cell(trailing: AnyElement, gives_way: bool, inset: Pixels) -> Stateful<Div> {
    div()
        .id("row-trailing")
        .flex()
        .items_center()
        .flex_none()
        .whitespace_nowrap()
        .when(gives_way, |el| {
            el.refine_style(&give_way_at_end(StyleRefinement::default(), inset))
        })
        .child(trailing)
}

/// How the text of a row is laid out.
#[derive(Clone, Copy)]
struct TextLayout {
    detail_first: bool,
    detail_align: Align,
    size: FieldSize,
    muted: Hsla,
}

/// The cells of the text of a row: the label and the detail side by side, or, when the row has
/// a subtitle, one column with them on its first line and the subtitle under them.
fn text_cells(
    label: Option<AnyElement>,
    detail: Option<AnyElement>,
    subtitle: Option<AnyElement>,
    layout: TextLayout,
) -> Vec<AnyElement> {
    let TextLayout {
        detail_first,
        detail_align,
        size,
        muted,
    } = layout;
    let has_detail = detail.is_some();
    let label = label.map(|label| label_cell(label, detail_first, has_detail));
    let detail = detail.map(|detail| detail_cell(detail, detail_align, detail_first, size, muted));
    let Some(subtitle) = subtitle else {
        return label
            .into_iter()
            .chain(detail)
            .map(IntoElement::into_any_element)
            .collect();
    };
    let first = div()
        .flex()
        .items_center()
        .gap(zoomed(gap(size)))
        .min_w_0()
        .children(label)
        .children(detail);
    vec![
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(first)
            .child(
                truncated(div())
                    .text_size(zoomed(size.text() - 1.0))
                    .text_color(muted)
                    .child(subtitle),
            )
            .into_any_element(),
    ]
}

/// The cell of the label: it keeps its width, or gives way to the detail, as the row asks.
fn label_cell(label: AnyElement, detail_first: bool, has_detail: bool) -> Div {
    if detail_first {
        truncated(div().flex_shrink(LABEL_SHRINK))
            .min_w(zoomed(LABEL_MIN_WIDTH))
            .child(label)
    } else if has_detail {
        // The detail gives way first; the label is cut off once it has none left.
        truncated(div().flex_shrink_1()).child(label)
    } else {
        truncated(div().flex_1().child(label))
    }
}

/// The cell of the detail, in smaller muted text.
fn detail_cell(
    detail: AnyElement,
    align: Align,
    detail_first: bool,
    size: FieldSize,
    muted: Hsla,
) -> Div {
    let end = align == Align::End;
    let cell = if detail_first {
        // An end-aligned detail gets there by an auto margin.
        truncated(div().flex_shrink_1().max_w(relative(DETAIL_SHARE))).when(end, Styled::ml_auto)
    } else {
        truncated(div().flex_1())
    };
    cell.text_size(zoomed(size.text() - 1.0))
        .text_color(muted)
        .when(end, Styled::text_right)
        .child(detail)
}

/// One line that is cut off with an ellipsis instead of wrapping.
fn truncated(el: Div) -> Div {
    el.min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
}

/// What a row does when its chevron is clicked.
type DiscloseHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The chevron of a row of a tree.
struct Chevron {
    disclosure: Disclosure,
    side: Pixels,
    color: Hsla,
    /// The color under the pointer, for a chevron that is a button.
    hover: Hsla,
    on_click: Option<DiscloseHandler>,
}

/// The chevron of a branch, or the space of one for a leaf.
fn disclosure_slot(chevron: Chevron) -> AnyElement {
    let Chevron {
        disclosure,
        side,
        color,
        hover,
        on_click,
    } = chevron;
    let slot = div().flex_none().size(side).text_color(color);
    let slot = match disclosure {
        Disclosure::Expanded => slot.child(Icon::new(IconName::ChevronDown).with_size(side)),
        Disclosure::Collapsed => slot.child(Icon::new(IconName::ChevronRight).with_size(side)),
        // The side is already at the zoom, which the spinner applies itself.
        Disclosure::Loading => {
            slot.child(Spinner::new().size(side.as_f32() / zoom::factor() * 0.8))
        }
        Disclosure::Leaf => slot,
    };
    match on_click.filter(|_| disclosure != Disclosure::Leaf) {
        Some(handler) => slot
            .id("disclose")
            .cursor_pointer()
            .hover(move |style| style.text_color(hover))
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                handler(event, window, cx);
            })
            .into_any_element(),
        None => slot.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn tones() -> Tones {
        Tones {
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            active: hsla(0.0, 0.0, 0.3, 1.0),
        }
    }

    #[test]
    fn a_resting_row_tints_under_the_pointer() {
        let look = Look::resolve(tones(), false, false, false);
        assert_eq!(look.background, Hsla::transparent_black());
        assert_eq!(look.hover_background, tones().hover);
    }

    #[test]
    fn a_selected_row_keeps_its_tint_under_the_pointer() {
        for focused in [true, false] {
            let look = Look::resolve(tones(), true, focused, false);
            assert_eq!(look.hover_background, look.background);
        }
    }

    #[test]
    fn the_selection_of_a_list_without_the_focus_is_quieter_but_in_view() {
        let focused = Look::resolve(tones(), true, true, false);
        let away = Look::resolve(tones(), true, false, false);
        assert_eq!(focused.background, tones().active);
        assert!(away.background.a < focused.background.a);
        assert!(away.background.a > 0.0);
    }

    #[test]
    fn a_passive_row_does_not_react() {
        let look = Look::resolve(tones(), false, false, true);
        assert_eq!(look.hover_background, look.background);
    }

    #[test]
    fn a_disabled_row_is_an_item_that_cannot_be_chosen_and_a_heading_stays_one() {
        assert_eq!(ListRow::new("a").disabled(true).role, Role::Disabled);
        assert_eq!(ListRow::new("a").disabled(false).role, Role::Item);
        assert_eq!(
            ListRow::new("a").passive().disabled(true).role,
            Role::Header
        );
    }

    #[test]
    fn the_gap_follows_the_size() {
        assert!(gap(FieldSize::Small) < gap(FieldSize::Medium));
    }
}
