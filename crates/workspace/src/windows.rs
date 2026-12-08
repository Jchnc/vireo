//! The windows of the application: which are open, what each has open,
//! which was used last, and the ways to open, find and close them.
//!
//! Every window has a workspace of its own. What the application shares
//! (the settings, themes, key bindings and the list of recent folders)
//! lives in globals, so this list is the only place that knows about more
//! than one window. Each workspace reports what it has open here, and the
//! sessions written for the next start are made from that.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Result;
use vireo_platform::instance::WindowChoice;
use vireo_ui::gpui::base::Root;
use vireo_ui::gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Global, Pixels, Point, WeakEntity,
    Window, WindowBounds, WindowHandle, WindowId, WindowOptions, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, window_background};

use crate::session::{Session, Sessions};
use crate::settings::{self, OpenFolders};
use crate::workspace::{Start, Workspace};
use crate::workspace_file::is_workspace_file;

/// How far each window opens from the one before it.
const CASCADE_STEP: f32 = 32.0;
/// How many windows cascade before they start again at the centre.
const CASCADE_LENGTH: usize = 6;

/// A window of the list and what it last reported.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry<H> {
    pub handle: H,
    pub session: Session,
    /// What the window is called when listed, such as the folder's name.
    pub label: String,
    /// Whether the window has nothing open, so a folder can take its place.
    pub blank: bool,
}

/// The windows in the order they were opened, and the order they were used.
#[derive(Debug, Clone)]
pub(crate) struct Roster<H> {
    entries: Vec<Entry<H>>,
    /// The windows, the one used last first.
    recent: Vec<H>,
}

impl<H> Default for Roster<H> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            recent: Vec::new(),
        }
    }
}

impl<H: Clone + PartialEq> Roster<H> {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Adds a window with nothing open yet; it counts as the one used last.
    pub(crate) fn add(&mut self, handle: H) {
        if self.entries.iter().any(|entry| entry.handle == handle) {
            return;
        }
        self.recent.insert(0, handle.clone());
        self.entries.push(Entry {
            handle,
            session: Session::default(),
            label: String::new(),
            blank: true,
        });
    }

    /// Takes a window off the list; whether it was on it.
    pub(crate) fn remove(&mut self, handle: &H) -> bool {
        self.recent.retain(|other| other != handle);
        let before = self.entries.len();
        self.entries.retain(|entry| entry.handle != *handle);
        self.entries.len() != before
    }

    /// Records what `handle` has open now.
    pub(crate) fn report(&mut self, handle: &H, session: Session, label: String, blank: bool) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.handle == *handle)
        {
            entry.session = session;
            entry.label = label;
            entry.blank = blank;
        }
    }

    /// Notes that `handle` was used just now.
    pub(crate) fn activated(&mut self, handle: &H) {
        if self.recent.first() == Some(handle) || !self.recent.contains(handle) {
            return;
        }
        self.recent.retain(|other| other != handle);
        self.recent.insert(0, handle.clone());
    }

    /// The window used last.
    pub(crate) fn last_used(&self) -> Option<&H> {
        self.recent.first()
    }

    /// The window that has `folder` open.
    pub(crate) fn showing(&self, folder: &Path) -> Option<&H> {
        self.entries
            .iter()
            .find(|entry| entry.session.is_only(folder))
            .map(|entry| &entry.handle)
    }

    /// The window that has the workspace file `file` open.
    pub(crate) fn showing_workspace(&self, file: &Path) -> Option<&H> {
        self.entries
            .iter()
            .find(|entry| entry.session.workspace.as_deref() == Some(file))
            .map(|entry| &entry.handle)
    }

    /// The window whose folder holds `file`; the innermost folder when
    /// windows have folders inside one another.
    pub(crate) fn holding(&self, file: &Path) -> Option<&H> {
        self.entries
            .iter()
            .flat_map(|entry| {
                entry
                    .session
                    .folders()
                    .filter(|folder| file.starts_with(folder))
                    .map(|folder| (folder.components().count(), &entry.handle))
            })
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, handle)| handle)
    }

    /// The window with nothing open that was used last, which a folder can
    /// take over.
    pub(crate) fn blank(&self) -> Option<&H> {
        self.recent.iter().find(|handle| {
            self.entries
                .iter()
                .any(|entry| entry.blank && entry.handle == **handle)
        })
    }

    /// The windows, the one used last first, for choosing among them.
    pub(crate) fn by_use(&self) -> impl Iterator<Item = &Entry<H>> {
        self.recent
            .iter()
            .filter_map(|handle| self.entries.iter().find(|entry| entry.handle == *handle))
    }

    /// The handles in the order the windows were opened.
    pub(crate) fn handles(&self) -> Vec<H> {
        self.entries
            .iter()
            .map(|entry| entry.handle.clone())
            .collect()
    }

    /// What the windows have open, for the next start.
    pub(crate) fn sessions(&self) -> Sessions {
        Sessions {
            windows: self
                .entries
                .iter()
                .map(|entry| entry.session.clone())
                .collect(),
        }
    }
}

