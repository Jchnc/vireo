//! Updating Vireo from inside its windows.
//!
//! One [`Updates`] model is shared by every window. It looks at the feed
//! shortly after start and every few hours, downloads what it finds in the
//! background, and tells the windows through events and its status, which
//! they draw as a pill in the title bar and a toast. Nothing is installed
//! until someone asks: "Restart to Update" quits Vireo, which hands the
//! files to the installer or the helper that swaps them in, and starts the
//! new version. A copy that may not change its own files, such as the one a
//! `.deb` installed, is given the checked download to install with the tools
//! of the system instead, and goes on running.

pub(crate) mod notes;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::color;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::{Icon, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action as _, AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter,
    FontWeight, Global, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::zoomed;
use vireo_update::{
    AssetKind, Channel, Config, Downloaded, Flavor, Install, Progress, Update, Updater,
    current_version, default_feed_url, trusted_public_key,
};

use crate::actions::{RestartToUpdate, ShowUpdate};
use crate::settings::settings;

/// How long after start the first check waits, so it never competes with
/// opening the window.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
/// How long between checks of a Vireo that stays open.
const CHECK_EVERY: Duration = Duration::from_hours(6);

/// Where an update is.
#[derive(Debug, Clone)]
pub(crate) enum Status {
    /// Nothing is known, or this version is the newest.
    Idle,
    /// The feed is being asked.
    Checking,
    /// A newer version is being downloaded.
    Downloading {
        update: Arc<Update>,
        /// Percent done, once the first piece has arrived.
        percent: Option<u8>,
    },
    /// A newer version exists that this copy does not install by itself,
    /// such as one built from the sources.
    Available(Arc<Update>),
    /// A newer version is downloaded, checked, and waits for a restart.
    Ready(Arc<Ready>),
}

/// An update that is downloaded and checked.
#[derive(Debug)]
pub(crate) struct Ready {
    pub update: Update,
    pub downloaded: Downloaded,
}

/// What the windows are told, for the one that is in use to show.
#[derive(Debug, Clone)]
pub(crate) enum Event {
    /// A check somebody asked for found nothing newer.
    UpToDate,
    /// A check somebody asked for cannot be made, and why.
    Unconfigured(String),
    /// Something went wrong; only said of what somebody asked for.
    Failed(String),
    /// A newer version, which this copy does not install itself, exists.
    Found(Arc<Update>),
    /// A newer version is downloaded and waits for a restart.
    Ready(Arc<Ready>),
}

/// The update state shared by the windows.
pub(crate) struct Updates {
    status: Status,
    flavor: Flavor,
    /// The check or download in progress; dropping it ends it.
    work: Task<()>,
    cancel: Arc<AtomicBool>,
}

impl EventEmitter<Event> for Updates {}

/// The model, kept where every window finds it.
struct Shared(Entity<Updates>);

impl Global for Shared {}

/// Creates the model and starts looking for updates. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let updates = cx.new(|_| Updates {
        status: Status::Idle,
        flavor: Flavor::current(),
        work: Task::ready(()),
        cancel: Arc::new(AtomicBool::new(false)),
    });
    cx.set_global(Shared(updates.clone()));
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| Flavor::current().swap_dir(&exe))
    {
        // What a swap that was cut short left behind.
        cx.background_spawn(async move { vireo_update::clear_leftovers(&dir) })
            .detach();
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_CHECK_AFTER).await;
        loop {
            updates.update(cx, |updates, cx| updates.check(false, cx));
            cx.background_executor().timer(CHECK_EVERY).await;
        }
    })
    .detach();
}

/// The model, unless the application started without one.
pub(crate) fn shared(cx: &App) -> Option<Entity<Updates>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

/// Whether an update is downloaded and waits for a restart. One that the
/// person has to install themselves does not wait for a restart.
pub(crate) fn is_ready(cx: &App) -> bool {
    shared(cx).is_some_and(|updates| {
        let updates = updates.read(cx);
        matches!(updates.status, Status::Ready(_)) && updates.flavor.replaces_itself()
    })
}

