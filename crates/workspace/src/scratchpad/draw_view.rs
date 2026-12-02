//! A drawing in a tab of its own: a canvas to draw on, like a whiteboard that has no edges.
//!
//! The tools float over the canvas in a bar, with the settings of what is picked or of what
//! the tool in hand will draw at its left, undo and redo at the bottom left and the zoom at
//! the bottom right. Besides what is drawn with the pen and the shapes, the canvas holds text
//! and pictures, which are picked, moved, resized, turned, copied and deleted like anything
//! else on it.

mod bars;
mod edit;
mod images;
mod paint;
mod pointer;
mod props;
mod select;
mod words;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vireo_scratchpad::{
    Board, Element, FileRef, Frame as Oriented, GRID, Guide, Handle, ImageStore, ItemRef,
    LINE_HEIGHT, Mention, Palette, Pt, Saved, Shape, Style, Tool, View, finish_stroke,
    follow_among,
};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::component::input::{InputEvent, InputState, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::{
    App, AppContext as _, Bounds, Context, CursorStyle, Entity, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent,
    KeyUpEvent, MouseButton, ParentElement as _, Pixels, Point, Render, SharedString, Styled as _,
    Subscription, Task, Window, actions, canvas, div,
};

use self::bars::Chrome;
use self::paint::{CanvasPaint, Shown};
use self::words::Words;
use super::canvas::{Grid, Pictures, Tessellations, ui_font};
use super::chip_menu::ChipAction;
use super::library::Library;
use super::ref_field::{Ask, RefField};
use super::tracker::RefTracker;
use vireo_ui::menu::ContextMenuExt as _;

const KEY_CONTEXT: &str = "DrawView";
/// How long the drawing waits for a pause in the drawing before it is written.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// How far the eraser reaches, in pixels.
const ERASER_RADIUS: f32 = 9.0;
/// How much a step of the zoom buttons or keys zooms.
const ZOOM_STEP: f32 = 1.25;
/// The room left around a drawing that is fitted to the window, in pixels.
const FIT_MARGIN: f32 = 96.0;
/// How many pixels of scrolling zoom the canvas by a factor of e.
const SCROLL_ZOOM: f32 = 240.0;
/// What a line of scrolling counts for, in pixels.
const LINE: f32 = 20.0;
/// How near the end of an arrow has to be to a shape to be tied to it, in pixels.
const BIND_REACH: f32 = 10.0;

actions!(
    draw_view,
    [
        Undo,
        Redo,
        UseSelect,
        UseHand,
        UseRectangle,
        UseDiamond,
        UseEllipse,
        UseArrow,
        UseLine,
        UsePen,
        UseText,
        UseImage,
        UseEraser,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ZoomActual,
        DeleteSelected,
        ClearSelection,
        SelectAll,
        Paste,
        CopyPicked,
        CutPicked,
        Duplicate,
        GroupPicked,
        UngroupPicked,
        BringToFront,
        BringForward,
        SendBackward,
        SendToBack,
        ToggleGrid,
        EditWords,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeLeftFar,
        NudgeRightFar,
        NudgeUpFar,
        NudgeDownFar,
    ]
);

/// Registers the keys of a drawing. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    // The letters would reach the box a text is typed in, which is why it is left out.
    let context = Some("DrawView && !Input");
    cx.bind_keys([
        KeyBinding::new(vireo_ui::secondary!("z"), Undo, context),
        KeyBinding::new(vireo_ui::secondary!("y"), Redo, context),
        KeyBinding::new(vireo_ui::secondary!("shift-z"), Redo, context),
        KeyBinding::new(vireo_ui::secondary!("a"), SelectAll, context),
        KeyBinding::new(vireo_ui::secondary!("c"), CopyPicked, context),
        KeyBinding::new(vireo_ui::secondary!("x"), CutPicked, context),
        KeyBinding::new(vireo_ui::secondary!("v"), Paste, context),
        KeyBinding::new(vireo_ui::secondary!("d"), Duplicate, context),
        KeyBinding::new(vireo_ui::secondary!("g"), GroupPicked, context),
        KeyBinding::new(vireo_ui::secondary!("shift-g"), UngroupPicked, context),
        KeyBinding::new("delete", DeleteSelected, context),
        KeyBinding::new("backspace", DeleteSelected, context),
        KeyBinding::new("escape", ClearSelection, context),
        KeyBinding::new("enter", EditWords, context),
        KeyBinding::new(vireo_ui::secondary!("]"), BringForward, context),
        KeyBinding::new(vireo_ui::secondary!("shift-]"), BringToFront, context),
        KeyBinding::new(vireo_ui::secondary!("["), SendBackward, context),
        KeyBinding::new(vireo_ui::secondary!("shift-["), SendToBack, context),
        KeyBinding::new("left", NudgeLeft, context),
        KeyBinding::new("right", NudgeRight, context),
        KeyBinding::new("up", NudgeUp, context),
        KeyBinding::new("down", NudgeDown, context),
        KeyBinding::new("shift-left", NudgeLeftFar, context),
        KeyBinding::new("shift-right", NudgeRightFar, context),
        KeyBinding::new("shift-up", NudgeUpFar, context),
        KeyBinding::new("shift-down", NudgeDownFar, context),
    ]);
    cx.bind_keys([
        KeyBinding::new("v", UseSelect, context),
        KeyBinding::new("1", UseSelect, context),
        KeyBinding::new("h", UseHand, context),
        KeyBinding::new("r", UseRectangle, context),
        KeyBinding::new("2", UseRectangle, context),
        KeyBinding::new("d", UseDiamond, context),
        KeyBinding::new("3", UseDiamond, context),
        KeyBinding::new("o", UseEllipse, context),
        KeyBinding::new("4", UseEllipse, context),
        KeyBinding::new("a", UseArrow, context),
        KeyBinding::new("5", UseArrow, context),
        KeyBinding::new("l", UseLine, context),
        KeyBinding::new("6", UseLine, context),
        KeyBinding::new("p", UsePen, context),
        KeyBinding::new("7", UsePen, context),
        KeyBinding::new("t", UseText, context),
        KeyBinding::new("8", UseText, context),
        KeyBinding::new("9", UseImage, context),
        KeyBinding::new("e", UseEraser, context),
        KeyBinding::new("0", UseEraser, context),
        KeyBinding::new("=", ZoomIn, context),
        KeyBinding::new("+", ZoomIn, context),
        KeyBinding::new("-", ZoomOut, context),
        KeyBinding::new("f", ZoomFit, context),
        KeyBinding::new(vireo_ui::secondary!("0"), ZoomActual, context),
        KeyBinding::new("g", ToggleGrid, context),
    ]);
}