/// A window and the workspace in it.
#[derive(Clone)]
pub(crate) struct Target {
    pub window: AnyWindowHandle,
    pub workspace: WeakEntity<Workspace>,
}

impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        self.window.window_id() == other.window.window_id()
    }
}

impl Target {
    /// Runs `then` on the workspace in its window; `None` when the window
    /// is gone, or is the one being updated now.
    pub(crate) fn update<R>(
        &self,
        cx: &mut App,
        then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> Option<R> {
        self.window
            .update(cx, |_, window, cx| {
                self.workspace
                    .update(cx, |workspace, cx| then(workspace, window, cx))
                    .ok()
            })
            .ok()
            .flatten()
    }

    /// Brings the window to the front.
    pub(crate) fn activate(&self, cx: &mut App) {
        let _ = self
            .window
            .update(cx, |_, window, _| window.activate_window());
    }

    /// Whether the window is the one with the id.
    fn is(&self, id: WindowId) -> bool {
        self.window.window_id() == id
    }
}

impl Roster<Target> {
    /// The target of the window with `id`.
    fn of_window(&self, id: WindowId) -> Option<Target> {
        self.entries
            .iter()
            .find(|entry| entry.handle.is(id))
            .map(|entry| entry.handle.clone())
    }
}

/// The list of windows, shared by all of them.
#[derive(Clone, Default)]
struct Windows(Rc<RefCell<Roster<Target>>>);

impl Global for Windows {}

/// Starts the list; call once at startup.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    // A window that goes away without being closed from the window itself.
    cx.on_window_closed(|cx, id| {
        roster(cx, |roster| {
            if let Some(gone) = roster.of_window(id) {
                roster.remove(&gone);
            }
        });
    })
    .detach();
}

fn roster<R>(cx: &App, then: impl FnOnce(&mut Roster<Target>) -> R) -> R {
    let windows = cx.global::<Windows>().clone();
    let mut roster = windows.0.borrow_mut();
    then(&mut roster)
}

/// Adds the window of `workspace` to the list.
pub(crate) fn register(window: AnyWindowHandle, workspace: WeakEntity<Workspace>, cx: &App) {
    roster(cx, |roster| roster.add(Target { window, workspace }));
}

/// Notes that the window was used just now.
pub(crate) fn activated(window: AnyWindowHandle, cx: &App) {
    roster(cx, |roster| {
        if let Some(target) = roster.of_window(window.window_id()) {
            roster.activated(&target);
        }
    });
}

/// Records what a window has open and writes the sessions of all of them.
pub(crate) fn report(
    window: AnyWindowHandle,
    session: Session,
    label: String,
    blank: bool,
    cx: &App,
) {
    let sessions = roster(cx, |roster| {
        let found = roster.of_window(window.window_id())?;
        roster.report(&found, session, label, blank);
        Some(roster.sessions())
    });
    if let Some(sessions) = sessions {
        sessions.save();
    }
}

/// Whether closing a window of the application, of which `open` are open, leaves its session to
/// be brought back at the next start: only the last window does, since closing it ends the
/// application, which reopens it. Any other is forgotten, and with it what it held that was
/// not written to a file.
fn is_reopened(open: usize) -> bool {
    open < 2
}

