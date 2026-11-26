//! A drawing in a tab of its own: the canvas, and the strip of tools above it.
//!
//! Besides what is drawn with the pen and the shapes, the canvas holds pictures, which are
//! pasted, taken from a file or dropped, and which can be picked with the select tool, moved,
//! resized and deleted like anything else on it.

mod images;
mod paint;
mod select;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vireo_scratchpad::{
    Board, FileRef, ImageStore, Ink, ItemRef, MAX_ZOOM, MIN_ZOOM, Palette, Pt, STROKE_WIDTH, Saved,
    Shape, Tool, View, finish_stroke, resized_box,
};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, CursorStyle, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, Render, Rgba, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, actions, canvas, div, px,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::tip::Tipped;
use vireo_ui::zoom::zoomed;

use self::paint::{CanvasPaint, Shown};
use super::canvas::{Pictures, Tessellations, ink_color, preview};
use super::library::Library;
use super::ref_field::{Ask, Candidate, RefField};
use super::ref_text;
use super::tracker::RefTracker;

const KEY_CONTEXT: &str = "DrawView";
/// How long the drawing waits for a pause in the drawing before it is written.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// How far the eraser reaches, in pixels.
const ERASER_RADIUS: f32 = 9.0;
/// How much a step of the zoom buttons or keys zooms.
const ZOOM_STEP: f32 = 1.25;
/// The room left around a drawing that is fitted to the window, in pixels.
const FIT_MARGIN: f32 = 48.0;
/// How many pixels of scrolling zoom the canvas by a factor of e.
const SCROLL_ZOOM: f32 = 240.0;
/// What a line of scrolling counts for, in pixels.
const LINE: f32 = 20.0;
/// How wide the tab has to be for the tools to fit on one line, at a zoom of one.
const ONE_LINE_WIDTH: f32 = 920.0;

actions!(
    draw_view,
    [
        Undo,
        Redo,
        UseSelect,
        UsePen,
        UseRectangle,
        UseEllipse,
        UseArrow,
        UseText,
        UseEraser,
        UseHand,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ZoomActual,
        DeleteSelected,
        ClearSelection,
        SelectAll,
        PasteImage,
    ]
);

/// Registers the keys of a drawing. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    // The letters would reach the box a text is typed in, which is why it is left out.
    let context = Some("DrawView && !Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-y", Redo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-v", PasteImage, context),
        KeyBinding::new("delete", DeleteSelected, context),
        KeyBinding::new("backspace", DeleteSelected, context),
        KeyBinding::new("escape", ClearSelection, context),
        KeyBinding::new("v", UseSelect, context),
        KeyBinding::new("p", UsePen, context),
        KeyBinding::new("r", UseRectangle, context),
        KeyBinding::new("o", UseEllipse, context),
        KeyBinding::new("a", UseArrow, context),
        KeyBinding::new("t", UseText, context),
        KeyBinding::new("e", UseEraser, context),
        KeyBinding::new("h", UseHand, context),
        KeyBinding::new("=", ZoomIn, context),
        KeyBinding::new("+", ZoomIn, context),
        KeyBinding::new("-", ZoomOut, context),
        KeyBinding::new("f", ZoomFit, context),
        KeyBinding::new("0", ZoomActual, context),
    ]);
}

/// What the drawing asks of the window.
pub(crate) enum DrawEvent {
    /// Save the drawing as a PNG.
    Export {
        drawing: Saved,
        palette: Palette,
        /// Where the drawing's pictures are kept, to draw them into the PNG.
        images: Option<ImageStore>,
    },
    /// Show a place a text of the drawing holds as a chip, beside the others when `beside`.
    OpenRef { link: FileRef, beside: bool },
    /// The menu of an `@` typed in the text being written is wanted; answer with
    /// [`DrawView::offer`].
    Ask(Ask),
}

impl EventEmitter<DrawEvent> for DrawView {}