/// How this copy came to be.
fn flavor(cx: &App) -> Flavor {
    shared(cx).map_or(Flavor::Unmanaged, |updates| updates.read(cx).flavor)
}

/// What `settings` and this build say about where to look.
fn config(flavor: Flavor, cx: &App) -> Config {
    let update = settings(cx).update;
    let feed_url = match update.feed_url.trim() {
        "" => default_feed_url().unwrap_or_default().to_owned(),
        // The password of the address is in the keychain, not in the file.
        url => crate::settings::secrets::reveal(url),
    };
    Config {
        feed_url,
        channel: update.channel,
        current: current_version(),
        flavor,
        key: trusted_public_key(),
    }
}

/// Why a check cannot be made, for the settings that stop it.
fn unconfigured(config: &Config) -> Option<String> {
    if config.channel == Channel::Off {
        Some("Updates are turned off. Set update.channel to stable or preview in the settings to look for them.".to_owned())
    } else if config.feed_url.trim().is_empty() {
        Some("This copy of Vireo has no address to look for updates at. Set update.feed_url in the settings.".to_owned())
    } else {
        None
    }
}

/// Where downloads wait; the same folder every time, so a download that
/// was cut short is continued.
fn download_dir() -> PathBuf {
    std::env::temp_dir().join("vireo-update")
}

impl Updates {
    /// Looks for a newer version and, finding one this copy installs by
    /// itself, downloads it. `manual` is a person's request, which is answered
    /// whatever the outcome; an automatic check keeps quiet unless it finds
    /// something.
    pub(crate) fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        match &self.status {
            Status::Checking | Status::Downloading { .. } => return,
            Status::Ready(ready) => {
                if manual {
                    cx.emit(Event::Ready(ready.clone()));
                }
                return;
            }
            Status::Available(update) => {
                if manual {
                    cx.emit(Event::Found(update.clone()));
                }
                return;
            }
            Status::Idle => {}
        }
        let config = config(self.flavor, cx);
        if let Some(reason) = unconfigured(&config) {
            if manual {
                cx.emit(Event::Unconfigured(reason));
            }
            return;
        }
        self.status = Status::Checking;
        cx.notify();
        self.work = cx.spawn(async move |this, cx| {
            let updater = Arc::new(Updater::new(config));
            let found = cx
                .background_spawn({
                    let updater = updater.clone();
                    async move { updater.check() }
                })
                .await;
            let _ = this.update(cx, |this, cx| match found {
                Ok(Some(update)) => this.found(update, updater, cx),
                Ok(None) => this.finish(manual.then_some(Event::UpToDate), cx),
                Err(err) => this.finish(manual.then(|| Event::Failed(err.to_string())), cx),
            });
        });
    }

    /// Back to nothing known, and an event for the window in use.
    fn finish(&mut self, event: Option<Event>, cx: &mut Context<Self>) {
        self.status = Status::Idle;
        cx.notify();
        if let Some(event) = event {
            cx.emit(event);
        }
    }

    /// Starts downloading `update`, or only tells of it when this copy cannot
    /// install it.
    fn found(&mut self, update: Update, updater: Arc<Updater>, cx: &mut Context<Self>) {
        let update = Arc::new(update);
        if self.flavor.asset_kind().is_none() || update.asset.is_none() {
            self.status = Status::Available(update.clone());
            cx.notify();
            cx.emit(Event::Found(update));
            return;
        }
        self.status = Status::Downloading {
            update: update.clone(),
            percent: None,
        };
        cx.notify();
        let cancel = self.cancel.clone();
        let (sender, mut receiver) = mpsc::unbounded::<Progress>();
        self.work = cx.spawn(async move |this, cx| {
            let work = cx.background_spawn({
                let update = update.clone();
                async move {
                    updater.download(&update, &download_dir(), &cancel, move |progress| {
                        let _ = sender.unbounded_send(progress);
                    })
                }
            });
            // The sender goes with the download, which ends this loop.
            while let Some(progress) = receiver.next().await {
                let percent = percent(progress);
                let _ = this.update(cx, |this, cx| this.progressed(percent, cx));
            }
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| match outcome {
                Ok(downloaded) => {
                    let ready = Arc::new(Ready {
                        update: (*update).clone(),
                        downloaded,
                    });
                    this.status = Status::Ready(ready.clone());
                    cx.notify();
                    cx.emit(Event::Ready(ready));
                }
                // A download that failed is tried again at the next check.
                Err(err) => {
                    tracing::warn!("the update could not be downloaded: {err}");
                    this.finish(Some(Event::Failed(err.to_string())), cx);
                }
            });
        });
    }

    fn progressed(&mut self, percent: u8, cx: &mut Context<Self>) {
        if let Status::Downloading { percent: shown, .. } = &mut self.status
            && *shown != Some(percent)
        {
            *shown = Some(percent);
            cx.notify();
        }
    }
}