/// Whether what a window holds is brought back at the next start if it is closed now.
pub(crate) fn reopened_on_close(cx: &App) -> bool {
    is_reopened(count(cx))
}

/// Takes a window that is being closed off the list, so the next start
/// does not bring it back. The last window stays: closing it ends the
/// application, which reopens it.
pub(crate) fn closing(window: AnyWindowHandle, cx: &App) {
    let sessions = roster(cx, |roster| {
        if is_reopened(roster.len()) {
            return None;
        }
        let found = roster.of_window(window.window_id())?;
        roster.remove(&found);
        Some(roster.sessions())
    });
    if let Some(sessions) = sessions {
        sessions.save();
    }
}

/// The window used last, and the workspace in it.
pub(crate) fn last_used(cx: &App) -> Option<Target> {
    roster(cx, |roster| roster.last_used().cloned())
}

/// How many windows are open.
pub(crate) fn count(cx: &App) -> usize {
    roster(cx, |roster| roster.len())
}

/// The windows open, the one used last first: id, label and folder.
pub(crate) fn listing(cx: &App) -> Vec<(Target, String, Option<PathBuf>)> {
    roster(cx, |roster| {
        roster
            .by_use()
            .map(|entry| {
                (
                    entry.handle.clone(),
                    entry.label.clone(),
                    entry
                        .session
                        .workspace
                        .clone()
                        .or_else(|| entry.session.folder.clone()),
                )
            })
            .collect()
    })
}

/// The windows in the order they were opened.
pub(crate) fn all(cx: &App) -> Vec<Target> {
    roster(cx, |roster| roster.handles())
}

/// The bounds a window opens with: centered, and a step further for each
/// window already open so that they do not hide one another.
fn next_bounds(cx: &App) -> Bounds<Pixels> {
    let open = count(cx);
    let mut bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
    let steps = u8::try_from(open % CASCADE_LENGTH).unwrap_or_default();
    let step = px(CASCADE_STEP * f32::from(steps));
    bounds.origin = Point::new(bounds.origin.x + step, bounds.origin.y + step);
    bounds
}

/// Opens a window.
pub(crate) fn open_window(start: Start, cx: &mut App) -> Result<WindowHandle<Root>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(next_bounds(cx))),
        window_min_size: Some(size(px(vireo_ui::MIN_WINDOW_WIDTH), px(320.0))),
        window_background: window_background(cx.vireo_theme()),
        app_id: Some("vireo".to_owned()),
        ..vireo_ui::title_bar::window_options()
    };
    let window = cx.open_window(options, move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(start, window, cx));
        cx.new(|cx| Root::new(workspace, window, cx))
    })?;
    Ok(window)
}

/// Opens the windows of a start of the application: the one asked for, or
/// the ones the last run left open, or an empty one when there are none.
/// Returns the first, for timing the start.
pub fn open_startup_windows(path: Option<PathBuf>, cx: &mut App) -> Result<WindowHandle<Root>> {
    if let Some(path) = path {
        return open_window(Start::Path(path), cx);
    }
    let sessions = if settings::settings(cx).window.restore_session {
        Sessions::load().windows
    } else {
        Vec::new()
    };
    let mut windows = sessions
        .into_iter()
        .map(|session| open_window(Start::Restored(Box::new(session)), cx));
    let Some(first) = windows.next() else {
        return open_window(Start::Blank, cx);
    };
    for other in windows {
        if let Err(err) = other {
            tracing::warn!("a window of the last session did not open: {err:#}");
        }
    }
    first
}

/// Opens an empty window.
pub(crate) fn open_blank(cx: &mut App) {
    if let Err(err) = open_window(Start::Blank, cx) {
        tracing::error!("cannot open a window: {err:#}");
    }
}

