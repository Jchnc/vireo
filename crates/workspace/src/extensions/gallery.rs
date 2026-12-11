//! What the Browse tab of the Extensions view lists: the registries that were read, the
//! extensions they offer, which of them are installed, which have a newer version, and what is
//! being downloaded.
//!
//! Nothing here runs at startup. The first thing that reads a registry is opening Browse, or the
//! daily check once a few minutes have passed; both fetch away from the interface thread (see
//! [`jobs`]) and the windows are told when there is something new to show.

mod jobs;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};

use vireo_gallery::{Gallery, Index, Listing, Release, Source, Trust, Update, search};
use vireo_ui::gpui::{App, Global};

use super::catalog::{Origin, State};
use super::{Item, items};
use crate::extension_page::PageData;

pub(crate) use jobs::{
    Target, announce, check_updates, commit, forget, icon, install, readme, refresh, rollback,
    schedule_checks,
};

/// The prefix of the key of a page that shows an extension that is not installed.
pub(crate) const PAGE_PREFIX: &str = "registry:";

/// A registry that was read.
pub(crate) struct Registry {
    pub source: Source,
    /// What it calls itself, or its address.
    pub name: String,
    pub index: Index,
    /// Whether the server could not be reached and this is the copy of an earlier visit.
    pub offline: bool,
}

/// Why a registry is not listed.
#[derive(Debug, Clone)]
pub(crate) struct Problem {
    /// The address, as it is in the settings.
    pub registry: String,
    pub message: String,
}

/// Where reading the registries stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Nothing was read yet.
    Idle,
    Loading,
    Ready,
}

/// What an extension that is being installed is doing.
#[derive(Clone)]
pub(crate) struct Busy {
    pub step: Step,
    /// Bytes of the package that have arrived, and how many it has.
    pub progress: Arc<(AtomicU64, AtomicU64)>,
    /// Set to stop the download.
    pub cancel: Arc<AtomicBool>,
}

/// The part of an install that is under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Downloading,
    Installing,
}

/// The gallery of the application.
pub(crate) struct Browse {
    runtime: Option<Arc<Gallery>>,
    pub registries: Vec<Registry>,
    pub phase: Phase,
    pub problems: Vec<Problem>,
    pub updates: Vec<Update>,
    pub busy: HashMap<String, Busy>,
    /// The addresses of the settings the registries were read from, to read them again when the
    /// settings list others.
    pub read_from: String,
}

impl Global for Browse {}

impl Browse {
    fn new() -> Self {
        let runtime = store_root()
            .zip(super::extensions_dir())
            .map(|(store, extensions)| Arc::new(Gallery::new(store, extensions)));
        Self {
            runtime,
            registries: Vec::new(),
            phase: Phase::Idle,
            problems: Vec::new(),
            updates: Vec::new(),
            busy: HashMap::new(),
            read_from: String::new(),
        }
    }
}

/// Looks at the registry at `address`, as the settings write it, and tells what it offers. A copy
/// fetched less than `fresh_for` ago is used without asking the server. Blocks: call it away from
/// the interface thread.
pub(crate) fn probe_address(
    address: &str,
    fresh_for: std::time::Duration,
) -> Result<vireo_gallery::Probe, String> {
    let location = vireo_gallery::Location::parse(address).map_err(|error| error.to_string())?;
    let root = store_root().ok_or("There is no configuration folder to keep a cache in.")?;
    let client = vireo_gallery::Client::new(vireo_gallery::Store::new(root).cache_dir());
    vireo_gallery::probe(&client, &location, fresh_for).map_err(|error| error.to_string())
}

/// Where the gallery keeps its record of installs, its cache and the versions that updates replaced.
pub(crate) fn store_root() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("gallery"))
}

/// The gallery of the application, made when something first needs it.
fn state_mut(cx: &mut App) -> &mut Browse {
    if !cx.has_global::<Browse>() {
        cx.set_global(Browse::new());
    }
    cx.global_mut::<Browse>()
}

/// The gallery as it is, without making it.
pub(crate) fn state(cx: &App) -> Option<&Browse> {
    cx.try_global::<Browse>()
}

/// How many installed extensions have a newer version in a registry.
pub(crate) fn update_count(cx: &App) -> usize {
    state(cx).map_or(0, |browse| browse.updates.len())
}

/// The installed extensions that came from the extensions folder, as id and version.
pub(crate) fn installed_versions(cx: &App) -> Vec<(String, String)> {
    items(cx)
        .into_iter()
        .filter(|item| item.origin == Origin::Installed && item.is_loaded())
        .filter_map(|item| item.version.map(|version| (item.id, version)))
        .collect()
}

