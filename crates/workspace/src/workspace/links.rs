//! Opening links, from wherever they are clicked.
//!
//! Every place that opens a link hands it to [`vireo_ui::link::open`], which
//! reaches [`Workspace::open_link`] of the window used last. The settings
//! `workbench.open_links` and `workbench.open_local_links` say where it
//! opens; with `ask` a small question puts it to the user, who can make the
//! answer the rule.

use std::time::{Duration, Instant};

use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Window};
use vireo_ui::toast::Toast;
use vireo_webview::WebView;
use vireo_webview::address;
use vireo_webview::dev_server::DevServer;
use vireo_webview::route::{self, Decision, LinkPolicy, LocalPolicy, Place};

use super::{TabKey, Workspace};
use crate::browser;
use crate::windows;

/// What the web view of this window is made a child of, or zero where the window has nothing
/// to hold one.
fn web_view_parent(window: &Window) -> isize {
    vireo_ui::web_view_parent(window).unwrap_or_default()
}

/// Makes the links of the whole interface go through the window used last.
pub(crate) fn init(cx: &mut App) {
    vireo_ui::link::set_opener(cx, |url, cx| {
        let opened = windows::last_used(cx).and_then(|target| {
            target.update(cx, |workspace, window, cx| {
                workspace.open_link(url, window, cx);
            })
        });
        if opened.is_none() {
            cx.open_url(url);
        }
    });
}

impl Workspace {
    /// Opens the link at `url` where the settings say, asking when they say so.
    pub(crate) fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let workbench = &self.window_settings.workbench;
        match route::decide(url, workbench.open_links, workbench.open_local_links) {
            Decision::Open(place) => self.open_link_in(place, url, window, cx),
            Decision::Ask { local } => Self::ask_where_to_open(url, local, window, cx),
            Decision::Refuse => window.push_notification(
                Toast::warning(url.chars().take(80).collect::<String>())
                    .title("Vireo does not open this address"),
                cx,
            ),
        }
    }

    /// Opens the link at `url` in `place`.
    pub(super) fn open_link_in(
        &mut self,
        place: Place,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if place == Place::System || !WebView::available(web_view_parent(window)) {
            cx.open_url(url);
            return;
        }
        self.show_page(url, window, cx);
    }

    /// Shows the page at `url` in a tab: the one that already shows a page of
    /// that server, or a new one.
    fn show_page(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let origin = address::origin(url);
        let existing = origin.as_deref().and_then(|origin| {
            self.browsers
                .iter()
                .map(|tab| &tab.view)
                .find(|view| address::origin(view.read(cx).url()).as_deref() == Some(origin))
                .cloned()
        });
        let Some(view) = existing else {
            self.open_browser(Some(url.to_owned()), window, cx);
            return;
        };
        view.update(cx, |view, cx| view.open(url, window, cx));
        let key = TabKey::Browser(view.entity_id());
        if let Some((group, index)) = self.area.groups.locate(&key) {
            self.activate_tab(group, index, window, cx);
        }
    }

    /// Puts the question where to open `url` to the user, with the way to
    /// make the answer the rule for links like it.
    fn ask_where_to_open(url: &str, local: bool, window: &mut Window, cx: &mut Context<Self>) {
        let url = url.to_owned();
        let shown: String = url.chars().take(120).collect();
        let answer = confirm(
            window,
            cx,
            Prompt::new("Where should this link open?")
                .kind(Kind::Info)
                .message(shown)
                .primary("Vireo")
                .secondary("System Browser")
                // Escape or a click outside is the way out.
                .without_cancel()
                .dont_ask_again("Remember my choice"),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let place = match answer.choice {
                vireo_ui::confirm::Choice::Primary => Place::Vireo,
                vireo_ui::confirm::Choice::Secondary => Place::System,
                vireo_ui::confirm::Choice::Cancel => return,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if answer.dont_ask_again {
                    this.remember_link_place(place, local, window, cx);
                }
                this.open_link_in(place, &url, window, cx);
            });
        })
        .detach();
    }

    /// Makes `place` the rule for links to this computer when `local`, and
    /// for the other links otherwise, in the settings file too.
    fn remember_link_place(
        &mut self,
        place: Place,
        local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workbench = &mut self.window_settings.workbench;
        let (key, value) = if local {
            workbench.open_local_links = LocalPolicy::from(place);
            ("workbench.open_local_links", place_name(place))
        } else {
            workbench.open_links = LinkPolicy::from(place);
            ("workbench.open_links", place_name(place))
        };
        Self::save_setting(
            key,
            &serde_json::Value::String(value.to_owned()),
            window,
            cx,
        );
    }

    /// Offers to open a server a terminal announced, unless it was offered
    /// not long ago or a tab shows it already.
    pub(super) fn offer_server(
        &mut self,
        server: &DevServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !WebView::available(web_view_parent(window)) {
            return;
        }
        // New tabs list it whether or not it is offered here.
        browser::announce(server, cx);
        if !self.window_settings.workbench.detect_dev_servers {
            return;
        }
        let now = Instant::now();
        if self
            .offered_servers
            .get(&server.port)
            .is_some_and(|offered| now.duration_since(*offered) < OFFER_AGAIN_AFTER)
        {
            return;
        }
        self.offered_servers.insert(server.port, now);
        let url = server.url.to_string();
        let origin = address::origin(&url);
        if self
            .browsers
            .iter()
            .any(|tab| address::origin(tab.view.read(cx).url()) == origin)
        {
            return;
        }
        let this = cx.entity().downgrade();
        let (page, system) = (url.clone(), url.clone());
        window.push_notification(
            Toast::info(address::display(&url))
                .title("A server is running")
                .replacing::<DevServerToast>()
                .action("Open in Vireo", ButtonKind::Primary, move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.show_page(&page, window, cx));
                })
                .action("Open in Browser", ButtonKind::Secondary, move |_, cx| {
                    cx.open_url(&system);
                }),
            cx,
        );
    }
}

/// Names the toast that offers a server, so that a second one replaces it.
struct DevServerToast;

/// How long a server is not offered again after it was.
const OFFER_AGAIN_AFTER: Duration = Duration::from_secs(300);

/// The name of a place as the settings spell it.
fn place_name(place: Place) -> &'static str {
    match place {
        Place::Vireo => "vireo",
        Place::System => "system",
    }
}