/// Does what a launch of Vireo asked of the running instance, in the window `window` says:
/// brings forward the window that has a folder open already, and puts any other folder where
/// File > Open Folder would, in place of the folder of the window used last or, as the settings
/// say, in a new window. A file opens in the window whose folder holds it or else the window
/// used last, and with nothing to open the window used last comes forward. Only the first
/// folder follows `window` and the settings: each of the others gets a window of its own.
pub fn open_requested(paths: Vec<PathBuf>, window: WindowChoice, cx: &mut App) {
    if paths.is_empty() {
        match last_used(cx) {
            Some(target) => target.activate(cx),
            None => open_blank(cx),
        }
        return;
    }
    let mut folders = 0;
    for path in paths {
        if path.is_dir() || is_workspace_file(&path) {
            let choice = if folders == 0 {
                window
            } else {
                WindowChoice::New
            };
            folders += 1;
            open_folder_anywhere(path, choice, cx);
        } else {
            open_file_anywhere(path, window, cx);
        }
    }
}

/// Opens the file `path` as a tab where it belongs, or in a window of its own when `window`
/// asks for a new one.
fn open_file_anywhere(path: PathBuf, window: WindowChoice, cx: &mut App) {
    let target = (window != WindowChoice::New)
        .then(|| {
            roster(cx, |roster| {
                roster
                    .holding(&normalized(path.clone()))
                    .or_else(|| roster.last_used())
                    .cloned()
            })
        })
        .flatten();
    let Some(target) = target else {
        if let Err(err) = open_window(Start::Path(path), cx) {
            tracing::error!("cannot open a window: {err:#}");
        }
        return;
    };
    let opening = path.clone();
    target.update(cx, |workspace, window, cx| {
        workspace.open_requested_file(opening, window, cx);
    });
    target.activate(cx);
}

/// Shows each web address of `urls` in a browser tab of the window used last, which comes
/// forward; a window with nothing open is made first when there is none.
pub fn open_urls(urls: Vec<String>, cx: &mut App) {
    if urls.is_empty() {
        return;
    }
    if last_used(cx).is_none() {
        open_blank(cx);
    }
    let Some(target) = last_used(cx) else {
        return;
    };
    target.update(cx, |workspace, window, cx| {
        for url in urls {
            workspace.open_browser(Some(url), window, cx);
        }
    });
    target.activate(cx);
}

/// Where the folder `root` goes when another launch asks for it: see [`route_folder`].
fn open_folder_anywhere(root: PathBuf, window: WindowChoice, cx: &mut App) {
    let root = normalized(root);
    let setting = settings::settings(cx).window.open_folders_in_new_window;
    match roster(cx, |roster| route_folder(roster, &root, window, setting)) {
        FolderRoute::Show(target) => target.activate(cx),
        FolderRoute::Replace(target) => {
            let taken = target.update(cx, |workspace, window, cx| {
                workspace.open_requested_folder(root.clone(), window, cx);
            });
            if taken.is_some() {
                target.activate(cx);
            } else if let Err(err) = open_window(Start::Path(root), cx) {
                tracing::error!("cannot open a window: {err:#}");
            }
        }
        FolderRoute::NewWindow => {
            if let Err(err) = open_window(Start::Path(root), cx) {
                tracing::error!("cannot open a window: {err:#}");
            }
        }
    }
}

/// What becomes of a folder that another launch asks to open.
#[derive(Debug, PartialEq, Eq)]
enum FolderRoute<H> {
    /// A window has it open: that window comes forward.
    Show(H),
    /// The window takes it in place of the folder it has, after asking about what is not saved.
    Replace(H),
    /// A window of its own is opened for it.
    NewWindow,
}

/// Decides where the folder `root` goes. A window that has it open comes forward, whatever else
/// is asked. Otherwise it opens in a new window when `window` asks for one, or when it leaves
/// the decision to the settings and `setting` is on, and then a window with nothing open is
/// used first. In every other case it takes the place of the folder of the window used last,
/// which is what File > Open Folder does.
fn route_folder<H: Clone + PartialEq>(
    roster: &Roster<H>,
    root: &Path,
    window: WindowChoice,
    setting: OpenFolders,
) -> FolderRoute<H> {
    if let Some(open) = showing(roster, root) {
        return FolderRoute::Show(open.clone());
    }
    let in_new_window = match window {
        WindowChoice::New => true,
        WindowChoice::Reuse => false,
        WindowChoice::Settings => setting.in_new_window(),
    };
    let candidate = if in_new_window {
        roster.blank()
    } else {
        roster.last_used()
    };
    candidate.map_or(FolderRoute::NewWindow, |target| {
        FolderRoute::Replace(target.clone())
    })
}

