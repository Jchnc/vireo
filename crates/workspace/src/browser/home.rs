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
/// The most servers that terminals announced that are kept, and looked for.
const MOST_ANNOUNCED: usize = 12;

/// The pages visited lately, which the windows share and a file keeps. Without a folder to keep
/// them in, they last until the window closes.
struct Recents {
    pages: Recent,
    path: Option<PathBuf>,
}

impl Recents {
    /// Writes the pages to the file, when there is one.
    fn save(&self) -> std::io::Result<()> {
        self.path
            .as_deref()
            .map_or(Ok(()), |path| self.pages.save(path))
    }
}

impl Global for Recents {}

/// The servers terminals of Vireo announced, whether or not they still run.
#[derive(Default)]
struct Announced(Vec<DevServer>);

impl Global for Announced {}

impl Announced {
    /// Notes `server`, forgetting the one announced longest ago when there are too many. What
    /// is printed in a terminal is not under the user's control, and every one that is kept
    /// is looked for again and again.
    fn note(&mut self, server: &DevServer) {
        if self.0.iter().any(|known| known.port == server.port) {
            return;
        }
        if self.0.len() >= MOST_ANNOUNCED {
            self.0.remove(0);
        }
        self.0.push(server.clone());
    }
}

/// Where the pages visited are kept: in the configuration folder of Vireo, which is private to
/// the person. There is nowhere else that is.
fn recent_file() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("webview").join("recent.json"))
}

/// Reads the pages visited before. Call once at startup.
pub(super) fn init(cx: &mut App) {
    let path = recent_file();
    cx.set_global(Recents {
        pages: path.as_deref().map(Recent::load).unwrap_or_default(),
        path,
    });
    cx.set_global(Announced::default());
}

/// Notes that a terminal printed the address of `server`, for new tabs to offer.
pub(crate) fn announce(server: &DevServer, cx: &mut App) {
    cx.default_global::<Announced>().note(server);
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
                && let Err(err) = recents.save()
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
                                let _ = recents.save();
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
                    let _ = recents.save();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn server(port: u16) -> DevServer {
        DevServer {
            url: format!("http://localhost:{port}/")
                .parse()
                .expect("an address"),
            port,
        }
    }

    #[test]
    fn terminals_can_announce_only_so_many_servers() {
        let mut announced = Announced::default();
        for port in 1000..1000 + 100 {
            announced.note(&server(port));
        }
        assert_eq!(announced.0.len(), MOST_ANNOUNCED);
        // The newest are the ones kept, and one that is announced again is not twice in it.
        assert_eq!(announced.0.last().map(|known| known.port), Some(1099));
        announced.note(&server(1099));
        assert_eq!(announced.0.len(), MOST_ANNOUNCED);
    }

    #[test]
    fn pages_are_not_written_without_a_folder_for_them() {
        let mut recents = Recents {
            pages: Recent::default(),
            path: None,
        };
        recents.pages.visit("https://a.dev/", "A");
        assert!(recents.save().is_ok());
    }
}
