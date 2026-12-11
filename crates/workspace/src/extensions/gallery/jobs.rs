//! The work of the gallery: reading the registries, the daily look for updates, and installing,
//! updating and rolling back. All of it blocks, so it runs on the background executor; what it
//! finds is put in [`Browse`] on the interface thread and the windows are told.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vireo_extensions::Extension;
use vireo_gallery::{Candidate, Error, Gallery, Index, Source, Update};
use vireo_ui::gpui::{App, AppContext as _, Task};
use vireo_ui::toast::Toast;

use super::{
    Busy, Entry, Phase, Problem, Registry, Step, installed_versions, state_mut, store_root,
};
use crate::extensions::catalog::Origin;
use crate::settings::settings;

/// How long after startup the first look for updates is made, so that it never competes with
/// opening the window.
const FIRST_CHECK_AFTER: Duration = Duration::from_mins(3);

/// How often it is worked out whether a daily check is due.
const CHECK_EVERY: Duration = Duration::from_hours(1);

/// The time between two looks for updates.
const DAY: Duration = Duration::from_hours(24);

/// A registry read less than this long ago is not asked again when Browse is opened.
const FRESH_FOR: Duration = Duration::from_mins(10);

/// How often the progress of a download reaches the windows.
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

/// File of the store that holds when the registries were last checked.
const LAST_CHECK_FILE: &str = "last-check";

/// What is to be installed: a release of a listing in a registry.
#[derive(Clone)]
pub(crate) struct Target {
    pub source: Source,
    pub listing: vireo_gallery::Listing,
    pub release: vireo_gallery::Release,
}

impl From<&Entry> for Target {
    fn from(entry: &Entry) -> Self {
        Self {
            source: entry.source.clone(),
            listing: entry.listing.clone(),
            release: entry.release.clone(),
        }
    }
}

impl From<&Update> for Target {
    fn from(update: &Update) -> Self {
        Self {
            source: update.source.clone(),
            listing: update.listing.clone(),
            release: update.release.clone(),
        }
    }
}

/// Tells every window that the gallery changed. Windows cannot be updated while one of them runs
/// the frame that called this.
pub(crate) fn announce(cx: &mut App) {
    cx.defer(|cx| {
        for target in crate::windows::all(cx) {
            target.update(cx, |workspace, window, cx| {
                workspace.gallery_changed(window, cx);
            });
        }
    });
}

/// Shows `toast` in the window that was used last.
pub(crate) fn notify(toast: Toast, cx: &mut App) {
    cx.defer(move |cx| {
        if let Some(target) = crate::windows::last_used(cx) {
            target.update(cx, move |_, window, cx| {
                use vireo_ui::gpui::component::WindowExt as _;
                window.push_notification(toast.fading(), cx);
            });
        }
    });
}

/// Reads the registries unless that was done a moment ago; opening Browse calls it.
pub(crate) fn refresh(force: bool, cx: &mut App) -> Task<()> {
    let addresses = settings(cx).gallery.registries;
    let browse = state_mut(cx);
    // The registries are read again when the settings list others than were read.
    let listed_again = browse.phase == Phase::Ready && browse.read_from != addresses;
    if browse.phase == Phase::Loading || (browse.phase == Phase::Ready && !force && !listed_again) {
        return Task::ready(());
    }
    let first = browse.phase == Phase::Idle;
    browse.phase = Phase::Loading;
    browse.read_from.clone_from(&addresses);
    let runtime = browse.runtime.clone();
    announce(cx);
    cx.spawn(async move |cx| {
        let fresh_for = if force && !first {
            Duration::ZERO
        } else {
            FRESH_FOR
        };
        let (registries, problems) = cx
            .background_spawn(async move { read_all(runtime.as_deref(), &addresses, fresh_for) })
            .await;
        cx.update(|cx| {
            let browse = state_mut(cx);
            browse.registries = registries;
            browse.problems = problems;
            browse.phase = Phase::Ready;
            find_updates(cx);
            announce(cx);
        });
    })
}

