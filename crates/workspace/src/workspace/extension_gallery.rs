//! Installing, updating and rolling back extensions of the registries, from the Browse tab, the
//! pages of extensions and the Updates section: what is asked of the user, and what is said when
//! it is done or refused.
//!
//! The work itself, which blocks, is in [`crate::extensions::gallery`]; this is the part that
//! needs a window to ask and to answer in.

use vireo_extensions::Permission;
use vireo_gallery::{Candidate, Error, Trust};
use vireo_ui::confirm::{Kind, Prompt, alert, confirm};
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::extensions::gallery::{self, Entry};
use crate::extensions::{self, Item, catalog::Origin};

/// What an install needs the user to say yes to, in plain words; `None` when nothing is at stake:
/// the publisher is verified or the extension ships in Vireo, and the extension asks for nothing
/// it was not already allowed.
fn question(candidate: &Candidate) -> Option<Prompt> {
    let manifest = candidate.manifest();
    let new: Vec<Permission> = candidate.new_permissions();
    let unsigned = matches!(candidate.trust(), Trust::Unsigned);
    if new.is_empty() && !unsigned {
        return None;
    }
    let updating = candidate.replaces().is_some();
    let verb = if updating { "Update" } else { "Install" };
    let mut text = match (candidate.trust(), updating) {
        (Trust::Verified { publisher, .. }, _) => format!(
            "Signed by {publisher}; the signature and the digest of the package were checked."
        ),
        (Trust::Bundled, _) => format!("{} ships with Vireo.", manifest.name),
        (Trust::Unsigned, _) => "This package is not signed, so nothing shows who made it. \
            Install it only if you trust where it came from."
            .to_owned(),
    };
    if !new.is_empty() {
        text.push_str(if updating {
            " This version also asks to be allowed to:"
        } else {
            " It asks to be allowed to:"
        });
    }
    Some(
        Prompt::new(format!("{verb} {} {}?", manifest.name, manifest.version))
            .kind(if unsigned { Kind::Warning } else { Kind::Info })
            .message(text)
            .items(
                new.iter()
                    .map(|permission| permission.describe().to_owned()),
            )
            .items_whole()
            .primary(verb),
    )
}

/// How a failed install is titled: a package that was refused for what it is, or one that could
/// not be fetched or unpacked.
fn failure_title(error: &Error) -> &'static str {
    match error {
        Error::Digest { .. }
        | Error::Signature
        | Error::NoKey
        | Error::KeyChanged { .. }
        | Error::Mismatch { .. } => "The package was refused",
        _ => "The extension was not installed",
    }
}

