//! The page of one extension, shown in a tab of the editor area: what it is (its README), what
//! it adds to Vireo, what it asks to be allowed and what it costs, with the buttons that switch,
//! reload and remove it.

mod listed;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use vireo_extensions::Profile;
use vireo_markdown::{Block, Document};
use vireo_ui::form::{Button, ButtonKind};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, img,
};
use vireo_ui::scrolled;
use vireo_ui::zoom::zoomed;

use crate::extensions::catalog::{Origin, State};
use crate::extensions::details::{Group, duration_text, size_text};
use crate::extensions::gallery::{self, GalleryPage};
use crate::extensions::{self, Item};
use crate::markdown_preview::{Ctx, render_block};

/// How often the page looks again at what the extension costs.
const COST_REFRESH: Duration = Duration::from_secs(1);

/// Widest the page is drawn: a line of the README stays readable.
const MAX_WIDTH: f32 = 960.0;

/// Width of the column beside the README.
const ASIDE_WIDTH: f32 = 272.0;

/// Narrowest the README column is drawn before the other column goes under it.
const README_MIN_WIDTH: f32 = 360.0;

/// What the page shows of an extension, gathered by the window.
#[derive(Debug, Clone)]
pub(crate) struct PageData {
    pub item: Item,
    pub dir: PathBuf,
    pub authors: Vec<String>,
    pub activation: Vec<String>,
    pub groups: Vec<Group>,
    /// Each permission the extension asks for, with what it allows in a sentence.
    pub permissions: Vec<(String, String)>,
    pub cost: Option<Profile>,
    /// What the registries say about it, when one lists it.
    pub gallery: Option<GalleryPage>,
    /// The text of the page, for an extension that has no README of its own because it is part
    /// of Vireo.
    pub about: Option<String>,
}

/// What the page asks of the window. Keys are those of [`Item::key`].
pub(crate) enum PageEvent {
    Toggle(String),
    Reload(String),
    Uninstall(String),
    StopDeveloping(String),
    OpenFolder(String),
    /// A link to a file in the extension's folder was clicked.
    OpenFile(PathBuf),
    /// Install the extension a registry lists, by its id.
    Install(String),
    /// Install the newer version of an installed extension, by its id.
    Update(String),
    /// Go back to the version the last update replaced, by id.
    Rollback(String),
    /// Switch whether the extension updates itself, by id.
    ToggleAutoUpdate(String),
    /// Stop the download of an extension, by id.
    Cancel(String),
}

impl EventEmitter<PageEvent> for ExtensionPage {}

pub(crate) struct ExtensionPage {
    data: PageData,
    readme: Option<Arc<Document>>,
    /// Whether the README has been looked for yet.
    readme_read: bool,
    /// The icon a registry gives the extension, once it is fetched.
    icon: Option<PathBuf>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    read: Task<()>,
    fetch_icon: Task<()>,
    /// Looks again at what the extension costs while the page is open.
    watch: Task<()>,
}