/// Places the folder `root` that the window `here` chose: shows the window
/// that already has it, else opens a new window for it when `in_new_window`
/// says so, and otherwise leaves it to `here`.
pub(crate) fn place_folder(
    root: &Path,
    here: AnyWindowHandle,
    in_new_window: bool,
    cx: &mut App,
) -> Placement {
    let root = normalized(root.to_path_buf());
    if let Some(target) = roster(cx, |roster| showing(roster, &root).cloned()) {
        if target.is(here.window_id()) {
            return Placement::Here(root);
        }
        target.activate(cx);
        return Placement::Shown;
    }
    if !in_new_window {
        return Placement::Here(root);
    }
    if let Err(err) = open_window(Start::Path(root), cx) {
        tracing::error!("cannot open a window: {err:#}");
    }
    Placement::Shown
}

/// The window that has the folder or the workspace file `path` open.
fn showing<'a, H: Clone + PartialEq>(roster: &'a Roster<H>, path: &Path) -> Option<&'a H> {
    if is_workspace_file(path) {
        roster.showing_workspace(path)
    } else {
        roster.showing(path)
    }
}

/// What became of a folder a window chose.
pub(crate) enum Placement {
    /// The window takes it.
    Here(PathBuf),
    /// Another window has it, or a new one was opened.
    Shown,
}

/// The path as the windows know folders by: absolute, with links
/// resolved and without the verbatim prefix of Windows.
pub(crate) fn normalized(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path)
        .map(crate::workspace::strip_verbatim)
        .unwrap_or(path)
}

/// Asks every window to close, in the order they were opened, and quits
/// the application once each has agreed. A window with unsaved files asks
/// first, and answering Cancel stops the quit there. The windows stay on
/// the list so the next start brings them back.
pub(crate) fn quit(cx: &mut App) {
    quit_then(
        cx,
        Rc::new(|cx| {
            crate::persist::flush();
            cx.quit();
        }),
    );
}

/// Like [`quit`], but runs `finish` in place of quitting, once every window
/// has agreed. It decides whether the application ends.
pub(crate) fn quit_then(cx: &mut App, finish: Rc<dyn Fn(&mut App)>) {
    quit_from(all(cx), finish, cx);
}