impl Workspace {
    /// The extensions or the registries changed: the lists, the pages and the count on the
    /// Extensions icon follow.
    pub(crate) fn gallery_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.extensions_ui
            .panel
            .update(cx, crate::extensions_panel::ExtensionsPanel::changed);
        self.refresh_extension_pages(window, cx);
        cx.notify();
    }

    /// Shows the page of the extension a registry lists, or its page as installed when it is.
    pub(super) fn open_listed_page(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let installed: Option<Item> = extensions::items(cx)
            .into_iter()
            .find(|item| item.id == id && item.origin == Origin::Installed);
        let key =
            installed.map_or_else(|| format!("{}{id}", gallery::PAGE_PREFIX), |item| item.key);
        self.open_extension_page(&key, window, cx);
    }

    /// Installs the extension of a registry with this id.
    pub(super) fn install_listed(id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = gallery::entry_of(id, cx) {
            Self::run_install(&entry, window, cx);
        }
    }

    /// Updates the installed extension with this id to the version of its registry.
    pub(super) fn update_listed(id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let update = gallery::state(cx)
            .and_then(|browse| browse.updates.iter().find(|update| update.id == id))
            .cloned();
        if let Some(update) = update {
            Self::run_target(gallery::Target::from(&update), window, cx);
        }
    }

    fn run_install(entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        Self::run_target(gallery::Target::from(entry), window, cx);
    }

    /// Downloads the release, asks if there is something to ask, and installs it.
    fn run_target(target: gallery::Target, window: &mut Window, cx: &mut Context<Self>) {
        let prepared = gallery::install(target, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match prepared.await {
                Ok(candidate) => Self::approve_and_commit(&this, candidate, cx).await,
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |_, window, cx| match outcome {
                Ok(Some(done)) => Self::announce_installed(&done, window, cx),
                Ok(None) | Err(Error::Cancelled) => {}
                Err(error) => alert(window, cx, failure_title(&error), &error.to_string()),
            });
        })
        .detach();
    }

    /// Asks about the candidate when the install needs it and commits it when the answer is yes.
    /// `None` when the user said no.
    async fn approve_and_commit(
        this: &vireo_ui::gpui::WeakEntity<Self>,
        candidate: Candidate,
        cx: &mut vireo_ui::gpui::AsyncWindowContext,
    ) -> Result<Option<Installed>, Error> {
        let name = candidate.manifest().name.clone();
        let before = candidate.replaces().map(|old| old.manifest.version.clone());
        if let Some(prompt) = question(&candidate) {
            let answer = this
                .update_in(cx, |_, window, cx| confirm(window, cx, prompt))
                .ok();
            let Some(answer) = answer else {
                return Ok(None);
            };
            if !answer.await.accepted() {
                // Dropping the candidate discards what was unpacked.
                return Ok(None);
            }
        }
        let committed = cx.update(|_, cx| gallery::commit(candidate, cx));
        let Ok(committed) = committed else {
            return Ok(None);
        };
        let extension = committed.await?;
        Ok(Some(Installed {
            name,
            before,
            version: extension.manifest.version.clone(),
            key: extension.dir.display().to_string(),
        }))
    }

    fn announce_installed(done: &Installed, window: &mut Window, cx: &mut App) {
        let text = match &done.before {
            Some(before) if *before != done.version => {
                format!("Updated {} from {before} to {}.", done.name, done.version)
            }
            Some(_) => format!("Reinstalled {} {}.", done.name, done.version),
            None => format!("Installed {} {}.", done.name, done.version),
        };
        let key = done.key.clone();
        let note = Toast::success(text).action("Show", ButtonKind::Secondary, move |_, cx| {
            let key = key.clone();
            if let Some(this) = crate::windows::last_used(cx) {
                this.update(cx, |this, window, cx| {
                    this.open_extension_page(&key, window, cx);
                });
            }
        });
        window.push_notification(note.fading(), cx);
    }

    /// Updates every extension that has a newer version, one after the other.
    pub(super) fn update_all(window: &mut Window, cx: &mut Context<Self>) {
        let updates = gallery::state(cx)
            .map(|browse| browse.updates.clone())
            .unwrap_or_default();
        cx.spawn_in(window, async move |this, cx| {
            let mut done = 0_usize;
            for update in updates {
                let target = gallery::Target::from(&update);
                let Ok(prepared) = cx.update(|_, cx| gallery::install(target, cx)) else {
                    return;
                };
                let outcome = match prepared.await {
                    Ok(candidate) => Self::approve_and_commit(&this, candidate, cx).await,
                    Err(error) => Err(error),
                };
                match outcome {
                    Ok(Some(_)) => done += 1,
                    Ok(None) | Err(Error::Cancelled) => {}
                    Err(error) => {
                        let _ = this.update_in(cx, |_, window, cx| {
                            alert(window, cx, failure_title(&error), &error.to_string());
                        });
                    }
                }
            }
            let _ = this.update_in(cx, |_, window, cx| {
                let text = match done {
                    0 => "Nothing was updated.".to_owned(),
                    1 => "Updated 1 extension.".to_owned(),
                    count => format!("Updated {count} extensions."),
                };
                window.push_notification(Toast::info(text).fading(), cx);
            });
        })
        .detach();
    }

    /// Reads the registries again, and says how many updates there are.
    pub(super) fn check_extension_updates(window: &mut Window, cx: &mut Context<Self>) {
        let checked = gallery::check_updates(cx);
        cx.spawn_in(window, async move |_, cx| {
            checked.await;
            let _ = cx.update(|window, cx| {
                let text = match gallery::update_count(cx) {
                    0 => "Every extension is up to date.".to_owned(),
                    1 => "1 extension has an update.".to_owned(),
                    count => format!("{count} extensions have an update."),
                };
                window.push_notification(Toast::info(text).fading(), cx);
            });
        })
        .detach();
    }

    /// Asks before going back to the version an update replaced, and does it.
    pub(super) fn confirm_rollback(id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(extension) = extensions::installed_extension(id, cx) else {
            return;
        };
        let Some(page) = gallery::installed_page(id, &extension.manifest.version, cx) else {
            return;
        };
        let Some(previous) = page.previous else {
            return;
        };
        let name = extension.manifest.name.clone();
        let auto = extensions::auto_update_enabled(id, cx);
        let id = id.to_owned();
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Go back to {name} {previous}?"))
                .kind(Kind::Info)
                .message(format!(
                    "{name} {} is kept, so you can return to it the same way.",
                    extension.manifest.version
                ))
                .primary("Go Back"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.accepted() {
                return;
            }
            let Ok(restored) = cx.update(|_, cx| gallery::rollback(extension, cx)) else {
                return;
            };
            let restored = restored.await;
            let _ = this.update_in(cx, |_, window, cx| match restored {
                Ok(restored) => {
                    // Updating itself would take the version that was just left straight back.
                    extensions::set_auto_update(&id, false, cx);
                    let mut text = format!("{name} is at {}.", restored.manifest.version);
                    if auto {
                        text.push_str(" It no longer updates itself.");
                    }
                    window.push_notification(Toast::info(text).fading(), cx);
                }
                Err(error) => alert(
                    window,
                    cx,
                    "The extension was not rolled back",
                    &error.to_string(),
                ),
            });
        })
        .detach();
    }

    /// Switches whether the installed extension with this id updates itself.
    pub(super) fn toggle_auto_update(id: &str, cx: &mut Context<Self>) {
        let on = !extensions::auto_update_enabled(id, cx);
        extensions::set_auto_update(id, on, cx);
        gallery::announce(cx);
    }

    /// Stops the download of the extension with this id.
    pub(super) fn cancel_install(id: &str, cx: &mut Context<Self>) {
        if let Some(busy) = gallery::state(cx).and_then(|browse| browse.busy.get(id)) {
            busy.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// What an install did, for the note that says so.
struct Installed {
    name: String,
    before: Option<String>,
    version: String,
    key: String,
}
