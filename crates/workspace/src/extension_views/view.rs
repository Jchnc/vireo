//! The state of one extension's view in a window, and what the person does with it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vireo_extensions::{
    Children, HandlerId, Input, Node, SelectOption, ToolAction, ViewEvent, ViewLocation, ViewState,
    ViewTree, ViewUpdate, ViewValue,
};
use vireo_ui::form::FieldSize;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::select::{SelectEvent, SelectState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ListAlignment, ListState, ParentElement as _, Pixels, Render, SharedString,
    Styled as _, Subscription, Window, div, list, px,
};
use vireo_ui::list::Scope;
use vireo_ui::loading::{SkeletonRows, Spinner, after_delay};
use vireo_ui::menu::{ContextMenuExt as _, Menu};
use vireo_ui::scrolled;
use vireo_ui::sidebar::{EmptyState, LinkButton};
use vireo_ui::tool_strip::{Tool, ToolStrip};
use vireo_ui::zoom::{crisp, zoomed};

use super::id::ViewId;
use super::lines::{self, Line, Memory, Nested, Panes, RowLine};
use super::nav::{Route, Target};
use super::table::TableState;
use super::{
    Activate, Collapse, Expand, KEY_CONTEXT, SelectFirst, SelectLast, SelectNext, SelectPrevious,
};
use crate::bottom_tabs::{self, Tab};
use crate::extensions::{self, RunExtensionCommand};
use crate::tree_guides;

/// How far in from the edges of its tab the content of a page is, at a zoom of one.
const PAGE_INSET: f32 = 16.0;

/// How tall a row is, at a zoom of one.
const ROW_HEIGHT: f32 = 24.0;

/// How far past the visible lines the list measures, so that scrolling does not pop.
const OVERDRAW: f32 = 240.0;

/// How many rows of skeleton stand where a view will be until it is first drawn.
const WAITING_ROWS: usize = 8;

/// What a view is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// In the sidebar or the panel, in the small type of their views.
    View,
    /// In a tab of the editor area: more room, and a layout that may fill it.
    Page,
    /// Between the lines of an editor, as tall as what it holds.
    Widget,
}

/// Where the view stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Status {
    /// The extension has not drawn it yet.
    Waiting,
    Ready,
    Failed(SharedString),
}

/// A text field of the view and what is known of its text.
pub(super) struct Field {
    pub input: Entity<InputState>,
    pub placeholder: String,
    /// The text the script last set, which is not its news when it comes back as a change.
    pub applied: Option<String>,
    /// The number of the latest event this field sent.
    pub sent: u64,
    pub on_change: Option<HandlerId>,
    pub on_submit: Option<HandlerId>,
    _events: Subscription,
}

/// A dropdown of the view.
pub(super) struct Choice {
    pub state: Entity<SelectState<Vec<Pick>>>,
    pub options: Vec<SelectOption>,
    pub applied: Option<String>,
    pub on_change: Option<HandlerId>,
    _events: Subscription,
}

/// One entry of a dropdown.
#[derive(Clone)]
pub(super) struct Pick {
    pub value: String,
    pub label: SharedString,
}