/// What the drawing asks of the window.
pub(crate) enum DrawEvent {
    /// Write the drawing as a PNG, to a file or to the clipboard.
    Export {
        drawing: Saved,
        palette: Palette,
        /// Where the drawing's pictures are kept, to draw them into the PNG.
        images: Option<ImageStore>,
        /// Whether the picture goes to the clipboard rather than to a file.
        copy: bool,
    },
    /// Do with the place of a chip in a text of the drawing what its menu offers or a click
    /// asks.
    Chip { link: FileRef, action: ChipAction },
    /// The menu of an `@` typed in the text being written is wanted; answer with
    /// [`DrawView::offer`].
    Ask(Ask),
    /// The words of the element `key` were kept with `@file:line` mentions typed in them: answer
    /// with [`DrawView::relink`] when they name files, which makes them chips.
    Mentions { key: u64, text: String },
    /// A space was typed after the `mention`, which is written `words`, in the text being
    /// written: answer with [`DrawView::link_typed`] when it names a file, which makes it a
    /// chip.
    Typed { mention: Mention, words: String },
    /// Alt is held for a drag that copies, which is no tap of it that would bring up the menu
    /// bar.
    AltUsed,
}

impl EventEmitter<DrawEvent> for DrawView {}

/// What a drag of what is picked is doing.
struct Moving {
    /// Where the pointer went down.
    from: Pt,
    /// How far what is picked is to go, as it is snapped.
    delta: Pt,
    /// Whether it is copied, which leaves it where it is.
    copy: bool,
    /// What the click on a picked element picks when nothing is moved: that element, or its
    /// group.
    clicked: Option<Vec<u64>>,
    /// The box around what is picked.
    bounds: (Pt, Pt),
    /// The boxes of the elements that are not picked, which it lines up with.
    others: Vec<(Pt, Pt)>,
    /// What it lines up with now.
    guides: Vec<Guide>,
}

