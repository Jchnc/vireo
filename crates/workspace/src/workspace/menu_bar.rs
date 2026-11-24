//! The menus in the title bar: what they show of the window, the commands
//! only they offer, and the logo before them.

use std::rc::Rc;

use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use vireo_ui::gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, IntoElement, KeyDownEvent,
    ModifiersChangedEvent, ParentElement as _, Styled as _, WeakEntity, Window, div, px,
};
use vireo_ui::menu::{Build, MenuBar};

use super::Workspace;
use super::sidebar::SidebarView;
use crate::actions::{Exit, SaveAll, ShowAbout, ToggleAutoSave, ToggleMinimap, ToggleStickyScroll};
use crate::bottom_tabs::Tab;
use crate::menus::{self, Facts, Mark, Recent, When};
use crate::settings::{self, AutoSave};
use vireo_ui::zoom::zoomed;

/// Side of the logo in the title bar.
const LOGO_SIZE: f32 = 18.0;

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
        let sidebar = self.sidebar.visible.then_some(match self.sidebar.view {
            SidebarView::Explorer => Mark::Explorer,
            SidebarView::Search => Mark::Search,
            SidebarView::SourceControl => Mark::SourceControl,
            SidebarView::Testing => Mark::Testing,
        });
        let panel = self.bottom.map(|tab| match tab {
            Tab::Terminal => Mark::Terminal,
            Tab::Problems => Mark::Problems,
        });
        let holding = [
            (self.active_editor().is_some(), When::Editor),
            (
                self.area.groups.focused_group().active_tab().is_some(),
                When::Tab,
            ),
            (self.project.is_some(), When::Folder),
            (
                self.hosts().any(|editor| super::is_dirty(editor, cx)),
                When::Unsaved,
            ),
            (self.task_status().is_some(), When::Task),
        ]
        .into_iter()
        .filter_map(|(holds, when)| holds.then_some(when))
        .collect();
        Facts {
            holding,
            settings: settings::settings(cx),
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
            .rounded(px(5.0))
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
        self.save_all_then(dirty, window, cx, Box::new(|_, _, _| {}));
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn toggle_auto_save(
        &mut self,
        _: &ToggleAutoSave,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = settings::settings(cx);
        settings.files.auto_save = if settings.files.auto_save == AutoSave::Off {
            AutoSave::AfterDelay
        } else {
            AutoSave::Off
        };
        cx.set_global(settings);
    }

    pub(super) fn toggle_minimap(
        &mut self,
        _: &ToggleMinimap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = settings::settings(cx);
        settings.editor.minimap = !settings.editor.minimap;
        cx.set_global(settings);
        self.apply_view_settings(window, cx);
    }

    pub(super) fn toggle_sticky_scroll(
        &mut self,
        _: &ToggleStickyScroll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = settings::settings(cx);
        settings.editor.sticky_scroll = !settings.editor.sticky_scroll;
        cx.set_global(settings);
        self.apply_view_settings(window, cx);
    }

    /// Quits the application: every window closes, each asking about its
    /// unsaved changes first.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn exit(&mut self, _: &Exit, _: &mut Window, cx: &mut Context<Self>) {
        // After this window's update, which the first question needs.
        App::defer(cx, crate::windows::quit);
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
                env!("CARGO_PKG_VERSION")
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
        if self
            .menu_bar
            .update(cx, |bar, cx| bar.key_down(event, window, cx))
        {
            cx.stop_propagation();
        }
    }

    /// Lets the menu bar see Alt pressed and let go on its own.
    pub(super) fn menu_bar_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_bar
            .update(cx, |bar, cx| bar.modifiers_changed(event, window, cx));
    }
}