/// How much of the file has arrived, in whole percent.
fn percent(progress: Progress) -> u8 {
    if progress.total == 0 {
        return 0;
    }
    u8::try_from((progress.received.saturating_mul(100) / progress.total).min(100)).unwrap_or(100)
}

/// Quits Vireo, windows asking about their unsaved files first, and hands the
/// update over to what installs it. A copy that does not replace itself shows
/// the download to the system instead and goes on. Without an update that
/// waits, nothing happens.
pub(crate) fn restart_to_update(cx: &mut App) {
    let Some(updates) = shared(cx) else { return };
    let Status::Ready(ready) = updates.read(cx).status.clone() else {
        return;
    };
    if !updates.read(cx).flavor.replaces_itself() {
        hand_over(&ready, cx);
        return;
    }
    crate::windows::quit_then(
        cx,
        Rc::new(move |cx| {
            let install = Install {
                exe: std::env::current_exe().unwrap_or_default(),
                log: vireo_platform::config_dir().map(|dir| dir.join("update.log")),
            };
            match ready.downloaded.apply(&install) {
                Ok(()) => {
                    crate::persist::flush();
                    cx.quit();
                }
                Err(err) => {
                    tracing::warn!("the update could not be applied: {err}");
                    updates.update(cx, |_, cx| cx.emit(Event::Failed(err.to_string())));
                }
            }
        }),
    );
}

/// Shows the download to the system, which installs it: a package opens in
/// the software installer. When that cannot be done the toast says how to
/// install it by hand.
fn hand_over(ready: &Ready, cx: &mut App) {
    let Err(err) = ready.downloaded.hand_over() else {
        return;
    };
    tracing::warn!("the update could not be shown to the system: {err}");
    let Some(updates) = shared(cx) else { return };
    let message = match ready.downloaded.install_command() {
        Some(command) => format!("{err}. To install it yourself, run: {command}"),
        None => err.to_string(),
    };
    updates.update(cx, |_, cx| cx.emit(Event::Failed(message)));
}

/// The toasts a window shows for `event`; the pill keeps the news
/// afterwards.
pub(crate) fn announce(event: &Event, window: &mut Window, cx: &mut App) {
    let toast = match event {
        Event::UpToDate => Toast::success(format!(
            "Vireo {} is the newest version.",
            vireo_update::VERSION
        ))
        .title("You're up to date"),
        Event::Unconfigured(reason) => Toast::info(reason.clone()).title("Updates"),
        Event::Failed(reason) => Toast::error(reason.clone()).title("The update did not work"),
        Event::Found(update) => {
            let release = update.release.clone();
            Toast::info(format!(
                "Vireo {} is out. {}",
                update.release.version,
                available_note(flavor(cx), update)
            ))
            .title("Update available")
            .action("Release Notes", ButtonKind::Primary, move |window, cx| {
                notes::show(&release, window, cx);
            })
            .action("Later", ButtonKind::Ghost, |_, _| {})
        }
        Event::Ready(ready) if flavor(cx).replaces_itself() => {
            let release = ready.update.release.clone();
            Toast::info(format!(
                "Vireo {} is downloaded and ready to install.",
                ready.update.release.version
            ))
            .title("Update available")
            .action("Restart to Update", ButtonKind::Primary, |window, cx| {
                window.dispatch_action(RestartToUpdate.boxed_clone(), cx);
            })
            .action("Later", ButtonKind::Ghost, |_, _| {})
            .action("Release Notes", ButtonKind::Ghost, move |window, cx| {
                notes::show(&release, window, cx);
            })
        }
        Event::Ready(ready) => manual_toast(ready),
    };
    window.push_notification(toast.replacing::<UpdateToast>(), cx);
}