/// An extension a registry offers, as the list shows it.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub listing: Listing,
    /// The version the list offers: the newest this Vireo can run.
    pub release: Release,
    pub source: Source,
    /// The name of the registry.
    pub registry: String,
    /// How the publisher vouches for the release; `None` when its signature is wrong.
    pub trust: Option<Trust>,
    /// The version that is installed.
    pub installed: Option<String>,
    /// Whether `release` is newer than what is installed.
    pub update: bool,
}

impl Entry {
    pub(crate) fn id(&self) -> &str {
        &self.listing.id
    }

    /// The permissions the release asks for, as sentences for people.
    pub(crate) fn permission_lines(&self) -> Vec<(String, String)> {
        let mut lines: Vec<(String, String)> = self
            .release
            .known_permissions()
            .into_iter()
            .map(|permission| {
                (
                    permission.name().to_owned(),
                    permission.describe().to_owned(),
                )
            })
            .collect();
        lines.extend(self.release.unknown_permissions().into_iter().map(|name| {
            (
                name.to_owned(),
                "Something this version of Vireo does not know.".to_owned(),
            )
        }));
        lines
    }
}

/// What each registry offers that this Vireo can run, one release for each id: the newest, and
/// the one of the registry listed first when two have the same.
fn offered<'a>(
    browse: &'a Browse,
    vireo: &vireo_update::Version,
    only: Option<&str>,
) -> Vec<(&'a Registry, &'a Listing, &'a Release)> {
    let mut best: Vec<(&Registry, &Listing, &Release)> = Vec::new();
    for registry in &browse.registries {
        for listing in &registry.index.listings {
            if only.is_some_and(|id| id != listing.id) {
                continue;
            }
            let Some(release) = listing.latest(vireo) else {
                continue;
            };
            match best.iter().position(|(_, seen, _)| seen.id == listing.id) {
                Some(at) if is_newer(&release.version, &best[at].2.version) => {
                    best[at] = (registry, listing, release);
                }
                Some(_) => {}
                None => best.push((registry, listing, release)),
            }
        }
    }
    best
}

/// The entry of `release`, with how it stands against what is installed.
fn entry_from(
    (registry, listing, release): (&Registry, &Listing, &Release),
    installed: &[(String, String)],
) -> Entry {
    let have = installed
        .iter()
        .find(|(id, _)| *id == listing.id)
        .map(|(_, version)| version.clone());
    Entry {
        update: have
            .as_deref()
            .is_some_and(|have| is_newer(&release.version, have)),
        installed: have,
        trust: vireo_gallery::trust::verify(listing, release)
            .ok()
            .map(|trust| {
                if matches!(registry.source, Source::Starters) {
                    Trust::Bundled
                } else {
                    trust
                }
            }),
        listing: listing.clone(),
        release: release.clone(),
        source: registry.source.clone(),
        registry: registry.name.clone(),
    }
}

/// The extensions of the registries that answer `query` and are filed under `category`, best
/// first. An extension that several registries list comes from the one with the newest version.
pub(crate) fn entries(query: &str, category: Option<&str>, cx: &App) -> Vec<Entry> {
    let Some(browse) = state(cx) else {
        return Vec::new();
    };
    let installed = installed_versions(cx);
    let all: Vec<Entry> = offered(browse, &vireo_update::current_version(), None)
        .into_iter()
        .map(|offer| entry_from(offer, &installed))
        .collect();
    search::rank(&all, |entry| &entry.listing, query, category)
        .into_iter()
        .map(|at| all[at].clone())
        .collect()
}

/// Whether `version` is newer than `have`, both as versions.
fn is_newer(version: &str, have: &str) -> bool {
    version
        .parse::<vireo_update::Version>()
        .ok()
        .zip(have.parse::<vireo_update::Version>().ok())
        .is_some_and(|(version, have)| version > have)
}

/// The categories the registries file their extensions under, with how many each has.
pub(crate) fn categories(cx: &App) -> Vec<(String, usize)> {
    state(cx).map_or_else(Vec::new, |browse| {
        search::categories(
            browse
                .registries
                .iter()
                .flat_map(|registry| registry.index.listings.iter()),
        )
    })
}

/// The folder key of the installed extension with this id.
pub(crate) fn installed_key(id: &str, cx: &App) -> Option<String> {
    items(cx)
        .into_iter()
        .find(|item| item.id == id && item.origin == Origin::Installed)
        .map(|item| item.key)
}

