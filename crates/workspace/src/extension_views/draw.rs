//! A view's lines as the widgets every view of the sidebar is made of.

use vireo_extensions::{
    Action, ButtonKind, Empty, Input, MenuEntry, Node, Progress, Select, Text, Toggle, Tone,
    ViewValue,
};
use vireo_ui::form::{
    Button, ButtonKind as Look, FieldSize, IconButton, SearchField, SelectField, Switch, TextField,
};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, WeakEntity, Window, div, relative,
};
use vireo_ui::list::{CountBadge, Disclosure, ListRow};
use vireo_ui::loading::Loading;
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::sidebar::{EmptyState, INSET, LinkButton, ROW_INSET, SectionHeader, toolbar};
use vireo_ui::zoom::zoomed;

use super::inline::{self, Style};
use super::lines::{Branch, Header, Line, RowLine};
use super::view::ExtensionView;
use crate::tree_guides;

/// How tall the bar of a progress is, at a zoom of one.
const BAR_HEIGHT: f32 = 4.0;

impl ExtensionView {
    /// The element of the line at `ix`.
    pub(super) fn line(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(line) = self.lines.get(ix).cloned() else {
            return div().into_any_element();
        };
        match line {
            Line::Header(header) => Self::header_line(ix, &header, cx),
            Line::Row(row) => self.row_line(ix, &row, window, cx),
            Line::Block(node) => self.block_line(ix, &node, window, cx),
        }
    }

