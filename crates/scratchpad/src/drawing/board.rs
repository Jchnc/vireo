//! The drawing being edited, with what can be undone and redone.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::bind::follow_among;
use super::geometry::Pt;
use super::pick::union;
use super::route::Route;
use super::shape::{Element, Shape};
use super::style::{Prop, Style};
use super::view::View;
use super::xform::Map;

/// How many edits are remembered for undoing.
const HISTORY: usize = 1000;
/// The version of the file that this writes. Before 2 pictures were always drawn under the
/// other elements, wherever they were in the list; before 3 elements could not be grouped, which
/// a file of 2 reads as having no groups.
const VERSION: u32 = 3;

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// A drawing as its file keeps it. Elements are shared, so taking one to write it off the
/// interface's thread costs a pointer for each, however many strokes there are.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Saved {
    /// How the file is laid out.
    #[serde(default)]
    pub version: u32,
    /// What the drawing is called.
    #[serde(default)]
    pub title: String,
    /// How the canvas was seen.
    #[serde(default)]
    pub view: View,
    /// Whether the panel of settings was tucked away.
    #[serde(default, skip_serializing_if = "is_false")]
    pub folded: bool,
    /// Whether the grid was shown.
    #[serde(default, skip_serializing_if = "is_false")]
    pub grid: bool,
    /// What is on it, the first drawn first.
    #[serde(default)]
    pub elements: Vec<Arc<Element>>,
}

impl Saved {
    /// The text of the file.
    pub fn to_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(std::io::Error::from)
    }

    /// The box around everything on the canvas.
    pub fn bounds(&self) -> Option<(Pt, Pt)> {
        bounds_of(&self.elements)
    }

    /// The names of the files of the pictures on the canvas.
    pub fn image_files(&self) -> Vec<&str> {
        image_files(&self.elements)
    }
}

/// The box around `elements`: its top left and bottom right.
pub(crate) fn bounds_of(elements: &[Arc<Element>]) -> Option<(Pt, Pt)> {
    union(elements.iter().map(|element| element.bounds()))
}

fn image_files(elements: &[Arc<Element>]) -> Vec<&str> {
    elements
        .iter()
        .filter_map(|element| match &element.shape {
            Shape::Image { file, .. } => Some(file.as_str()),
            _ => None,
        })
        .collect()
}

/// Where in the stack of elements something goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Over everything else.
    Top,
    /// Under everything else.
    Bottom,
}

/// How elements are moved in the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Over everything else.
    Front,
    /// One step toward the front.
    Forward,
    /// One step toward the back.
    Backward,
    /// Under everything else.
    Back,
}

/// One step of the history.
#[derive(Clone, Debug)]
enum Edit {
    /// Elements put on the canvas, each with the place it has, in the order they went in.
    Inserted(Vec<(usize, Arc<Element>)>),
    /// Elements taken away, each with the place it had when it was, in the order they went.
    Removed(Vec<(usize, Arc<Element>)>),
    /// Elements put in the place of others: each pair is what was and what is.
    Replaced(Vec<(Arc<Element>, Arc<Element>)>),
    /// The stack put in another order.
    Reordered {
        before: Vec<Arc<Element>>,
        after: Vec<Arc<Element>>,
    },
    /// Several edits that are undone together, the last made undone first.
    Group(Vec<Edit>),
}

impl Edit {
    fn elements(&self) -> Box<dyn Iterator<Item = &Arc<Element>> + '_> {
        match self {
            Self::Inserted(list) | Self::Removed(list) => {
                Box::new(list.iter().map(|(_, element)| element))
            }
            Self::Replaced(pairs) => Box::new(pairs.iter().flat_map(|(a, b)| [a, b])),
            Self::Reordered { before, after } => Box::new(before.iter().chain(after)),
            Self::Group(edits) => Box::new(edits.iter().flat_map(Self::elements)),
        }
    }
}

/// A drawing with its history.
#[derive(Debug, Default)]
pub struct Board {
    title: String,
    view: View,
    folded: bool,
    grid: bool,
    elements: Vec<Arc<Element>>,
    next_id: u64,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// What the eraser has taken since it went down, which one step of the history undoes.
    erased: Vec<(usize, Arc<Element>)>,
}