impl vireo_ui::gpui::component::searchable_list::SearchableListItem for Pick {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

/// A view an extension contributes, in one window.
pub(crate) struct ExtensionView {
    pub(super) id: ViewId,
    pub(super) status: Status,
    pub(super) tree: Option<Arc<ViewTree>>,
    pub(super) lines: Vec<Line>,
    /// What the containers among the lines hold, which are laid out in their own panes.
    pub(super) panes: Panes,
    /// The rows inside those panes, by id.
    pub(super) nested: Nested,
    pub(super) memory: Memory,
    /// The tables of the view and how they are scrolled and sorted, by id.
    pub(super) tables: HashMap<String, TableState>,
    /// The scroll of each pane that scrolls on its own, by the name of the pane.
    pub(super) scrolls: HashMap<String, vireo_ui::gpui::ScrollHandle>,
    /// How many trees have arrived, which a table is sorted again for.
    pub(super) generation: u64,
    /// The row a drag is over and which side of it the rows would land on.
    pub(super) drop_mark: Option<super::selection::DropMark>,
    /// What the view is: the content of a sidebar or of a tab.
    pub(super) surface: Surface,
    /// Whether the page is one element that fills the tab, whose panes scroll by themselves.
    pub(super) fills: bool,
    /// The id of the split whose divider is being dragged.
    pub(super) split_drag: Option<String>,
    /// The table the cursor is in, when it is in one.
    pub(super) table_focus: Option<String>,
    /// The ids of the tables, in the order they are drawn.
    pub(super) table_order: Vec<String>,
    /// Where the rows outside the view's own list were last drawn.
    pub(super) row_bounds: super::nav::RowBounds,
    /// How wide each chart was drawn.
    pub(super) chart_widths: super::chart::ChartWidths,
    /// The table row the context menu that is opening is about.
    pub(super) menu_table: Option<(String, String)>,
    /// The markdown of each element, parsed, with the source it was parsed from.
    pub(super) documents: HashMap<String, (String, Arc<vireo_markdown::Document>)>,
    /// The pictures made from bytes a script gave, by the id of the element.
    pub(super) pictures: HashMap<String, Arc<vireo_ui::gpui::Image>>,
    /// The images, by id, that were clicked to show at their own size rather than to fit.
    pub(super) zoomed_images: HashSet<String>,
    /// The id of the extension the view belongs to, which its relative paths start from.
    pub(super) extension: Option<String>,
    /// The folder of the project, which relative links and project images start from.
    pub(super) project: Option<std::path::PathBuf>,
    pub(super) list: ListState,
    pub(super) focus: FocusHandle,
    /// The row the cursor is on, by id.
    pub(super) selected: Option<String>,
    /// The rows that are selected, by id, the cursor among them; several only in a list that
    /// takes several.
    pub(super) chosen: HashSet<String>,
    /// The row a selection of several started at, by id.
    pub(super) anchor: Option<String>,
    /// The row the context menu that is opening is about, by id.
    pub(super) menu_row: Option<String>,
    /// The guide that stands out around the selected row.
    pub(super) scope: Option<Scope>,
    pub(super) fields: HashMap<String, Field>,
    pub(super) choices: HashMap<String, Choice>,
    /// The number of the latest event sent, and of the latest the extension has dealt with.
    sent: u64,
    pub(super) handled: u64,
    /// The width of the list when every line was last given the height of a row, or nothing
    /// when some has not been.
    hinted_width: Pixels,
    /// What the header of the bottom panel shows, for a view that is a tab of it: whether the
    /// panel fills the window's body, and the count of problems the Problems tab carries.
    maximized: bool,
    problems: usize,
    /// What a view between the lines of an editor keeps.
    pub(super) widget: Option<super::widget::Widget>,
}

impl Focusable for ExtensionView {
    fn focus_handle(&self, _: &vireo_ui::gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExtensionView {
    pub(crate) fn new(id: ViewId, cx: &mut Context<Self>) -> Self {
        Self {
            id,
            status: Status::Waiting,
            tree: None,
            lines: Vec::new(),
            panes: Panes::new(),
            nested: Nested::default(),
            memory: Memory::default(),
            tables: HashMap::new(),
            scrolls: HashMap::new(),
            generation: 0,
            drop_mark: None,
            surface: Surface::View,
            fills: false,
            split_drag: None,
            table_focus: None,
            table_order: Vec::new(),
            row_bounds: super::nav::RowBounds::default(),
            chart_widths: super::chart::ChartWidths::default(),
            menu_table: None,
            documents: HashMap::new(),
            pictures: HashMap::new(),
            zoomed_images: HashSet::new(),
            extension: None,
            project: None,
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            focus: cx.focus_handle(),
            selected: None,
            chosen: HashSet::new(),
            anchor: None,
            menu_row: None,
            scope: None,
            fields: HashMap::new(),
            choices: HashMap::new(),
            sent: 0,
            handled: 0,
            hinted_width: Pixels::ZERO,
            maximized: false,
            problems: 0,
            widget: None,
        }
    }

    /// A view between the lines of an editor, of the extension `extension`; `home` is the focus
    /// of the editor, which Escape gives back.
    pub(crate) fn new_widget(
        id: ViewId,
        extension: String,
        project: Option<std::path::PathBuf>,
        home: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(id, cx);
        view.set_surface(Surface::Widget, extension, project);
        view.widget = Some(super::widget::Widget::new(
            home,
            cx.focus_handle().tab_stop(true),
        ));
        view
    }

    /// Whether the panel the view is a tab of fills the window's body.
    pub(crate) fn set_maximized(&mut self, maximized: bool, cx: &mut Context<Self>) {
        if self.maximized != maximized {
            self.maximized = maximized;
            cx.notify();
        }
    }

    /// The count of problems the header of the panel shows on the Problems tab.
    pub(crate) fn set_problem_count(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.problems != count {
            self.problems = count;
            cx.notify();
        }
    }

    /// Makes the view the content of a tab of the extension `extension`, in a project at
    /// `project`.
    pub(crate) fn set_surface(
        &mut self,
        surface: Surface,
        extension: String,
        project: Option<std::path::PathBuf>,
    ) {
        self.surface = surface;
        self.extension = Some(extension);
        self.project = project;
    }

    /// Tells the extension the view is on screen, which draws it and, the first time, starts
    /// the extension.
    pub(crate) fn show(&mut self, cx: &mut Context<Self>) {
        self.emit(ViewEvent::Show, cx);
    }

    /// Takes what the extension drew. Nothing is measured again for what did not change.
    pub(crate) fn apply(&mut self, update: &ViewUpdate, cx: &mut Context<Self>) {
        self.handled = self.handled.max(update.handled);
        match &update.state {
            ViewState::Ready(tree) => {
                self.status = Status::Ready;
                if !self
                    .tree
                    .as_ref()
                    .is_some_and(|known| Arc::ptr_eq(known, tree))
                {
                    self.tree = Some(Arc::clone(tree));
                    self.generation += 1;
                    self.relayout(cx);
                }
            }
            ViewState::Failed(message) => {
                self.status = Status::Failed(message.clone().into());
            }
        }
        cx.notify();
    }

    /// Sends an event to the extension and notes its number.
    pub(super) fn emit(&mut self, event: ViewEvent, cx: &mut Context<Self>) -> u64 {
        let seq = extensions::send_view_event(self.id, self.extension.clone(), event, cx);
        self.sent = seq;
        // The view shows that it waits for the extension if that takes a while.
        cx.notify();
        seq
    }

    /// Runs the function `handler` names, with `value`.
    pub(super) fn run(&mut self, handler: &HandlerId, value: ViewValue, cx: &mut Context<Self>) {
        self.emit(
            ViewEvent::Run {
                handler: handler.to_string(),
                value,
            },
            cx,
        );
    }

    /// Lays the tree out again after it or what the person did changed, and has the list
    /// measure only the lines that are not what they were.
    pub(super) fn relayout(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = &self.tree else {
            return;
        };
        let next = lines::flatten(&tree.nodes, &self.memory);
        if let Some((replaced, count)) = lines::changed(&self.lines, &next) {
            self.list.splice(replaced, count);
            // The lines that are new have no height yet, see `hint_heights`.
            self.hinted_width = Pixels::ZERO;
        }
        self.lines = next;
        (self.panes, self.nested) = lines::collect(&self.lines, &self.memory);
        self.table_order = lines::table_ids(&tree.nodes);
        self.row_bounds.borrow_mut().clear();
        self.fills = self.surface == Surface::Page
            && matches!(&self.lines[..], [Line::Block(node)] if lines::is_container(node));
        if self.selected.is_none() {
            self.selected = first_selected(&tree.nodes);
            self.chosen.extend(self.selected.clone());
        }
        // Rows that are gone are not selected any more.
        if self.chosen.len() > 1 {
            let present: HashSet<&str> = self
                .lines
                .iter()
                .filter_map(|line| match line {
                    Line::Row(row) => Some(row.row.id.as_str()),
                    _ => None,
                })
                .collect();
            self.chosen
                .retain(|id| present.contains(id.as_str()) || self.nested.contains(id));
        }
        self.refresh_scope(cx);
        cx.notify();
    }

    /// Tells the list that every line is as tall as a row until it has measured it. The
    /// scrollbar is sized by what the list knows of the lines, so without this a long list would
    /// look short until it had been scrolled through. The list forgets it whenever its width
    /// changes, so it is said again then.
    fn hint_heights(&mut self) {
        let width = self.list.viewport_bounds().size.width;
        if width > Pixels::ZERO && width != self.hinted_width {
            self.list
                .clone()
                .with_uniform_item_height(crisp(ROW_HEIGHT));
            self.hinted_width = width;
        }
    }

    /// The row `id`, wherever it is: in the view's own list or in a pane of a container.
    pub(super) fn row_by_id(&self, id: &str) -> Option<RowLine> {
        lines::find_row(&self.lines, id)
            .and_then(|at| lines::row_at(&self.lines, at))
            .or_else(|| self.nested.get(id))
            .cloned()
    }

    /// The guide that stands out around the selected row.
    pub(super) fn refresh_scope(&mut self, cx: &mut Context<Self>) {
        let selected = self
            .selected
            .as_deref()
            .and_then(|id| lines::find_row(&self.lines, id));
        let lines = &self.lines;
        self.scope = tree_guides::scope(
            lines.len(),
            selected,
            lines.len(),
            |ix| lines::row_at(lines, ix).map_or(0, |row| row.depth),
            cx,
        );
    }

    /// Opens or closes the row `id`; a row whose children are read when needed asks for them.
    pub(super) fn toggle_row(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(line) = self.row_by_id(id) else {
            return;
        };
        let open = !self.memory.is_open(id, line.row.open);
        let lazy = matches!(line.row.children, Children::Lazy);
        self.memory.opened.insert(id.to_owned(), open);
        if lazy {
            self.emit(
                ViewEvent::Expand {
                    row: id.to_owned(),
                    open,
                },
                cx,
            );
        }
        self.relayout(cx);
    }

    /// Folds the section `id` away, or opens it.
    pub(super) fn toggle_section(&mut self, id: &str, cx: &mut Context<Self>) {
        let folded = self
            .lines
            .iter()
            .any(|line| matches!(line, Line::Header(header) if header.id == id && !header.open));
        self.memory.folded.insert(id.to_owned(), !folded);
        self.relayout(cx);
    }

    pub(super) fn select_at(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        if let Some(row) = at.and_then(|at| lines::row_at(&self.lines, at)) {
            let id = row.row.id.clone();
            self.select(&id, cx);
        }
    }

    pub(super) fn selected_line(&self) -> Option<usize> {
        self.selected
            .as_deref()
            .and_then(|id| lines::find_row(&self.lines, id))
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Target::Previous, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Target::Next, cx);
    }

    fn select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Target::First, cx);
    }