/// The toast of an update that is downloaded and checked, and that the person
/// installs: what to do, and the buttons that do it.
fn manual_toast(ready: &Arc<Ready>) -> Toast {
    let release = ready.update.release.clone();
    let kind = ready.downloaded.kind;
    let mut toast = Toast::info(manual_message(
        &ready.update.release.version.to_string(),
        kind,
    ))
    .title("Update available");
    if let Some(label) = open_label(kind) {
        let downloaded = ready.clone();
        toast = toast.action(label, ButtonKind::Primary, move |_, cx| {
            hand_over(&downloaded, cx);
        });
    }
    if let Some(command) = ready.downloaded.install_command() {
        // The command is the way to go when nothing opens the file.
        let kind = if open_label(kind).is_some() {
            ButtonKind::Ghost
        } else {
            ButtonKind::Primary
        };
        toast = toast.action("Copy Command", kind, move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
        });
    }
    toast.action("Release Notes", ButtonKind::Ghost, move |window, cx| {
        notes::show(&release, window, cx);
    })
}

/// What the toast says of a download that the person installs.
fn manual_message(version: &str, kind: AssetKind) -> String {
    let how = match kind {
        AssetKind::Package => {
            "Open it with your software installer to update, then start Vireo again."
        }
        AssetKind::Archive => {
            "Install it with the command that Copy Command puts on the clipboard, then start Vireo again."
        }
        AssetKind::Bundle => {
            "This copy is in a folder that Vireo may not change: unzip it, drag the new Vireo over this one in the same folder, and start it again."
        }
        AssetKind::Installer | AssetKind::Portable => "Install it, then start Vireo again.",
    };
    format!("Vireo {version} is downloaded and checked. {how}")
}

/// The button that shows the download to the system, for the kinds of file
/// that the system opens.
fn open_label(kind: AssetKind) -> Option<&'static str> {
    match kind {
        AssetKind::Package => Some("Open Installer"),
        AssetKind::Bundle => Some("Show in Finder"),
        AssetKind::Installer | AssetKind::Portable | AssetKind::Archive => None,
    }
}

/// Why a copy that finds an update leaves it to the person to install.
fn available_note(flavor: Flavor, update: &Update) -> &'static str {
    if flavor.asset_kind().is_some() && update.asset.is_none() {
        return "The release has no download for this computer yet. See its notes.";
    }
    if cfg!(windows) {
        "This copy was not installed by Vireo's installer, so it does not update itself."
    } else if cfg!(target_os = "macos") {
        "This copy is not an installed application, so it does not update itself: download the new version from its release page."
    } else {
        "This copy was not put in place by Vireo's install script or its package, so it does not update itself: download the new version from its release page."
    }
}

/// Names the toast of an update, so that a newer one replaces it.
struct UpdateToast;

/// Shows the release notes of the update the pill speaks of, or the toast
/// that offers it.
pub(crate) fn show_update(window: &mut Window, cx: &mut App) {
    let Some(updates) = shared(cx) else { return };
    let event = match updates.read(cx).status.clone() {
        Status::Ready(ready) => Event::Ready(ready),
        Status::Available(update) => Event::Found(update),
        Status::Idle | Status::Checking | Status::Downloading { .. } => return,
    };
    announce(&event, window, cx);
}