/// The entry for the extension with this id.
pub(crate) fn entry_of(id: &str, cx: &App) -> Option<Entry> {
    let browse = state(cx)?;
    let offer = offered(browse, &vireo_update::current_version(), Some(id))
        .into_iter()
        .next()?;
    Some(entry_from(offer, &installed_versions(cx)))
}

/// What the page of an extension that came from a registry adds to what an installed extension's
/// page shows: where it stands, how it is vouched for, and what can be done to it.
#[derive(Debug, Clone)]
pub(crate) struct GalleryPage {
    pub id: String,
    /// The installed version, if it is installed.
    pub installed: Option<String>,
    /// The version an update would install.
    pub update: Option<String>,
    /// The version a rollback would go back to.
    pub previous: Option<String>,
    pub trust: Option<Trust>,
    pub publisher: String,
    pub registry: String,
    pub busy: Option<BusyText>,
    pub versions: Vec<VersionLine>,
    pub notes: Option<String>,
    pub auto_update: bool,
    pub size: u64,
    pub links: Vec<(&'static str, String)>,
    pub license: Option<String>,
    /// Set when the installed version was withdrawn by its publisher, with their reason.
    pub installed_withdrawn: Option<Withdrawn>,
}

/// A version its publisher withdrew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Withdrawn {
    /// Why, in a sentence, when the publisher said.
    pub reason: Option<String>,
}

/// What an install shows while it runs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BusyText {
    pub text: String,
    /// How much of the download has arrived, from 0 to 1, when it is known.
    pub fraction: Option<f32>,
}

/// One version in the list of an extension's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VersionLine {
    pub version: String,
    pub date: Option<String>,
    pub installed: bool,
    /// Set for a version the publisher withdrew, with the reason they gave.
    pub withdrawn: Option<Withdrawn>,
}

/// How an install that is under way is worded, for a row.
pub(crate) fn busy_label(busy: &Busy) -> String {
    busy_text(busy).text
}

/// How an install that is under way is described.
fn busy_text(busy: &Busy) -> BusyText {
    use std::sync::atomic::Ordering::Relaxed;
    match busy.step {
        Step::Installing => BusyText {
            text: "Installing…".to_owned(),
            fraction: None,
        },
        Step::Downloading => {
            let (received, total) = (busy.progress.0.load(Relaxed), busy.progress.1.load(Relaxed));
            let fraction = (total > 0).then(|| {
                let permille =
                    u16::try_from(received.min(total).saturating_mul(1000) / total).unwrap_or(1000);
                f32::from(permille) / 1000.0
            });
            BusyText {
                text: fraction.map_or_else(
                    || "Downloading…".to_owned(),
                    |fraction| format!("Downloading {:.0}%", fraction * 100.0),
                ),
                fraction,
            }
        }
    }
}

/// What the registries say about the installed extension `id`, for its page: the update it can
/// have, the version a rollback returns to and whether it updates itself. `None` when no
/// registry lists it and there is nothing to return to.
pub(crate) fn installed_page(id: &str, version: &str, cx: &App) -> Option<GalleryPage> {
    let entry = entry_of(id, cx);
    // A version kept for a rollback is only offered while its folder is still there.
    let previous = store_root().and_then(|root| {
        let store = vireo_gallery::Store::new(root);
        let record = store.ledger().get(id).cloned()?;
        store
            .previous_dir(id)
            .is_dir()
            .then_some(record.previous)
            .flatten()
    });
    if entry.is_none() && previous.is_none() {
        return None;
    }
    let mut page = entry.as_ref().map_or_else(
        || GalleryPage {
            id: id.to_owned(),
            installed: Some(version.to_owned()),
            update: None,
            previous: None,
            trust: None,
            publisher: String::new(),
            registry: String::new(),
            busy: None,
            versions: Vec::new(),
            notes: None,
            auto_update: false,
            size: 0,
            links: Vec::new(),
            license: None,
            installed_withdrawn: None,
        },
        |entry| page_of(entry, cx),
    );
    page.installed = Some(version.to_owned());
    page.previous = previous;
    // How it was vouched for when it was installed counts, not what the registry says now, but
    // only for the version that was installed then: a record of another version says nothing
    // of the one that is here.
    if let Some(record) = store_root()
        .and_then(|root| vireo_gallery::Store::new(root).ledger().get(id).cloned())
        .filter(|record| record.version == version)
    {
        page.trust = Some(Trust::from(record.vouched));
    }
    page.auto_update = super::auto_update_enabled(id, cx);
    Some(page)
}