/// What the pointer is doing.
enum Gesture {
    Idle,
    /// Drawing a freehand line through these canvas points.
    Pen(Vec<Pt>),
    /// Dragging out a shape from one canvas point to another.
    Shape {
        tool: Tool,
        from: Pt,
        to: Pt,
    },
    Erasing,
    /// Moving the canvas; where the pointer was last, in window pixels.
    Panning(Pt),
    /// Dragging a box around elements to pick them, which adds to `base`.
    Marquee {
        from: Pt,
        to: Pt,
        base: Vec<u64>,
    },
    /// Moving what is picked, which has gone `delta` from where the pointer went down at `from`.
    Moving {
        from: Pt,
        delta: Pt,
    },
    /// Dragging the corner `grip` of the picture `id`, which has the box `min`–`max`, to `to`.
    Resizing {
        id: u64,
        min: Pt,
        max: Pt,
        grip: Pt,
        to: Pt,
        keep_ratio: bool,
    },
}

impl Gesture {
    /// Whether the select tool is dragging something.
    fn is_select(&self) -> bool {
        matches!(
            self,
            Self::Marquee { .. } | Self::Moving { .. } | Self::Resizing { .. }
        )
    }
}

pub(crate) struct DrawView {
    item: ItemRef,
    file: PathBuf,
    library: Entity<Library>,
    board: Board,
    title: Entity<InputState>,
    tool: Tool,
    ink: Ink,
    gesture: Gesture,
    /// The elements that are picked, by name.
    selected: Vec<u64>,
    tessellations: Rc<RefCell<Tessellations>>,
    /// The textures of the pictures on the canvas.
    pictures: Rc<RefCell<Pictures>>,
    /// Where the drawing's pictures are kept.
    images: Option<ImageStore>,
    /// Where the canvas is in the window, found as it is painted.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where the pointer is over the canvas, for the eraser's ring.
    pointer: Option<Pt>,
    /// How the pointer reshapes a picture it is over a corner of.
    grip: Option<CursorStyle>,
    /// The text being typed and where it goes.
    text: RefField,
    text_at: Option<Pt>,
    /// The folder of the project the drawing belongs to, which its references are kept inside of.
    home: Option<PathBuf>,
    /// What is known of the files the references point at.
    tracker: Entity<RefTracker>,
    save: Option<Task<()>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for DrawView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DrawView {
    pub(crate) fn new(
        item: ItemRef,
        file: PathBuf,
        board: Board,
        (library, tracker): (Entity<Library>, Entity<RefTracker>),
        home: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Untitled drawing");
            state.set_value(board.title().to_owned(), window, cx);
            state
        });
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Text"));
        let subscriptions = vec![
            cx.subscribe_in(&title, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.board.set_title(&text);
                    this.changed(cx);
                }
            }),
            cx.subscribe_in(
                &text,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } if this.text.just_taken() => {}
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.commit_text(window, cx);
                    }
                    InputEvent::Change => {
                        if let Some(ask) = this.text.changed(cx) {
                            cx.emit(DrawEvent::Ask(ask));
                        }
                        cx.notify();
                    }
                    InputEvent::Focus => {}
                },
            ),
        ];
        let images = library.read(cx).store().images(&item);
        Self {
            item,
            file,
            library,
            board,
            title,
            tool: Tool::Pen,
            ink: Ink::Ink,
            gesture: Gesture::Idle,
            selected: Vec::new(),
            tessellations: Rc::default(),
            pictures: Rc::default(),
            images,
            bounds: Rc::default(),
            pointer: None,
            grip: None,
            text: RefField::new(text),
            text_at: None,
            home,
            tracker,
            save: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// What the tab is called.
    pub(crate) fn title(&self) -> SharedString {
        if self.board.title().is_empty() {
            "Drawing".into()
        } else {
            self.board.title().to_owned().into()
        }
    }

    /// Puts the cursor in the title, for a drawing that was just made.
    pub(crate) fn focus_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.title.update(cx, |input, cx| input.focus(window, cx));
    }

    /// The drawing changed: tells the library and writes the file once the drawing pauses.
    fn changed(&mut self, cx: &mut Context<Self>) {
        let title = self.board.title().to_owned();
        let item = self.item.clone();
        self.library
            .update(cx, |library, cx| library.patch(&item, &title, None, cx));
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |this, _| this.write());
        }));
        cx.notify();
    }

    fn write(&mut self) {
        self.save = None;
        let drawing = self.board.saved();
        crate::persist::write(self.file.clone(), move || drawing.to_bytes());
    }

    /// Writes what is still waiting for the drawing to pause.
    pub(crate) fn flush(&mut self) {
        if self.save.is_some() {
            self.write();
        }
    }

    fn view(&self) -> View {
        self.board.view()
    }

    /// Where the window's pointer is over the canvas, in pixels from its corner.
    fn local(&self, position: Point<Pixels>) -> Pt {
        let origin = self.bounds.get().origin;
        [
            (position.x - origin.x).as_f32(),
            (position.y - origin.y).as_f32(),
        ]
    }

    fn canvas_size(&self) -> Pt {
        let size = self.bounds.get().size;
        [size.width.as_f32(), size.height.as_f32()]
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.board.set_view(view);
        self.changed(cx);
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let size = self.canvas_size();
        let mut view = self.view();
        view.zoom_at([size[0] / 2.0, size[1] / 2.0], factor);
        self.set_view(view, cx);
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        let view = match self.board.bounds() {
            Some((min, max)) => View::fit(min, max, self.canvas_size(), FIT_MARGIN),
            None => View::default(),
        };
        self.set_view(view, cx);
    }

    fn actual_size(&mut self, cx: &mut Context<Self>) {
        let size = self.canvas_size();
        let mut view = self.view();
        view.zoom_at([size[0] / 2.0, size[1] / 2.0], 1.0 / view.zoom);
        self.set_view(view, cx);
    }

    fn use_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_text(window, cx);
        if tool != Tool::Select {
            self.selected.clear();
        }
        self.grip = None;
        self.tool = tool;
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.board.undo() {
            self.keep_picked_that_remain();
            self.changed(cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.board.redo() {
            self.keep_picked_that_remain();
            self.changed(cx);
        }
    }

    // --- The pointer --------------------------------------------------------

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.commit_text(window, cx);
        let local = self.local(event.position);
        let at = self.view().to_canvas(local);
        let tool = if event.button == MouseButton::Middle {
            Tool::Hand
        } else {
            self.tool
        };
        if tool == Tool::Select
            && let Some(link) = self.chip_under(local, window, cx)
        {
            cx.emit(DrawEvent::OpenRef {
                link,
                beside: event.modifiers.control,
            });
            return;
        }
        if tool != Tool::Select {
            self.selected.clear();
        }
        self.gesture = match tool {
            Tool::Select => self.press_select(at, event.modifiers.shift),
            Tool::Pen => Gesture::Pen(vec![at]),
            Tool::Rectangle | Tool::Ellipse | Tool::Arrow => Gesture::Shape {
                tool,
                from: at,
                to: at,
            },
            Tool::Text => {
                self.begin_text(at, window, cx);
                Gesture::Idle
            }
            Tool::Eraser => {
                self.board.erase_at(at, ERASER_RADIUS / self.view().zoom);
                Gesture::Erasing
            }
            Tool::Hand => Gesture::Panning(local),
        };
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let local = self.local(event.position);
        self.pointer = Some(local);
        let view = self.view();
        let at = view.to_canvas(local);
        match &mut self.gesture {
            Gesture::Idle => {}
            Gesture::Pen(points) => points.push(at),
            Gesture::Shape { to, .. } => *to = at,
            Gesture::Erasing => {
                self.board.erase_at(at, ERASER_RADIUS / view.zoom);
            }
            Gesture::Panning(last) => {
                let mut view = view;
                view.pan([local[0] - last[0], local[1] - last[1]]);
                *last = local;
                self.board.set_view(view);
            }
            Gesture::Marquee { .. } | Gesture::Moving { .. } | Gesture::Resizing { .. } => {
                self.drag_select(at, event.modifiers.shift);
            }
        }
        if self.tool == Tool::Select && matches!(self.gesture, Gesture::Idle) {
            let grip = self.grip_cursor(at);
            if grip != self.grip {
                self.grip = grip;
                cx.notify();
            }
        }
        if !matches!(self.gesture, Gesture::Idle) || self.tool == Tool::Eraser {
            cx.notify();
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let gesture = std::mem::replace(&mut self.gesture, Gesture::Idle);
        if gesture.is_select() {
            self.finish_select(gesture, cx);
            return;
        }
        let shape = match gesture {
            Gesture::Pen(raw) => Some(Shape::Stroke {
                points: finish_stroke(&raw, self.view().zoom),
            }),
            Gesture::Shape { tool, from, to } => shape_of(tool, from, to),
            Gesture::Erasing => {
                self.board.finish_erase();
                self.changed(cx);
                return;
            }
            Gesture::Panning(_) => {
                self.changed(cx);
                return;
            }
            _ => return,
        };
        if let Some(shape) = shape {
            self.board.add(shape, self.ink, STROKE_WIDTH);
            self.changed(cx);
        }
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(LINE));
        let (dx, dy) = (delta.x.as_f32(), delta.y.as_f32());
        let mut view = self.view();
        if event.modifiers.control || event.modifiers.platform {
            let local = self.local(event.position);
            view.zoom_at(local, (dy / SCROLL_ZOOM).exp());
        } else if event.modifiers.shift {
            view.pan([dy, dx]);
        } else {
            view.pan([dx, dy]);
        }
        self.set_view(view, cx);
    }

    // --- Text ---------------------------------------------------------------

    /// The folder of the project the drawing belongs to, which its references are kept inside of.
    pub(crate) fn home(&self) -> Option<&std::path::Path> {
        self.home.as_deref()
    }

    /// Shows the menu the window made for what the text being typed asked.
    pub(crate) fn offer(&mut self, ask: &Ask, items: Vec<Candidate>, cx: &mut Context<Self>) {
        self.text.offer(ask, items);
        cx.notify();
    }

    /// The reference whose chip is under the point `local` of the canvas, in a text of the
    /// drawing.
    fn chip_under(&self, local: Pt, window: &Window, cx: &App) -> Option<FileRef> {
        let view = self.view();
        let theme = cx.theme();
        self.board
            .elements()
            .iter()
            .rev()
            .find_map(|element| match &element.shape {
                Shape::Text { at, text, size } if text.contains(vireo_scratchpad::SCHEME) => {
                    let origin = view.to_screen(*at);
                    let font = px(size * view.zoom);
                    let laid = ref_text::lay_out(window, cx, text, font, theme.foreground);
                    let inside =
                        local[1] >= origin[1] && local[1] <= origin[1] + font.as_f32() * 1.3;
                    inside.then(|| ref_text::chip_at(&laid, local[0] - origin[0]))?
                }
                _ => None,
            })
    }

    fn begin_text(&mut self, at: Pt, window: &mut Window, cx: &mut Context<Self>) {
        self.text_at = Some(at);
        self.text.set_text("", window, cx);
        // A box that has not been drawn yet does not take the focus.
        let input = self.text.input().clone();
        window.on_next_frame(move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
    }

    fn commit_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.text_at.take() else {
            return;
        };
        let text = self.text.text(cx);
        self.text.dismiss();
        if let Some(shape) = Shape::text(at, &text) {
            self.board.add(shape, self.ink, STROKE_WIDTH);
            self.changed(cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn cancel_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text_at.take().is_some() {
            self.text.dismiss();
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    // --- Export -------------------------------------------------------------

    fn export(&mut self, cx: &mut Context<Self>) {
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
        };
        cx.emit(DrawEvent::Export {
            drawing: self.board.saved(),
            palette,
            images: self.images.clone(),
        });
    }

    // --- Drawing ------------------------------------------------------------

    /// What the pointer is drawing, as an element that is not in the drawing yet.
    fn live(&self) -> Option<vireo_scratchpad::Element> {
        let shape = match &self.gesture {
            Gesture::Pen(points) => Some(Shape::Stroke {
                points: finish_stroke(points, self.view().zoom),
            }),
            Gesture::Shape { tool, from, to } => shape_of(*tool, *from, *to),
            _ => None,
        }?;
        Some(preview(shape, self.ink))
    }

    fn render_tool(
        &self,
        tool: Tool,
        icon: IconName,
        tip: &'static str,
        keys: &'static str,
        cx: &mut Context<Self>,
    ) -> IconButton {
        IconButton::new(("draw-tool", tool as usize), icon)
            .size(FieldSize::Small)
            .toggled(self.tool == tool)
            .tooltip(tip)
            .shortcut(keys)
            .on_click(cx.listener(move |this, _, window, cx| this.use_tool(tool, window, cx)))
    }

    fn render_inks(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        h_flex()
            .gap_1()
            .items_center()
            .children(Ink::ALL.map(|ink| {
                let selected = self.ink == ink;
                let color = ink_color(ink, &theme);
                let swatch = div()
                    .id(("draw-ink", ink as usize))
                    .flex_none()
                    .size(zoomed(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if selected {
                        color
                    } else {
                        Hsla::transparent_black()
                    })
                    .child(div().size(zoomed(10.0)).rounded_full().bg(color))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ink = ink;
                        cx.notify();
                    }));
                Tipped::new(("draw-ink", ink as usize), ink.label(), swatch)
            }))
    }

    /// The tools that draw, and the colors to draw in.
    fn render_drawing_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        h_flex()
            .flex_none()
            .gap_0p5()
            .items_center()
            .child(self.render_tool(Tool::Select, IconName::MousePointer2, "Select", "V", cx))
            .child(self.render_tool(Tool::Pen, IconName::Pencil, "Pen", "P", cx))
            .child(self.render_tool(Tool::Rectangle, IconName::Square, "Rectangle", "R", cx))
            .child(self.render_tool(Tool::Ellipse, IconName::Circle, "Ellipse", "O", cx))
            .child(self.render_tool(Tool::Arrow, IconName::MoveUpRight, "Arrow", "A", cx))
            .child(self.render_tool(Tool::Text, IconName::Type, "Text", "T", cx))
            .child(self.render_tool(Tool::Eraser, IconName::Eraser, "Eraser", "E", cx))
            .child(self.render_tool(Tool::Hand, IconName::Hand, "Move the Canvas", "H", cx))
    }

    /// Undo and redo, adding a picture and deleting what is picked.
    fn render_edit_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let add = div()
            .id("draw-picture")
            .child(
                IconButton::new("draw-picture-button", IconName::ImagePlus)
                    .size(FieldSize::Small)
                    .tooltip("Add a Picture"),
            )
            .dropdown_menu(move |_, _| picture_menu(&view));
        h_flex()
            .flex_none()
            .gap_0p5()
            .items_center()
            .child(
                IconButton::new("draw-undo", IconName::Undo2)
                    .size(FieldSize::Small)
                    .disabled(!self.board.can_undo())
                    .tooltip("Undo")
                    .shortcut("Ctrl+Z")
                    .on_click(cx.listener(|this, _, window, cx| this.undo(&Undo, window, cx))),
            )
            .child(
                IconButton::new("draw-redo", IconName::Redo2)
                    .size(FieldSize::Small)
                    .disabled(!self.board.can_redo())
                    .tooltip("Redo")
                    .shortcut("Ctrl+Y")
                    .on_click(cx.listener(|this, _, window, cx| this.redo(&Redo, window, cx))),
            )
            .child(add)
            .child(
                IconButton::new("draw-delete", IconName::Trash)
                    .size(FieldSize::Small)
                    .disabled(self.selected.is_empty())
                    .tooltip("Delete What Is Selected")
                    .shortcut("Delete")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.delete_selected(&DeleteSelected, window, cx);
                    })),
            )
    }

    /// Zooming and the picture of the drawing.
    fn render_view_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let percent = format!("{:.0}%", self.view().zoom * 100.0);
        h_flex()
            .flex_none()
            .gap_0p5()
            .items_center()
            .child(
                IconButton::new("draw-zoom-out", IconName::ZoomOut)
                    .size(FieldSize::Small)
                    .disabled(self.view().zoom <= MIN_ZOOM)
                    .tooltip("Zoom Out")
                    .shortcut("-")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / ZOOM_STEP, cx))),
            )
            .child(Tipped::new(
                "draw-zoom-percent",
                "Actual Size",
                div()
                    .id("draw-zoom-percent")
                    .w(zoomed(44.0))
                    .text_center()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .child(percent)
                    .on_click(cx.listener(|this, _, _, cx| this.actual_size(cx))),
            ))
            .child(
                IconButton::new("draw-zoom-in", IconName::ZoomIn)
                    .size(FieldSize::Small)
                    .disabled(self.view().zoom >= MAX_ZOOM)
                    .tooltip("Zoom In")
                    .shortcut("+")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, cx))),
            )
            .child(
                IconButton::new("draw-fit", IconName::Focus)
                    .size(FieldSize::Small)
                    .tooltip("Fit the Drawing")
                    .shortcut("F")
                    .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
            )
            .child(
                IconButton::new("draw-export", IconName::ImageDown)
                    .size(FieldSize::Small)
                    .disabled(self.board.is_empty())
                    .tooltip("Export as PNG…")
                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
            )
    }

    /// The strip of tools: one line, or two when the tab is too narrow for one, the title with
    /// the view tools above and the tools that draw and edit below, so that every tool stays
    /// within reach.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let separator = || {
            div()
                .flex_none()
                .w(px(1.0))
                .h(zoomed(16.0))
                .mx_1()
                .bg(theme.border)
        };
        let width = self.canvas_size()[0];
        let title = TextField::new("draw-title", &self.title).bare(true);
        if width > 0.0 && width < ONE_LINE_WIDTH {
            return v_flex()
                .flex_none()
                .px_3()
                .py_0p5()
                .gap_0p5()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .min_h(zoomed(34.0))
                        .items_center()
                        .gap_0p5()
                        .child(div().flex_1().min_w_0().child(title))
                        .child(self.render_view_tools(cx)),
                )
                .child(
                    h_flex()
                        .min_h(zoomed(34.0))
                        .flex_wrap()
                        .items_center()
                        .gap_x_0p5()
                        .child(self.render_drawing_tools(cx))
                        .child(separator())
                        .child(self.render_inks(cx))
                        // A line that is full wraps here, which a rule would be left at the end of.
                        .child(div().ml_2().child(self.render_edit_tools(cx))),
                )
                .into_any_element();
        }
        h_flex()
            .flex_none()
            .min_h(zoomed(38.0))
            .px_3()
            .items_center()
            .gap_0p5()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().w(zoomed(190.0)).child(title))
            .child(separator())
            .child(self.render_drawing_tools(cx))
            .child(separator())
            .child(self.render_inks(cx))
            .child(separator())
            .child(self.render_edit_tools(cx))
            .child(div().flex_1().min_w(px(8.0)))
            .child(self.render_view_tools(cx))
            .into_any_element()
    }

    /// The box a text is typed in, at the place it will have on the canvas.
    fn render_text_box(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        let view = self.view();
        self.text_at.map(|at| {
            let local = view.to_screen(at);
            let font = (vireo_scratchpad::TEXT_SIZE * view.zoom).max(10.0);
            div()
                .absolute()
                .left(px(local[0]))
                .top(px(local[1]))
                .w(px(220.0))
                .border_b_1()
                .border_color(theme.primary)
                .text_size(px(font))
                .h(px(font * 1.6))
                .child(self.text.render(
                    "draw-text",
                    (&self.tracker, self.home.clone()),
                    px(font),
                    {
                        let view = cx.entity().downgrade();
                        move |link, _, cx| {
                            let _ = view.update(cx, |_, cx| {
                                cx.emit(DrawEvent::OpenRef {
                                    link,
                                    beside: false,
                                });
                            });
                        }
                    },
                    {
                        let view = cx.entity().downgrade();
                        move |index, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.text.pick(index, window, cx);
                                cx.notify();
                            });
                        }
                    },
                    cx,
                ))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if this.text.key(event, window, cx) {
                        cx.stop_propagation();
                        cx.notify();
                    } else if event.keystroke.key == "escape" {
                        this.cancel_text(window, cx);
                    }
                }))
        })
    }

    /// How the pointer looks over the canvas.
    fn cursor(&self) -> CursorStyle {
        match self.tool {
            Tool::Text => CursorStyle::IBeam,
            Tool::Hand if matches!(self.gesture, Gesture::Panning(_)) => CursorStyle::ClosedHand,
            Tool::Hand => CursorStyle::OpenHand,
            Tool::Eraser => CursorStyle::Arrow,
            Tool::Select => match (&self.gesture, self.grip) {
                (Gesture::Resizing { .. } | Gesture::Idle, Some(grip)) => grip,
                _ => CursorStyle::Arrow,
            },
            _ => CursorStyle::Crosshair,
        }
    }

    /// What the canvas shows besides the elements: what is picked, and what is being dragged.
    fn shown(&self) -> Shown {
        let moving = match &self.gesture {
            Gesture::Moving { delta, .. } => {
                Some((self.selected.iter().copied().collect(), *delta))
            }
            _ => None,
        };
        let resizing = match &self.gesture {
            Gesture::Resizing {
                id,
                min,
                max,
                grip,
                to,
                keep_ratio,
            } => {
                let (low, high) = resized_box(*min, *max, *grip, *to, *keep_ratio);
                Some((*id, low, high))
            }
            _ => None,
        };
        let marquee = match &self.gesture {
            Gesture::Marquee { from, to, .. } => Some((*from, *to)),
            _ => None,
        };
        Shown {
            picked: self.selected.clone(),
            moving,
            resizing,
            marquee,
        }
    }

    fn render_canvas(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.request_pictures(cx);
        let theme = cx.theme().clone();
        let measured = Rc::clone(&self.bounds);
        let painted = CanvasPaint {
            elements: self.board.elements().to_vec(),
            view: self.view(),
            live: self.live(),
            tessellations: Rc::clone(&self.tessellations),
            pictures: Rc::clone(&self.pictures),
            shown: self.shown(),
            ring: (self.tool == Tool::Eraser)
                .then_some(self.pointer)
                .flatten()
                .map(|at| (at, theme.muted_foreground)),
        };
        let accent = theme.primary;
        div()
            .id("draw-canvas")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(theme.background)
            .cursor(self.cursor())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::release))
            .on_scroll(cx.listener(Self::scroll))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let at = window.mouse_position();
                this.drop_pictures(paths.paths(), at, window, cx);
            }))
            .group("draw-canvas")
            .child(
                canvas(
                    move |bounds, _, _| measured.set(bounds),
                    move |bounds, (), window, cx| painted.paint(bounds, window, cx),
                )
                .absolute()
                .size_full(),
            )
            .children(self.render_text_box(cx))
            // What dropping a picture here would do, outlined while one is dragged over.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .border_2()
                    .border_color(Hsla::transparent_black())
                    .group_drag_over::<ExternalPaths>("draw-canvas", move |style| {
                        style.border_color(accent)
                    }),
            )
    }
}