fn quit_from(mut remaining: Vec<Target>, finish: Rc<dyn Fn(&mut App)>, cx: &mut App) {
    if remaining.is_empty() {
        finish(cx);
        return;
    }
    let next = remaining.remove(0);
    let (after, then) = (remaining.clone(), finish.clone());
    let asked = next.update(cx, move |workspace, window, cx| {
        workspace.confirm_quit(window, cx, Box::new(move |cx| quit_from(after, then, cx)));
    });
    if asked.is_none() {
        // The window is gone already; the others still have a say.
        quit_from(remaining, finish, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(folder: &str) -> Session {
        Session::new(Some(PathBuf::from(folder)), None)
    }

    fn roster_of(windows: &[u32]) -> Roster<u32> {
        let mut roster = Roster::default();
        for window in windows {
            roster.add(*window);
        }
        roster
    }

    fn report(roster: &mut Roster<u32>, window: u32, folder: &str) {
        roster.report(&window, session(folder), folder.to_owned(), false);
    }

    fn route(
        roster: &Roster<u32>,
        folder: &str,
        window: WindowChoice,
        setting: OpenFolders,
    ) -> FolderRoute<u32> {
        route_folder(roster, Path::new(folder), window, setting)
    }

    #[test]
    fn a_folder_replaces_the_one_of_the_window_used_last() {
        let mut roster = roster_of(&[1, 2]);
        report(&mut roster, 1, "/work/api");
        report(&mut roster, 2, "/work/web");
        roster.activated(&1);
        let routed = route(
            &roster,
            "/work/docs",
            WindowChoice::Settings,
            OpenFolders::Default,
        );
        assert_eq!(routed, FolderRoute::Replace(1));
    }

    #[test]
    fn a_folder_that_a_window_has_open_brings_that_window_forward_whatever_is_asked() {
        let mut roster = roster_of(&[1, 2]);
        report(&mut roster, 1, "/work/api");
        report(&mut roster, 2, "/work/web");
        roster.activated(&1);
        for window in [
            WindowChoice::Settings,
            WindowChoice::New,
            WindowChoice::Reuse,
        ] {
            for setting in [OpenFolders::Default, OpenFolders::On] {
                assert_eq!(
                    route(&roster, "/work/web", window, setting),
                    FolderRoute::Show(2),
                    "{window:?} {setting:?}"
                );
            }
        }
    }

    #[test]
    fn the_setting_or_the_flag_opens_a_folder_in_a_new_window_unless_a_window_is_blank() {
        let mut roster = roster_of(&[1]);
        report(&mut roster, 1, "/work/api");
        for (window, setting) in [
            (WindowChoice::Settings, OpenFolders::On),
            (WindowChoice::New, OpenFolders::Default),
            (WindowChoice::New, OpenFolders::On),
        ] {
            assert_eq!(
                route(&roster, "/work/docs", window, setting),
                FolderRoute::NewWindow,
                "{window:?} {setting:?}"
            );
        }
        // A window with nothing open takes the folder first, as it always did.
        roster.add(2);
        assert_eq!(
            route(
                &roster,
                "/work/docs",
                WindowChoice::New,
                OpenFolders::Default
            ),
            FolderRoute::Replace(2)
        );
    }

    #[test]
    fn reusing_the_window_wins_over_the_setting() {
        let mut roster = roster_of(&[1, 2]);
        report(&mut roster, 1, "/work/api");
        report(&mut roster, 2, "/work/web");
        assert_eq!(
            route(&roster, "/work/docs", WindowChoice::Reuse, OpenFolders::On),
            FolderRoute::Replace(2)
        );
    }

    #[test]
    fn a_folder_with_no_window_open_gets_one() {
        let roster = roster_of(&[]);
        for window in [
            WindowChoice::Settings,
            WindowChoice::New,
            WindowChoice::Reuse,
        ] {
            assert_eq!(
                route(&roster, "/work/api", window, OpenFolders::Default),
                FolderRoute::NewWindow
            );
        }
    }

    #[test]
    fn only_the_last_window_is_brought_back_when_it_closes() {
        assert!(is_reopened(0));
        assert!(is_reopened(1));
        assert!(!is_reopened(2));
        assert!(!is_reopened(5));
    }

    #[test]
    fn a_window_is_listed_once_and_starts_out_blank() {
        let mut roster = roster_of(&[1, 2]);
        roster.add(2);
        assert_eq!(roster.len(), 2);
        assert_eq!(roster.handles(), [1, 2]);
        assert_eq!(roster.blank(), Some(&2));
    }

    #[test]
    fn the_window_used_last_comes_first() {
        let mut roster = roster_of(&[1, 2, 3]);
        assert_eq!(roster.last_used(), Some(&3));
        roster.activated(&1);
        assert_eq!(roster.last_used(), Some(&1));
        let order: Vec<u32> = roster.by_use().map(|entry| entry.handle).collect();
        assert_eq!(order, [1, 3, 2]);
        // A window that is not listed changes nothing.
        roster.activated(&9);
        assert_eq!(roster.last_used(), Some(&1));
        // Opening order does not follow use.
        assert_eq!(roster.handles(), [1, 2, 3]);
    }

    #[test]
    fn removing_a_window_takes_it_out_of_both_orders() {
        let mut roster = roster_of(&[1, 2, 3]);
        assert!(roster.remove(&3));
        assert!(!roster.remove(&3));
        assert_eq!(roster.last_used(), Some(&2));
        assert_eq!(roster.handles(), [1, 2]);
    }

    #[test]
    fn the_window_with_a_folder_is_found_by_it() {
        let mut roster = roster_of(&[1, 2]);
        report(&mut roster, 1, "/work/api");
        report(&mut roster, 2, "/work/web");
        assert_eq!(roster.showing(Path::new("/work/web")), Some(&2));
        assert_eq!(roster.showing(Path::new("/work/api")), Some(&1));
        assert_eq!(roster.showing(Path::new("/work")), None);
    }

    #[test]
    fn a_file_belongs_to_the_window_with_the_innermost_folder_around_it() {
        let mut roster = roster_of(&[1, 2, 3]);
        report(&mut roster, 1, "/work");
        report(&mut roster, 2, "/work/api");
        roster.report(&3, Session::default(), String::new(), true);
        assert_eq!(roster.holding(Path::new("/work/api/src/a.rs")), Some(&2));
        assert_eq!(roster.holding(Path::new("/work/web/b.rs")), Some(&1));
        assert_eq!(roster.holding(Path::new("/elsewhere/c.rs")), None);
        // A folder with a similar name does not hold it.
        assert_eq!(roster.holding(Path::new("/work/apiary/d.rs")), Some(&1));
    }

    fn report_all(roster: &mut Roster<u32>, window: u32, session: Session) {
        roster.report(&window, session, String::new(), false);
    }

    #[test]
    fn a_window_of_several_folders_is_not_the_window_of_its_first() {
        let mut roster = roster_of(&[1, 2]);
        report_all(
            &mut roster,
            1,
            session("/work/api").with_more_folders(vec![PathBuf::from("/work/web")]),
        );
        report(&mut roster, 2, "/work/docs");

        // The folder alone is not shown by the window that has it among others.
        assert_eq!(roster.showing(Path::new("/work/api")), None);
        assert_eq!(roster.showing(Path::new("/work/docs")), Some(&2));
    }

    #[test]
    fn a_workspace_file_is_found_by_the_window_that_has_it_open() {
        let mut roster = roster_of(&[1, 2]);
        let file = PathBuf::from("/work/shop.vireo-workspace");
        report_all(
            &mut roster,
            1,
            session("/work/api").with_workspace(Some(file.clone())),
        );
        report(&mut roster, 2, "/work/web");

        assert_eq!(roster.showing_workspace(&file), Some(&1));
        assert_eq!(
            roster.showing_workspace(Path::new("/work/other.vireo-workspace")),
            None
        );
    }

    #[test]
    fn a_file_belongs_to_the_window_with_the_innermost_of_all_its_folders() {
        let mut roster = roster_of(&[1, 2]);
        report_all(
            &mut roster,
            1,
            session("/work/api").with_more_folders(vec![PathBuf::from("/play/web")]),
        );
        report(&mut roster, 2, "/play");

        assert_eq!(roster.holding(Path::new("/play/web/a.js")), Some(&1));
        assert_eq!(roster.holding(Path::new("/play/other/b.js")), Some(&2));
        assert_eq!(roster.holding(Path::new("/work/api/c.rs")), Some(&1));
    }

    #[test]
    fn a_blank_window_is_one_that_has_nothing_open() {
        let mut roster = roster_of(&[1, 2, 3]);
        report(&mut roster, 1, "/work/api");
        roster.report(&2, Session::default(), String::new(), true);
        // Window 3 was opened last and is blank too: it was used last.
        assert_eq!(roster.blank(), Some(&3));
        report(&mut roster, 3, "/work/web");
        assert_eq!(roster.blank(), Some(&2));
        report(&mut roster, 2, "/play");
        assert_eq!(roster.blank(), None);
    }

    #[test]
    fn the_sessions_follow_the_order_the_windows_were_opened() {
        let mut roster = roster_of(&[1, 2]);
        report(&mut roster, 1, "/work/api");
        report(&mut roster, 2, "/work/web");
        roster.activated(&1);
        let folders: Vec<_> = roster
            .sessions()
            .windows
            .into_iter()
            .map(|session| session.folder)
            .collect();
        assert_eq!(
            folders,
            [
                Some(PathBuf::from("/work/api")),
                Some(PathBuf::from("/work/web"))
            ]
        );
    }

    #[test]
    fn a_report_of_a_window_that_is_not_listed_is_ignored() {
        let mut roster = roster_of(&[1]);
        report(&mut roster, 7, "/work/api");
        assert_eq!(roster.showing(Path::new("/work/api")), None);
        assert_eq!(roster.len(), 1);
    }
}
