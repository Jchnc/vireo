//! The page of a new tab: the servers running on this computer, which a terminal of Vireo
//! announced or which listen where servers usually do, and the pages visited lately.

use std::path::PathBuf;
use std::time::Duration;

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, FontWeight, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div,
};
use vireo_ui::list::ListRow;
use vireo_ui::zoom::zoomed;
use vireo_webview::address;
use vireo_webview::dev_server::{self, DevServer};
use vireo_webview::recent::{Page, Recent};

use super::BrowserView;

/// How long a new tab waits before it looks again for servers.
const LOOK_AGAIN: Duration = Duration::from_secs(4);
/// The most servers a new tab lists.
const MOST_SERVERS: usize = 6;

/// The pages visited lately, which the windows share and a file keeps.
struct Recents {
    pages: Recent,
    path: PathBuf,
}

impl Global for Recents {}

/// The servers terminals of Vireo announced, whether or not they still run.
#[derive(Default)]
struct Announced(Vec<DevServer>);

impl Global for Announced {}

/// Where the pages visited are kept: in the configuration folder of Vireo.
fn recent_file() -> PathBuf {
    vireo_platform::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("webview")
        .join("recent.json")
}

/// Reads the pages visited before. Call once at startup.
pub(super) fn init(cx: &mut App) {
    let path = recent_file();
    cx.set_global(Recents {
        pages: Recent::load(&path),
        path,
    });
    cx.set_global(Announced::default());
}

/// Notes that a terminal printed the address of `server`, for new tabs to offer.
pub(crate) fn announce(server: &DevServer, cx: &mut App) {
    let announced = cx.default_global::<Announced>();
    if !announced.0.iter().any(|known| known.port == server.port) {
        announced.0.push(server.clone());
    }
}

/// The caption over a list of a new tab's page.
fn heading(
    title: &'static str,
    theme: &Theme,
    actions: impl IntoIterator<Item = IconButton>,
) -> impl IntoElement {
    h_flex()
        .h(zoomed(24.0))
        .items_center()
        .px(zoomed(8.0))
        .gap(zoomed(2.0))
        .child(
            div()
                .flex_1()
                .text_size(zoomed(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title.to_uppercase()),
        )
        .children(actions)
}

impl BrowserView {
    /// Notes the page as visited, for the next new tab.
    pub(super) fn remember(&self, cx: &mut Context<Self>) {
        if self.url.is_empty() || !cx.has_global::<Recents>() {
            return;
        }
        let (url, title) = (self.url.clone(), self.title.clone());
        cx.update_global::<Recents, _>(|recents, _| {
            if recents.pages.visit(&url, &title)
                && let Err(err) = recents.pages.save(&recents.path)
            {
                tracing::warn!("recent pages: cannot save: {err}");
            }
        });
    }

    /// Looks for the servers that are running, and keeps looking while the tab is a new one.
    pub(super) fn look_for_servers(&mut self, cx: &mut Context<Self>) {
        self.looking = Some(cx.spawn(async move |this, cx| {
            loop {
                let announced = cx
                    .update(|cx| cx.try_global::<Announced>().map(|known| known.0.clone()))
                    .unwrap_or_default();
                let live = cx
                    .background_spawn(async move { dev_server::live(&announced) })
                    .await;
                let Ok(blank) = this.update(cx, |this, cx| {
                    if this.servers != live {
                        this.servers = live;
                        cx.notify();
                    }
                    this.url.is_empty()
                }) else {
                    break;
                };
                if !blank {
                    break;
                }
                cx.background_executor().timer(LOOK_AGAIN).await;
            }
        }));
    }

    /// The servers that are running, as the rows of a list and a button to look again.
    fn render_servers(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.servers.iter().take(MOST_SERVERS).map(|server| {
            let url = server.url.to_string();
            ListRow::new(("browser-server", usize::from(server.port)))
                .size(FieldSize::Medium)
                .icon(Lucide::Server)
                .label(format!("localhost:{}", server.port))
                .detail("Running")
                .detail_end()
                .on_click(cx.listener(move |this, _, window, cx| this.open(&url, window, cx)))
        });
        let refresh = IconButton::new("browser-look-again", Lucide::RefreshCw)
            .size(FieldSize::Small)
            .tooltip("Look Again")
            .on_click(cx.listener(|this, _, _, cx| this.look_for_servers(cx)));
        v_flex()
            .gap(zoomed(2.0))
            .child(heading("On this computer", theme, [refresh]))
            .children(rows)
            .when(self.servers.is_empty(), |list| {
                list.child(
                    div()
                        .px(zoomed(8.0))
                        .py(zoomed(4.0))
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child("No server is listening. Ones started in a terminal show up here."),
                )
            })
            .into_any_element()
    }

    /// The pages visited lately, as the rows of a list and a button to forget them.
    fn render_recent(pages: &[Page], theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let rows = pages.iter().enumerate().map(|(index, page)| {
            let (url, forget) = (page.url.clone(), page.url.clone());
            let name = if page.title.trim().is_empty() {
                address::fallback_title(&page.url)
            } else {
                page.title.trim().to_owned()
            };
            ListRow::new(("browser-recent", index))
                .size(FieldSize::Medium)
                .icon(Lucide::Globe)
                .label(name)
                .detail(address::display(&page.url))
                .detail_end()
                .actions([IconButton::new(("browser-forget", index), Lucide::X)
                    .tooltip("Forget")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.update_global::<Recents, _>(|recents, _| {
                            if recents.pages.forget(&forget) {
                                let _ = recents.pages.save(&recents.path);
                            }
                        });
                        cx.notify();
                    }))])
                .on_click(cx.listener(move |this, _, window, cx| this.open(&url, window, cx)))
        });
        let clear = IconButton::new("browser-clear-recent", Lucide::Trash)
            .size(FieldSize::Small)
            .tooltip("Clear Recent Pages")
            .on_click(cx.listener(|_, _, _, cx| {
                cx.update_global::<Recents, _>(|recents, _| {
                    recents.pages.clear();
                    let _ = recents.pages.save(&recents.path);
                });
                cx.notify();
            }));
        v_flex()
            .gap(zoomed(2.0))
            .child(heading("Recent", theme, [clear]))
            .children(rows)
            .into_any_element()
    }

    /// The page of a new tab.
    pub(super) fn render_home(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let recent: Vec<Page> = cx
            .try_global::<Recents>()
            .map(|recents| recents.pages.pages().to_vec())
            .unwrap_or_default();
        let intro = v_flex()
            .gap(zoomed(8.0))
            .px(zoomed(8.0))
            .child(
                Icon::new(Lucide::Globe)
                    .size(zoomed(24.0))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_size(zoomed(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("New Tab"),
            )
            .child(
                div()
                    .text_size(zoomed(12.5))
                    .text_color(theme.muted_foreground)
                    .child("Type an address or a search above, or go back to where you were."),
            );
        h_flex()
            .id("browser-home")
            .absolute()
            .size_full()
            .justify_center()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(zoomed(520.0))
                    .h_full()
                    .px(zoomed(24.0))
                    .pt(zoomed(72.0))
                    .pb(zoomed(32.0))
                    .gap(zoomed(20.0))
                    .child(intro)
                    .child(self.render_servers(&theme, cx))
                    .when(!recent.is_empty(), |column| {
                        column.child(Self::render_recent(&recent, &theme, cx))
                    }),
            )
            .into_any_element()
    }
}
