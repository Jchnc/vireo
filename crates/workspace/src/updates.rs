//! Updating Vireo from inside its windows.
//!
//! One [`Updates`] model is shared by every window. It looks at the feed
//! shortly after start, every few hours while Vireo stays open and when a
//! window comes back to the front after a long while, downloads what it finds
//! in the background, and tells the windows through events and its status,
//! which they draw as a pill in the title bar and a toast. Nothing is installed
//! until someone asks: "Restart to Update" quits Vireo, which hands the files
//! to the installer, the system's package tools or the helper that swaps them
//! in, and starts the new version. Whether that worked or not Vireo comes
//! back, and a failure is told at the next start.
//!
//! The toast of a ready update is shown once when the download ends, and again
//! at the next start and once a day for as long as it waits: never more often.
//! What fails by itself, such as a download that broke, is only said by the pill
//! until a person looks, and then with a button to try again.

pub(crate) mod notes;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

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
    Config, Downloaded, Flavor, Install, Progress, Update, Updater, advice, current_version,
    default_feed_url, trusted_public_key,
};

use crate::actions::ShowUpdate;
use crate::settings::settings;

/// How long after the start of Vireo, and after a failed update was told of,
/// the first check waits, so it never competes with opening the window.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
/// How long after start a failed update of the last run is told of.
const FAILURE_TOLD_AFTER: Duration = Duration::from_secs(4);
/// How often the model looks at the clock: a laptop that slept is behind
/// the timers of a program that was running.
const TICK_EVERY: Duration = Duration::from_mins(30);
/// How long between checks of a Vireo that stays open.
const CHECK_EVERY: Duration = Duration::from_hours(6);
/// How long a ready update waits before its toast is shown again.
const OFFER_EVERY: Duration = Duration::from_hours(24);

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
    /// An update did not work: its download broke, or the last run could not
    /// finish installing it. Looking again is how it is tried again.
    Failed(Arc<str>),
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
    /// Something went wrong, and what; `retry` says whether looking again may
    /// help.
    Failed { message: String, retry: bool },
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
    /// When the feed was last asked, by a person or by the clock.
    last_checked: Option<SystemTime>,
    /// When the toast of a ready update was last shown.
    last_offered: Option<SystemTime>,
}

impl EventEmitter<Event> for Updates {}

/// The model, kept where every window finds it.
struct Shared(Entity<Updates>);

impl Global for Shared {}

/// Where a failed update says why, for the next start to tell.
pub(crate) fn log_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("update.log"))
}

/// Creates the model and starts looking for updates. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let updates = cx.new(|_| Updates {
        status: Status::Idle,
        flavor: Flavor::current(),
        work: Task::ready(()),
        cancel: Arc::new(AtomicBool::new(false)),
        last_checked: None,
        last_offered: None,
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
    // The files that brought this version here.
    cx.background_spawn(async {
        vireo_update::clear_old_downloads(&vireo_update::download_dir(), &current_version());
    })
    .detach();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FAILURE_TOLD_AFTER).await;
        let failure = cx
            .background_spawn(
                async move { log_path().and_then(|log| vireo_update::take_failure(&log)) },
            )
            .await;
        if let Some(failure) = failure {
            updates.update(cx, |updates, cx| updates.last_run_failed(&failure, cx));
        }
        cx.background_executor().timer(FIRST_CHECK_AFTER).await;
        loop {
            updates.update(cx, Updates::tick);
            cx.background_executor().timer(TICK_EVERY).await;
        }
    })
    .detach();
}

/// The model, unless the application started without one.
pub(crate) fn shared(cx: &App) -> Option<Entity<Updates>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

/// A window came to the front: a laptop that was asleep for hours did not
/// tick, so this is the moment to look at the clock again.
pub(crate) fn window_activated(cx: &mut App) {
    if let Some(updates) = shared(cx) {
        updates.update(cx, Updates::tick);
    }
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
    Config {
        feed_url: feed_url(&update),
        channel: update.channel,
        current: current_version(),
        flavor,
        key: trusted_public_key(),
    }
}

/// Where the feed is: the setting, or else the address built into Vireo.
fn feed_url(update: &crate::settings::UpdateSettings) -> String {
    match update.feed_url.trim() {
        "" => default_feed_url().unwrap_or_default().to_owned(),
        // The password of the address is in the keychain, not in the file.
        url => crate::settings::secrets::reveal(url),
    }
}