/// The menu of the button that adds a picture.
fn picture_menu(view: &gpui::WeakEntity<DrawView>) -> Menu {
    Menu::new()
        .item(
            MenuItem::new("Picture from a File\u{2026}")
                .icon(IconName::Image)
                .on_view(view, |_, window, cx| DrawView::choose_pictures(window, cx)),
        )
        .item(
            MenuItem::new("Paste a Picture")
                .icon(IconName::ClipboardPaste)
                .keys("Ctrl+V")
                .on_view(view, |this, window, cx| {
                    this.paste(&PasteImage, window, cx);
                }),
        )
}

/// The shape a drag from `from` to `to` makes with `tool`, when it makes one.
fn shape_of(tool: Tool, from: Pt, to: Pt) -> Option<Shape> {
    match tool {
        Tool::Rectangle => Shape::rect(from, to),
        Tool::Ellipse => Shape::ellipse(from, to),
        Tool::Arrow => Shape::arrow(from, to),
        _ => None,
    }
}

impl Render for DrawView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .id("draw-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::use_select))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::clear_selection))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::paste))
            .on_action(
                cx.listener(|this, _: &UsePen, window, cx| this.use_tool(Tool::Pen, window, cx)),
            )
            .on_action(cx.listener(|this, _: &UseRectangle, window, cx| {
                this.use_tool(Tool::Rectangle, window, cx);
            }))
            .on_action(cx.listener(|this, _: &UseEllipse, window, cx| {
                this.use_tool(Tool::Ellipse, window, cx);
            }))
            .on_action(cx.listener(|this, _: &UseArrow, window, cx| {
                this.use_tool(Tool::Arrow, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &UseText, window, cx| this.use_tool(Tool::Text, window, cx)),
            )
            .on_action(cx.listener(|this, _: &UseEraser, window, cx| {
                this.use_tool(Tool::Eraser, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &UseHand, window, cx| this.use_tool(Tool::Hand, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_by(ZOOM_STEP, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_by(1.0 / ZOOM_STEP, cx)))
            .on_action(cx.listener(|this, _: &ZoomFit, _, cx| this.fit(cx)))
            .on_action(cx.listener(|this, _: &ZoomActual, _, cx| this.actual_size(cx)))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_toolbar(cx))
            .child(self.render_canvas(cx))
    }
}
