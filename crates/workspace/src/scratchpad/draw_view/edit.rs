//! What is done with what is picked, as commands: copying and pasting, duplicating, deleting,
//! moving in the stack and by a step, changing a setting, and writing the drawing as a picture.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vireo_scratchpad::{Element, ImageStore, Ink, Order, Palette, Prop, Pt, Shape, Tool, pick};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Hsla, Rgba, WeakEntity, Window,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::toast::Toast;

use super::{
    BringForward, BringToFront, CopyPicked, CutPicked, DeleteSelected, DrawEvent, DrawView,
    Duplicate, GroupPicked, Paste, SelectAll, SendBackward, SendToBack, UngroupPicked,
};
use crate::scratchpad::canvas::ink_color;
use vireo_ui::gpui::component::ActiveTheme as _;

/// What a copy puts on the clipboard, as text: the elements, and where the pictures among them
/// are kept, so that another drawing can take them in.
#[derive(Serialize, Deserialize)]
struct Clip {
    /// Tells this from any other JSON on the clipboard.
    vireo_drawing: u32,
    /// The folder of the pictures of the drawing the elements are from.
    images: Option<PathBuf>,
    elements: Vec<Element>,
}

/// How far a duplicate is put from what it is a copy of, in canvas units.
const DUPLICATE_OFFSET: f32 = 20.0;
/// How far an arrow key moves what is picked, and with shift, in canvas units.
pub(super) const NUDGE: (f32, f32) = (1.0, 10.0);
/// How much of a pasted text is kept, in characters.
const MOST_TEXT: usize = 4000;

impl DrawView {
    /// Deletes the picked elements, as one step that can be undone.
    pub(super) fn delete_selected(
        &mut self,
        _: &DeleteSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_empty() {
            return;
        }
        let picked = std::mem::take(&mut self.selected);
        self.board.remove(&picked);
        self.changed(cx);
    }

    /// Puts the picked elements on the clipboard.
    pub(super) fn copy(&mut self, _: &CopyPicked, _: &mut Window, cx: &mut Context<Self>) {
        let picked = self.picked();
        let elements: Vec<Element> = self
            .board
            .elements()
            .iter()
            .filter(|element| picked.contains(&element.key))
            .map(|element| (**element).clone())
            .collect();
        if elements.is_empty() {
            return;
        }
        let clip = Clip {
            vireo_drawing: 1,
            images: self.images.as_ref().map(|store| store.dir().to_path_buf()),
            elements,
        };
        if let Ok(text) = serde_json::to_string(&clip) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Moves the picked elements to the clipboard.
    pub(super) fn cut(&mut self, _: &CutPicked, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&CopyPicked, window, cx);
        self.delete_selected(&DeleteSelected, window, cx);
    }

    /// Puts copies of the picked elements beside them, and picks the copies.
    pub(super) fn duplicate(&mut self, _: &Duplicate, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        self.selected = self
            .board
            .duplicate(&self.selected, [DUPLICATE_OFFSET, DUPLICATE_OFFSET]);
        self.changed(cx);
    }

    /// Puts what is picked in a group, which is then picked, moved, turned and deleted as one.
    pub(super) fn group_picked(&mut self, _: &GroupPicked, _: &mut Window, cx: &mut Context<Self>) {
        if self.board.group(&self.selected).is_some() {
            self.entered = None;
            self.changed(cx);
        }
    }

    /// Takes apart the groups that what is picked is all of.
    pub(super) fn ungroup_picked(
        &mut self,
        _: &UngroupPicked,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board.ungroup(&self.selected) > 0 {
            self.entered = None;
            self.changed(cx);
        }
    }

    /// Whether what is picked can be put in a group, and whether it holds one to take apart.
    pub(super) fn grouping(&self) -> (bool, bool) {
        let groups = self.board.groups();
        (
            self.selected.len() > 1,
            !groups.whole(&self.selected).is_empty(),
        )
    }