    fn select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Target::Last, cx);
    }

    /// Opens the selected branch; an open one steps into its first child.
    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        if let Route::Nested(id) = self.route() {
            self.nested_expand(&id, cx);
            return;
        }
        let Some(at) = self.selected_line() else {
            return;
        };
        let Some(line) = lines::row_at(&self.lines, at).cloned() else {
            return;
        };
        match line.branch {
            lines::Branch::Closed => self.toggle_row(&line.row.id, cx),
            lines::Branch::Open => {
                let child =
                    lines::row_at(&self.lines, at + 1).filter(|next| next.depth > line.depth);
                if let Some(child) = child.map(|child| child.row.id.clone()) {
                    self.select(&child, cx);
                }
            }
            lines::Branch::Loading | lines::Branch::Leaf => {}
        }
    }

    /// Closes the selected branch; anything else selects the row it is in.
    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        if let Route::Nested(id) = self.route() {
            self.nested_collapse(&id, cx);
            return;
        }
        let Some(at) = self.selected_line() else {
            return;
        };
        let Some(line) = lines::row_at(&self.lines, at).cloned() else {
            return;
        };
        if matches!(line.branch, lines::Branch::Open | lines::Branch::Loading) {
            self.toggle_row(&line.row.id, cx);
        } else {
            let parent = lines::parent_row(&self.lines, at);
            self.select_at(parent, cx);
        }
    }

    /// Does what clicking the selected row does.
    fn activate(&mut self, _: &Activate, _: &mut Window, cx: &mut Context<Self>) {
        self.activate_cursor(cx);
    }

    /// The text field of `input`, made when the view first draws it. The script's text is set
    /// only while no typing of the person is on its way to the extension, so a field never
    /// jumps back while it is typed in.
    pub(super) fn field(
        &mut self,
        input: &Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if !self.fields.contains_key(&input.id) {
            let state =
                cx.new(|cx| InputState::new(window, cx).placeholder(input.placeholder.clone()));
            let id = input.id.clone();
            let events = cx.subscribe_in(&state, window, move |this, state, event, _, cx| {
                this.field_event(&id, state, event, cx);
            });
            self.fields.insert(
                input.id.clone(),
                Field {
                    input: state,
                    placeholder: input.placeholder.clone(),
                    applied: None,
                    sent: 0,
                    on_change: None,
                    on_submit: None,
                    _events: events,
                },
            );
        }
        let handled = self.handled;
        let field = self
            .fields
            .get_mut(&input.id)
            .expect("the field was just made");
        field.on_change.clone_from(&input.on_change);
        field.on_submit.clone_from(&input.on_submit);
        let state = field.input.clone();
        if field.placeholder != input.placeholder {
            field.placeholder.clone_from(&input.placeholder);
            let placeholder = input.placeholder.clone();
            state.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
        }
        if let Some(value) = &input.value
            && field.applied.as_ref() != Some(value)
            && field.sent <= handled
        {
            field.applied = Some(value.clone());
            if state.read(cx).value().as_ref() != value.as_str() {
                let value = value.clone();
                state.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        state
    }

    fn field_event(
        &mut self,
        id: &str,
        state: &Entity<InputState>,
        event: &InputEvent,
        cx: &mut Context<Self>,
    ) {
        let text = state.read(cx).value().to_string();
        let Some(field) = self.fields.get(id) else {
            return;
        };
        let handler = match event {
            InputEvent::Change if field.applied.as_deref() != Some(text.as_str()) => {
                field.on_change.clone()
            }
            InputEvent::PressEnter { .. } => field.on_submit.clone(),
            _ => None,
        };
        let Some(handler) = handler else {
            return;
        };
        let seq = self.emit(
            ViewEvent::Run {
                handler: handler.to_string(),
                value: ViewValue::Text(text),
            },
            cx,
        );
        if let Some(field) = self.fields.get_mut(id) {
            field.sent = seq;
        }
    }

    /// The dropdown of `select`, made when the view first draws it and made again when its
    /// choices change.
    pub(super) fn choice(
        &mut self,
        select: &vireo_extensions::Select,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<Pick>>> {
        let changed = self
            .choices
            .get(&select.id)
            .is_none_or(|choice| choice.options != select.options);
        if changed {
            let items: Vec<Pick> = select
                .options
                .iter()
                .map(|option| Pick {
                    value: option.value.clone(),
                    label: option.label.clone().into(),
                })
                .collect();
            let state = cx.new(|cx| SelectState::new(items, None, window, cx));
            let id = select.id.clone();
            let events = cx.subscribe_in(
                &state,
                window,
                move |this, _, event: &SelectEvent<Vec<Pick>>, _, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    let handler = this.choices.get_mut(&id).and_then(|choice| {
                        choice.applied = Some(value.clone());
                        choice.on_change.clone()
                    });
                    if let Some(handler) = handler {
                        this.run(&handler, ViewValue::Text(value.clone()), cx);
                    }
                },
            );
            self.choices.insert(
                select.id.clone(),
                Choice {
                    state,
                    options: select.options.clone(),
                    applied: None,
                    on_change: None,
                    _events: events,
                },
            );
        }
        let choice = self
            .choices
            .get_mut(&select.id)
            .expect("the choice was just made");
        choice.on_change.clone_from(&select.on_change);
        let state = choice.state.clone();
        if let Some(value) = &select.value
            && choice.applied.as_ref() != Some(value)
        {
            choice.applied = Some(value.clone());
            let value = value.clone();
            state.update(cx, |state, cx| state.set_selected_value(&value, window, cx));
        }
        state
    }
}

/// The tools in the header of the view `id`, which `view` shows: the buttons it declares, or
/// those its script set. Each runs its command, or its function by way of the view, which
/// keeps count of what it sent.
pub(crate) fn tools(
    view: &Entity<ExtensionView>,
    id: ViewId,
    cx: &vireo_ui::gpui::App,
) -> Vec<Tool> {
    extensions::view_tools(id, cx)
        .into_iter()
        .enumerate()
        .filter_map(|(at, tool)| {
            let icon = vireo_ui::lucide(&tool.icon)?;
            let name = format!("{}-tool-{at}", id.as_str());
            let action = tool.action;
            Some(
                Tool::new(name, icon, tool.tooltip)
                    .disabled(tool.disabled)
                    .on_view(view, move |view, window, cx| match &action {
                        ToolAction::Handler(handler) => view.run(handler, ViewValue::None, cx),
                        ToolAction::Command(command) => {
                            let run = RunExtensionCommand {
                                id: command.clone(),
                                path: None,
                            };
                            window.dispatch_action(Box::new(run), cx);
                        }
                    }),
            )
        })
        .collect()
}

/// The row a list says starts selected, if any.
fn first_selected(nodes: &[Node]) -> Option<String> {
    nodes.iter().find_map(|node| match node {
        Node::List(list) => list.selected.clone(),
        Node::Section(section) => first_selected(&section.children),
        _ => None,
    })
}

impl ExtensionView {
    /// The body of a view that has been drawn: its lines in a list, or for a page that fills
    /// its tab the one element that does.
    fn ready_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.lines.first().cloned() {
            // A page that is one split, columns or tabs element fills its tab, and its panes
            // scroll by themselves.
            Some(Line::Block(node)) if self.fills && self.lines.len() == 1 => div()
                .size_full()
                .child(self.rich_block(0, &node, window, cx))
                .into_any_element(),
            _ => {
                self.hint_heights();
                let this = cx.entity();
                let rows = list(self.list.clone(), move |ix, window, cx| {
                    this.update(cx, |view, cx| view.line(ix, window, cx))
                })
                .size_full()
                .py_1();
                scrolled(rows, &self.list).into_any_element()
            }
        }
    }
}