/// The pill in the title bar that tells of an update, if there is news.
pub(crate) fn pill(cx: &App) -> Option<AnyElement> {
    let status = shared(cx)?.read(cx).status.clone();
    let (label, tip, clickable) = match &status {
        Status::Idle | Status::Checking => return None,
        Status::Downloading { update, percent } => (
            percent.map_or_else(
                || "Updating…".to_owned(),
                |percent| format!("Updating… {percent}%"),
            ),
            Tip::new(format!("Downloading Vireo {}", update.release.version)),
            false,
        ),
        Status::Available(update) => (
            "Update available".to_owned(),
            Tip::new(format!("Vireo {} is out", update.release.version))
                .detail("Click to read what is new"),
            true,
        ),
        Status::Ready(ready) => (
            "Update available".to_owned(),
            Tip::new(format!("Vireo {} is ready", ready.update.release.version)).detail(
                if flavor(cx).replaces_itself() {
                    "Click to restart and update, or read what is new"
                } else {
                    "Click to install it, or read what is new"
                },
            ),
            true,
        ),
    };
    let tone = Hsla::from(color(cx.vireo_theme().colors.accent));
    let pill = h_flex()
        .id("update-pill")
        .flex_none()
        .items_center()
        .gap(zoomed(5.0))
        .h(zoomed(20.0))
        .px(zoomed(8.0))
        .rounded_full()
        .border_1()
        .border_color(tone.opacity(0.34))
        .bg(tone.opacity(0.12))
        .text_color(tone)
        .text_size(zoomed(11.5))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(Icon::new(IconName::Download).size(zoomed(12.0)))
        .child(div().child(label))
        .when(clickable, |pill| {
            pill.cursor_pointer()
                .hover(move |style| style.bg(tone.opacity(0.2)))
                .on_click(|_, window, cx| {
                    window.dispatch_action(ShowUpdate.boxed_clone(), cx);
                })
        });
    Some(Tipped::new("update-pill-tip", tip, pill).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_counts_whole_percent_and_stops_at_a_hundred() {
        let at = |received, total| percent(Progress { received, total });
        assert_eq!(at(0, 200), 0);
        assert_eq!(at(1, 200), 0);
        assert_eq!(at(100, 200), 50);
        assert_eq!(at(200, 200), 100);
        assert_eq!(at(300, 200), 100);
        assert_eq!(at(5, 0), 0);
    }

    fn update_with(asset: bool) -> Update {
        let release = vireo_update::Release {
            version: "0.30.0".parse().expect("a version"),
            date: None,
            notes: String::new(),
            notes_url: None,
            assets: Vec::new(),
        };
        let asset = asset.then(|| vireo_update::Asset {
            platform: vireo_update::platform(),
            kind: AssetKind::Package,
            url: "https://updates.example.org/vireo.deb".into(),
            size: 1,
            sha256: "00".into(),
            signature: "00".into(),
        });
        Update { release, asset }
    }

    #[test]
    fn what_the_person_installs_is_told_how() {
        let said = |kind| manual_message("0.30.0", kind);
        assert!(said(AssetKind::Package).starts_with("Vireo 0.30.0 is downloaded and checked."));
        assert!(said(AssetKind::Package).contains("software installer"));
        assert!(said(AssetKind::Archive).contains("Copy Command"));
        assert!(said(AssetKind::Bundle).contains("drag the new Vireo"));
    }

    #[test]
    fn only_what_the_system_opens_has_a_button_that_opens_it() {
        assert_eq!(open_label(AssetKind::Package), Some("Open Installer"));
        assert_eq!(open_label(AssetKind::Bundle), Some("Show in Finder"));
        assert_eq!(open_label(AssetKind::Archive), None);
    }

    #[test]
    fn a_missing_download_is_not_blamed_on_the_copy() {
        let manual = Flavor::Manual(AssetKind::Package);
        assert!(available_note(manual, &update_with(false)).contains("no download"));
        assert!(!available_note(manual, &update_with(true)).contains("no download"));
        assert!(available_note(Flavor::Unmanaged, &update_with(false)).contains("does not update"));
    }

    #[test]
    fn a_check_needs_a_channel_and_a_feed() {
        let mut config = Config {
            feed_url: String::new(),
            channel: Channel::Stable,
            current: current_version(),
            flavor: Flavor::Portable,
            key: None,
        };
        assert!(unconfigured(&config).is_some_and(|reason| reason.contains("update.feed_url")));
        config.feed_url = "https://updates.example.org/feed.json".into();
        assert_eq!(unconfigured(&config), None);
        config.channel = Channel::Off;
        assert!(unconfigured(&config).is_some_and(|reason| reason.contains("update.channel")));
    }
}