impl Board {
    /// An empty drawing called `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            next_id: 1,
            ..Self::default()
        }
    }

    /// Reads a drawing from the text of its file.
    pub fn parse(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let mut saved: Saved = serde_json::from_slice(bytes)?;
        saved.view = saved.view.bounded();
        for slot in &mut saved.elements {
            let mut element = Element::clone(slot).bounded();
            // Files from before elements were kept by a name of their own have the name they had.
            if element.key == 0 {
                element.key = element.id;
            }
            *slot = Arc::new(element);
        }
        if saved.version < 2 {
            // Pictures were always drawn first. Putting them first makes the drawing look as it did.
            saved.elements.sort_by_key(|element| !element.is_image());
        }
        reroute(&mut saved.elements);
        let next_id = saved
            .elements
            .iter()
            .map(|element| {
                let group = element.groups.iter().copied().max().unwrap_or(0);
                element.id.max(element.key).max(group)
            })
            .max()
            .map_or(1, |id| id + 1);
        Ok(Self {
            title: saved.title,
            view: saved.view,
            folded: saved.folded,
            grid: saved.grid,
            elements: saved.elements,
            next_id,
            ..Self::default()
        })
    }

    /// What the file keeps.
    pub fn saved(&self) -> Saved {
        Saved {
            version: VERSION,
            title: self.title.clone(),
            view: self.view,
            folded: self.folded,
            grid: self.grid,
            elements: self.elements.clone(),
        }
    }

    /// What a file would keep of the elements called `keys` alone, such as to export them.
    pub fn saved_of(&self, keys: &HashSet<u64>) -> Saved {
        Saved {
            elements: self
                .elements
                .iter()
                .filter(|element| keys.contains(&element.key))
                .cloned()
                .collect(),
            ..self.saved()
        }
    }

    /// What the drawing is called.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Renames the drawing.
    pub fn set_title(&mut self, title: &str) {
        title.trim().clone_into(&mut self.title);
    }

    /// How the canvas is seen.
    pub fn view(&self) -> View {
        self.view
    }

    /// Changes how the canvas is seen. The view is not an edit: it is kept with the drawing but
    /// does not make it modified or enter the history.
    pub fn set_view(&mut self, view: View) {
        self.view = view;
    }

    /// Works out the routes of the elbow arrows that are tied to shapes again, for what has
    /// changed since they were: the file may not have known of a way around a shape, and the
    /// text of a text is set in a font that may not have been known when it was read. It is no
    /// edit and cannot be undone.
    pub fn refit(&mut self) {
        reroute(&mut self.elements);
    }

    /// Whether the panel of settings is tucked away.
    pub fn folded(&self) -> bool {
        self.folded
    }

    /// Tucks the panel of settings away, or brings it back. Like the view it is kept with the
    /// drawing and is not an edit.
    pub fn set_folded(&mut self, folded: bool) {
        self.folded = folded;
    }

    /// Whether the grid is shown.
    pub fn grid(&self) -> bool {
        self.grid
    }

    /// Shows the grid, or hides it. Like the view it is kept with the drawing and is not an edit.
    pub fn set_grid(&mut self, grid: bool) {
        self.grid = grid;
    }

    /// What is on the canvas, the first drawn first.
    pub fn elements(&self) -> &[Arc<Element>] {
        &self.elements
    }

    /// Whether there is nothing on the canvas.
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// The box around everything on the canvas.
    pub fn bounds(&self) -> Option<(Pt, Pt)> {
        bounds_of(&self.elements)
    }

    /// The element called `key`.
    pub fn element(&self, key: u64) -> Option<&Arc<Element>> {
        self.elements.iter().find(|element| element.key == key)
    }

    pub(super) fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Puts a new element on top and returns it.
    pub fn add(&mut self, shape: Shape, style: &Style) -> Arc<Element> {
        self.add_at(shape, style, Place::Top)
    }

    /// Puts a new element at `place` and returns it.
    pub fn add_at(&mut self, shape: Shape, style: &Style, place: Place) -> Arc<Element> {
        let id = self.take_id();
        self.add_element(Element::new(id, shape, style), place)
    }

    /// Puts a new arrow on top, its start and its end tied to the elements called by `ties`,
    /// and returns it.
    pub fn add_tied(
        &mut self,
        shape: Shape,
        style: &Style,
        ties: [Option<u64>; 2],
    ) -> Arc<Element> {
        let id = self.take_id();
        let mut arrow = Element::new(id, shape, style);
        [arrow.start_bind, arrow.end_bind] = ties;
        self.add_element(arrow, Place::Top)
    }

    /// Puts `element`, which has the name it was made with, on the canvas at `place` and returns
    /// it. An arrow that is tied to shapes is put on them.
    pub fn add_element(&mut self, mut element: Element, place: Place) -> Arc<Element> {
        self.finish_erase();
        if element.start_bind.is_some() || element.end_bind.is_some() {
            element = follow_among(&element, &self.elements);
        }
        let at = match place {
            Place::Top => self.elements.len(),
            Place::Bottom => 0,
        };
        let element = Arc::new(element);
        self.elements.insert(at, Arc::clone(&element));
        self.record(Edit::Inserted(vec![(at, Arc::clone(&element))]));
        element
    }

    fn record(&mut self, edit: Edit) {
        self.redo.clear();
        self.undo.push(edit);
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
    }

    /// Takes away what a disc of `radius` at `p` touches and reports whether it took anything.
    /// A whole sweep of the eraser is one step of the history, which [`Self::finish_erase`]
    /// ends.
    pub fn erase_at(&mut self, p: Pt, radius: f32) -> bool {
        let before = self.erased.len();
        let mut at = 0;
        while at < self.elements.len() {
            if self.elements[at].touches(p, radius) {
                let element = self.elements.remove(at);
                self.erased.push((at, element));
            } else {
                at += 1;
            }
        }
        self.erased.len() > before
    }

    /// Ends the sweep of the eraser, so that what it took can be undone in one step.
    pub fn finish_erase(&mut self) {
        if !self.erased.is_empty() {
            let erased = std::mem::take(&mut self.erased);
            let gone: HashSet<u64> = erased.iter().map(|(_, element)| element.key).collect();
            let mut steps = vec![Edit::Removed(erased)];
            steps.extend(self.release(&gone));
            self.record(group(steps));
        }
    }

    /// Lets go of the arrows that were tied to elements that are gone, which stay where they are.
    fn release(&mut self, gone: &HashSet<u64>) -> Option<Edit> {
        let mut pairs = Vec::new();
        for at in 0..self.elements.len() {
            let arrow = &self.elements[at];
            let tied = |bind: Option<u64>| bind.is_some_and(|key| gone.contains(&key));
            if tied(arrow.start_bind) || tied(arrow.end_bind) {
                let mut next = (**arrow).clone();
                next.id = self.next_id;
                self.next_id += 1;
                if tied(next.start_bind) {
                    next.start_bind = None;
                }
                if tied(next.end_bind) {
                    next.end_bind = None;
                }
                let next = Arc::new(next);
                pairs.push((
                    std::mem::replace(&mut self.elements[at], Arc::clone(&next)),
                    next,
                ));
            }
        }
        (!pairs.is_empty()).then_some(Edit::Replaced(pairs))
    }

    /// Takes the elements called `keys` off the canvas, as one step that can be undone, and
    /// returns how many there were.
    pub fn remove(&mut self, keys: &[u64]) -> usize {
        self.finish_erase();
        let mut removed = Vec::new();
        let mut at = 0;
        while at < self.elements.len() {
            if keys.contains(&self.elements[at].key) {
                removed.push((at, self.elements.remove(at)));
            } else {
                at += 1;
            }
        }
        let count = removed.len();
        if count > 0 {
            let gone: HashSet<u64> = removed.iter().map(|(_, element)| element.key).collect();
            let mut steps = vec![Edit::Removed(removed)];
            steps.extend(self.release(&gone));
            self.record(group(steps));
        }
        count
    }

    /// Carries the elements called `keys` by `map` as one step that can be undone, and returns
    /// how many there were. An arrow that was tied to a shape that is not carried with it is
    /// let go, and arrows tied to what is carried follow it.
    pub fn transform(&mut self, keys: &[u64], map: &Map) -> usize {
        self.replace_with(keys, true, |element, id| element.mapped(map, id))
    }

    /// Moves the elements called `keys` by `delta`, as one step that can be undone.
    pub fn translate(&mut self, keys: &[u64], delta: Pt) -> usize {
        self.transform(keys, &Map::shift(delta))
    }

    /// Changes a setting of the elements called `keys` that it means something for, as one step
    /// that can be undone, and returns how many were changed.
    pub fn set_prop(&mut self, keys: &[u64], prop: Prop) -> usize {
        let wanted: Vec<u64> = keys
            .iter()
            .copied()
            .filter(|key| {
                self.element(*key)
                    .is_some_and(|e| e.takes(prop) && e.with_prop(prop, e.id) != **e)
            })
            .collect();
        if matches!(prop, Prop::Route(_)) {
            // A route changes where an arrow meets the shapes it is tied to.
            let stack = self.elements.clone();
            return self.replace_with(&wanted, false, |element, id| {
                follow_among(&element.with_prop(prop, id), &stack)
            });
        }
        self.replace_with(&wanted, false, |element, id| element.with_prop(prop, id))
    }

    /// Changes the label of the shape `key` as one step, when it changed.
    pub fn set_label(&mut self, key: u64, label: &str) -> bool {
        let same = self
            .element(key)
            .is_none_or(|e| e.label == label.trim_matches(['\n', '\r']).trim_end());
        !same && self.replace_with(&[key], false, |e, id| e.with_label(label, id)) > 0
    }

    /// Changes the text of `key` as one step, when it changed.
    pub fn set_text(&mut self, key: u64, text: &str) -> bool {
        let same = self.element(key).is_none_or(|e| match &e.shape {
            Shape::Text { text: own, .. } => own == text.trim_matches(['\n', '\r']).trim_end(),
            _ => true,
        });
        !same && self.replace_with(&[key], false, |e, id| e.with_text(text, id)) > 0
    }

    /// Ties the start or the end of the arrow `key` to the element `target`, or lets it go with
    /// none, putting the end on the outline of the target.
    pub fn tie(&mut self, key: u64, start: bool, target: Option<u64>) -> bool {
        let Some(arrow) = self.element(key) else {
            return false;
        };
        let mut next = (**arrow).clone();
        if start {
            next.start_bind = target;
        } else {
            next.end_bind = target;
        }
        let next = follow_among(&next, &self.elements);
        self.replace_with(&[key], false, |_, id| Element { id, ..next.clone() }) > 0
    }

    /// Moves the start or the end of the arrow `key` to `to`, tied to the element `tie` when there
    /// is one, as one step that can be undone.
    pub fn move_end(&mut self, key: u64, start: bool, to: Pt, tie: Option<u64>) -> bool {
        let Some(arrow) = self.element(key) else {
            return false;
        };
        let next = arrow.with_end(start, to, tie);
        let next = follow_among(&next, &self.elements);
        self.replace_with(&[key], false, |_, id| Element { id, ..next.clone() }) > 0
    }

    /// Moves the run `index` (see [`Element::runs`]) of the elbow arrow `key` to the canvas point
    /// `to`, as one step that can be undone.
    pub fn bend(&mut self, key: u64, index: usize, to: Pt) -> bool {
        let Some(arrow) = self.element(key) else {
            return false;
        };
        let next = follow_among(&arrow.with_run_at(index, to, arrow.id), &self.elements);
        if next == **arrow {
            return false;
        }
        self.replace_with(&[key], false, |_, id| Element { id, ..next.clone() }) > 0
    }

    /// Puts what `make` builds from each element of `keys` in its place, under a new name, as
    /// one step of the history, and returns how many there were. With `geometry` the arrows
    /// that are tied to the elements follow them.
    pub(super) fn replace_with(
        &mut self,
        keys: &[u64],
        geometry: bool,
        make: impl Fn(&Element, u64) -> Element,
    ) -> usize {
        self.finish_erase();
        let mut next = self.next_id;
        let plan = self.plan(keys, geometry, &make, &mut next);
        self.next_id = next;
        let pairs: Vec<_> = plan
            .into_iter()
            .map(|(at, new)| {
                (
                    std::mem::replace(&mut self.elements[at], Arc::clone(&new)),
                    new,
                )
            })
            .collect();
        let count = pairs.len();
        if count > 0 {
            self.record(Edit::Replaced(pairs));
        }
        count
    }

    /// What carrying the elements called `keys` by `map` would make of them and of the arrows
    /// tied to them, without doing it: for showing it while it is being dragged.
    pub fn preview(&self, keys: &[u64], map: &Map) -> Vec<Arc<Element>> {
        let mut next = self.next_id;
        self.plan(
            keys,
            true,
            &|element, id| element.mapped(map, id),
            &mut next,
        )
        .into_iter()
        .map(|(_, element)| element)
        .collect()
    }

    /// The places in the stack that change and what goes in each, when `make` is applied to the
    /// elements called `keys`; new names are taken from `next_id`.
    fn plan(
        &self,
        keys: &[u64],
        geometry: bool,
        make: &dyn Fn(&Element, u64) -> Element,
        next_id: &mut u64,
    ) -> Vec<(usize, Arc<Element>)> {
        let mut stack = self.elements.clone();
        let mut changed = Vec::new();
        for (at, slot) in stack.iter_mut().enumerate() {
            if keys.contains(&slot.key) {
                let id = *next_id;
                *next_id += 1;
                *slot = Arc::new(make(slot, id));
                changed.push(at);
            }
        }
        if geometry {
            keep_arrows_tied(&mut stack, &self.elements, keys, &mut changed, next_id);
        }
        changed.sort_unstable();
        changed.dedup();
        changed
            .into_iter()
            .map(|at| (at, Arc::clone(&stack[at])))
            .collect()
    }

    /// Moves the elements called `keys` in the stack as one step that can be undone, and reports
    /// whether anything moved.
    pub fn reorder(&mut self, keys: &[u64], order: Order) -> bool {
        self.finish_erase();
        let picked = |element: &Arc<Element>| keys.contains(&element.key);
        let before = self.elements.clone();
        let mut after = before.clone();
        match order {
            Order::Front => after.sort_by_key(|element| picked(element)),
            Order::Back => after.sort_by_key(|element| !picked(element)),
            Order::Forward => {
                for at in (0..after.len().saturating_sub(1)).rev() {
                    if picked(&after[at]) && !picked(&after[at + 1]) {
                        after.swap(at, at + 1);
                    }
                }
            }
            Order::Backward => {
                for at in 1..after.len() {
                    if picked(&after[at]) && !picked(&after[at - 1]) {
                        after.swap(at, at - 1);
                    }
                }
            }
        }
        let same = before.iter().zip(&after).all(|(a, b)| Arc::ptr_eq(a, b));
        if same {
            return false;
        }
        self.elements.clone_from(&after);
        self.record(Edit::Reordered { before, after });
        true
    }

    /// Puts copies of `elements` on top, moved by `delta`, as one step that can be undone, and
    /// returns the keys of the copies. A copy of an arrow is tied to the copy of what the arrow
    /// was tied to when that is copied too, and to nothing otherwise.
    pub fn insert_copies<'a>(
        &mut self,
        elements: impl IntoIterator<Item = &'a Element>,
        delta: Pt,
    ) -> Vec<u64> {
        self.finish_erase();
        let sources: Vec<&Element> = elements.into_iter().collect();
        let mut renamed: HashMap<u64, u64> = HashMap::new();
        // A group that is copied is a group of its own: the copies are not in the original.
        let mut regrouped: HashMap<u64, u64> = HashMap::new();
        for source in &sources {
            let id = self.take_id();
            renamed.insert(source.key, id);
            for group in &source.groups {
                if !regrouped.contains_key(group) {
                    let fresh = self.take_id();
                    regrouped.insert(*group, fresh);
                }
            }
        }
        let mut inserted = Vec::new();
        for source in sources {
            let id = renamed[&source.key];
            let mut copy = source.moved(delta, id).bounded();
            copy.key = id;
            copy.start_bind = copy.start_bind.and_then(|key| renamed.get(&key).copied());
            copy.end_bind = copy.end_bind.and_then(|key| renamed.get(&key).copied());
            copy.groups = source.groups.iter().map(|group| regrouped[group]).collect();
            let at = self.elements.len();
            let copy = Arc::new(copy);
            self.elements.push(Arc::clone(&copy));
            inserted.push((at, copy));
        }
        let keys = inserted.iter().map(|(_, element)| element.key).collect();
        if !inserted.is_empty() {
            self.record(Edit::Inserted(inserted));
        }
        keys
    }

    /// Puts copies of the elements called `keys` on top, moved by `delta`, and returns the keys
    /// of the copies.
    pub fn duplicate(&mut self, keys: &[u64], delta: Pt) -> Vec<u64> {
        let sources: Vec<Element> = self
            .elements
            .iter()
            .filter(|element| keys.contains(&element.key))
            .map(|element| (**element).clone())
            .collect();
        self.insert_copies(&sources, delta)
    }

    /// The names of the files of the pictures on the canvas.
    pub fn image_files(&self) -> Vec<&str> {
        image_files(&self.elements)
    }

    /// The names of the files of the pictures that are on the canvas or that undoing or redoing
    /// brings back, which are the ones that must be kept.
    pub fn kept_image_files(&self) -> HashSet<&str> {
        let mut files: HashSet<&str> = self.image_files().into_iter().collect();
        for edit in self.undo.iter().chain(&self.redo) {
            for element in edit.elements() {
                if let Shape::Image { file, .. } = &element.shape {
                    files.insert(file);
                }
            }
        }
        for (_, element) in &self.erased {
            if let Shape::Image { file, .. } = &element.shape {
                files.insert(file);
            }
        }
        files
    }

    /// Takes everything off the canvas, as one step that can be undone.
    pub fn clear(&mut self) {
        self.finish_erase();
        let removed: Vec<_> = self
            .elements
            .drain(..)
            .map(|element| (0, element))
            .collect();
        if !removed.is_empty() {
            self.record(Edit::Removed(removed));
        }
    }

    /// Whether there is a step to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || !self.erased.is_empty()
    }

    /// Whether there is a step to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Undoes the last step and reports whether there was one.
    pub fn undo(&mut self) -> bool {
        self.finish_erase();
        let Some(edit) = self.undo.pop() else {
            return false;
        };
        self.revert(&edit);
        self.redo.push(edit);
        true
    }

    /// Does again what was undone last and reports whether there was anything.
    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        self.apply(&edit);
        self.undo.push(edit);
        true
    }

    fn revert(&mut self, edit: &Edit) {
        match edit {
            Edit::Inserted(list) => {
                for (_, element) in list {
                    self.take_out(element.id);
                }
            }
            Edit::Removed(removed) => {
                for (at, element) in removed.iter().rev() {
                    self.elements
                        .insert((*at).min(self.elements.len()), Arc::clone(element));
                }
            }
            Edit::Replaced(pairs) => self.swap(pairs.iter().map(|(old, new)| (new.id, old))),
            Edit::Reordered { before, .. } => self.elements.clone_from(before),
            Edit::Group(edits) => edits.iter().rev().for_each(|edit| self.revert(edit)),
        }
    }

    fn apply(&mut self, edit: &Edit) {
        match edit {
            Edit::Inserted(list) => {
                for (at, element) in list {
                    self.elements
                        .insert((*at).min(self.elements.len()), Arc::clone(element));
                }
            }
            Edit::Removed(removed) => {
                for (_, element) in removed {
                    self.take_out(element.id);
                }
            }
            Edit::Replaced(pairs) => self.swap(pairs.iter().map(|(old, new)| (old.id, new))),
            Edit::Reordered { after, .. } => self.elements.clone_from(after),
            Edit::Group(edits) => edits.iter().for_each(|edit| self.apply(edit)),
        }
    }

    /// Puts each element of `with` where the element called by its first half is.
    fn swap<'a>(&mut self, with: impl Iterator<Item = (u64, &'a Arc<Element>)>) {
        for (id, element) in with {
            if let Some(slot) = self.elements.iter_mut().find(|slot| slot.id == id) {
                *slot = Arc::clone(element);
            }
        }
    }

    fn take_out(&mut self, id: u64) {
        self.elements.retain(|element| element.id != id);
    }
}