/// The registries the settings list, after the starters, each read or the reason it was not.
fn read_all(
    runtime: Option<&Gallery>,
    addresses: &str,
    fresh_for: Duration,
) -> (Vec<Registry>, Vec<Problem>) {
    let starters = vireo_gallery::starters::index();
    let mut registries = vec![Registry {
        source: Source::Starters,
        name: starters.name.clone(),
        index: starters,
        offline: false,
    }];
    let mut problems = Vec::new();
    for (address, location) in vireo_gallery::parse_list(addresses) {
        let read = location.and_then(|location| {
            let client = runtime.map(|runtime| &runtime.client).ok_or_else(|| {
                Error::Address("there is no configuration folder to keep a cache in".to_owned())
            })?;
            let (index, fetched) = client.index(&location, fresh_for)?;
            Ok((location, index, fetched.offline))
        });
        match read {
            Ok((location, index, offline)) => {
                if !index.skipped.is_empty() {
                    problems.push(Problem {
                        registry: address.clone(),
                        message: skipped_message(&index),
                    });
                }
                registries.push(Registry {
                    source: Source::Registry(location),
                    name: if index.name.is_empty() {
                        address
                    } else {
                        index.name.clone()
                    },
                    index,
                    offline,
                });
            }
            Err(error) => problems.push(Problem {
                registry: address,
                message: error.to_string(),
            }),
        }
    }
    (registries, problems)
}

/// What is wrong with the listings of an index that were left out, in a sentence.
fn skipped_message(index: &Index) -> String {
    let first = &index.skipped[0];
    match index.skipped.len() {
        1 => format!("{} was left out: {}.", first.id, first.reason),
        more => format!(
            "{} listings were left out, such as {}: {}.",
            more, first.id, first.reason
        ),
    }
}

/// Works out which installed extensions have a newer version in the registries that were read.
pub(crate) fn find_updates(cx: &mut App) {
    let installed = installed_versions(cx);
    let ledger = store_root()
        .map(|root| vireo_gallery::Store::new(root).ledger())
        .unwrap_or_default();
    let browse = state_mut(cx);
    let registries: Vec<(Source, Index)> = browse
        .registries
        .iter()
        .map(|registry| (registry.source.clone(), registry.index.clone()))
        .collect();
    browse.updates = vireo_gallery::available(
        &installed,
        &registries,
        &vireo_update::current_version(),
        &ledger,
    );
}

/// Looks for updates now: reads the registries again, then updates the extensions that update
/// themselves. The daily check and the refresh button run it.
pub(crate) fn check_updates(cx: &mut App) -> Task<()> {
    let refreshed = refresh(true, cx);
    cx.spawn(async move |cx| {
        refreshed.await;
        cx.update(|cx| {
            mark_checked(cx);
            auto_update(cx).detach();
        });
    })
}

/// Starts the daily check: a task that sleeps until a few minutes after startup, then looks for
/// updates whenever a day has passed since the last time. Nothing is read before that.
pub(crate) fn schedule_checks(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_CHECK_AFTER).await;
        loop {
            let enabled = cx.update(|cx| settings(cx).gallery.check_updates);
            if enabled && cx.background_spawn(async { due() }).await {
                cx.update(|cx| check_updates(cx).detach());
            }
            cx.background_executor().timer(CHECK_EVERY).await;
        }
    })
    .detach();
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Whether a day has passed since registries were last checked for updates.
fn due() -> bool {
    let last = store_root()
        .and_then(|root| std::fs::read_to_string(root.join(LAST_CHECK_FILE)).ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0);
    seconds_now().saturating_sub(last) >= DAY.as_secs()
}

fn mark_checked(cx: &mut App) {
    let Some(root) = store_root() else {
        return;
    };
    cx.background_spawn(async move {
        let _ = std::fs::create_dir_all(&root);
        let _ = std::fs::write(root.join(LAST_CHECK_FILE), seconds_now().to_string());
    })
    .detach();
}