impl Focusable for ExtensionPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExtensionPage {
    pub(crate) fn new(data: PageData, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            data,
            readme: None,
            readme_read: false,
            icon: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            read: Task::ready(()),
            fetch_icon: Task::ready(()),
            watch: Task::ready(()),
        };
        page.read_readme(cx);
        page.read_icon(cx);
        page.watch_cost(cx);
        page
    }

    pub(crate) fn key(&self) -> &str {
        &self.data.item.key
    }

    pub(crate) fn name(&self) -> &str {
        &self.data.item.name
    }

    /// The extension changed: the page shows it as it is now. The README is read again.
    pub(crate) fn set_data(&mut self, data: PageData, cx: &mut Context<Self>) {
        // What a registry lists changes while it is downloaded from; its README does not.
        let same_listing = self.is_listed()
            && data.item.key == self.data.item.key
            && data.item.version == self.data.item.version
            && self.readme_read;
        self.data = data;
        if !same_listing {
            self.read_readme(cx);
        }
        cx.notify();
    }

    /// Fetches the icon of an extension a registry lists, which the header shows once it is here.
    fn read_icon(&mut self, cx: &mut Context<Self>) {
        if !self.is_listed() {
            return;
        }
        let fetching = gallery::icon(&self.data.item.id, cx);
        self.fetch_icon = cx.spawn(async move |this, cx| {
            let icon = fetching.await;
            let _ = this.update(cx, |this, cx| {
                this.icon = icon;
                cx.notify();
            });
        });
    }

    /// Whether the page shows an extension that comes with Vireo.
    fn is_builtin(&self) -> bool {
        self.data.item.origin == Origin::Builtin
    }

    /// Whether the page shows an extension that a registry lists and that is not installed.
    fn is_listed(&self) -> bool {
        self.data.item.key.starts_with(gallery::PAGE_PREFIX)
    }

    /// Reads what the extension costs once a second, which the extension's own thread keeps
    /// counting while the page is open.
    fn watch_cost(&mut self, cx: &mut Context<Self>) {
        self.watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(COST_REFRESH).await;
                let alive = this.update(cx, |this, cx| {
                    let cost = extensions::page_data(this.key(), cx).map(|data| data.cost);
                    if let Some(cost) = cost
                        && cost != this.data.cost
                    {
                        this.data.cost = cost;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
    }

    fn read_readme(&mut self, cx: &mut Context<Self>) {
        if let Some(about) = &self.data.about {
            // Part of Vireo: the text is at hand, so there is nothing to wait for.
            self.readme = Some(Arc::new(vireo_markdown::parse(about)));
            self.readme_read = true;
            return;
        }
        let path = self.data.dir.join(vireo_extensions::README_FILE);
        let listed = self
            .is_listed()
            .then(|| gallery::readme(&self.data.item.id, cx));
        self.read = cx.spawn(async move |this, cx| {
            let document = cx
                .background_spawn(async move {
                    match listed {
                        Some(text) => text.await,
                        None => std::fs::read_to_string(path).ok(),
                    }
                    .map(|text| Arc::new(vireo_markdown::parse(&text)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.readme = document;
                this.readme_read = true;
                cx.notify();
            });
        });
    }

    fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
            vireo_ui::link::open(url, cx);
            return;
        }
        if self.is_builtin() {
            return;
        }
        let relative = url.split('#').next().unwrap_or(url);
        let path = self
            .data
            .dir
            .join(crate::markdown_preview::percent_decode(relative));
        if path.starts_with(&self.data.dir) && path.is_file() {
            cx.emit(PageEvent::OpenFile(path));
        }
    }

    /// The buttons that switch, reload, show and remove the extension.
    fn render_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.is_listed() {
            return self.render_listed_actions(cx);
        }
        if self.is_builtin() {
            return self.render_builtin_actions(cx);
        }
        let update_actions = self.render_update_actions(cx);
        let item = &self.data.item;
        let key = item.key.clone();
        let emit = |event: fn(String) -> PageEvent| {
            let key = key.clone();
            cx.listener(move |_, _, _, cx| cx.emit(event(key.clone())))
        };
        let loaded = item.is_loaded();
        h_flex()
            .gap_2()
            .flex_wrap()
            .children(update_actions)
            .children(loaded.then(|| {
                Button::new(
                    "extension-page-toggle",
                    if item.enabled { "Disable" } else { "Enable" },
                )
                .kind(if item.enabled {
                    ButtonKind::Secondary
                } else {
                    ButtonKind::Primary
                })
                .icon(if item.enabled {
                    IconName::PowerOff
                } else {
                    IconName::Power
                })
                .on_click(emit(PageEvent::Toggle))
            }))
            .children(loaded.then(|| {
                Button::new("extension-page-reload", "Reload")
                    .icon(IconName::RotateCw)
                    .on_click(emit(PageEvent::Reload))
            }))
            .child(
                Button::new("extension-page-folder", "Open Folder")
                    .icon(IconName::FolderOpen)
                    .on_click(emit(PageEvent::OpenFolder)),
            )
            .children(match item.origin {
                Origin::Installed => Some(
                    Button::new("extension-page-remove", "Uninstall")
                        .kind(ButtonKind::Ghost)
                        .icon(IconName::Trash)
                        .on_click(emit(PageEvent::Uninstall)),
                ),
                Origin::Develop => Some(
                    Button::new("extension-page-remove", "Stop Developing")
                        .kind(ButtonKind::Ghost)
                        .icon(IconName::X)
                        .on_click(emit(PageEvent::StopDeveloping)),
                ),
                // Handled above: what comes with Vireo has no folder and cannot be removed.
                Origin::Builtin => None,
            })
            .into_any_element()
    }

    /// The button that switches an extension of Vireo on or off, which is all there is to do with
    /// it; one that cannot be switched off says so.
    fn render_builtin_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let item = &self.data.item;
        let key = item.key.clone();
        let theme = cx.theme().clone();
        if item.locked {
            return h_flex()
                .gap_1p5()
                .items_center()
                .text_size(zoomed(13.0))
                .text_color(theme.muted_foreground)
                .child(
                    Icon::new(IconName::Lock)
                        .size(zoomed(13.0))
                        .text_color(theme.muted_foreground),
                )
                .child("Always on")
                .into_any_element();
        }
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new(
                    "extension-page-toggle",
                    if item.enabled { "Disable" } else { "Enable" },
                )
                .kind(if item.enabled {
                    ButtonKind::Secondary
                } else {
                    ButtonKind::Primary
                })
                .icon(if item.enabled {
                    IconName::PowerOff
                } else {
                    IconName::Power
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(PageEvent::Toggle(key.clone()));
                })),
            )
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = &self.data.item;
        let (state_text, state_color) = if self.is_builtin() && item.enabled {
            ("Built in", theme.muted_foreground)
        } else {
            state_label(&item.state, &theme)
        };
        let authors = (!self.data.authors.is_empty()).then(|| self.data.authors.join(", "));
        let badge = div()
            .flex_none()
            .size(zoomed(52.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(zoomed(12.0))
            .bg(theme.primary.opacity(0.14))
            .child(match &self.icon {
                Some(path) => img(path.clone()).size(zoomed(36.0)).into_any_element(),
                None => Icon::new(if self.is_builtin() {
                    IconName::Package
                } else {
                    IconName::Blocks
                })
                .size(zoomed(26.0))
                .text_color(theme.primary)
                .into_any_element(),
            });
        h_flex()
            .gap_4()
            .items_start()
            .child(badge)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2p5()
                            .items_baseline()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(zoomed(22.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(SharedString::from(item.name.clone())),
                            )
                            .children(item.version.as_ref().map(|version| {
                                div()
                                    .text_size(zoomed(12.5))
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(format!("v{version}")))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .text_size(zoomed(12.5))
                            .text_color(theme.muted_foreground)
                            .children(self.render_status(state_text, state_color, &theme))
                            .child(SharedString::from(format!("· {}", item.id)))
                            .children(authors.map(|authors| format!("· {authors}"))),
                    )
                    .children(item.description.as_ref().map(|description| {
                        div()
                            .mt_1()
                            .text_size(zoomed(14.0))
                            .child(SharedString::from(description.clone()))
                    }))
                    .children(failure_note(&item.state, &theme))
                    .child(div().mt_3().child(self.render_actions(cx))),
            )
            .into_any_element()
    }

    fn render_readme(&self, ctx: &Ctx, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let body: AnyElement = match (&self.readme, self.readme_read) {
            (Some(document), _) => v_flex()
                .gap_3()
                .children(
                    without_title(&document.blocks, &self.data.item.name)
                        .iter()
                        .enumerate()
                        .map(|(index, block)| {
                            render_block(block, ctx, &format!("readme{index}"), cx)
                        }),
                )
                .into_any_element(),
            (None, true) => div()
                .text_color(theme.muted_foreground)
                .child("This extension has no README.")
                .into_any_element(),
            (None, false) => div().into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_w(zoomed(README_MIN_WIDTH))
            .child(body)
            .into_any_element()
    }

    fn render_aside(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let mut sections: Vec<AnyElement> = Vec::new();
        for group in &self.data.groups {
            sections.push(section(
                group.title,
                group
                    .lines
                    .iter()
                    .map(|line| line_of(line.clone(), theme.foreground))
                    .collect(),
                theme.muted_foreground,
            ));
        }
        if !self.data.activation.is_empty() {
            sections.push(section(
                "Starts on",
                self.data
                    .activation
                    .iter()
                    .map(|event| line_of(event.clone(), theme.foreground))
                    .collect(),
                theme.muted_foreground,
            ));
        }
        sections.extend(self.gallery_sections(theme));
        if self.is_builtin() {
            return v_flex()
                .flex_none()
                .w(zoomed(ASIDE_WIDTH))
                .gap_5()
                .children(sections)
                .into_any_element();
        }
        sections.push(section(
            if self.is_listed() {
                "Asks to be allowed to"
            } else {
                "Permissions"
            },
            if self.data.permissions.is_empty() {
                vec![line_of(
                    "None requested.".to_owned(),
                    theme.muted_foreground,
                )]
            } else {
                self.data
                    .permissions
                    .iter()
                    .map(|(name, text)| {
                        permission_line(name, text, theme.foreground, theme.muted_foreground)
                    })
                    .collect()
            },
            theme.muted_foreground,
        ));
        if !self.is_listed() {
            sections.push(section(
                "Cost",
                cost_lines(
                    self.data.cost,
                    &self.data.item.state,
                    theme.muted_foreground,
                    theme.foreground,
                ),
                theme.muted_foreground,
            ));
        }
        v_flex()
            .flex_none()
            .w(zoomed(ASIDE_WIDTH))
            .gap_5()
            .children(sections)
            .into_any_element()
    }
}

/// The blocks of a README without a first heading that only repeats the extension's name,
/// which the header of the page says already.
fn without_title<'a>(blocks: &'a [Block], name: &str) -> &'a [Block] {
    match blocks.split_first() {
        Some((
            Block::Heading {
                level: 1, content, ..
            },
            rest,
        )) if content.text.trim().eq_ignore_ascii_case(name.trim()) => rest,
        _ => blocks,
    }
}

