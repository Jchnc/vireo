//! The menus in the title bar: what they show of the window, the commands
//! only they offer, and the logo before them.

use std::rc::Rc;

use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use vireo_ui::gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, IntoElement, KeyDownEvent,
    ModifiersChangedEvent, ParentElement as _, Styled as _, WeakEntity, Window, div,
};
use vireo_ui::menu::{Build, Layout, MenuBar};

use super::Workspace;
use super::sidebar::SidebarView;
use crate::actions::{
    CheckForUpdates, Exit, RestartToUpdate, SaveAll, ShowAbout, ShowUpdate, ToggleAutoSave,
    ToggleMinimap, ToggleStickyScroll,
};
use crate::bottom_tabs::Tab;
use crate::menus::{self, Facts, Mark, Recent, When};
use crate::settings::AutoSave;
use vireo_ui::zoom::zoomed;

/// Side of the logo in the title bar.
const LOGO_SIZE: f32 = 18.0;

/// The width a window needs, at a zoom of one, to show every title of the menu bar beside the
/// history buttons, the name of the folder and the window controls.
const FULL_BAR_FROM: f32 = 700.0;

/// How the menu bar is drawn in a window `width` wide: the titles in a row give way to the one
/// button that opens them when the window is too narrow for the row at the zoom now.
pub(super) fn fitted_layout(wanted: Layout, width: f32) -> Layout {
    layout_at(wanted, width, vireo_ui::zoom::factor())
}

fn layout_at(wanted: Layout, width: f32, zoom: f32) -> Layout {
    if wanted == Layout::Full && width < FULL_BAR_FROM * zoom {
        Layout::Compact
    } else {
        wanted
    }
}

impl Workspace {
    /// The menu bar of the title bar, whose menus show how the window stands each time one opens.
    pub(super) fn new_menu_bar(
        home: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MenuBar> {
        let workspace = cx.weak_entity();
        cx.new(|cx| {
            MenuBar::new(
                menus::titles(),
                move |_, cx| Self::menu_builds(&workspace, cx),
                home,
                window,
                cx,
            )
        })
    }

    fn menu_builds(workspace: &WeakEntity<Self>, cx: &App) -> Vec<Build> {
        workspace
            .upgrade()
            .map(|this| menus::builds(this.read(cx).menu_facts(workspace, cx)))
            .unwrap_or_default()
    }

    /// What the menus need to know of the window to show their commands.
    fn menu_facts(&self, workspace: &WeakEntity<Self>, cx: &App) -> Facts {
        // An extension's view has no entry in the View menu to mark.
        let sidebar = self
            .sidebar
            .visible
            .then_some(match self.sidebar.view {
                SidebarView::Explorer => Some(Mark::Explorer),
                SidebarView::Search => Some(Mark::Search),
                SidebarView::SourceControl => Some(Mark::SourceControl),
                SidebarView::Testing => Some(Mark::Testing),
                SidebarView::Debug => Some(Mark::Debug),
                SidebarView::Bookmarks => Some(Mark::Bookmarks),
                SidebarView::Scratchpad => Some(Mark::Scratchpad),
                SidebarView::Requests => Some(Mark::Requests),
                SidebarView::Remote => Some(Mark::Remote),
                SidebarView::Extensions => Some(Mark::Extensions),
                SidebarView::ExtensionView(_) => None,
            })
            .flatten();
        let panel = self.bottom.and_then(|tab| match tab {
            Tab::Terminal => Some(Mark::Terminal),
            Tab::Problems => Some(Mark::Problems),
            Tab::DebugConsole => Some(Mark::DebugConsole),
            Tab::Extension(_) => None,
        });
        let holding = [
            (self.active_editor().is_some(), When::Editor),
            (
                self.area.groups.focused_group().active_tab().is_some(),
                When::Tab,
            ),
            (!self.projects.is_empty(), When::Folder),
            (
                self.hosts().any(|editor| super::is_dirty(editor, cx)),
                When::Unsaved,
            ),
            (self.task_status().is_some(), When::Task),
            (crate::updates::is_ready(cx), When::Update),
            (self.debug.phase().is_active(), When::Debugging),
            (self.has_remote_folder(), When::Remote),
        ]
        .into_iter()
        .filter_map(|(holds, when)| holds.then_some(when))
        .collect();
        Facts {
            holding,
            settings: self.window_settings.clone(),
            sidebar,
            panel,
            recent: self
                .recent
                .folders()
                .iter()
                .map(|folder| {
                    let (workspace, folder) = (workspace.clone(), folder.path.clone());
                    Recent {
                        folder: folder.clone(),
                        open: Rc::new(move |window, cx| {
                            let folder = folder.clone();
                            workspace
                                .update(cx, |this, cx| this.open_chosen_folder(&folder, window, cx))
                                .ok();
                        }),
                    }
                })
                .collect(),
        }
    }

    /// The mark of the application before the menus: a rounded tile in the accent color.
    pub(super) fn render_logo(cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(zoomed(LOGO_SIZE))
            .rounded(zoomed(5.0))
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .child(Icon::new(IconName::Bird).with_size(zoomed(LOGO_SIZE - 6.0)))
    }

    pub(super) fn save_all(&mut self, _: &SaveAll, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<_> = self
            .hosts()
            .filter(|editor| super::is_dirty(editor, cx))
            .cloned()
            .collect();
        self.save_all_asking_once(dirty, window, cx);
    }

    pub(super) fn toggle_auto_save(
        &mut self,
        _: &ToggleAutoSave,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        let auto_save = &mut self.window_settings.files.auto_save;
        *auto_save = if *auto_save == AutoSave::Off {
            AutoSave::AfterDelay
        } else {
            AutoSave::Off
        };
    }

    pub(super) fn toggle_minimap(
        &mut self,
        _: &ToggleMinimap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_settings.editor.minimap = !self.window_settings.editor.minimap;
        self.apply_view_settings(window, cx);
    }

    pub(super) fn toggle_sticky_scroll(
        &mut self,
        _: &ToggleStickyScroll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_settings.editor.sticky_scroll = !self.window_settings.editor.sticky_scroll;
        self.apply_view_settings(window, cx);
    }

    /// Quits the application: every window closes, each asking about its
    /// unsaved changes first.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn exit(&mut self, _: &Exit, _: &mut Window, cx: &mut Context<Self>) {
        // After this window's update, which the first question needs.
        App::defer(cx, crate::windows::quit);
    }

