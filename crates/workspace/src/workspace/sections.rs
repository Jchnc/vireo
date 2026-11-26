//! The views of the sidebar that show one section for each folder of the
//! window: the explorer, Source Control and the Test Explorer.
//!
//! A window with one folder shows the view as it always was. With several,
//! every folder gets a section under a header with its name and a hint of
//! where it is, which folds away, can be dragged to another place and has a
//! menu of its own.

use std::path::{Path, PathBuf};

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled, Window,
    div, px,
};
use vireo_ui::list::{Disclosure, ListRow};
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::zoom::zoomed;

use super::Workspace;
use super::project::ProjectSource;
use super::sidebar::SidebarView;
use super::welcome::display_path;
use crate::actions::AddFolderToWorkspace;
use crate::drag::{DragChip, DraggedRoot};
use crate::project_panel;

/// How much of a folder's path its header shows.
const HINT_WIDTH: usize = 40;

/// The smallest height an open section keeps, so that a crowded sidebar still
/// shows the start of every tree.
const SECTION_MIN_HEIGHT: f32 = 96.0;

impl Workspace {
    /// The body of `view`, which has a section for each folder.
    pub(super) fn render_sections(
        &mut self,
        view: SidebarView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.projects.len() == 1 {
            return self.section_body(0, view, cx);
        }
        let names = self.folder_names();
        let mut sections = Vec::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let project = &self.projects[index];
            let collapsed = project.collapsed.contains(&view);
            // A folder with no repository, or no tests, has a line to say so, which needs no more
            // room than that.
            let compact = match view {
                SidebarView::SourceControl => !project.scm.panel.read(cx).has_repository(),
                SidebarView::Testing => {
                    !matches!(project.source, ProjectSource::Local)
                        || project.tests.panel.read(cx).is_vacant()
                }
                _ => false,
            };
            let body = (!collapsed).then(|| self.section_body(index, view, cx));
            sections.push(self.render_section(index, name, view, body, compact, cx));
        }
        v_flex().size_full().children(sections).into_any_element()
    }

    /// What the section of the folder at `index` holds in `view`.
    fn section_body(
        &mut self,
        index: usize,
        view: SidebarView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = &self.projects[index];
        match view {
            SidebarView::Explorer => project.panel.clone().into_any_element(),
            SidebarView::SourceControl => project.scm.panel.clone().into_any_element(),
            SidebarView::Testing => self.render_testing_of(index, cx),
            SidebarView::Search
            | SidebarView::Debug
            | SidebarView::Bookmarks
            | SidebarView::Scratchpad
            | SidebarView::Requests => div().into_any_element(),
        }
    }

    /// One section: its header, and the body below it unless it is folded away.
    fn render_section(
        &self,
        index: usize,
        name: &str,
        view: SidebarView,
        body: Option<AnyElement>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let project = &self.projects[index];
        let root = project.root.clone();
        let open = body.is_some();
        let home = vireo_platform::home_dir();
        let hint = display_path(&root, home.as_deref(), HINT_WIDTH);
        let actions = match view {
            SidebarView::Explorer => project_panel::section_buttons(&project.panel, cx),
            _ => Vec::new(),
        };
        let header = ListRow::new(("section", index))
            .w_full()
            .disclosure(if open {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .icon(if open {
                Lucide::FolderOpen
            } else {
                Lucide::FolderClosed
            })
            .label(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(name.to_owned()),
            )
            .detail(hint)
            .actions(actions)
            .on_click({
                let root = root.clone();
                cx.listener(move |this, _, _, cx| {
                    this.focused_root = Some(root.clone());
                    this.toggle_folder_section(&root, view, cx);
                })
            })
            .on_drag(
                DraggedRoot {
                    root: root.clone(),
                    name: name.to_owned().into(),
                },
                |dragged, _, _, cx| cx.new(|_| DragChip::new(dragged.name.clone())),
            )
            .drag_over::<DraggedRoot>({
                let highlight = theme.list_active;
                move |style, _, _, _| style.bg(highlight)
            })
            .on_drop({
                let onto = root.clone();
                cx.listener(move |this, dragged: &DraggedRoot, window, cx| {
                    this.move_folder(&dragged.root, &onto, window, cx);
                })
            })
            .context_menu({
                let workspace = cx.weak_entity();
                let (names, roots_now) = (
                    self.folder_names(),
                    self.projects
                        .iter()
                        .map(|project| project.root.clone())
                        .collect::<Vec<_>>(),
                );
                let root = root.clone();
                move |_, _| section_menu(&workspace, &root, index, &names, &roots_now)
            });

        let focus_on_press = {
            let root = root.clone();
            cx.listener(move |this, _, _, _| this.focused_root = Some(root.clone()))
        };
        v_flex()
            .id(("folder-section", index))
            .w_full()
            .min_w_0()
            .when(open && !compact, |el| {
                el.flex_1().min_h(zoomed(SECTION_MIN_HEIGHT))
            })
            .when(open && compact, Styled::flex_none)
            .when(index > 0, |el| {
                el.border_t_1().border_color(theme.sidebar_border)
            })
            .on_mouse_down(MouseButton::Left, focus_on_press)
            .child(h_flex().w_full().flex_none().px_1().py_0p5().child(header))
            .when_some(body, |el, body| {
                el.child(div().flex_1().min_h(px(0.0)).overflow_hidden().child(body))
            })
            .into_any_element()
    }
}

/// The menu of a section's header: adding and removing folders, moving this
/// one, and what the system can do with it.
fn section_menu(
    workspace: &vireo_ui::gpui::WeakEntity<Workspace>,
    root: &Path,
    index: usize,
    names: &[String],
    roots_now: &[PathBuf],
) -> Menu {
    let mover = |label: &'static str, icon: Lucide, to: Option<usize>| {
        let target = to.and_then(|to| roots_now.get(to).cloned());
        let moving = root.to_path_buf();
        MenuItem::new(label)
            .icon(icon)
            .disabled(target.is_none())
            .on_view(workspace, move |this, window, cx| {
                if let Some(onto) = &target {
                    this.move_folder(&moving, onto, window, cx);
                }
            })
    };
    let removing = root.to_path_buf();
    let revealing = root.to_path_buf();
    let copying = root.to_path_buf();
    Menu::new()
        .item(
            MenuItem::new("Remove Folder from Workspace")
                .icon(Lucide::FolderMinus)
                .on_view(workspace, move |this, window, cx| {
                    this.remove_folder(&removing, window, cx);
                }),
        )
        .item(
            MenuItem::action("Add Folder to Workspace…", AddFolderToWorkspace)
                .icon(Lucide::FolderPlus),
        )
        .separator()
        .item(mover("Move Up", Lucide::ArrowUp, index.checked_sub(1)))
        .item(mover(
            "Move Down",
            Lucide::ArrowDown,
            (index + 1 < names.len()).then_some(index + 1),
        ))
        .separator()
        .item(
            MenuItem::new(reveal_label())
                .icon(Lucide::FolderOpen)
                .disabled(vireo_remote::is_remote_path(root))
                .on_click(move |_, cx| cx.reveal_path(&revealing)),
        )
        .item(MenuItem::new("Copy Path").icon(Lucide::Copy).on_click(
            move |_: &mut Window, cx: &mut App| {
                cx.write_to_clipboard(ClipboardItem::new_string(copying.display().to_string()));
            },
        ))
}

/// What the system's file manager is called, for the item that shows a folder in it.
fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(windows) {
        "Reveal in File Explorer"
    } else {
        "Reveal in File Manager"
    }
}