/// Downloads and checks the release of `target`, which the caller then asks about and commits.
/// While it runs the extension shows its progress in the list and on its page.
pub(crate) fn install(target: Target, cx: &mut App) -> Task<Result<Candidate, Error>> {
    let id = target.listing.id.clone();
    let Some(runtime) = state_mut(cx).runtime.clone() else {
        return Task::ready(Err(Error::Address(
            "there is no configuration folder to install into".to_owned(),
        )));
    };
    let progress = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
    let cancel = Arc::new(AtomicBool::new(false));
    state_mut(cx).busy.insert(
        id.clone(),
        Busy {
            step: Step::Downloading,
            progress: progress.clone(),
            cancel: cancel.clone(),
        },
    );
    announce(cx);
    let watching = progress.clone();
    cx.spawn(async move |cx| {
        let work = cx.background_spawn(async move {
            runtime.prepare(
                &target.source,
                &target.listing,
                &target.release,
                &cancel,
                &mut |step| {
                    watching.0.store(step.received, Ordering::Relaxed);
                    watching.1.store(step.total, Ordering::Relaxed);
                },
            )
        });
        let finished = Arc::new(AtomicBool::new(false));
        let poll = cx.spawn({
            let finished = finished.clone();
            async move |cx| {
                while !finished.load(Ordering::Relaxed) {
                    cx.background_executor().timer(PROGRESS_EVERY).await;
                    cx.update(announce);
                }
            }
        });
        let result = work.await;
        finished.store(true, Ordering::Relaxed);
        drop(poll);
        cx.update(|cx| {
            state_mut(cx).busy.remove(&id);
            announce(cx);
        });
        result
    })
}

/// Puts a candidate that was approved in place and lists the extension as installed.
pub(crate) fn commit(candidate: Candidate, cx: &mut App) -> Task<Result<Extension, Error>> {
    let id = candidate.manifest().id.clone();
    let browse = state_mut(cx);
    browse.busy.insert(
        id.clone(),
        Busy {
            step: Step::Installing,
            progress: Arc::default(),
            cancel: Arc::default(),
        },
    );
    announce(cx);
    cx.spawn(async move |cx| {
        let committed = cx.background_spawn(async move { candidate.commit() }).await;
        cx.update(|cx| {
            state_mut(cx).busy.remove(&id);
            if let Ok(extension) = &committed {
                crate::extensions::add(extension.clone(), Origin::Installed, cx);
            }
            find_updates(cx);
            announce(cx);
        });
        committed
    })
}

/// Goes back to the version that the last update of `extension` replaced.
pub(crate) fn rollback(extension: Extension, cx: &mut App) -> Task<Result<Extension, Error>> {
    let Some(runtime) = state_mut(cx).runtime.clone() else {
        return Task::ready(Err(Error::Address(
            "there is no configuration folder to roll back in".to_owned(),
        )));
    };
    cx.spawn(async move |cx| {
        let restored = cx
            .background_spawn(async move { runtime.rollback(&extension) })
            .await;
        cx.update(|cx| {
            if let Ok(extension) = &restored {
                crate::extensions::add(extension.clone(), Origin::Installed, cx);
            }
            find_updates(cx);
            announce(cx);
        });
        restored
    })
}

/// Forgets what the gallery keeps of an extension that was uninstalled.
pub(crate) fn forget(id: &str, cx: &mut App) {
    let id = id.to_owned();
    if let Some(root) = store_root() {
        let store = vireo_gallery::Store::new(root);
        cx.background_spawn(async move { store.forget(&id) })
            .detach();
    }
    find_updates(cx);
    announce(cx);
}

/// Updates the extensions that update themselves and have a newer version, one after the other.
/// An update that asks for something the installed version did not, or that another registry than
/// the one the extension came from offers, is left for the user, who is shown it as any other
/// update.
pub(crate) fn auto_update(cx: &mut App) -> Task<()> {
    let updates = state_mut(cx).updates.clone();
    let ledger = store_root().map(|root| vireo_gallery::Store::new(root).ledger());
    let wanted: Vec<Update> = updates
        .into_iter()
        .filter(|update| crate::extensions::auto_update_enabled(&update.id, cx))
        .filter(|update| {
            from_its_own_registry(
                update,
                ledger.as_ref().and_then(|ledger| ledger.get(&update.id)),
            )
        })
        .collect();
    cx.spawn(async move |cx| {
        for update in wanted {
            let Ok(candidate) = cx.update(|cx| install(Target::from(&update), cx)).await else {
                continue;
            };
            if !candidate.new_permissions().is_empty() {
                continue;
            }
            let name = candidate.manifest().name.clone();
            let version = candidate.manifest().version.clone();
            if cx.update(|cx| commit(candidate, cx)).await.is_ok() {
                cx.update(|cx| {
                    notify(Toast::info(format!("Updated {name} to {version}.")), cx);
                });
            }
        }
    })
}

/// Whether `update` is offered by the registry the extension was installed from. Another registry
/// that lists the same id is not who the person chose to take code from, and an extension that
/// no record says where it came from, such as one installed from a file, has no registry to
/// update from.
fn from_its_own_registry(update: &Update, record: Option<&vireo_gallery::Record>) -> bool {
    record.is_some_and(|record| record.registry == update.source.address())
}