impl Render for ExtensionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.surface == Surface::Widget {
            return self.widget_body(window, cx);
        }
        let body = match self.status.clone() {
            Status::Waiting => SkeletonRows::new(WAITING_ROWS)
                .row_height(ROW_HEIGHT)
                .px_1()
                .py_1()
                .into_any_element(),
            Status::Failed(message) => {
                let retry = LinkButton::new("extension-view-retry", "Try again")
                    .icon(IconName::RotateCcw)
                    .on_click(cx.listener(|this, _, _, cx| this.show(cx)));
                EmptyState::new(IconName::TriangleAlert, "This view could not be drawn")
                    .hint(message)
                    .action(retry)
                    .into_any_element()
            }
            Status::Ready => self.ready_body(window, cx),
        };
        // An event is on its way to the extension, which has not dealt with it yet. A quick
        // answer shows nothing, and a slow one a quiet spinner in the corner: the view stays
        // as it was and keeps taking input.
        let waiting = self.status == Status::Ready && self.sent > self.handled;
        let panel = extensions::view_decl(self.id, cx)
            .is_some_and(|view| view.location == ViewLocation::Panel);
        let theme = cx.theme().clone();
        // One menu for the whole view: it is about the row the pointer pressed, or about the
        // cursor when the keyboard asks, and there is none for what is not a row.
        let (menu, anchor) = (cx.weak_entity(), cx.weak_entity());
        let root = v_flex()
            .id(self.id.as_str())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::activate))
            .on_action(cx.listener(Self::extend_previous))
            .on_action(cx.listener(Self::extend_next))
            .on_action(cx.listener(Self::select_all))
            .size_full()
            .text_size(zoomed(12.5))
            .when(panel, |el| {
                let tools = tools(&cx.entity(), self.id, cx);
                // What the strip needs to show every tool: a button and the gap after it.
                let count = f32::from(u8::try_from(tools.len()).unwrap_or(u8::MAX));
                let reserve = count * (FieldSize::Small.height() + 2.0);
                let strip = ToolStrip::new("extension-view-tools", tools);
                el.bg(theme.background).text_color(theme.foreground).child(
                    bottom_tabs::header(Tab::Extension(self.id), self.problems)
                        .extra(strip.into_any_element(), reserve)
                        .maximized(self.maximized),
                )
            })
            .when(!panel && self.surface == Surface::View, |el| {
                el.text_color(theme.sidebar_foreground)
            })
            .when(self.surface == Surface::Page, |el| {
                el.bg(crate::browser::background(cx))
                    .text_color(theme.foreground)
            })
            .when(self.surface == Surface::Page && !self.fills, |el| {
                el.px(zoomed(PAGE_INSET))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .when(waiting, |el| {
                        // In the corner under the rows, where it covers no field of the view.
                        el.child(
                            div()
                                .absolute()
                                .bottom(zoomed(8.0))
                                .right(zoomed(12.0))
                                .child(after_delay(
                                    div().child(Spinner::new().size(12.0)),
                                    "extension-view-busy",
                                )),
                        )
                    }),
            );
        root.context_menu(move |_, cx| {
            menu.update(cx, ExtensionView::row_menu)
                .unwrap_or_else(|_| Menu::new())
        })
        .keyboard_anchor(move |_, cx| {
            anchor
                .update(cx, |view, _| view.menu_anchor())
                .ok()
                .flatten()
        })
        .into_any_element()
    }
}