    /// Puts what the clipboard holds on the canvas: elements that were copied, pictures, or
    /// text, where the pointer is, or in the middle of what is visible.
    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            Self::nothing_to_paste(window, cx);
            return;
        };
        let text = item.text();
        if let Some(clip) = text
            .as_deref()
            .and_then(|text| serde_json::from_str::<Clip>(text).ok())
            && clip.vireo_drawing > 0
        {
            self.paste_elements(clip, window, cx);
            return;
        }
        let has_picture = item.entries().iter().any(|entry| {
            matches!(
                entry,
                ClipboardEntry::Image(_) | ClipboardEntry::ExternalPaths(_)
            )
        });
        if has_picture {
            self.paste_pictures(&item, window, cx);
        } else if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
            let at = self.paste_point();
            let text: String = text.chars().take(MOST_TEXT).collect();
            if let Some(shape) = Shape::text(at, &text, self.style.text_size) {
                let element = self.board.add(shape, &self.style);
                self.tool = Tool::Select;
                self.selected = vec![element.key];
                self.changed(cx);
            }
        } else {
            Self::nothing_to_paste(window, cx);
        }
    }

    fn nothing_to_paste(window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(
            Toast::info(
                "Copy something on the drawing, a picture, or some text, and paste it here.",
            )
            .title("There is nothing on the clipboard to paste"),
            cx,
        );
    }

    /// Where pasted things are put: under the pointer, or in the middle of the canvas.
    fn paste_point(&self) -> Pt {
        let size = self.canvas_size();
        let local = self.pointer.unwrap_or([size[0] / 2.0, size[1] / 2.0]);
        self.view().to_canvas(local)
    }

    /// Puts copied elements on the canvas around the paste point, taking in their pictures.
    fn paste_elements(&mut self, clip: Clip, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.paste_point();
        let files: Vec<String> = clip
            .elements
            .iter()
            .filter_map(|element| match &element.shape {
                Shape::Image { file, .. } => Some(file.clone()),
                _ => None,
            })
            .collect();
        let from = {
            let library = self.library.read(cx);
            clip.images
                .filter(|dir| library.store().is_images_dir(dir))
                .map(ImageStore::new)
        };
        let store = self.images.clone();
        let missing = |store: &Option<ImageStore>| {
            files.iter().any(|file| {
                store
                    .as_ref()
                    .is_none_or(|s| s.path(file).is_none_or(|p| !p.is_file()))
            })
        };
        if !missing(&store) {
            self.put_elements(&clip.elements, at, cx);
            return;
        }
        let elements = clip.elements;
        cx.spawn_in(window, async move |this, cx| {
            let wanted = files.clone();
            cx.background_spawn(async move {
                if let (Some(from), Some(store)) = (from, store) {
                    for file in &wanted {
                        if let Ok(bytes) = from.read(file) {
                            let _ = store.add(&bytes);
                        }
                    }
                }
            })
            .await;
            let _ = this.update(cx, |this, cx| this.put_elements(&elements, at, cx));
        })
        .detach();
    }

    /// Puts copies of `elements` on the canvas with the middle of their box at `at`.
    fn put_elements(&mut self, elements: &[Element], at: Pt, cx: &mut Context<Self>) {
        let bounds = vireo_scratchpad::union(elements.iter().map(Element::bounds));
        let Some((min, max)) = bounds else {
            return;
        };
        let delta = [
            at[0] - f32::midpoint(min[0], max[0]),
            at[1] - f32::midpoint(min[1], max[1]),
        ];
        self.tool = Tool::Select;
        self.selected = self.board.insert_copies(elements, delta);
        self.changed(cx);
    }

    /// Moves what is picked in the stack of elements.
    pub(super) fn order(&mut self, order: Order, cx: &mut Context<Self>) {
        if self.board.reorder(&self.selected, order) {
            self.changed(cx);
        }
    }

    pub(super) fn bring_to_front(
        &mut self,
        _: &BringToFront,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.order(Order::Front, cx);
    }

    pub(super) fn bring_forward(
        &mut self,
        _: &BringForward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.order(Order::Forward, cx);
    }

    pub(super) fn send_backward(
        &mut self,
        _: &SendBackward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.order(Order::Backward, cx);
    }

    pub(super) fn send_to_back(&mut self, _: &SendToBack, _: &mut Window, cx: &mut Context<Self>) {
        self.order(Order::Back, cx);
    }

    /// Moves what is picked by `dx` and `dy` steps, which is what the arrow keys do.
    pub(super) fn nudge(&mut self, dx: f32, dy: f32, far: bool, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        let step = if far { NUDGE.1 } else { NUDGE.0 };
        self.board.translate(&self.selected, [dx * step, dy * step]);
        self.changed(cx);
    }

    /// Changes a setting of what is picked, and of what is drawn next.
    pub(super) fn set_prop(&mut self, prop: Prop, cx: &mut Context<Self>) {
        self.style = self.style.with(prop);
        if !self.selected.is_empty() && self.board.set_prop(&self.selected, prop) > 0 {
            self.changed(cx);
        } else {
            cx.notify();
        }
    }

    /// Turns the grid on or off, which the drawing is opened with again.
    pub(super) fn toggle_grid(&mut self, cx: &mut Context<Self>) {
        self.grid = !self.grid;
        self.board.set_grid(self.grid);
        self.changed(cx);
    }

    /// Writes the drawing, or what is picked of it, as a picture to a file or to the clipboard.
    pub(super) fn export(&mut self, picked_only: bool, copy: bool, cx: &mut Context<Self>) {
        let theme = cx.theme().clone();
        let rgb = |color: Hsla| {
            let Rgba { r, g, b, .. } = color.into();
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a channel is within 0 to 1"
            )]
            let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
            [byte(r), byte(g), byte(b)]
        };
        let palette = Palette {
            background: rgb(theme.background),
            inks: Ink::ALL.map(|ink| rgb(ink_color(ink, &theme))),
            transparent: false,
        };
        let drawing = if picked_only {
            self.board.saved_of(&self.picked())
        } else {
            self.board.saved()
        };
        if drawing.elements.is_empty() {
            return;
        }
        cx.emit(DrawEvent::Export {
            drawing,
            palette,
            images: self.images.clone(),
            copy,
        });
    }
}