/// A title in small muted text over lines.
fn section(title: &'static str, lines: Vec<AnyElement>, muted: Hsla) -> AnyElement {
    v_flex()
        .gap_1p5()
        .child(
            div()
                .text_size(zoomed(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(title),
        )
        .children(lines)
        .into_any_element()
}

fn line_of(text: String, color: Hsla) -> AnyElement {
    div()
        .text_size(zoomed(13.0))
        .text_color(color)
        .child(SharedString::from(text))
        .into_any_element()
}

fn permission_line(name: &str, text: &str, color: Hsla, muted: Hsla) -> AnyElement {
    v_flex()
        .child(
            div()
                .text_size(zoomed(13.0))
                .text_color(color)
                .child(SharedString::from(text.to_owned())),
        )
        .child(
            div()
                .text_size(zoomed(11.5))
                .text_color(muted)
                .child(SharedString::from(name.to_owned())),
        )
        .into_any_element()
}

/// What the extension has cost since it started, in a few lines.
fn cost_lines(cost: Option<Profile>, state: &State, muted: Hsla, color: Hsla) -> Vec<AnyElement> {
    let Some(cost) = cost else {
        let text = match state {
            State::Disabled => "Switched off, so it costs nothing.",
            State::Failed(_) => "Nothing measured.",
            _ => "Not started yet, so it costs nothing.",
        };
        return vec![line_of(text.to_owned(), muted)];
    };
    let calls = if cost.calls == 0 {
        "No calls yet".to_owned()
    } else {
        format!(
            "{} {}, {} in all ({} each)",
            cost.calls,
            if cost.calls == 1 { "call" } else { "calls" },
            duration_text(cost.total),
            duration_text(cost.mean())
        )
    };
    vec![
        pair("Startup", duration_text(cost.activation), muted, color),
        pair("Calls", calls, muted, color),
        pair("Memory", size_text(cost.memory_bytes), muted, color),
    ]
}

fn pair(label: &'static str, value: String, muted: Hsla, color: Hsla) -> AnyElement {
    h_flex()
        .gap_2()
        .text_size(zoomed(13.0))
        .child(
            div()
                .flex_none()
                .w(zoomed(64.0))
                .text_color(muted)
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .text_color(color)
                .child(SharedString::from(value)),
        )
        .into_any_element()
}

/// The word that says how an extension stands, and its color.
fn state_label(state: &State, theme: &vireo_ui::gpui::component::Theme) -> (&'static str, Hsla) {
    match state {
        State::Active => ("Running", theme.success),
        State::Idle => ("Not started yet", theme.muted_foreground),
        State::Disabled => ("Disabled", theme.muted_foreground),
        State::Failed(_) => ("Error", theme.danger),
    }
}

/// The reason an extension failed, under its description.
fn failure_note(state: &State, theme: &vireo_ui::gpui::component::Theme) -> Option<AnyElement> {
    let State::Failed(reason) = state else {
        return None;
    };
    Some(
        h_flex()
            .mt_2()
            .gap_2()
            .items_start()
            .text_size(zoomed(13.0))
            .text_color(theme.danger)
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size(zoomed(14.0))
                    .text_color(theme.danger),
            )
            .child(div().min_w_0().child(SharedString::from(reason.clone())))
            .into_any_element(),
    )
}

impl Render for ExtensionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let ctx = Ctx::new(
            cx,
            (!self.is_builtin()).then(|| self.data.dir.clone()),
            Rc::new(move |url, _, cx| {
                let _ = this.update(cx, |this, cx| this.open_link(url, cx));
            }),
            Rc::new(|_, _, _| {}),
        );
        let header = self.render_header(cx);
        let readme = self.render_readme(&ctx, cx);
        let aside = self.render_aside(cx);
        let content = v_flex()
            .w_full()
            .max_w(zoomed(MAX_WIDTH))
            .mx_auto()
            .px_8()
            .py_8()
            .gap_6()
            .child(header)
            .child(div().h(vireo_ui::zoom::crisp(1.0)).bg(theme.border))
            .child(
                h_flex()
                    .gap_8()
                    .items_start()
                    .flex_wrap()
                    .child(readme)
                    .child(aside),
            );
        v_flex()
            .id("extension-page")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(scrolled(
                div()
                    .id("extension-page-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content),
                &self.scroll,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_heading_that_repeats_the_name_is_left_out() {
        let document = vireo_markdown::parse(
            "# Word Count

Counts words.

## Usage
",
        );
        assert_eq!(without_title(&document.blocks, "word count").len(), 2);
        assert_eq!(without_title(&document.blocks, "Other").len(), 3);
        let intro = vireo_markdown::parse(
            "Intro

# Word Count
",
        );
        assert_eq!(without_title(&intro.blocks, "Word Count").len(), 2);
    }
}