    fn header_line(ix: usize, header: &Header, cx: &mut Context<Self>) -> AnyElement {
        let id = header.id.clone();
        let actions = Self::action_buttons(ix, &header.actions, None, cx);
        let title = SectionHeader::new(("ext-header", ix), header.title.clone())
            .when(header.foldable, |title| title.open(header.open))
            .when_some(header.count, SectionHeader::count)
            .when_some(
                header.icon.as_deref().and_then(vireo_ui::lucide),
                SectionHeader::icon,
            )
            .actions(actions)
            .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_section(&id, cx)));
        div().w_full().px_1().child(title).into_any_element()
    }

    /// The buttons of `actions`; each one runs its function, with the key of its row if it is
    /// on one.
    fn action_buttons(
        ix: usize,
        actions: &[Action],
        key: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<IconButton> {
        actions
            .iter()
            .enumerate()
            .filter_map(|(at, action)| {
                let icon = vireo_ui::lucide(&action.icon)?;
                let handler = action.on_click.clone();
                let key = key.map(str::to_owned);
                Some(
                    IconButton::new(("ext-action", (ix * 8 + at) as u64), icon)
                        .tooltip(action.tooltip.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(handler) = &handler {
                                let value = key.clone().map_or(ViewValue::None, ViewValue::Text);
                                this.run(handler, value, cx);
                            }
                        })),
                )
            })
            .collect()
    }

    fn row_line(
        &mut self,
        ix: usize,
        line: &RowLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = &line.row;
        let selected = self.selected.as_deref() == Some(row.id.as_str());
        let focused = self.focus_handle_contains(window, cx);
        let (click, disclose, select) = (row.id.clone(), row.id.clone(), row.id.clone());
        let actions = Self::action_buttons(ix, &row.actions, Some(&row.key), cx);
        let guides = (line.in_tree && line.depth > 0)
            .then(|| tree_guides::guides(ix, line.depth, self.scope.as_ref(), cx))
            .flatten();
        let item = ListRow::new(("ext-row", ix))
            .w_full()
            .indent(tree_guides::indent(line.depth))
            .selected(selected)
            .focused(focused)
            .label(tinted(&row.label, row.tone, cx))
            .when(line.in_tree, |item| {
                item.disclosure(disclosure(line.branch))
            })
            .when(line.branch != Branch::Leaf, |item| {
                item.on_disclose(cx.listener(move |this, _, _, cx| this.toggle_row(&disclose, cx)))
            })
            .when_some(guides, ListRow::guides)
            .when_some(
                row.icon.as_deref().and_then(vireo_ui::lucide),
                ListRow::icon,
            )
            .when_some(row.description.clone(), ListRow::detail)
            .when_some(row.badge.clone(), |item, badge| {
                item.trailing(CountBadge::text(badge))
            })
            .actions(actions)
            .on_click(cx.listener(move |this, _, window, cx| this.click_row(&click, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| this.select(&select, cx)),
            );
        let item = if row.menu.is_empty() {
            item.into_any_element()
        } else {
            let weak = cx.weak_entity();
            let (entries, key) = (row.menu.clone(), row.key.clone());
            item.context_menu(move |_, _| menu_of(&weak, &entries, &key))
                .into_any_element()
        };
        div().w_full().px_1().child(item).into_any_element()
    }

    fn focus_handle_contains(&self, window: &Window, cx: &Context<Self>) -> bool {
        vireo_ui::gpui::Focusable::focus_handle(self, cx).contains_focused(window, cx)
    }

    fn block_line(
        &mut self,
        ix: usize,
        node: &Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            Node::Text(text) => paragraph(text, cx),
            Node::Button(button) => toolbar()
                .child(Self::button(ix, button, cx))
                .into_any_element(),
            Node::Input(input) => self.input_block(ix, input, window, cx),
            Node::Toggle(toggle) => Self::toggle_block(ix, toggle, cx),
            Node::Select(select) => self.select_block(ix, select, window, cx),
            Node::Progress(progress) => bar(progress, cx),
            Node::Empty(empty) => Self::empty_block(ix, empty, cx),
            Node::Divider(_) => div()
                .mx(zoomed(INSET))
                .my(zoomed(4.0))
                .h(zoomed(1.0))
                .bg(cx.theme().border)
                .into_any_element(),
            // A section or a list is laid out into lines of its own.
            Node::Section(_) | Node::List(_) => div().into_any_element(),
        }
    }

    fn button(ix: usize, button: &vireo_extensions::Button, cx: &mut Context<Self>) -> Button {
        let handler = button.on_click.clone();
        let look = match button.kind {
            ButtonKind::Primary => Look::Primary,
            ButtonKind::Secondary => Look::Secondary,
            ButtonKind::Ghost => Look::Ghost,
        };
        Button::new(("ext-button", ix), button.label.clone())
            .kind(look)
            .size(FieldSize::Small)
            .disabled(button.disabled)
            .when_some(
                button.icon.as_deref().and_then(vireo_ui::lucide),
                Button::icon,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(handler) = &handler {
                    this.run(handler, ViewValue::None, cx);
                }
            }))
    }

    fn input_block(
        &mut self,
        ix: usize,
        input: &Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.field(input, window, cx);
        let field: AnyElement = if input.search {
            SearchField::new(("ext-input", ix), &state)
                .size(FieldSize::Small)
                .disabled(input.disabled)
                .into_any_element()
        } else {
            TextField::new(("ext-input", ix), &state)
                .size(FieldSize::Small)
                .disabled(input.disabled)
                .into_any_element()
        };
        toolbar()
            .child(div().flex_1().min_w_0().child(field))
            .into_any_element()
    }

    fn toggle_block(ix: usize, toggle: &Toggle, cx: &mut Context<Self>) -> AnyElement {
        let handler = toggle.on_change.clone();
        let switch = Switch::new(("ext-toggle", ix), toggle.value)
            .label(toggle.label.clone())
            .size(FieldSize::Small)
            .disabled(toggle.disabled)
            .on_change(cx.listener(move |this, value: &bool, _, cx| {
                if let Some(handler) = &handler {
                    this.run(handler, ViewValue::Bool(*value), cx);
                }
            }));
        toolbar().child(switch).into_any_element()
    }

    fn select_block(
        &mut self,
        ix: usize,
        select: &Select,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.choice(select, window, cx);
        let label: SharedString = if select.placeholder.is_empty() {
            "Choose".into()
        } else {
            select.placeholder.clone().into()
        };
        let field = SelectField::new(("ext-select", ix), label.clone(), &state)
            .placeholder(label)
            .size(FieldSize::Small)
            .disabled(select.disabled);
        toolbar()
            .child(div().flex_1().min_w_0().child(field))
            .into_any_element()
    }

    fn empty_block(ix: usize, empty: &Empty, cx: &mut Context<Self>) -> AnyElement {
        let icon = empty
            .icon
            .as_deref()
            .and_then(vireo_ui::lucide)
            .unwrap_or(IconName::Inbox);
        let action = empty.action.as_ref().map(|action| {
            let handler = action.on_click.clone();
            LinkButton::new(("ext-empty-action", ix), action.label.clone())
                .when_some(
                    action.icon.as_deref().and_then(vireo_ui::lucide),
                    LinkButton::icon,
                )
                .disabled(action.disabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(handler) = &handler {
                        this.run(handler, ViewValue::None, cx);
                    }
                }))
        });
        EmptyState::new(icon, empty.title.clone())
            .when_some(empty.hint.clone(), EmptyState::hint)
            .when_some(action, EmptyState::action)
            .into_any_element()
    }
}

