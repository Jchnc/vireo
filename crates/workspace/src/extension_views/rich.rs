//! The richer elements of a view or a page: layouts, tabs, forms, markdown, code, images and the
//! small pieces that go in a line of text.
//!
//! Containers lay out *panes*: the lines of what they hold, which [`lines::collect`] works out
//! when the tree arrives. A pane is drawn by the same code as the lines of the view's own list,
//! so a row, a button or a section means the same inside a split as outside one.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use vireo_extensions::{
    Align, Badge, Code, Columns, Field, Form, Image, ImageSource, InlineSpan, Kbd, Markdown, Node,
    Split, SplitSize, Stack, Stat, Tabs, Text, ViewValue,
};
use vireo_markdown::Document;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, Div, FontWeight, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled, StyledImage as _, Window,
    div, img, px, relative,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::{self, zoomed};
use vireo_ui::{Edge, Press, ResizeHandle, Shortcut, follow_pointer, scrolled};

use super::draw::{pill, tone_color};
use super::lines::pane_key;
use super::view::ExtensionView;
use crate::extensions::{self, OpenExtensionFile, RunExtensionCommand, Runnable};
use crate::markdown_preview::{Ctx, contained_file, render_block, render_code};

/// How far the contents of a form are held to, at a zoom of one.
const FORM_WIDTH: f32 = 520.0;

/// How tall a split is when it has no page to fill, at a zoom of one.
const SPLIT_HEIGHT: f32 = 360.0;

/// The most the lines of a pane are numbered by, so that their element ids stay apart.
const PANE_LINES: usize = 1 << 12;

/// A number that tells the panes of a view apart in the ids of the elements they hold.
fn salt(id: &str) -> usize {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    // The low bits of the hash, shifted up so that the lines of a pane count from there.
    usize::try_from(hash & 0x000f_ffff).unwrap_or(0) * PANE_LINES
}