    /// Asks the feed for a newer version and says what it found.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn check_for_updates(
        &mut self,
        _: &CheckForUpdates,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(updates) = crate::updates::shared(cx) {
            updates.update(cx, |updates, cx| updates.check(true, cx));
        }
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn restart_to_update(
        &mut self,
        _: &RestartToUpdate,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // After this window's update, which the first question needs.
        App::defer(cx, crate::updates::restart_to_update);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn show_update(
        &mut self,
        _: &ShowUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::updates::show_update(window, cx);
    }

    /// Redraws with the news of an update, and says it in the window in use.
    pub(super) fn watch_updates(window: &mut Window, cx: &mut Context<Self>) {
        let Some(updates) = crate::updates::shared(cx) else {
            return;
        };
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&updates, window, |_, _, event, window, cx| {
            if window.is_window_active() {
                crate::updates::announce(event, window, cx);
            }
        })
        .detach();
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn show_about(
        &mut self,
        _: &ShowAbout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = Prompt::new("Vireo")
            .kind(Kind::Info)
            .message(format!(
                "Version {}\nA fast, native code editor.",
                vireo_update::VERSION
            ))
            .without_cancel()
            .primary("OK");
        confirm(window, cx, request).detach();
    }
}

impl Workspace {
    /// Lets the menu bar take Alt with a mnemonic letter, which opens a menu.
    pub(super) fn menu_bar_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Option types letters on a Mac, and the menus are not in the window.
        if crate::native_menu::IS_NATIVE {
            return;
        }
        if self
            .menu_bar
            .update(cx, |bar, cx| bar.key_down(event, window, cx))
        {
            cx.stop_propagation();
        }
    }

    /// Tells the menu bar that Alt is held for a drag, which is no tap on it.
    pub(super) fn menu_bar_alt_used(&mut self, cx: &mut Context<Self>) {
        self.menu_bar.update(cx, MenuBar::use_alt);
    }

    /// Lets the menu bar see Alt pressed and let go on its own.
    pub(super) fn menu_bar_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::native_menu::IS_NATIVE {
            self.menu_bar
                .update(cx, |bar, cx| bar.modifiers_changed(event, window, cx));
        }
        self.file_drag_modifiers_changed(event.modifiers.alt, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_titles_give_way_to_one_button_when_the_window_is_narrow() {
        assert_eq!(layout_at(Layout::Full, 900.0, 1.0), Layout::Full);
        assert_eq!(layout_at(Layout::Full, 640.0, 1.0), Layout::Compact);
    }

    #[test]
    fn the_zoom_makes_the_row_need_more_room() {
        assert_eq!(layout_at(Layout::Full, 900.0, 1.5), Layout::Compact);
        assert_eq!(layout_at(Layout::Full, 1100.0, 1.5), Layout::Full);
    }

    #[test]
    fn a_layout_that_was_asked_for_is_never_widened() {
        assert_eq!(layout_at(Layout::Compact, 2000.0, 1.0), Layout::Compact);
        assert_eq!(layout_at(Layout::Hidden, 300.0, 1.0), Layout::Hidden);
    }
}