/// What `vireo update` starts from: the settings file, without a window.
pub(crate) fn command_line_defaults() -> vireo_update::cli::Defaults {
    let update = crate::settings::settings_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| crate::Settings::parse(&text).ok())
        .unwrap_or_default()
        .update;
    vireo_update::cli::Defaults {
        feed_url: feed_url(&update),
        channel: update.channel,
        log: log_path(),
    }
}

/// Whether `every` has passed since `last`. A clock that was set back counts as
/// time passed, so that nothing waits for years.
fn is_due(last: Option<SystemTime>, now: SystemTime, every: Duration) -> bool {
    last.is_none_or(|last| now.duration_since(last).is_ok_and(|passed| passed >= every))
        || last.is_some_and(|last| last > now)
}

impl Updates {
    /// What the clock asks for: a look at the feed when the last one is long
    /// ago, and the toast of a ready update again when it was shown a day ago.
    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        let now = SystemTime::now();
        match &self.status {
            Status::Ready(ready) => {
                if is_due(self.last_offered, now, OFFER_EVERY) {
                    cx.emit(Event::Ready(ready.clone()));
                }
            }
            Status::Idle | Status::Failed(_) => {
                if is_due(self.last_checked, now, CHECK_EVERY) {
                    self.check(false, cx);
                }
            }
            // What was found and is not installed by this copy is not found again.
            Status::Available(_) | Status::Checking | Status::Downloading { .. } => {}
        }
    }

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
            Status::Idle | Status::Failed(_) => {}
        }
        let config = config(self.flavor, cx);
        if let Some(reason) = config.unconfigured() {
            if manual {
                cx.emit(Event::Unconfigured(reason));
            }
            return;
        }
        self.status = Status::Checking;
        self.last_checked = Some(SystemTime::now());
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
                Ok(Some(update)) => this.found(update, &updater, manual, cx),
                Ok(None) => this.finish(manual.then_some(Event::UpToDate), cx),
                // A feed that cannot be reached is nothing to nag about; a
                // person who asked is told.
                Err(err) => {
                    tracing::warn!("could not look for updates: {err}");
                    this.finish(manual.then(|| check_failed(&err)), cx);
                }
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

    /// The last run began an update that did not finish: the old version
    /// runs, and the person is told why.
    fn last_run_failed(&mut self, failure: &str, cx: &mut Context<Self>) {
        tracing::warn!("the last update did not finish: {failure}");
        let message = format!(
            "The last update could not be finished: {failure}. The version you had is the one running."
        );
        self.status = Status::Failed(message.as_str().into());
        cx.notify();
        cx.emit(Event::Failed {
            message,
            retry: true,
        });
    }

    /// Starts downloading `update`, or only tells of it when this copy cannot
    /// install it.
    fn found(
        &mut self,
        update: Update,
        updater: &Arc<Updater>,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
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
        let updater = updater.clone();
        let (sender, mut receiver) = mpsc::unbounded::<Progress>();
        self.work = cx.spawn(async move |this, cx| {
            let work = cx.background_spawn({
                let update = update.clone();
                async move {
                    updater.download(
                        &update,
                        &vireo_update::download_dir(),
                        &cancel,
                        move |progress| {
                            let _ = sender.unbounded_send(progress);
                        },
                    )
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
                // A download that failed is tried again at the next check; the
                // pill says so, and a toast only when a person was waiting.
                Err(err) => {
                    tracing::warn!("the update could not be downloaded: {err}");
                    let message = format!(
                        "Vireo {} could not be downloaded: {err}.",
                        update.release.version
                    );
                    this.status = Status::Failed(message.as_str().into());
                    cx.notify();
                    if manual {
                        cx.emit(Event::Failed {
                            message,
                            retry: true,
                        });
                    }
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

    /// Notes that the toast of the ready update was shown.
    fn offered(&mut self) {
        self.last_offered = Some(SystemTime::now());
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
/// update over to what installs it. Without an update that waits, or for a
/// copy that installs nothing itself, nothing happens.
pub(crate) fn restart_to_update(cx: &mut App) {
    let Some(updates) = shared(cx) else { return };
    let Status::Ready(ready) = updates.read(cx).status.clone() else {
        return;
    };
    if !updates.read(cx).flavor.replaces_itself() {
        return;
    }
    crate::windows::quit_then(
        cx,
        Rc::new(move |cx| {
            let install =
                Install::after_quit(std::env::current_exe().unwrap_or_default(), log_path());
            match ready.downloaded.apply(&install) {
                Ok(()) => {
                    crate::persist::flush();
                    cx.quit();
                }
                Err(err) => {
                    tracing::warn!("the update could not be applied: {err}");
                    updates.update(cx, |_, cx| {
                        cx.emit(Event::Failed {
                            message: format!(
                                "Vireo {} could not be installed: {err}.",
                                ready.update.release.version
                            ),
                            retry: false,
                        });
                    });
                }
            }
        }),
    );
}

/// What a person who asked for an update check is told when it failed. The server out of reach
/// is the usual reason and says nothing a person can act on beyond trying again, so its detail
/// goes to the log only.
fn check_failed(err: &vireo_update::Error) -> Event {
    match err {
        vireo_update::Error::Network(_) => Event::Failed {
            message:
                "Vireo could not reach the update server. Check your connection and try again."
                    .to_owned(),
            retry: true,
        },
        other => Event::Failed {
            message: sentence(&other.to_string()),
            retry: false,
        },
    }
}

/// `text` as a sentence: a capital first letter and a full stop.
fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Whether `release` has notes to show, or a page of them to open.
fn has_notes(release: &vireo_update::Release) -> bool {
    !release.notes.trim().is_empty() || release.notes_url.is_some()
}

/// Adds the button that shows the notes of `release`, when it has any.
fn with_notes(toast: Toast, release: &vireo_update::Release, kind: ButtonKind) -> Toast {
    if !has_notes(release) {
        return toast;
    }
    let release = release.clone();
    toast.action("Release Notes", kind, move |window, cx| {
        notes::show(&release, window, cx);
    })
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
        Event::Failed { message, retry } => failed_toast(message, *retry),
        Event::Found(update) => {
            let exe = std::env::current_exe().unwrap_or_default();
            let toast = Toast::info(advice::why_not_automatic(flavor(cx), update, &exe))
                .title(format!("Vireo {} is out", update.release.version));
            with_notes(toast, &update.release, ButtonKind::Primary).action(
                "Later",
                ButtonKind::Ghost,
                |_, _| {},
            )
        }
        Event::Ready(ready) => {
            if let Some(updates) = shared(cx) {
                updates.update(cx, |updates, _| updates.offered());
            }
            if flavor(cx).replaces_itself() {
                ready_toast(ready, flavor(cx))
            } else {
                manual_toast(ready)
            }
        }
    };
    window.push_notification(toast.replacing::<UpdateToast>(), cx);
}

/// The toast of an update that is downloaded, checked and waits: the
/// buttons that restart into it, put it off, or tell what it brings.
fn ready_toast(ready: &Arc<Ready>, flavor: Flavor) -> Toast {
    let permission = if flavor == Flavor::Package {
        " Your system will ask for permission to install it."
    } else {
        ""
    };
    let toast = Toast::info(format!(
        "Restart to finish updating. Vireo asks about unsaved files first.{permission}"
    ))
    .title(format!("Vireo {} is ready", ready.update.release.version))
    // Called, not dispatched as an action: an action goes to whatever has
    // the focus, which is nothing until the window has been clicked.
    .action("Restart to Update", ButtonKind::Primary, |_, cx| {
        cx.defer(restart_to_update);
    })
    .action("Later", ButtonKind::Ghost, |_, _| {});
    with_notes(toast, &ready.update.release, ButtonKind::Ghost)
}

/// The toast of something that went wrong, with the button that tries again
/// when that may help.
fn failed_toast(message: &str, retry: bool) -> Toast {
    let toast = Toast::error(message.to_owned()).title("The update did not work");
    if retry {
        toast
            .action("Retry", ButtonKind::Primary, |_, cx| {
                if let Some(updates) = shared(cx) {
                    updates.update(cx, |updates, cx| updates.check(true, cx));
                }
            })
            .action("Later", ButtonKind::Ghost, |_, _| {})
    } else {
        toast
    }
}

/// The toast of an update that is downloaded and checked, and that the person
/// installs: what to do, and the buttons that do it.
fn manual_toast(ready: &Arc<Ready>) -> Toast {
    let kind = ready.downloaded.kind;
    let mut toast = Toast::info(advice::manual_steps(kind)).title(format!(
        "Vireo {} is downloaded",
        ready.update.release.version
    ));
    if let Some(command) = ready.downloaded.install_command() {
        toast = toast.action("Copy Command", ButtonKind::Primary, move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
        });
    }
    with_notes(toast, &ready.update.release, ButtonKind::Ghost)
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
        Status::Failed(message) => Event::Failed {
            message: message.to_string(),
            retry: true,
        },
        Status::Idle | Status::Checking | Status::Downloading { .. } => return,
    };
    announce(&event, window, cx);
}

/// The pill in the title bar that tells of an update, if there is news.
pub(crate) fn pill(cx: &App) -> Option<AnyElement> {
    let status = shared(cx)?.read(cx).status.clone();
    let colors = &cx.vireo_theme().colors;
    let (label, tip, clickable, tone) = match &status {
        Status::Idle | Status::Checking => return None,
        Status::Downloading { update, percent } => (
            percent.map_or_else(
                || "Downloading…".to_owned(),
                |percent| format!("Downloading… {percent}%"),
            ),
            Tip::new(format!("Downloading Vireo {}", update.release.version)),
            false,
            colors.accent,
        ),
        Status::Available(update) => (
            "Update available".to_owned(),
            Tip::new(format!("Vireo {} is out", update.release.version))
                .detail("Click to read what is new"),
            true,
            colors.accent,
        ),
        Status::Ready(ready) => {
            let restarts = flavor(cx).replaces_itself();
            (
                if restarts {
                    "Restart to update"
                } else {
                    "Update ready"
                }
                .to_owned(),
                Tip::new(format!("Vireo {} is ready", ready.update.release.version)).detail(
                    if restarts {
                        "Click to restart and update, or read what is new"
                    } else {
                        "Click to see how to install it"
                    },
                ),
                true,
                colors.accent,
            )
        }
        Status::Failed(message) => (
            "Update failed".to_owned(),
            Tip::new("The update did not work").detail(message.to_string()),
            true,
            colors.error,
        ),
    };
    let tone = Hsla::from(color(tone));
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
        .child(
            Icon::new(match status {
                Status::Failed(_) => IconName::TriangleAlert,
                _ => IconName::Download,
            })
            .size(zoomed(12.0)),
        )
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
    use vireo_update::Channel;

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

    #[test]
    fn the_clock_decides_when_to_look_and_when_to_offer_again() {
        let now = SystemTime::now();
        let ago = |hours: u64| Some(now - Duration::from_hours(hours));
        // Never looked, or looked long ago: it is time.
        assert!(is_due(None, now, CHECK_EVERY));
        assert!(is_due(ago(7), now, CHECK_EVERY));
        assert!(!is_due(ago(2), now, CHECK_EVERY));
        // A toast that was shown today is not shown again today.
        assert!(!is_due(ago(23), now, OFFER_EVERY));
        assert!(is_due(ago(25), now, OFFER_EVERY));
        // A clock that was set back does not make the wait last for years.
        assert!(is_due(
            Some(now + Duration::from_hours(48)),
            now,
            CHECK_EVERY
        ));
    }

    #[test]
    fn a_server_out_of_reach_is_said_plainly_and_can_be_retried() {
        let Event::Failed { message, retry } = check_failed(&vireo_update::Error::Network(
            "error sending request: os error 10060".into(),
        )) else {
            panic!("a failure");
        };
        assert!(retry);
        assert!(message.starts_with("Vireo could not reach the update server."));
        assert!(!message.contains("10060"));
        let Event::Failed { message, retry } = check_failed(&vireo_update::Error::Signature) else {
            panic!("a failure");
        };
        assert!(!retry);
        assert_eq!(message, "The signature of the update is not valid.");
    }

    #[test]
    fn sentences_start_with_a_capital_and_end_with_a_stop() {
        assert_eq!(sentence("the feed is not valid"), "The feed is not valid.");
        assert_eq!(sentence("Done."), "Done.");
        assert_eq!(sentence("  "), "");
    }

    #[test]
    fn release_notes_are_offered_only_when_there_are_some() {
        let mut release = vireo_update::Release {
            version: "1.0.0".parse().expect("a version"),
            date: None,
            notes: " \n".into(),
            notes_url: None,
            assets: Vec::new(),
        };
        assert!(!has_notes(&release));
        release.notes_url = Some("https://example.org/notes".into());
        assert!(has_notes(&release));
        release.notes_url = None;
        release.notes = "- Faster startup".into();
        assert!(has_notes(&release));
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
        assert!(
            config
                .unconfigured()
                .is_some_and(|reason| reason.contains("update.feed_url"))
        );
        config.feed_url = "https://updates.example.org/feed-2.json".into();
        assert_eq!(config.unconfigured(), None);
        config.channel = Channel::Off;
        assert!(
            config
                .unconfigured()
                .is_some_and(|reason| reason.contains("update.channel"))
        );
    }
}
