//! Pictures on the canvas: pasted from the clipboard, taken from a file, or dropped, kept as
//! files beside the drawing, and read for the screen in the background.

use std::path::PathBuf;
use std::sync::Arc;

use vireo_scratchpad::{DISPLAY_SIDE, MAX_BYTES, Place, Pt, Shape, Style, Tool, first_size};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AppContext as _, ClipboardEntry, ClipboardItem, Context, PathPromptOptions, Pixels, Point,
    Window,
};
use vireo_ui::toast::Toast;

use super::DrawView;
use crate::scratchpad::canvas::{Slot, texture_of};

/// How much of the visible canvas a picture may take when it is first put on it.
const FIRST_SHARE: f32 = 0.6;
/// How far each of several pictures added together is moved from the one before, in canvas
/// units, so that they do not hide each other.
const CASCADE: f32 = 28.0;

/// Where a picture comes from.
enum Source {
    /// The bytes of a picture file, as the clipboard holds them.
    Bytes(Vec<u8>),
    /// A file to read.
    File(PathBuf),
}

/// What taking a picture in made of it.
struct Taken {
    file: String,
    width: u32,
    height: u32,
}

impl DrawView {
    /// Starts reading the pictures on the canvas that have no texture yet, so that they show
    /// as soon as they are read.
    pub(super) fn request_pictures(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.images.clone() else {
            return;
        };
        let files: Vec<String> = self
            .board
            .image_files()
            .into_iter()
            .map(str::to_owned)
            .collect();
        for file in files {
            if !self.pictures.borrow_mut().begin(&file) {
                continue;
            }
            let store = store.clone();
            cx.spawn(async move |this, cx| {
                let name = file.clone();
                let read = cx
                    .background_spawn(async move { store.decode(&name, DISPLAY_SIDE) })
                    .await;
                let slot = match read.ok().and_then(texture_of) {
                    Some(texture) => Slot::Ready(Arc::new(texture)),
                    None => Slot::Failed,
                };
                let _ = this.update(cx, |this, cx| {
                    this.pictures.borrow_mut().finish(&file, slot);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The canvas point under a window position.
    pub(super) fn canvas_point(&self, position: Point<Pixels>) -> Pt {
        self.view().to_canvas(self.local(position))
    }

    /// Puts the picture, or the pictures, that the clipboard holds on the canvas.
    pub(super) fn paste_pictures(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut sources = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => sources.push(Source::Bytes(image.bytes().to_vec())),
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.extend(paths.paths().iter().cloned().map(Source::File));
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if sources.is_empty() {
            window.push_notification(
                Toast::info("Copy a picture, or a picture file, and paste it here.")
                    .title("There is no picture on the clipboard"),
                cx,
            );
            return;
        }
        self.take_pictures(sources, None, window, cx);
    }

    /// Asks for picture files and puts them on the canvas.
    pub(super) fn choose_pictures(window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.take_pictures(
                    paths.into_iter().map(Source::File).collect(),
                    None,
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Puts picture files that were dropped on the canvas, where the pointer is.
    pub(super) fn drop_pictures(
        &mut self,
        paths: &[PathBuf],
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.canvas_point(position);
        let sources = paths.iter().cloned().map(Source::File).collect();
        self.take_pictures(sources, Some(at), window, cx);
    }

    /// Keeps the pictures as files beside the drawing, then puts them on the canvas: around `at`
    /// when it is given, else in the middle of what is visible, picked and ready to be moved.
    fn take_pictures(
        &mut self,
        sources: Vec<Source>,
        at: Option<Pt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.images.clone() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let (taken, failed) = cx
                .background_spawn(async move {
                    let mut taken = Vec::new();
                    let mut failed = 0_usize;
                    for source in sources {
                        let bytes = match source {
                            Source::Bytes(bytes) => Ok(bytes),
                            Source::File(path) => read_picture(&path),
                        };
                        match bytes.and_then(|bytes| store.add(&bytes)) {
                            Ok(added) => taken.push(Taken {
                                file: added.file,
                                width: added.width,
                                height: added.height,
                            }),
                            Err(err) => {
                                tracing::debug!("a picture was not taken: {err}");
                                failed += 1;
                            }
                        }
                    }
                    (taken, failed)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.place_pictures(&taken, at, cx);
                if failed > 0 {
                    window.push_notification(
                        Toast::warning(
                            "PNG, JPEG, GIF, WebP and BMP pictures can be added, up to 64 MB.",
                        )
                        .title(if failed == 1 {
                            "A file was not a picture Vireo can add".to_owned()
                        } else {
                            format!("{failed} files were not pictures Vireo can add")
                        }),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Puts pictures that are kept on the canvas and picks them.
    fn place_pictures(&mut self, taken: &[Taken], at: Option<Pt>, cx: &mut Context<Self>) {
        if taken.is_empty() {
            return;
        }
        let size = self.canvas_size();
        let view = self.view();
        let visible = [size[0] / view.zoom, size[1] / view.zoom];
        let middle = at.unwrap_or_else(|| {
            [
                view.origin[0] + visible[0] / 2.0,
                view.origin[1] + visible[1] / 2.0,
            ]
        });
        let mut picked = Vec::new();
        for (index, one) in taken.iter().enumerate() {
            let extent = first_size((one.width, one.height), visible, FIRST_SHARE);
            #[allow(clippy::cast_precision_loss)]
            let shift = CASCADE * index as f32;
            let top_left = [
                middle[0] - extent[0] / 2.0 + shift,
                middle[1] - extent[1] / 2.0 + shift,
            ];
            // Under everything drawn, so that what is drawn on a picture shows.
            let element = self.board.add_at(
                Shape::image(top_left, extent, &one.file),
                &Style::default(),
                Place::Bottom,
            );
            picked.push(element.key);
        }
        self.tool = Tool::Select;
        self.selected = picked;
        self.changed(cx);
    }
}

/// The bytes of a picture file, which is refused when it is bigger than a picture may be.
fn read_picture(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_BYTES as u64 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the picture is too big",
        ));
    }
    std::fs::read(path)
}