impl DrawView {
    /// Picks what is under the pointer, when it is not picked already, and leaves nothing picked
    /// when there is nothing there: what the menu of the canvas is about.
    fn pick_under_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(local) = self.pointer else {
            return;
        };
        let view = self.view();
        let at = view.to_canvas(local);
        match pick(self.board.elements(), at, 6.0 / view.zoom) {
            Some(key) if !self.selected.contains(&key) => self.selected = vec![key],
            Some(_) => {}
            None => self.selected.clear(),
        }
        cx.notify();
    }

    /// The items of the submenu that moves what is picked in the stack.
    fn order_menu(view: WeakEntity<Self>) -> impl Fn(Menu) -> Menu + 'static {
        move |menu: Menu| {
            menu.item(
                MenuItem::new("Bring to Front")
                    .icon(IconName::BringToFront)
                    .keys(vireo_ui::primary("Ctrl+Shift+]"))
                    .on_view(&view, |this, _, cx| this.order(Order::Front, cx)),
            )
            .item(
                MenuItem::new("Bring Forward")
                    .icon(IconName::ChevronUp)
                    .keys(vireo_ui::primary("Ctrl+]"))
                    .on_view(&view, |this, _, cx| this.order(Order::Forward, cx)),
            )
            .item(
                MenuItem::new("Send Backward")
                    .icon(IconName::ChevronDown)
                    .keys(vireo_ui::primary("Ctrl+["))
                    .on_view(&view, |this, _, cx| this.order(Order::Backward, cx)),
            )
            .item(
                MenuItem::new("Send to Back")
                    .icon(IconName::SendToBack)
                    .keys(vireo_ui::primary("Ctrl+Shift+["))
                    .on_view(&view, |this, _, cx| this.order(Order::Back, cx)),
            )
        }
    }

    /// The menu of the canvas, for what is under the pointer: the menu of a chip when there is
    /// one there.
    pub(super) fn canvas_menu(view: &WeakEntity<Self>, window: &Window, cx: &mut App) -> Menu {
        let Some(entity) = view.upgrade() else {
            return Menu::new();
        };
        if let Some(menu) = Self::chip_menu_at(view, window, cx) {
            return menu;
        }
        let (picked, (can_group, can_ungroup)) = entity.update(cx, |this, cx| {
            this.pick_under_pointer(cx);
            (!this.selected.is_empty(), this.grouping())
        });
        let order = Self::order_menu(view.clone());
        Menu::new()
            .item(
                MenuItem::new("Copy")
                    .icon(IconName::Copy)
                    .keys(vireo_ui::primary("Ctrl+C"))
                    .disabled(!picked)
                    .on_view(view, |this, window, cx| this.copy(&CopyPicked, window, cx)),
            )
            .item(
                MenuItem::new("Cut")
                    .icon(IconName::Scissors)
                    .keys(vireo_ui::primary("Ctrl+X"))
                    .disabled(!picked)
                    .on_view(view, |this, window, cx| this.cut(&CutPicked, window, cx)),
            )
            .item(
                MenuItem::new("Paste")
                    .icon(IconName::ClipboardPaste)
                    .keys(vireo_ui::primary("Ctrl+V"))
                    .on_view(view, |this, window, cx| this.paste(&Paste, window, cx)),
            )
            .item(
                MenuItem::new("Duplicate")
                    .icon(IconName::CopyPlus)
                    .keys(vireo_ui::primary("Ctrl+D"))
                    .disabled(!picked)
                    .on_view(view, |this, window, cx| {
                        this.duplicate(&Duplicate, window, cx);
                    }),
            )
            .separator()
            .item(
                MenuItem::new("Group")
                    .icon(IconName::Group)
                    .keys(vireo_ui::primary("Ctrl+G"))
                    .disabled(!can_group)
                    .on_view(view, |this, window, cx| {
                        this.group_picked(&GroupPicked, window, cx);
                    }),
            )
            .item(
                MenuItem::new("Ungroup")
                    .icon(IconName::Ungroup)
                    .keys(vireo_ui::primary("Ctrl+Shift+G"))
                    .disabled(!can_ungroup)
                    .on_view(view, |this, window, cx| {
                        this.ungroup_picked(&UngroupPicked, window, cx);
                    }),
            )
            .when(picked, |menu| {
                menu.item(MenuItem::submenu("Order", order).icon(IconName::Layers))
            })
            .item(
                MenuItem::new("Select All")
                    .keys(vireo_ui::primary("Ctrl+A"))
                    .on_view(view, |this, window, cx| {
                        this.select_all(&SelectAll, window, cx);
                    }),
            )
            .separator()
            .item(
                MenuItem::new("Delete")
                    .icon(IconName::Trash)
                    .keys("Delete")
                    .danger()
                    .disabled(!picked)
                    .on_view(view, |this, window, cx| {
                        this.delete_selected(&DeleteSelected, window, cx);
                    }),
            )
    }
}