/// What the pointer is doing.
#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    /// Drawing a freehand line through these canvas points.
    Pen(Vec<Pt>),
    /// Dragging out a shape from one canvas point to another, with the shapes the two ends of
    /// an arrow are tied to.
    Shape {
        tool: Tool,
        from: Pt,
        to: Pt,
        ties: [Option<u64>; 2],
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
    /// Moving what is picked.
    Moving(Moving),
    /// Dragging a handle of the box around what is picked to `to`.
    Resizing {
        frame: Oriented,
        handle: Handle,
        to: Pt,
        keep_ratio: bool,
        /// Whether the proportions are kept whatever is held, as they are for text.
        forced: bool,
        /// Whether the box grows to both sides of its middle, which alt asks for.
        from_center: bool,
    },
    /// Dragging the handle that turns the box around what is picked, which the pointer was at
    /// `from_angle` from the middle of when it went down.
    Turning {
        frame: Oriented,
        from_angle: f32,
        to: Pt,
        snap: bool,
    },
    /// Dragging the run `run` of the elbow arrow `key` to `to`.
    Bending {
        key: u64,
        run: usize,
        to: Pt,
    },
    /// Dragging an end of the arrow `key` to `to`, to be tied to `tie`.
    Dragging {
        key: u64,
        start: bool,
        to: Pt,
        tie: Option<u64>,
    },
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag for each thing that is on or off"
)]
pub(crate) struct DrawView {
    item: ItemRef,
    file: PathBuf,
    library: Entity<Library>,
    board: Board,
    title: Entity<InputState>,
    tool: Tool,
    /// Whether a tool stays in hand after it has drawn something.
    sticky: bool,
    /// What new elements are drawn with.
    style: Style,
    gesture: Gesture,
    /// The elements that are picked, by key.
    selected: Vec<u64>,
    /// The group that was entered by double clicking one of its elements: what is clicked in
    /// it is picked by the groups inside it, down to the elements themselves.
    entered: Option<u64>,
    /// Whether the grid is shown and what is drawn and moved goes to it.
    grid: bool,
    /// Whether the panel of settings is open, rather than tucked into a button.
    props_open: bool,
    /// Whether the space key is down, which moves the canvas with the pointer.
    space: bool,
    tessellations: Rc<RefCell<Tessellations>>,
    /// The textures of the pictures on the canvas.
    pictures: Rc<RefCell<Pictures>>,
    /// Where the drawing's pictures are kept.
    images: Option<ImageStore>,
    /// Where the canvas is in the window, found as it is painted.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where the pieces that float over the canvas are, found as they are painted.
    chrome: Rc<Chrome>,
    /// Where the pointer is over the canvas, in pixels from its corner.
    pointer: Option<Pt>,
    /// How the pointer looks over a handle of what is picked.
    hover: Option<CursorStyle>,
    /// The text being typed, and what it is for.
    words: RefField<TextareaState>,
    editing: Option<Words>,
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
        mut board: Board,
        (library, tracker): (Entity<Library>, Entity<RefTracker>),
        home: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The file was read before the font that its text is measured by was known.
        ui_font(cx);
        board.refit();
        let title = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Untitled drawing");
            state.set_value(board.title().to_owned(), window, cx);
            state
        });
        let words = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, words::MOST_ROWS)
                .soft_wrap(false)
                .placeholder("Text")
        });
        let subscriptions = vec![
            cx.subscribe_in(&title, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.board.set_title(&text);
                    this.changed(cx);
                }
            }),
            cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| {
                match event {
                    // Enter makes a new line; Ctrl+Enter, and leaving the box, end the text.
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.commit_words(window, cx),
                    // The menu of a chip in the box has the focus while it is open.
                    InputEvent::Blur if this.words.blur_ends_typing() => {
                        this.commit_words(window, cx);
                    }
                    InputEvent::Focus => this.words.focused_again(),
                    InputEvent::Change => this.words_typed(cx),
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {}
                }
            }),
        ];
        let images = library.read(cx).store().images(&item);
        let (props_open, grid) = (!board.folded(), board.grid());
        // A multi-line box takes Enter and the arrows for itself, so what the menu of files
        // wants of them is taken before the box has them.
        let view = cx.entity().downgrade();
        let mut subscriptions = subscriptions;
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let Some(view) = view.upgrade() else {
                return;
            };
            if view.update(cx, |this, cx| this.menu_key(&event.keystroke, window, cx)) {
                cx.stop_propagation();
            }
        }));
        Self {
            item,
            file,
            library,
            board,
            title,
            tool: Tool::Select,
            sticky: false,
            style: Style::default(),
            gesture: Gesture::Idle,
            selected: Vec::new(),
            entered: None,
            grid,
            props_open,
            space: false,
            tessellations: Rc::default(),
            pictures: Rc::default(),
            images,
            bounds: Rc::default(),
            chrome: Rc::default(),
            pointer: None,
            hover: None,
            words: RefField::new(words).lined(LINE_HEIGHT).fitted(),
            editing: None,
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

    /// Writes the drawing, and then deletes the pictures no drawing holds any more: those that
    /// are neither on the canvas nor what undoing would bring back.
    fn write(&mut self) {
        self.save = None;
        let drawing = self.board.saved();
        crate::persist::write(self.file.clone(), move || drawing.to_bytes());
        if let Some(images) = self.images.clone() {
            let keep: HashSet<String> = self
                .board
                .kept_image_files()
                .into_iter()
                .map(str::to_owned)
                .collect();
            crate::persist::run(move || {
                let keep: HashSet<&str> = keep.iter().map(String::as_str).collect();
                match images.prune(&keep) {
                    Ok(0) => {}
                    Ok(count) => tracing::debug!("{count} unused pictures were deleted"),
                    Err(err) => tracing::debug!("the pictures were not pruned: {err}"),
                }
            });
        }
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
        self.commit_words(window, cx);
        window.focus(&self.focus, cx);
        if tool == Tool::Image {
            Self::choose_pictures(window, cx);
            return;
        }
        if tool != Tool::Select {
            self.selected.clear();
            self.entered = None;
        }
        self.hover = None;
        self.gesture = Gesture::Idle;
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

    /// Holds the canvas to the pointer while the space key is down.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" && !self.space && self.focus.is_focused(window) {
            self.space = true;
            cx.notify();
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" && self.space {
            self.space = false;
            cx.notify();
        }
    }

    /// What the pointer is drawing, as an element that is not in the drawing yet.
    fn live(&self) -> Option<Element> {
        let (shape, mut style, ties) = match &self.gesture {
            Gesture::Pen(points) => (
                Shape::Stroke {
                    points: finish_stroke(points, self.view().zoom),
                },
                self.style,
                [None, None],
            ),
            Gesture::Shape {
                tool,
                from,
                to,
                ties,
            } => (pointer::shape_of(*tool, *from, *to)?, self.style, *ties),
            _ => return None,
        };
        if matches!(
            &self.gesture,
            Gesture::Shape {
                tool: Tool::Line,
                ..
            }
        ) {
            style.start_head = vireo_scratchpad::Head::None;
            style.end_head = vireo_scratchpad::Head::None;
            style.route = vireo_scratchpad::Route::Straight;
        }
        let mut element = Element::new(0, shape, &style);
        if matches!(
            &self.gesture,
            Gesture::Shape {
                tool: Tool::Arrow,
                ..
            }
        ) {
            [element.start_bind, element.end_bind] = ties;
            element = follow_among(&element, self.board.elements());
        }
        Some(element)
    }

    /// How the pointer looks over the canvas.
    fn cursor(&self) -> CursorStyle {
        match (&self.gesture, self.tool) {
            (Gesture::Panning(_), _) => CursorStyle::ClosedHand,
            _ if self.space => CursorStyle::OpenHand,
            (_, Tool::Hand) => CursorStyle::OpenHand,
            (_, Tool::Text) => CursorStyle::IBeam,
            (_, Tool::Eraser) => CursorStyle::Arrow,
            (Gesture::Resizing { handle, .. }, _) => self.hit_cursor(select::Hit::Resize(*handle)),
            (Gesture::Turning { .. }, _) => self.hit_cursor(select::Hit::Turn),
            (Gesture::Dragging { .. }, _) => CursorStyle::Crosshair,
            (Gesture::Bending { run, .. }, _) => self.hit_cursor(select::Hit::Bend(*run)),
            (_, Tool::Select) => self.hover.unwrap_or(CursorStyle::Arrow),
            _ => CursorStyle::Crosshair,
        }
    }

    /// What the canvas shows besides the elements: what is picked, and what is being dragged.
    fn shown(&self, cx: &App) -> Shown {
        let moving = match &self.gesture {
            Gesture::Moving(moving) if moving.delta != [0.0, 0.0] => {
                Some((self.picked(), moving.delta, moving.copy))
            }
            _ => None,
        };
        let theme = cx.theme();
        let turned = self
            .editing
            .and_then(|_| self.turned_words(&self.words.text(cx)));
        Shown {
            chrome: self.chrome(turned.as_ref()),
            moving,
            standing_in: self.standing_in(turned.as_ref()),
            grid: self
                .grid
                .then(|| (Grid { gap: GRID }, theme.border.opacity(0.5))),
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
            shown: self.shown(cx),
            ring: (self.tool == Tool::Eraser)
                .then_some(self.pointer)
                .flatten()
                .map(|at| (at, ERASER_RADIUS, theme.muted_foreground)),
        };
        let accent = theme.primary;
        div()
            .id("draw-canvas")
            .absolute()
            .inset_0()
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
            .context_menu({
                let view = cx.entity().downgrade();
                move |window, cx| Self::canvas_menu(&view, window, cx)
            })
    }
}