/// The icon of the extension `id` as a file of the cache, fetched away from the interface thread.
pub(crate) fn icon(id: &str, cx: &mut App) -> Task<Option<std::path::PathBuf>> {
    let runtime = state_mut(cx).runtime.clone();
    let entry = super::entry_of(id, cx);
    cx.background_spawn(async move {
        let entry = entry?;
        runtime?.icon(&entry.source, &entry.listing)
    })
}

/// The README of the extension `id`, fetched and cached away from the interface thread.
pub(crate) fn readme(id: &str, cx: &mut App) -> Task<Option<String>> {
    let runtime = state_mut(cx).runtime.clone();
    let entry = super::entry_of(id, cx);
    cx.background_spawn(async move {
        let entry = entry?;
        match &entry.source {
            Source::Starters => vireo_gallery::starters::readme(&entry.listing),
            Source::Registry(_) => runtime?.readme(&entry.source, &entry.listing),
        }
    })
}

#[cfg(test)]
mod tests {
    use vireo_gallery::{Listing, Location, Record, Release, Vouched};

    use super::*;

    fn offered_by(source: Source) -> Update {
        let listing: Listing = serde_json::from_str(
            r#"{ "id": "acme.tool", "name": "Tool", "publisher": { "name": "Acme" }, "versions": [] }"#,
        )
        .expect("listing");
        let release: Release = serde_json::from_str(
            r#"{ "version": "2.0.0", "url": "tool.vireoext", "sha256": "00", "size": 1 }"#,
        )
        .expect("release");
        Update {
            id: "acme.tool".to_owned(),
            from: "1.0.0".to_owned(),
            source,
            listing,
            release,
        }
    }

    fn installed_from(registry: &str) -> Record {
        Record {
            version: "1.0.0".to_owned(),
            registry: registry.to_owned(),
            vouched: Vouched::Unsigned,
            previous: None,
            previous_vouched: None,
        }
    }

    #[test]
    fn an_update_is_taken_only_from_the_registry_the_extension_came_from() {
        let mine = Location::parse("https://registry.example/index.json").expect("address");
        let theirs = Location::parse("https://other.example/index.json").expect("address");
        let from_mine = offered_by(Source::Registry(mine.clone()));
        let from_theirs = offered_by(Source::Registry(theirs));
        let record = installed_from(&mine.to_string());
        assert!(from_its_own_registry(&from_mine, Some(&record)));
        assert!(!from_its_own_registry(&from_theirs, Some(&record)));
        // The starters have an empty address, and no other registry has.
        assert!(from_its_own_registry(
            &offered_by(Source::Starters),
            Some(&installed_from(""))
        ));
        assert!(!from_its_own_registry(
            &from_mine,
            Some(&installed_from(""))
        ));
        // An extension that was not installed from a registry is not updated by one.
        assert!(!from_its_own_registry(&from_mine, None));
    }

    #[test]
    fn the_starters_are_listed_before_any_registry_and_a_bad_one_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let runtime = Gallery::new(dir.path().join("store"), dir.path().join("extensions"));
        let registry = dir.path().join("registry");
        std::fs::create_dir_all(&registry).expect("creates");
        std::fs::write(
            registry.join("index.json"),
            r#"{ "schema": 1, "name": "Mine", "extensions": [ { "id": "Bad Id" } ] }"#,
        )
        .expect("writes");
        let addresses = format!(
            "{}; {}",
            registry.display(),
            dir.path().join("nothing").display()
        );
        let (registries, problems) = read_all(Some(&runtime), &addresses, Duration::ZERO);
        let names: Vec<_> = registries
            .iter()
            .map(|registry| registry.name.as_str())
            .collect();
        assert_eq!(names, ["Starters", "Mine"]);
        assert_eq!(problems.len(), 2);
        assert!(
            problems[0].message.contains("was left out"),
            "{}",
            problems[0].message
        );
        assert!(problems[1].registry.ends_with("nothing"));
    }

    #[test]
    fn without_a_configuration_folder_only_the_starters_are_read() {
        let (registries, problems) =
            read_all(None, "https://example.org/index.json", Duration::ZERO);
        assert_eq!(registries.len(), 1);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].message.contains("configuration folder"));
    }
}