/// The most elbow arrows that are tied to shapes which are routed again at once. Each one looks
/// through the whole drawing for what is in its way, so in a drawing of tens of thousands the work
/// would keep the editor busy for minutes: the arrows past this keep the route they were saved
/// with.
const MOST_ROUTED: usize = 500;

/// Works out the routes of the elbow arrows among `elements` that are tied to shapes again.
fn reroute(elements: &mut [Arc<Element>]) {
    let stack = elements.to_vec();
    let mut routed_arrows = 0;
    for slot in elements {
        if slot.route == Route::Elbow && (slot.start_bind.is_some() || slot.end_bind.is_some()) {
            if routed_arrows == MOST_ROUTED {
                break;
            }
            routed_arrows += 1;
            let routed = follow_among(slot, &stack);
            if routed != **slot {
                *slot = Arc::new(routed);
            }
        }
    }
}

/// How far from the ways between its ends an arrow takes notice of a shape that moves, in canvas
/// units: a shape that comes closer is one it may have to go around, and one that leaves is one it
/// may not have to any more.
const NOTICE: f32 = 24.0;

/// The box around the path of the arrow and the straight way between its ends, which is where
/// a shape would be in its way.
fn route_reach(arrow: &Element) -> (Pt, Pt) {
    let mut points = arrow.route_points();
    if let Shape::Arrow { from, to } = arrow.shape {
        points.extend([from, to]);
    }
    let fold = |(min, max): (Pt, Pt), p: &Pt| {
        (
            [min[0].min(p[0]), min[1].min(p[1])],
            [max[0].max(p[0]), max[1].max(p[1])],
        )
    };
    let (min, max) = points.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), fold);
    (
        [min[0] - NOTICE, min[1] - NOTICE],
        [max[0] + NOTICE, max[1] + NOTICE],
    )
}