impl DrawView {
    /// Listens for what chooses a tool.
    fn tool_actions<E: gpui::InteractiveElement>(mut root: E, cx: &mut Context<Self>) -> E {
        macro_rules! tool {
            ($action:ty, $tool:expr) => {
                root = root.on_action(cx.listener(|this, _: &$action, window, cx| {
                    this.use_tool($tool, window, cx);
                }));
            };
        }
        tool!(UseHand, Tool::Hand);
        tool!(UseRectangle, Tool::Rectangle);
        tool!(UseDiamond, Tool::Diamond);
        tool!(UseEllipse, Tool::Ellipse);
        tool!(UseArrow, Tool::Arrow);
        tool!(UseLine, Tool::Line);
        tool!(UsePen, Tool::Pen);
        tool!(UseText, Tool::Text);
        tool!(UseImage, Tool::Image);
        tool!(UseEraser, Tool::Eraser);
        root.on_action(cx.listener(Self::use_select))
    }

    /// Listens for what is done with what is picked.
    fn edit_actions<E: gpui::InteractiveElement>(root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::clear_selection))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::duplicate))
            .on_action(cx.listener(Self::group_picked))
            .on_action(cx.listener(Self::ungroup_picked))
            .on_action(cx.listener(Self::edit_picked))
            .on_action(cx.listener(Self::bring_to_front))
            .on_action(cx.listener(Self::bring_forward))
            .on_action(cx.listener(Self::send_backward))
            .on_action(cx.listener(Self::send_to_back))
            .on_action(cx.listener(|this, _: &NudgeLeft, _, cx| this.nudge(-1.0, 0.0, false, cx)))
            .on_action(cx.listener(|this, _: &NudgeRight, _, cx| this.nudge(1.0, 0.0, false, cx)))
            .on_action(cx.listener(|this, _: &NudgeUp, _, cx| this.nudge(0.0, -1.0, false, cx)))
            .on_action(cx.listener(|this, _: &NudgeDown, _, cx| this.nudge(0.0, 1.0, false, cx)))
            .on_action(cx.listener(|this, _: &NudgeLeftFar, _, cx| this.nudge(-1.0, 0.0, true, cx)))
            .on_action(cx.listener(|this, _: &NudgeRightFar, _, cx| this.nudge(1.0, 0.0, true, cx)))
            .on_action(cx.listener(|this, _: &NudgeUpFar, _, cx| this.nudge(0.0, -1.0, true, cx)))
            .on_action(cx.listener(|this, _: &NudgeDownFar, _, cx| this.nudge(0.0, 1.0, true, cx)))
    }

    /// Listens for what moves the view.
    fn view_actions<E: gpui::InteractiveElement>(root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_by(ZOOM_STEP, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_by(1.0 / ZOOM_STEP, cx)))
            .on_action(cx.listener(|this, _: &ZoomFit, _, cx| this.fit(cx)))
            .on_action(cx.listener(|this, _: &ZoomActual, _, cx| this.actual_size(cx)))
            .on_action(cx.listener(|this, _: &ToggleGrid, _, cx| this.toggle_grid(cx)))
    }
}

impl Render for DrawView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let stage = div()
            .id("draw-stage")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(self.render_canvas(cx))
            .children(self.render_floating(cx))
            .children(self.render_props(cx))
            .children(self.render_words_box(cx));
        let root = v_flex()
            .id("draw-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up));
        let root = Self::view_actions(Self::edit_actions(Self::tool_actions(root, cx), cx), cx);
        root.size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_header(cx))
            .child(stage)
    }
}