/// What a line of the view that is a container or a rich element draws.
impl ExtensionView {
    pub(super) fn rich_block(
        &mut self,
        ix: usize,
        node: &Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            Node::Table(table) => self.table_block(table, cx),
            Node::Markdown(markdown) => self.markdown_block(markdown, cx),
            Node::Code(code) => Self::code_block(code, cx),
            Node::Image(image) => self.image_block(image, cx),
            Node::Chart(chart) => padded(self.chart_block(chart, cx)),
            Node::Tabs(tabs) => self.tabs_block(tabs, window, cx),
            Node::Stack(stack) => self.stack_block(stack, window, cx),
            Node::Columns(columns) => self.columns_block(columns, window, cx),
            Node::Split(split) => self.split_block(split, window, cx),
            Node::Field(field) => self.field_block(field, window, cx),
            Node::Form(form) => self.form_block(ix, form, window, cx),
            Node::Badge(badge) => padded(badge_element(badge, cx)),
            Node::Kbd(kbd) => padded(kbd_element(kbd)),
            Node::Stat(stat) => Self::stat_block(stat, cx),
            _ => div().into_any_element(),
        }
    }

    /// The lines of the pane `part` of the container `id`, drawn as a column.
    pub(super) fn pane(
        &mut self,
        id: &str,
        part: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.pane_spaced(id, part, 0.0, window, cx)
    }

    /// [`Self::pane`] with `gap` pixels, at a zoom of one, between its lines.
    fn pane_spaced(
        &mut self,
        id: &str,
        part: &str,
        gap: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(lines) = self.panes.get(&pane_key(id, part)).cloned() else {
            return div().into_any_element();
        };
        let base = salt(&pane_key(id, part));
        v_flex()
            .w_full()
            .min_w_0()
            // On a page that fills its tab the pane is as tall as its tab, so that a split or a
            // table in it can fill the room.
            .when(self.fills, Styled::h_full)
            .gap(zoomed(gap))
            .children(
                lines.iter().enumerate().map(|(at, line)| {
                    self.draw_line(base + at.min(PANE_LINES - 1), line, window, cx)
                }),
            )
            .into_any_element()
    }

    /// `content` in a box that scrolls by itself, for a pane of a page that fills its tab.
    fn scrolling(&mut self, key: &str, content: AnyElement) -> AnyElement {
        let handle = self.scrolls.entry(key.to_owned()).or_default().clone();
        scrolled(
            div()
                .id(SharedString::from(format!("ext-scroll-{key}")))
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .child(content),
            &handle,
        )
        .into_any_element()
    }

    /// A pane that scrolls on a page that fills its tab and is simply the column of its lines
    /// anywhere else.
    fn region(
        &mut self,
        id: &str,
        part: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.pane(id, part, window, cx);
        if self.fills {
            self.scrolling(&pane_key(id, part), content)
        } else {
            content
        }
    }

    fn stack_block(
        &mut self,
        stack: &Stack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let gap = zoomed(f32::from(stack.gap));
        let body = if stack.horizontal {
            // The lines of the pane are laid side by side instead of one under the other.
            let lines = self
                .panes
                .get(&pane_key(&stack.id, ""))
                .cloned()
                .unwrap_or_default();
            let base = salt(&pane_key(&stack.id, ""));
            let children: Vec<AnyElement> = lines
                .iter()
                .enumerate()
                .map(|(at, line)| {
                    // Each takes the room it needs, which a paragraph made for a column would
                    // otherwise stretch to all of the line.
                    div()
                        .flex_none()
                        .max_w_full()
                        .child(self.draw_line(base + at.min(PANE_LINES - 1), line, window, cx))
                        .into_any_element()
                })
                .collect();
            h_flex()
                .min_w_0()
                .gap(gap)
                .when(stack.wrap, Styled::flex_wrap)
                .map(|row| match stack.align {
                    Align::Start => row.items_start(),
                    Align::Center => row.items_center(),
                    Align::End => row.items_end(),
                })
                .children(children)
                .into_any_element()
        } else {
            let content = self.pane(&stack.id, "", window, cx);
            v_flex()
                .w_full()
                .min_w_0()
                .gap(gap)
                .map(|column| match stack.align {
                    Align::Start => column,
                    Align::Center => column.items_center(),
                    Align::End => column.items_end(),
                })
                .child(content)
                .into_any_element()
        };
        div()
            .w_full()
            .p(zoomed(f32::from(stack.padding)))
            .child(body)
            .into_any_element()
    }

    fn columns_block(
        &mut self,
        columns: &Columns,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cells: Vec<AnyElement> = (0..columns.children.len())
            .map(|at| {
                let weight = f32::from(columns.weights.get(at).copied().unwrap_or(1));
                let cell = self.region(&columns.id, &at.to_string(), window, cx);
                div()
                    .flex_basis(relative(0.0))
                    .flex_grow(weight)
                    .min_w_0()
                    .h_full_if(self.fills)
                    .child(cell)
                    .into_any_element()
            })
            .collect();
        h_flex()
            .w_full()
            .items_start()
            .when(self.fills, |row| row.h_full().items_stretch())
            .gap(zoomed(f32::from(columns.gap)))
            .children(cells)
            .into_any_element()
    }

    fn split_block(
        &mut self,
        split: &Split,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let first = self.region(&split.id, "first", window, cx);
        let second = self.region(&split.id, "second", window, cx);
        let theme = cx.theme().clone();
        let (id, horizontal) = (split.id.clone(), split.horizontal);
        let moved = self.memory.splits.get(&split.id).copied();
        let dragging = self.split_drag.as_deref() == Some(&split.id);
        let edge = if horizontal {
            Edge::Right
        } else {
            Edge::Bottom
        };
        let handle = ResizeHandle::new(SharedString::from(format!("ext-split-{id}")), edge)
            .active(dragging)
            .on_press({
                let (view, id) = (cx.weak_entity(), id.clone());
                move |press: &Press, _, cx| {
                    let (view, id) = (view.clone(), id.clone());
                    let press = *press;
                    let _ = view.update(cx, |this, cx| {
                        match press {
                            Press::Drag => this.split_drag = Some(id),
                            Press::Reset => {
                                this.memory.splits.remove(&id);
                            }
                        }
                        cx.notify();
                    });
                }
            });
        // Neither pane gets narrower than the least the script asked for, even in a tab that has
        // less room than the size of the first pane, which then gives way.
        let least = zoomed(f32::from(split.min));
        let keep = move |pane: Div| {
            if horizontal {
                pane.min_w(least)
            } else {
                pane.min_h(least)
            }
        };
        // The first pane has the size the person gave it, the script's size until then.
        let pane = keep(div().relative().flex_shrink(1.0).overflow_hidden()).map(|pane| {
            match (moved, split.size) {
                (Some(pixels), _) => sized(pane, horizontal, zoomed(pixels)),
                (None, SplitSize::Pixels(pixels)) => {
                    sized(pane, horizontal, zoomed(f32::from(pixels)))
                }
                (None, SplitSize::Share(share)) => {
                    let share = f32::from(share) / 1000.0;
                    if horizontal {
                        pane.w(relative(share)).h_full()
                    } else {
                        pane.h(relative(share)).w_full()
                    }
                }
            }
        });
        let tracker =
            dragging.then(|| Self::follow_split(&id, f32::from(split.min), horizontal, cx));
        let divider = div().flex_none().bg(theme.border).map(|line| {
            if horizontal {
                line.w(px(1.0)).h_full()
            } else {
                line.h(px(1.0)).w_full()
            }
        });
        let body = div()
            .relative()
            .flex()
            .when(!horizontal, Styled::flex_col)
            .size_full()
            .child(pane.child(first).child(handle))
            .child(divider)
            .child(keep(div().flex_1().min_w_0().min_h_0().overflow_hidden()).child(second))
            .children(tracker)
            .when(dragging, |el| el.child(ResizeHandle::overlay(edge)));
        if self.fills {
            body.into_any_element()
        } else {
            div()
                .w_full()
                .h(zoomed(SPLIT_HEIGHT))
                .child(body)
                .into_any_element()
        }
    }

    /// Follows the pointer while the divider of the split `id` is dragged.
    fn follow_split(
        id: &str,
        min: f32,
        horizontal: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = id.to_owned();
        follow_pointer(
            cx.weak_entity(),
            move |this: &mut Self, position, bounds, cx| {
                let (from, total) = if horizontal {
                    (bounds.origin.x, bounds.size.width)
                } else {
                    (bounds.origin.y, bounds.size.height)
                };
                let at = if horizontal { position.x } else { position.y };
                let scale = zoom::factor();
                let total = total.as_f32() / scale;
                let at = (at - from).as_f32() / scale;
                let largest = (total - min).max(min);
                this.memory
                    .splits
                    .insert(id.clone(), at.clamp(min, largest));
                cx.notify();
            },
            |this: &mut Self, cx| {
                this.split_drag = None;
                cx.notify();
            },
        )
    }

    fn tabs_block(
        &mut self,
        tabs: &Tabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = tabs
            .selected
            .clone()
            .or_else(|| self.memory.tabs.get(&tabs.id).cloned())
            .filter(|key| tabs.tabs.iter().any(|tab| &tab.key == key))
            .or_else(|| tabs.tabs.first().map(|tab| tab.key.clone()));
        let strip = h_flex()
            .flex_none()
            .gap(zoomed(4.0))
            .px(zoomed(8.0))
            .py(zoomed(6.0))
            .flex_wrap()
            .children(tabs.tabs.iter().map(|tab| {
                let (id, key) = (tabs.id.clone(), tab.key.clone());
                let handler = tabs.on_change.clone();
                let label = match &tab.badge {
                    Some(badge) => format!("{}  {badge}", tab.label),
                    None => tab.label.clone(),
                };
                TabItem::new(SharedString::from(format!("ext-tab-{id}-{key}")))
                    .shape(TabShape::Pill)
                    .label(label)
                    .when_some(
                        tab.icon.as_deref().and_then(vireo_ui::lucide),
                        TabItem::icon,
                    )
                    .selected(chosen.as_deref() == Some(tab.key.as_str()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.memory.tabs.insert(id.clone(), key.clone());
                        if let Some(handler) = &handler {
                            this.run(handler, ViewValue::Text(key.clone()), cx);
                        }
                        cx.notify();
                    }))
            }));
        let shown = match chosen {
            Some(key) => self.region(&tabs.id, &key, window, cx),
            None => div().into_any_element(),
        };
        let theme = cx.theme().clone();
        v_flex()
            .w_full()
            .when(self.fills, Styled::size_full)
            .child(strip)
            .child(div().flex_none().h(px(1.0)).w_full().bg(theme.border))
            .child(div().flex_1().min_h_0().child(shown))
            .into_any_element()
    }

    fn field_block(
        &mut self,
        field: &Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let control = self.pane(&field.id, "", window, cx);
        v_flex()
            .w_full()
            .gap(zoomed(2.0))
            .child(
                h_flex()
                    .px(zoomed(8.0))
                    .gap(zoomed(3.0))
                    .text_size(zoomed(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(field.label.clone())
                    .when(field.required, |el| {
                        el.child(div().text_color(theme.danger).child("*"))
                    }),
            )
            .child(control)
            .when_some(field.error.clone(), |el, error| {
                el.child(
                    h_flex()
                        .px(zoomed(8.0))
                        .gap(zoomed(4.0))
                        .items_center()
                        .text_size(zoomed(11.5))
                        .text_color(theme.danger)
                        .child(Icon::new(IconName::CircleAlert).size(zoomed(12.0)))
                        .child(error),
                )
            })
            .when(field.error.is_none(), |el| {
                el.when_some(field.hint.clone(), |el, hint| {
                    el.child(
                        div()
                            .px(zoomed(8.0))
                            .text_size(zoomed(11.5))
                            .text_color(theme.muted_foreground)
                            .child(hint),
                    )
                })
            })
            .into_any_element()
    }

    fn form_block(
        &mut self,
        ix: usize,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.pane_spaced(&form.id, "", 10.0, window, cx);
        let actions: Vec<AnyElement> = form
            .actions
            .iter()
            .enumerate()
            .map(|(at, button)| Self::button(ix * 8 + at, button, cx).into_any_element())
            .collect();
        v_flex()
            .w_full()
            .max_w(zoomed(FORM_WIDTH))
            .gap(zoomed(14.0))
            .py(zoomed(6.0))
            .child(content)
            .when(!actions.is_empty(), |el| {
                el.child(
                    h_flex()
                        .px(zoomed(8.0))
                        .gap(zoomed(8.0))
                        .justify_end()
                        .children(actions),
                )
            })
            .into_any_element()
    }

    fn stat_block(stat: &Stat, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let delta = tone_color(stat.tone, cx).unwrap_or(theme.muted_foreground);
        v_flex()
            .px(zoomed(8.0))
            .py(zoomed(6.0))
            .gap(zoomed(2.0))
            .child(
                div()
                    .text_size(zoomed(11.5))
                    .text_color(theme.muted_foreground)
                    .child(stat.label.clone()),
            )
            .child(
                h_flex()
                    .gap(zoomed(12.0))
                    .items_end()
                    .child(
                        div()
                            .text_size(zoomed(24.0))
                            .line_height(zoomed(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(stat.value.clone()),
                    )
                    .when(!stat.spark.is_empty(), |el| {
                        el.child(Self::spark(&stat.spark, stat.tone, cx))
                    }),
            )
            .when(stat.delta.is_some() || stat.hint.is_some(), |el| {
                el.child(
                    h_flex()
                        .gap(zoomed(6.0))
                        .text_size(zoomed(11.5))
                        .text_color(theme.muted_foreground)
                        .when_some(stat.delta.clone(), |el, delta_text| {
                            el.child(div().text_color(delta).child(delta_text))
                        })
                        .when_some(stat.hint.clone(), ParentElement::child),
                )
            })
            .into_any_element()
    }

    /// A paragraph with links, badges and keys among its words.
    pub(super) fn rich_paragraph(text: &Text, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let color = tone_color(text.tone, cx).unwrap_or(theme.sidebar_foreground);
        let mut parts: Vec<AnyElement> = Vec::new();
        for (at, span) in text.spans.iter().enumerate() {
            match span {
                InlineSpan::Text(words) => {
                    for (index, word) in words.text.split_inclusive(' ').enumerate() {
                        let mut piece = div()
                            .flex_none()
                            .whitespace_nowrap()
                            .child(word.to_owned())
                            .id(SharedString::from(format!(
                                "ext-w-{}-{at}-{index}",
                                text.id
                            )));
                        if words.bold {
                            piece = piece.font_weight(FontWeight::SEMIBOLD);
                        }
                        if words.italic {
                            piece = piece.italic();
                        }
                        if words.code {
                            piece = piece
                                .bg(theme.secondary)
                                .rounded(zoomed(3.0))
                                .px(zoomed(3.0))
                                .font_family(theme.mono_font_family.clone());
                        }
                        if let Some(tint) = tone_color(words.tone, cx) {
                            piece = piece.text_color(tint);
                        }
                        parts.push(piece.into_any_element());
                    }
                }
                InlineSpan::Link {
                    label,
                    icon,
                    disabled,
                    on_click,
                } => {
                    let handler = on_click.clone();
                    let disabled = *disabled;
                    parts.push(
                        h_flex()
                            .id(SharedString::from(format!("ext-l-{}-{at}", text.id)))
                            .flex_none()
                            .gap(zoomed(3.0))
                            .items_center()
                            .text_color(if disabled {
                                theme.muted_foreground
                            } else {
                                theme.primary
                            })
                            .when(!disabled, |el| {
                                el.cursor_pointer()
                                    .hover(Styled::underline)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(handler) = &handler {
                                            this.run(handler, ViewValue::None, cx);
                                        }
                                    }))
                            })
                            .when_some(icon.as_deref().and_then(vireo_ui::lucide), |el, icon| {
                                el.child(Icon::new(icon).size(zoomed(12.0)))
                            })
                            .child(label.clone())
                            .into_any_element(),
                    );
                }
                InlineSpan::Badge(badge) => parts.push(badge_element(badge, cx)),
                InlineSpan::Kbd(kbd) => parts.push(kbd_element(kbd)),
            }
        }
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .px(zoomed(8.0))
            .py(zoomed(3.0))
            .text_size(zoomed(12.5))
            .text_color(color)
            .children(parts)
            .into_any_element()
    }

    fn markdown_block(&mut self, markdown: &Markdown, cx: &mut Context<Self>) -> AnyElement {
        let document = match self.documents.get(&markdown.id) {
            Some((source, document)) if *source == markdown.content => Arc::clone(document),
            _ => {
                let document = Arc::new(vireo_markdown::parse(&markdown.content));
                self.documents.insert(
                    markdown.id.clone(),
                    (markdown.content.clone(), Arc::clone(&document)),
                );
                document
            }
        };
        let view = cx.weak_entity();
        let handler = markdown.on_link.clone();
        let on_link: vireo_ui::OnLink = Rc::new(move |url, window, cx| {
            let (url, handler) = (url.to_owned(), handler.clone());
            let _ = view.update(cx, |this, cx| {
                this.follow_link(&url, handler.as_ref(), window, cx);
            });
        });
        let on_hover: vireo_ui::OnLinkHover = Rc::new(|_, _, _| {});
        let base = self.base_dir();
        let ctx = Ctx::new(cx, base, on_link, on_hover).confined();
        render_document(&document, &ctx, &markdown.id, cx)
    }

    fn code_block(code: &Code, cx: &mut Context<Self>) -> AnyElement {
        let ctx = Ctx::new(cx, None, Rc::new(|_, _, _| {}), Rc::new(|_, _, _| {}));
        div()
            .w_full()
            .px(zoomed(8.0))
            .py(zoomed(3.0))
            .child(render_code(
                code.language.as_deref(),
                &code.content,
                code.first_line,
                &ctx,
                &code.id,
                cx,
            ))
            .into_any_element()
    }

    fn image_block(&mut self, image: &Image, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let alt = image.alt.clone();
        let described = move || {
            div()
                .text_color(theme.muted_foreground)
                .child(format!("[{alt}]"))
                .into_any_element()
        };
        let source = match &image.source {
            ImageSource::Extension(file) => self
                .extension_dir(cx)
                .and_then(|dir| contained_file(&dir, file))
                .map(vireo_ui::gpui::ImageSource::from),
            ImageSource::Project(file) => self
                .base_dir()
                .and_then(|dir| contained_file(&dir, file))
                .map(vireo_ui::gpui::ImageSource::from),
            ImageSource::Svg(text) => Some(
                self.picture(&image.id, ImageFormat::Svg, text.as_bytes())
                    .into(),
            ),
            ImageSource::Bytes(bytes) => {
                let format = if bytes.starts_with(&[0xff, 0xd8]) {
                    ImageFormat::Jpeg
                } else {
                    ImageFormat::Png
                };
                Some(self.picture(&image.id, format, bytes).into())
            }
        };
        let Some(source) = source else {
            return padded(described());
        };
        // Fitting the room, or at its own size, which scrolls sideways when it is wider.
        let own_size = image.zoomable && self.zoomed_images.contains(&image.id);
        let drawn = img(source)
            .rounded(zoomed(4.0))
            .when(!own_size, |el| {
                el.max_w_full()
                    .when_some(image.width, |el, width| el.w(zoomed(f32::from(width))))
                    .when_some(image.height, |el, height| el.h(zoomed(f32::from(height))))
            })
            .with_fallback(described);
        if !image.zoomable {
            return padded(drawn.into_any_element());
        }
        let id = image.id.clone();
        let toggled = div()
            .id(SharedString::from(format!("ext-img-{id}")))
            .w_full()
            .overflow_x_scroll()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.zoomed_images.remove(&id) {
                    this.zoomed_images.insert(id.clone());
                }
                cx.notify();
            }))
            .child(drawn);
        padded(toggled.into_any_element())
    }

    /// The picture made from `bytes` for the image `id`, which is made once for as long as the
    /// bytes are the same.
    fn picture(
        &mut self,
        id: &str,
        format: ImageFormat,
        bytes: &[u8],
    ) -> Arc<vireo_ui::gpui::Image> {
        if let Some(known) = self.pictures.get(id)
            && known.bytes() == bytes
        {
            return Arc::clone(known);
        }
        let picture = Arc::new(vireo_ui::gpui::Image::from_bytes(format, bytes.to_vec()));
        self.pictures.insert(id.to_owned(), Arc::clone(&picture));
        picture
    }

    /// The folder of the extension the view belongs to.
    fn extension_dir(&self, cx: &App) -> Option<PathBuf> {
        extensions::extension_dir(self.extension.as_deref()?, cx)
    }

    /// The folder that relative links and project images start from.
    fn base_dir(&self) -> Option<PathBuf> {
        self.project.clone()
    }

    /// Follows a link of a text. The script's own function hears it when the text has one, since
    /// the text can come from anyone and the function is how the script decides. Without one, a
    /// command runs if it is the extension's own, or one of Vireo's that its permissions allow, a
    /// web address opens in the browser, and a path opens in a tab.
    pub(super) fn follow_link(
        &mut self,
        url: &str,
        handler: Option<&vireo_extensions::HandlerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handler) = handler {
            self.run(handler, ViewValue::Text(url.to_owned()), cx);
        } else if let Some(command) = url.strip_prefix("command:") {
            self.follow_command_link(command, window, cx);
        } else if url.starts_with("http://")
            || url.starts_with("https://")
            || url.starts_with("mailto:")
        {
            vireo_ui::link::open(url, cx);
        } else if let Some(path) = self
            .base_dir()
            .and_then(|dir| contained_file(&dir, url.split('#').next().unwrap_or(url)))
        {
            let open = OpenExtensionFile {
                path: path.display().to_string(),
            };
            window.dispatch_action(Box::new(open), cx);
        }
    }

    /// Runs the command of a `command:` link, which only the extension of the view can name.
    fn follow_command_link(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self
            .extension
            .clone()
            .or_else(|| extensions::view_decl(self.id, cx).map(|decl| decl.extension.clone()));
        let runnable = match owner {
            Some(owner) => extensions::runnable(&owner, command, true, cx),
            None => Err("This view does not belong to an extension.".to_owned()),
        };
        match runnable {
            Ok(runnable) => {
                let id = match runnable {
                    Runnable::Extension(id) => id,
                    Runnable::Builtin(builtin) => builtin.id.to_owned(),
                };
                let run = RunExtensionCommand { id, path: None };
                window.dispatch_action(Box::new(run), cx);
            }
            Err(message) => window.push_notification(Toast::error(message), cx),
        }
    }
}