/// Lets go of the ends of the arrows among `keys` that are tied to elements outside them, and
/// puts the ends of the arrows that are tied to elements among them back on those. Elbow arrows
/// that are tied to something and have an element among `keys` come into their way, or leave it,
/// are routed again. `before` is the stack as it was, `changed` lists the places in `stack`
/// that were changed, and gets the ones that are changed here.
fn keep_arrows_tied(
    stack: &mut [Arc<Element>],
    before: &[Arc<Element>],
    keys: &[u64],
    changed: &mut Vec<usize>,
    next_id: &mut u64,
) {
    let inside = |bind: Option<u64>| bind.is_some_and(|key| keys.contains(&key));
    // Where the elements that are carried are and were.
    let moved: Vec<(Pt, Pt)> = before
        .iter()
        .chain(stack.iter())
        .filter(|element| element.is_bindable() && keys.contains(&element.key))
        .map(|element| element.bounds())
        .collect();
    #[allow(
        clippy::needless_range_loop,
        reason = "the others are looked at while one is changed"
    )]
    for at in 0..stack.len() {
        let arrow = &stack[at];
        if !matches!(arrow.shape, Shape::Arrow { .. }) {
            continue;
        }
        let own = keys.contains(&arrow.key);
        let (start, end) = (arrow.start_bind, arrow.end_bind);
        let keeps_start = !own || inside(start);
        let keeps_end = !own || inside(end);
        let follows = inside(start) || inside(end);
        let in_the_way = !moved.is_empty()
            && arrow.route == Route::Elbow
            && (start.is_some() || end.is_some())
            && {
                let (min, max) = route_reach(arrow);
                moved.iter().any(|(low, high)| {
                    low[0] <= max[0] && high[0] >= min[0] && low[1] <= max[1] && high[1] >= min[1]
                })
            };
        let lets_go = (start.is_some() && !keeps_start) || (end.is_some() && !keeps_end);
        if !follows && !lets_go && !in_the_way {
            continue;
        }
        let mut next = (**arrow).clone();
        if !keeps_start {
            next.start_bind = None;
        }
        if !keeps_end {
            next.end_bind = None;
        }
        let mut next = follow_among(&next, stack);
        if next == **arrow {
            continue;
        }
        next.id = *next_id;
        *next_id += 1;
        stack[at] = Arc::new(next);
        changed.push(at);
    }
}