/// Whether `link` is an `http` or `https` address with a host.
fn is_web_link(link: &str) -> bool {
    url::Url::parse(link)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

fn page_of(entry: &Entry, cx: &App) -> GalleryPage {
    let listing = &entry.listing;
    let installed = entry.installed.clone();
    // The registry is not trusted with where a click leads: only a web address is kept, since
    // anything else would be handed to whatever program the system has for its scheme.
    let links = [
        ("Website", &listing.homepage),
        ("Source", &listing.repository),
    ]
    .into_iter()
    .filter_map(|(label, link)| Some((label, link.as_ref().filter(|link| is_web_link(link))?)))
    .map(|(label, link)| (label, link.clone()))
    .collect();
    GalleryPage {
        id: listing.id.clone(),
        update: entry.update.then(|| entry.release.version.clone()),
        installed: installed.clone(),
        previous: None,
        trust: entry.trust.clone(),
        publisher: listing.publisher.name.clone(),
        registry: entry.registry.clone(),
        busy: state(cx)
            .and_then(|browse| browse.busy.get(&listing.id))
            .map(busy_text),
        versions: listing
            .newest_first()
            .into_iter()
            .map(|release| VersionLine {
                version: release.version.clone(),
                date: release.date.clone(),
                installed: installed.as_deref() == Some(release.version.as_str()),
                withdrawn: withdrawn(release),
            })
            .collect(),
        notes: entry.release.notes.clone(),
        auto_update: super::auto_update_enabled(&listing.id, cx),
        size: entry.release.size,
        links,
        license: listing.license.clone(),
        installed_withdrawn: installed
            .as_deref()
            .and_then(|version| listing.release(version))
            .and_then(withdrawn),
    }
}

/// What the publisher said of `release` when they withdrew it; `None` while it is offered.
fn withdrawn(release: &Release) -> Option<Withdrawn> {
    release.yanked.then(|| Withdrawn {
        reason: release
            .yank_reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned),
    })
}

/// What the page of an extension that is listed in a registry shows. When the extension is
/// installed, its own page is the one shown (see [`super::page_data`]).
pub(crate) fn page_data(id: &str, cx: &App) -> Option<PageData> {
    let entry = entry_of(id, cx)?;
    let item = Item {
        key: format!("{PAGE_PREFIX}{id}"),
        id: id.to_owned(),
        name: entry.listing.name.clone(),
        version: Some(entry.release.version.clone()),
        description: Some(entry.listing.description.clone()),
        origin: Origin::Installed,
        state: State::Idle,
        enabled: true,
        locked: false,
        note: None,
        dir: PathBuf::new(),
        loaded: false,
        search: String::new(),
    };
    Some(PageData {
        item,
        dir: PathBuf::new(),
        authors: vec![entry.listing.publisher.name.clone()],
        activation: Vec::new(),
        groups: Vec::new(),
        permissions: entry.permission_lines(),
        cost: None,
        gallery: Some(page_of(&entry, cx)),
        about: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_web_address_is_kept_as_a_link() {
        assert!(is_web_link("https://example.com/vireo"));
        assert!(is_web_link("http://localhost:8080"));
        for link in [
            "file:///etc/passwd",
            "ms-msdt:/id PCWDiagnostic",
            "mailto:me@example.com",
            "javascript:alert(1)",
            "https:",
            "https://",
            "example.com",
            "",
        ] {
            assert!(!is_web_link(link), "{link}");
        }
    }

    #[test]
    fn a_withdrawn_release_says_why() {
        let mut release = Release {
            version: "1.0.0".to_owned(),
            url: "x.vireoext".to_owned(),
            sha256: "ab".repeat(32),
            size: 1,
            signature: None,
            api: 1,
            min_vireo: None,
            permissions: Vec::new(),
            date: None,
            notes: None,
            yanked: false,
            yank_reason: None,
        };
        assert_eq!(withdrawn(&release), None);
        release.yanked = true;
        assert_eq!(withdrawn(&release), Some(Withdrawn { reason: None }));
        release.yank_reason = Some("  Deletes files.  ".to_owned());
        assert_eq!(
            withdrawn(&release),
            Some(Withdrawn {
                reason: Some("Deletes files.".to_owned())
            })
        );
    }

    #[test]
    fn newer_means_a_higher_version_not_a_later_string() {
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.9.0", "1.10.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("not", "1.0.0"));
        assert!(is_newer("1.0.0", "1.0.0-beta.1"));
    }
}