/// A document of markdown drawn as the preview draws it.
fn render_document(document: &Document, ctx: &Ctx, id: &str, cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_3()
        .px(zoomed(8.0))
        .py(zoomed(4.0))
        .text_size(zoomed(13.0))
        .children(
            document
                .blocks
                .iter()
                .enumerate()
                .map(|(at, block)| render_block(block, ctx, &format!("{id}-{at}"), cx)),
        )
        .into_any_element()
}

/// `element` with the room around it a block of a view has.
fn padded(element: AnyElement) -> AnyElement {
    div()
        .w_full()
        .px(zoomed(8.0))
        .py(zoomed(3.0))
        .child(element)
        .into_any_element()
}

fn badge_element(badge: &Badge, cx: &Context<ExtensionView>) -> AnyElement {
    pill(
        &badge.label,
        badge.tone,
        badge.icon.as_deref().and_then(vireo_ui::lucide),
        cx,
    )
}

fn kbd_element(kbd: &Kbd) -> AnyElement {
    Shortcut::new(&kbd.keys).small().into_any_element()
}

/// `pane` sized to `size` along the split and to the whole of the other way.
fn sized(pane: Div, horizontal: bool, size: vireo_ui::gpui::Pixels) -> Div {
    if horizontal {
        pane.w(size).h_full()
    } else {
        pane.h(size).w_full()
    }
}

/// What a column of a page that fills its tab needs of an element.
trait Fills {
    fn h_full_if(self, fills: bool) -> Self;
}

impl Fills for Div {
    fn h_full_if(self, fills: bool) -> Self {
        if fills { self.h_full() } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_each_pane_are_numbered_apart() {
        assert_ne!(salt("a"), salt("b"));
        assert_eq!(salt("a") % PANE_LINES, 0);
    }
}