fn group(mut steps: Vec<Edit>) -> Edit {
    if steps.len() == 1 {
        steps.remove(0)
    } else {
        Edit::Group(steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::shape::LIMIT;
    use crate::drawing::style::{Fill, Ink};

    fn style() -> Style {
        Style {
            ink: Ink::Blue,
            width: 2.0,
            ..Style::default()
        }
    }

    fn rect(board: &mut Board, x: f32) -> u64 {
        let shape = Shape::rect([x, 0.0], [x + 50.0, 50.0]).expect("big enough");
        board.add(shape, &style()).key
    }

    fn arrow(board: &mut Board, from: Pt, to: Pt) -> u64 {
        board
            .add(Shape::arrow(from, to).expect("long enough"), &style())
            .key
    }

    fn keys(board: &Board) -> Vec<u64> {
        board.elements().iter().map(|element| element.key).collect()
    }

    #[test]
    fn adding_can_be_undone_and_redone() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        assert_eq!(keys(&board), [a, b]);
        assert!(board.undo());
        assert_eq!(keys(&board), [a]);
        assert!(board.redo());
        assert_eq!(keys(&board), [a, b]);
        assert!(!board.redo());
    }

    #[test]
    fn a_new_edit_forgets_what_could_be_redone() {
        let mut board = Board::new("d");
        rect(&mut board, 0.0);
        board.undo();
        assert!(board.can_redo());
        rect(&mut board, 10.0);
        assert!(!board.can_redo());
    }

    #[test]
    fn a_sweep_of_the_eraser_is_one_step() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        let c = rect(&mut board, 200.0);
        assert!(board.erase_at([0.0, 25.0], 3.0));
        assert!(board.erase_at([200.0, 25.0], 3.0));
        assert!(!board.erase_at([500.0, 500.0], 3.0));
        board.finish_erase();
        assert_eq!(keys(&board), [b]);
        assert!(board.undo());
        assert_eq!(keys(&board), [a, b, c], "both come back, in their places");
        assert!(board.redo());
        assert_eq!(keys(&board), [b]);
    }

    #[test]
    fn undoing_while_the_eraser_is_down_ends_its_sweep_first() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        board.erase_at([0.0, 25.0], 3.0);
        assert!(board.can_undo());
        board.undo();
        assert_eq!(keys(&board), [a]);
    }

    #[test]
    fn clearing_can_be_undone_in_the_same_order() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        let c = rect(&mut board, 200.0);
        board.clear();
        assert!(board.is_empty());
        board.undo();
        assert_eq!(keys(&board), [a, b, c]);
    }

    #[test]
    fn the_history_is_bounded() {
        let mut board = Board::new("d");
        for i in 0..HISTORY + 20 {
            #[allow(clippy::cast_precision_loss)]
            rect(&mut board, i as f32);
        }
        let mut undone = 0;
        while board.undo() {
            undone += 1;
        }
        assert_eq!(undone, HISTORY);
        assert_eq!(board.elements().len(), 20);
    }

    #[test]
    fn a_drawing_round_trips_and_goes_on_numbering_after_the_last_id() {
        let mut board = Board::new("Sketch");
        rect(&mut board, 0.0);
        rect(&mut board, 100.0);
        board.set_view(View {
            origin: [5.0, 6.0],
            zoom: 2.0,
        });
        let bytes = board.saved().to_bytes().expect("serializes");
        let mut back = Board::parse(&bytes).expect("parses");
        assert_eq!(back.title(), "Sketch");
        assert_eq!(back.view(), board.view());
        assert_eq!(keys(&back), keys(&board));
        assert_eq!(rect(&mut back, 300.0), 3);
        assert!(!Board::parse(&bytes).expect("parses").can_undo());
    }

    #[test]
    fn a_folded_panel_is_kept_with_the_drawing_and_an_open_one_is_not_written() {
        let mut board = Board::new("d");
        let open = String::from_utf8(board.saved().to_bytes().expect("serializes")).expect("text");
        assert!(!open.contains("folded"), "{open}");
        assert!(!board.folded());
        board.set_folded(true);
        let bytes = board.saved().to_bytes().expect("serializes");
        assert!(Board::parse(&bytes).expect("parses").folded());
        assert!(!board.can_undo(), "folding the panel is no edit");
    }

    #[test]
    fn the_grid_is_kept_with_the_drawing_and_a_hidden_one_is_not_written() {
        let mut board = Board::new("d");
        let hidden =
            String::from_utf8(board.saved().to_bytes().expect("serializes")).expect("text");
        assert!(!hidden.contains("grid"), "{hidden}");
        assert!(!board.grid());
        board.set_grid(true);
        let bytes = board.saved().to_bytes().expect("serializes");
        assert!(Board::parse(&bytes).expect("parses").grid());
        assert!(!board.can_undo(), "showing the grid is no edit");
    }

    #[test]
    fn a_drawing_from_before_keys_and_stacking_looks_as_it_did() {
        let old = r#"{"title":"Old","elements":[
            {"id":1,"shape":{"type":"stroke","points":[[0,0],[5,5]]},"ink":"red","width":2.5},
            {"id":2,"shape":{"type":"image","min":[0,0],"max":[50,50],"file":"a.png"}},
            {"id":3,"shape":{"type":"arrow","from":[0,0],"to":[9,9]}}]}"#;
        let board = Board::parse(old.as_bytes()).expect("parses");
        assert_eq!(
            keys(&board),
            [2, 1, 3],
            "the picture was always drawn first"
        );
        assert!(board.elements().iter().all(|e| e.key == e.id));
        let again = Board::parse(&board.saved().to_bytes().expect("serializes")).expect("parses");
        assert_eq!(keys(&again), [2, 1, 3]);
        let mut next = again;
        assert!(rect(&mut next, 0.0) > 3);
    }

    #[test]
    fn a_picture_stays_where_it_was_put_in_a_new_drawing() {
        let mut board = Board::new("d");
        rect(&mut board, 0.0);
        let picture = board.add_element(
            Element::new(
                99,
                Shape::image([0.0, 0.0], [40.0, 30.0], "a.png"),
                &Style::default(),
            ),
            Place::Bottom,
        );
        let bytes = board.saved().to_bytes().expect("serializes");
        let back = Board::parse(&bytes).expect("parses");
        assert_eq!(back.elements()[0].key, picture.key);
        let stacked = Board::parse(
            br#"{"version":2,"elements":[
            {"id":1,"shape":{"type":"stroke","points":[[0,0],[5,5]]}},
            {"id":2,"shape":{"type":"image","min":[0,0],"max":[50,50],"file":"a.png"}}]}"#,
        )
        .expect("parses");
        assert_eq!(keys(&stacked), [1, 2], "a new file keeps its order");
    }

    #[test]
    fn the_bounds_cover_everything() {
        let mut board = Board::new("d");
        assert_eq!(board.bounds(), None);
        rect(&mut board, 0.0);
        rect(&mut board, 100.0);
        let (min, max) = board.bounds().expect("not empty");
        assert!(min[0] <= 0.0 && max[0] >= 150.0);
    }

    fn picture(board: &mut Board, x: f32) -> u64 {
        board
            .add(
                Shape::image([x, 0.0], [40.0, 30.0], "a.png"),
                &Style::default(),
            )
            .key
    }

    #[test]
    fn removing_elements_is_one_step_that_puts_them_back_in_their_places() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        let c = rect(&mut board, 200.0);
        assert_eq!(board.remove(&[a, c, 99]), 2);
        assert_eq!(keys(&board), [b]);
        assert_eq!(board.remove(&[99]), 0, "nothing to take is no step");
        assert!(board.undo());
        assert_eq!(keys(&board), [a, b, c]);
        assert!(board.redo());
        assert_eq!(keys(&board), [b]);
    }

    #[test]
    fn moving_elements_keeps_their_keys_and_can_be_undone_and_redone() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        let ids_before: Vec<u64> = board.elements().iter().map(|e| e.id).collect();
        assert_eq!(board.translate(&[a, b], [5.0, 7.0]), 2);
        assert_eq!(keys(&board), [a, b], "they keep their places in the stack");
        let ids: Vec<u64> = board.elements().iter().map(|e| e.id).collect();
        assert!(
            ids.iter().all(|id| !ids_before.contains(id)),
            "each is a new version"
        );
        let (min, _) = board.element(a).expect("there").bounds();
        assert!((min[0] - 4.0).abs() < 0.01, "moved right by 5 from -1");
        assert!(board.undo());
        let back: Vec<u64> = board.elements().iter().map(|e| e.id).collect();
        assert_eq!(back, ids_before);
        assert!(board.redo());
        assert_eq!(
            board.elements().iter().map(|e| e.id).collect::<Vec<_>>(),
            ids
        );
    }

    #[test]
    fn moving_nothing_is_no_step() {
        let mut board = Board::new("d");
        assert_eq!(board.translate(&[7], [1.0, 1.0]), 0);
        assert!(!board.can_undo());
    }

    #[test]
    fn a_new_element_after_a_move_never_takes_a_name_in_use() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        board.translate(&[a], [1.0, 1.0]);
        let moved_id = board.element(a).expect("there").id;
        let fresh = rect(&mut board, 50.0);
        assert!(fresh > moved_id);
        let bytes = board.saved().to_bytes().expect("serializes");
        let mut again = Board::parse(&bytes).expect("parses");
        assert!(rect(&mut again, 70.0) > fresh);
    }

    #[test]
    fn a_setting_is_changed_for_what_has_it_as_one_step() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = picture(&mut board, 100.0);
        let c = arrow(&mut board, [0.0, 100.0], [50.0, 100.0]);
        assert_eq!(
            board.set_prop(&[a, b, c], Prop::Fill(Fill::Solid)),
            1,
            "only the rectangle"
        );
        assert_eq!(board.element(a).expect("there").fill, Fill::Solid);
        assert_eq!(
            board.set_prop(&[a], Prop::Fill(Fill::Solid)),
            0,
            "already so: no step"
        );
        assert!(board.undo());
        assert_eq!(board.element(a).expect("there").fill, Fill::None);
    }

    #[test]
    fn a_label_and_a_text_change_only_when_they_differ() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        assert!(board.set_label(a, "hello\n"));
        assert_eq!(board.element(a).expect("there").label, "hello");
        assert!(!board.set_label(a, "hello"));
        let t = board
            .add(
                Shape::text([0.0, 0.0], "one", 20.0).expect("not blank"),
                &style(),
            )
            .key;
        assert!(board.set_text(t, "two"));
        assert!(!board.set_text(t, "two"));
        assert!(
            !board.set_text(a, "nothing to say"),
            "a rectangle has no text of its own"
        );
    }

    #[test]
    fn an_elbow_arrow_read_from_a_file_goes_around_the_shapes_it_is_tied_to() {
        let first = Element::new(
            1,
            Shape::rect([0.0, 0.0], [200.0, 100.0]).expect("big"),
            &style(),
        );
        let second = Element::new(
            2,
            Shape::rect([150.0, 110.0], [350.0, 210.0]).expect("big"),
            &style(),
        );
        let mut arrow = Element::new(
            3,
            Shape::arrow([206.0, 50.0], [144.0, 160.0]).expect("long"),
            &Style {
                route: Route::Elbow,
                ..style()
            },
        );
        arrow.start_bind = Some(1);
        arrow.end_bind = Some(2);
        let saved = Saved {
            version: 2,
            elements: [first, second, arrow].map(Arc::new).to_vec(),
            ..Saved::default()
        };
        let board = Board::parse(&saved.to_bytes().expect("writes")).expect("reads");
        let read = board.element(3).expect("there");
        assert!(read.route_points().len() > 4, "{:?}", read.route_points());
    }

    #[test]
    fn elements_move_in_the_stack_one_step_or_all_the_way() {
        let mut board = Board::new("d");
        let [a, b, c, d] = [0.0, 1.0, 2.0, 3.0].map(|x| rect(&mut board, x * 100.0));
        assert!(board.reorder(&[b], Order::Forward));
        assert_eq!(keys(&board), [a, c, b, d]);
        assert!(board.reorder(&[a, b], Order::Front));
        assert_eq!(keys(&board), [c, d, a, b]);
        assert!(
            !board.reorder(&[a, b], Order::Front),
            "already there: no step"
        );
        assert!(board.reorder(&[d], Order::Back));
        assert_eq!(keys(&board), [d, c, a, b]);
        assert!(board.reorder(&[a], Order::Backward));
        assert_eq!(keys(&board), [d, a, c, b]);
        assert!(board.undo());
        assert_eq!(keys(&board), [d, c, a, b]);
        assert!(board.undo() && board.undo() && board.undo());
        assert_eq!(keys(&board), [a, b, c, d]);
        assert!(board.redo());
        assert_eq!(keys(&board), [a, c, b, d]);
    }

    #[test]
    fn two_picked_elements_move_forward_together() {
        let mut board = Board::new("d");
        let [a, b, c, d] = [0.0, 1.0, 2.0, 3.0].map(|x| rect(&mut board, x * 100.0));
        assert!(board.reorder(&[a, b], Order::Forward));
        assert_eq!(keys(&board), [c, a, b, d]);
        assert!(
            !board.reorder(&[b, d], Order::Forward),
            "the one in front blocks the other"
        );
        assert_eq!(keys(&board), [c, a, b, d]);
    }

    #[test]
    fn copies_are_new_elements_on_top_and_arrows_among_them_follow_the_copies() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 200.0);
        let line = arrow(&mut board, [50.0, 25.0], [200.0, 25.0]);
        board.tie(line, true, Some(a));
        board.tie(line, false, Some(b));
        let copies = board.duplicate(&[a, b, line], [0.0, 300.0]);
        assert_eq!(copies.len(), 3);
        assert!(copies.iter().all(|key| ![a, b, line].contains(key)));
        let copied_arrow = board.element(copies[2]).expect("there");
        assert_eq!(copied_arrow.start_bind, Some(copies[0]));
        assert_eq!(copied_arrow.end_bind, Some(copies[1]));
        // Copied alone, the arrow is tied to nothing.
        let alone = board.duplicate(&[line], [10.0, 10.0]);
        let alone = board.element(alone[0]).expect("there");
        assert_eq!((alone.start_bind, alone.end_bind), (None, None));
        let count = board.elements().len();
        assert!(board.undo());
        assert_eq!(board.elements().len(), count - 1);
        assert!(board.undo());
        assert_eq!(board.elements().len(), count - 4);
    }

    #[test]
    fn an_elbow_arrow_goes_round_a_shape_moved_into_its_way_and_straight_again_when_it_leaves() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 400.0);
        let wall = rect(&mut board, 200.0);
        board.translate(&[wall], [0.0, 1000.0]);
        let line = arrow(&mut board, [50.0, 25.0], [400.0, 25.0]);
        board.tie(line, true, Some(a));
        board.tie(line, false, Some(b));
        board.set_prop(&[line], Prop::Route(Route::Elbow));
        let corners = |board: &Board| board.element(line).expect("there").route_points().len();
        assert_eq!(corners(&board), 2, "nothing is in its way");
        board.translate(&[wall], [0.0, -1000.0]);
        assert!(
            corners(&board) > 2,
            "it goes round the shape now in its way"
        );
        board.translate(&[wall], [0.0, 1000.0]);
        assert_eq!(corners(&board), 2, "and straight again once it is gone");
        // One step of the history undoes the move and what it did to the arrow.
        assert!(board.undo());
        assert!(corners(&board) > 2);
    }

    #[test]
    fn an_arrow_follows_the_shape_it_is_tied_to_and_is_let_go_when_moved_alone() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 300.0);
        let line = arrow(&mut board, [50.0, 25.0], [300.0, 25.0]);
        board.tie(line, true, Some(a));
        board.tie(line, false, Some(b));
        let end = |board: &Board| match board.element(line).expect("there").shape {
            Shape::Arrow { to, .. } => to,
            _ => panic!("an arrow"),
        };
        let at_first = end(&board);
        board.translate(&[b], [0.0, 200.0]);
        let followed = end(&board);
        assert!(
            followed[1] > at_first[1] + 50.0,
            "{at_first:?} -> {followed:?}"
        );
        assert_eq!(board.element(line).expect("there").end_bind, Some(b));
        // One step brings it all back: the shape and the arrow.
        assert!(board.undo());
        assert_eq!(end(&board), at_first);
        assert!(board.redo());
        // Moved on its own, the arrow comes away from what it was tied to.
        board.translate(&[line], [0.0, -100.0]);
        let loose = board.element(line).expect("there");
        assert_eq!((loose.start_bind, loose.end_bind), (None, None));
        assert!(board.undo());
        assert_eq!(board.element(line).expect("there").end_bind, Some(b));
    }

    #[test]
    fn an_arrow_moved_with_its_shapes_stays_tied() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 300.0);
        let line = arrow(&mut board, [50.0, 25.0], [300.0, 25.0]);
        board.tie(line, true, Some(a));
        board.tie(line, false, Some(b));
        board.translate(&[a, b, line], [10.0, 10.0]);
        let moved = board.element(line).expect("there");
        assert_eq!((moved.start_bind, moved.end_bind), (Some(a), Some(b)));
    }

    #[test]
    fn removing_a_shape_lets_go_of_the_arrows_tied_to_it_in_the_same_step() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let line = arrow(&mut board, [50.0, 25.0], [300.0, 25.0]);
        board.tie(line, true, Some(a));
        assert_eq!(board.remove(&[a]), 1);
        assert_eq!(board.element(line).expect("there").start_bind, None);
        assert!(board.undo());
        assert_eq!(board.element(line).expect("there").start_bind, Some(a));
        assert!(board.element(a).is_some());
        // The same for what the eraser takes.
        board.erase_at([0.0, 25.0], 3.0);
        board.finish_erase();
        assert_eq!(board.element(line).expect("there").start_bind, None);
        assert!(board.undo());
        assert_eq!(board.element(line).expect("there").start_bind, Some(a));
    }

    #[test]
    fn an_arrow_added_tied_to_shapes_is_put_on_them() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let mut line = Element::new(
            77,
            Shape::arrow([20.0, 20.0], [400.0, 20.0]).expect("long"),
            &style(),
        );
        line.start_bind = Some(a);
        let line = board.add_element(line, Place::Top);
        let Shape::Arrow { from, .. } = line.shape else {
            panic!("an arrow")
        };
        assert!(
            from[0] > 50.0,
            "on the outline of the rectangle, not inside: {from:?}"
        );
    }

    #[test]
    fn the_files_of_the_pictures_are_listed_with_those_that_undoing_brings_back() {
        let mut board = Board::new("d");
        rect(&mut board, 0.0);
        let p = picture(&mut board, 0.0);
        assert_eq!(board.image_files(), ["a.png"]);
        board.remove(&[p]);
        assert_eq!(board.image_files().len(), 0);
        assert!(
            board.kept_image_files().contains("a.png"),
            "undoing brings it back"
        );
    }

    #[test]
    fn a_selection_can_be_saved_alone() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        rect(&mut board, 100.0);
        let saved = board.saved_of(&[a].into());
        assert_eq!(saved.elements.len(), 1);
        assert_eq!(saved.title, "d");
    }

    #[test]
    fn what_a_drag_shows_is_what_it_makes() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 300.0);
        let line = arrow(&mut board, [50.0, 25.0], [300.0, 25.0]);
        board.tie(line, true, Some(a));
        board.tie(line, false, Some(b));
        let map = Map::resizing(
            crate::drawing::Frame::upright([300.0, 0.0], [350.0, 50.0]),
            crate::drawing::Handle::SouthEast,
            [450.0, 200.0],
            (false, false),
        );
        let shown = board.preview(&[b], &map);
        assert_eq!(shown.len(), 2, "the shape and the arrow tied to it");
        assert!(
            board.element(b).is_some_and(|e| e.bounds().1[0] < 400.0),
            "nothing changed yet"
        );
        let made = {
            board.transform(&[b], &map);
            [b, line].map(|key| board.element(key).expect("there").shape.clone())
        };
        let mut seen: Vec<_> = shown.iter().map(|e| (e.key, e.shape.clone())).collect();
        seen.sort_by_key(|(key, _)| *key);
        let mut wanted = vec![(b, made[0].clone()), (line, made[1].clone())];
        wanted.sort_by_key(|(key, _)| *key);
        assert_eq!(seen, wanted);
    }

    #[test]
    fn an_end_of_an_arrow_is_moved_and_tied_in_one_step() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 300.0);
        let line = arrow(&mut board, [200.0, 25.0], [250.0, 25.0]);
        assert!(board.move_end(line, false, [320.0, 25.0], Some(b)));
        let tied = board.element(line).expect("there");
        assert_eq!(tied.end_bind, Some(b));
        let Shape::Arrow { to, .. } = tied.shape else {
            panic!("an arrow")
        };
        assert!(
            to[0] < 300.0 && to[0] > 280.0,
            "on the near side of the shape: {to:?}"
        );
        assert!(board.move_end(line, true, [10.0, 10.0], Some(a)));
        assert!(board.undo());
        assert_eq!(board.element(line).expect("there").start_bind, None);
        assert!(board.undo());
        assert_eq!(board.element(line).expect("there").end_bind, None);
        assert!(!board.move_end(999, true, [0.0, 0.0], None));
    }

    #[test]
    fn a_title_is_trimmed() {
        let mut board = Board::new("a");
        board.set_title("  Plan  ");
        assert_eq!(board.title(), "Plan");
    }

    #[test]
    fn a_file_with_absurd_numbers_is_read_with_numbers_that_can_be_drawn() {
        let text = br#"{"version":2,"grid":true,"view":{"origin":[1e30,-1e30],"zoom":-4.0},
            "elements":[{"id":1,"shape":{"type":"rect","min":[-1e30,0.0],"max":[1e30,1e30]},
            "opacity":50.0,"width":-3.0,"angle":1e30,"sketchy":true,"fill":"hatch"}]}"#;
        let board = Board::parse(text).expect("reads");
        let view = board.view();
        assert!(
            view.zoom >= crate::drawing::view::MIN_ZOOM
                && view.zoom <= crate::drawing::view::MAX_ZOOM
        );
        assert!(view.origin.iter().all(|c| c.abs() <= LIMIT));
        let Shape::Rect { min, max } = board.elements()[0].shape else {
            panic!("a rectangle")
        };
        assert!([min, max].iter().flatten().all(|c| c.abs() <= LIMIT));
        let element = &board.elements()[0];
        assert!((0.0..=1.0).contains(&element.opacity));
        assert!(element.width >= 0.0);
        assert!(element.angle.abs() <= 1.0e4);
        // Making what is drawn of it ends.
        let _ = element.parts();
    }

    #[test]
    fn copies_of_elements_are_kept_to_the_limits_too() {
        let mut board = Board::new("d");
        let key = rect(&mut board, 0.0);
        let source = board.elements()[0].clone();
        assert_eq!(source.key, key);
        let inserted = board.insert_copies([&*source], [1.0e30, 0.0]);
        let copy = board
            .elements()
            .iter()
            .find(|element| element.key == inserted[0])
            .expect("inserted");
        let Shape::Rect { min, max } = copy.shape else {
            panic!("a rectangle")
        };
        assert!([min, max].iter().flatten().all(|c| c.abs() <= LIMIT));
    }
}