fn disclosure(branch: Branch) -> Disclosure {
    match branch {
        Branch::Leaf => Disclosure::Leaf,
        Branch::Open => Disclosure::Expanded,
        Branch::Closed => Disclosure::Collapsed,
        Branch::Loading => Disclosure::Loading,
    }
}

/// The color a tone is drawn in; the plain tone is the color of the text around it.
fn tone_color(tone: Tone, cx: &Context<ExtensionView>) -> Option<Hsla> {
    let theme = cx.theme();
    match tone {
        Tone::Plain => None,
        Tone::Muted => Some(theme.muted_foreground),
        Tone::Accent => Some(theme.primary),
        Tone::Success => Some(theme.success),
        Tone::Warning => Some(theme.warning),
        Tone::Danger => Some(theme.danger),
    }
}

fn tinted(label: &str, tone: Tone, cx: &Context<ExtensionView>) -> AnyElement {
    div()
        .when_some(tone_color(tone, cx), vireo_ui::gpui::Styled::text_color)
        .child(label.to_owned())
        .into_any_element()
}

/// A paragraph, with the small markdown when it asks for it.
fn paragraph(text: &Text, cx: &Context<ExtensionView>) -> AnyElement {
    let theme = cx.theme();
    let content: AnyElement = if text.markdown {
        let spans = inline::parse(&text.content);
        let highlights = spans.styled.iter().map(|(range, style)| {
            let style = match style {
                Style::Bold => HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..HighlightStyle::default()
                },
                Style::Italic => HighlightStyle {
                    font_style: Some(vireo_ui::gpui::FontStyle::Italic),
                    ..HighlightStyle::default()
                },
                Style::Code => HighlightStyle {
                    background_color: Some(theme.secondary),
                    ..HighlightStyle::default()
                },
            };
            (range.clone(), style)
        });
        StyledText::new(spans.text.clone())
            .with_highlights(highlights)
            .into_any_element()
    } else {
        text.content.clone().into_any_element()
    };
    div()
        .w_full()
        .min_w_0()
        .px(zoomed(ROW_INSET))
        .py(zoomed(3.0))
        .text_size(zoomed(12.0))
        .text_color(tone_color(text.tone, cx).unwrap_or(theme.sidebar_foreground))
        .child(content)
        .into_any_element()
}

/// A bar that fills; work of unknown length is a quiet loading note instead.
fn bar(progress: &Progress, cx: &Context<ExtensionView>) -> AnyElement {
    let theme = cx.theme();
    let Some(permille) = progress.permille else {
        let label = progress
            .label
            .clone()
            .unwrap_or_else(|| "Working".to_owned());
        return div()
            .px(zoomed(ROW_INSET))
            .py(zoomed(4.0))
            .child(Loading::new(label))
            .into_any_element();
    };
    let fill = f32::from(permille) / 1000.0;
    v_flex()
        .w_full()
        .gap(zoomed(4.0))
        .px(zoomed(ROW_INSET))
        .py(zoomed(4.0))
        .when_some(progress.label.clone(), |el, label| {
            el.child(
                h_flex()
                    .justify_between()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(label)
                    .child(format!("{}%", permille / 10)),
            )
        })
        .child(
            div()
                .w_full()
                .h(zoomed(BAR_HEIGHT))
                .rounded_full()
                .bg(theme.secondary)
                .child(
                    div()
                        .h_full()
                        .w(relative(fill))
                        .rounded_full()
                        .bg(theme.primary),
                ),
        )
        .into_any_element()
}

/// The menu of a row: its entries, each running its function with the row's key.
fn menu_of(weak: &WeakEntity<ExtensionView>, entries: &[MenuEntry], key: &str) -> Menu {
    entries.iter().fold(Menu::new(), |menu, entry| match entry {
        MenuEntry::Separator => menu.separator(),
        MenuEntry::Item {
            label,
            icon,
            danger,
            on_click,
        } => {
            let handler = on_click.clone();
            let key = key.to_owned();
            let item = icon
                .as_deref()
                .and_then(vireo_ui::lucide)
                .into_iter()
                .fold(MenuItem::new(label.clone()), MenuItem::icon)
                .disabled(handler.is_none())
                .on_view(weak, move |this, _, cx| {
                    if let Some(handler) = &handler {
                        this.run(handler, ViewValue::Text(key.clone()), cx);
                    }
                });
            menu.item(if *danger { item.danger() } else { item })
        }
    })
}
