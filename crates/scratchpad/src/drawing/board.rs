//! The drawing being edited, with what can be undone and redone.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::geometry::Pt;
use super::shape::{Element, Ink, Shape};
use super::view::View;

/// How many edits are remembered for undoing.
const HISTORY: usize = 1000;

/// A drawing as its file keeps it. Elements are shared, so taking one to write it off the
/// interface's thread costs a pointer for each, however many strokes there are.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Saved {
    /// What the drawing is called.
    #[serde(default)]
    pub title: String,
    /// How the canvas was seen.
    #[serde(default)]
    pub view: View,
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
}

/// The box around `elements`: its top left and bottom right.
pub(crate) fn bounds_of(elements: &[Arc<Element>]) -> Option<(Pt, Pt)> {
    elements
        .iter()
        .map(|element| element.bounds())
        .reduce(|a, b| {
            (
                [a.0[0].min(b.0[0]), a.0[1].min(b.0[1])],
                [a.1[0].max(b.1[0]), a.1[1].max(b.1[1])],
            )
        })
}

/// One step of the history.
#[derive(Clone, Debug)]
enum Edit {
    Added(Arc<Element>),
    /// Elements taken away, each with the place it had when it was, in the order they went.
    Removed(Vec<(usize, Arc<Element>)>),
    /// Elements put in the place of others: each pair is what was and what is.
    Replaced(Vec<(Arc<Element>, Arc<Element>)>),
}

/// A drawing with its history.
#[derive(Debug, Default)]
pub struct Board {
    title: String,
    view: View,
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
        let saved: Saved = serde_json::from_slice(bytes)?;
        let next_id = saved
            .elements
            .iter()
            .map(|element| element.id)
            .max()
            .map_or(1, |id| id + 1);
        Ok(Self {
            title: saved.title,
            view: saved.view,
            elements: saved.elements,
            next_id,
            ..Self::default()
        })
    }

    /// What the file keeps.
    pub fn saved(&self) -> Saved {
        Saved {
            title: self.title.clone(),
            view: self.view,
            elements: self.elements.clone(),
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

    /// Puts a new element on top and returns it.
    pub fn add(&mut self, shape: Shape, ink: Ink, width: f32) -> Arc<Element> {
        self.finish_erase();
        let element = Arc::new(Element {
            id: self.next_id,
            shape,
            ink,
            width,
        });
        self.next_id += 1;
        self.elements.push(Arc::clone(&element));
        self.record(Edit::Added(Arc::clone(&element)));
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
            self.record(Edit::Removed(erased));
        }
    }

    /// The element called `id`.
    pub fn element(&self, id: u64) -> Option<&Arc<Element>> {
        self.elements.iter().find(|element| element.id == id)
    }

    /// Takes the elements called `ids` off the canvas, as one step that can be undone, and
    /// returns how many there were.
    pub fn remove(&mut self, ids: &[u64]) -> usize {
        self.finish_erase();
        let mut removed = Vec::new();
        let mut at = 0;
        while at < self.elements.len() {
            if ids.contains(&self.elements[at].id) {
                removed.push((at, self.elements.remove(at)));
            } else {
                at += 1;
            }
        }
        let count = removed.len();
        if count > 0 {
            self.record(Edit::Removed(removed));
        }
        count
    }

    /// Moves the elements called `ids` by `delta` as one step that can be undone, and returns
    /// the names the moved elements have now, in the same order. An element that is moved is
    /// a new one, so that what was worked out for the old one is not taken for it.
    pub fn translate(&mut self, ids: &[u64], delta: Pt) -> Vec<u64> {
        self.replace_with(ids, |element, id| element.moved(delta, id))
    }

    /// Changes the box of the picture `id` as one step that can be undone, and returns the
    /// name it has now.
    pub fn resize_image(&mut self, id: u64, min: Pt, max: Pt) -> Option<u64> {
        let named = self.replace_with(&[id], |element, new| element.with_box(min, max, new));
        named.first().copied()
    }

    /// Puts what `make` builds from each element of `ids` in its place, under a new name, as
    /// one step of the history, and returns the new names in the order of `ids`.
    fn replace_with(&mut self, ids: &[u64], make: impl Fn(&Element, u64) -> Element) -> Vec<u64> {
        self.finish_erase();
        let mut pairs = Vec::new();
        for slot in &mut self.elements {
            if ids.contains(&slot.id) {
                let new = Arc::new(make(slot, self.next_id));
                self.next_id += 1;
                pairs.push((std::mem::replace(slot, Arc::clone(&new)), new));
            }
        }
        let names = ids
            .iter()
            .filter_map(|id| pairs.iter().find(|(old, _)| old.id == *id))
            .map(|(_, new)| new.id)
            .collect();
        if !pairs.is_empty() {
            self.record(Edit::Replaced(pairs));
        }
        names
    }

    /// The names of the files of the pictures on the canvas.
    pub fn image_files(&self) -> Vec<&str> {
        self.elements
            .iter()
            .filter_map(|element| match &element.shape {
                Shape::Image { file, .. } => Some(file.as_str()),
                _ => None,
            })
            .collect()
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
        match &edit {
            Edit::Added(element) => self.take_out(element.id),
            Edit::Removed(removed) => {
                for (at, element) in removed.iter().rev() {
                    self.elements
                        .insert((*at).min(self.elements.len()), Arc::clone(element));
                }
            }
            Edit::Replaced(pairs) => self.swap(pairs.iter().map(|(old, new)| (new.id, old))),
        }
        self.redo.push(edit);
        true
    }

    /// Does again what was undone last and reports whether there was anything.
    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        match &edit {
            Edit::Added(element) => self.elements.push(Arc::clone(element)),
            Edit::Removed(removed) => {
                for (_, element) in removed {
                    self.take_out(element.id);
                }
            }
            Edit::Replaced(pairs) => self.swap(pairs.iter().map(|(old, new)| (old.id, new))),
        }
        self.undo.push(edit);
        true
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(board: &mut Board, x: f32) -> u64 {
        let shape = Shape::rect([x, 0.0], [x + 50.0, 50.0]).expect("big enough");
        board.add(shape, Ink::Blue, 2.0).id
    }

    fn ids(board: &Board) -> Vec<u64> {
        board.elements().iter().map(|element| element.id).collect()
    }

    #[test]
    fn adding_can_be_undone_and_redone() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        assert_eq!(ids(&board), [a, b]);
        assert!(board.undo());
        assert_eq!(ids(&board), [a]);
        assert!(board.redo());
        assert_eq!(ids(&board), [a, b]);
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
        assert_eq!(ids(&board), [b]);
        assert!(board.undo());
        assert_eq!(ids(&board), [a, b, c], "both come back, in their places");
        assert!(board.redo());
        assert_eq!(ids(&board), [b]);
    }

    #[test]
    fn undoing_while_the_eraser_is_down_ends_its_sweep_first() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        board.erase_at([0.0, 25.0], 3.0);
        assert!(board.can_undo());
        board.undo();
        assert_eq!(ids(&board), [a]);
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
        assert_eq!(ids(&board), [a, b, c]);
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
        assert_eq!(ids(&back), ids(&board));
        assert_eq!(rect(&mut back, 300.0), 3);
        assert!(!Board::parse(&bytes).expect("parses").can_undo());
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
            .add(Shape::image([x, 0.0], [40.0, 30.0], "a.png"), Ink::Ink, 1.0)
            .id
    }

    #[test]
    fn removing_elements_is_one_step_that_puts_them_back_in_their_places() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        let c = rect(&mut board, 200.0);
        assert_eq!(board.remove(&[a, c, 99]), 2);
        assert_eq!(ids(&board), [b]);
        assert_eq!(board.remove(&[99]), 0, "nothing to take is no step");
        assert!(board.undo());
        assert_eq!(ids(&board), [a, b, c]);
        assert!(board.redo());
        assert_eq!(ids(&board), [b]);
    }

    #[test]
    fn moving_elements_renames_them_and_can_be_undone_and_redone() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let b = rect(&mut board, 100.0);
        let moved = board.translate(&[a, b], [5.0, 7.0]);
        assert_eq!(moved.len(), 2);
        assert_eq!(ids(&board), moved, "they keep their places in the stack");
        assert_ne!(moved, [a, b]);
        let (min, _) = board.element(moved[0]).expect("there").bounds();
        assert!((min[0] - 4.0).abs() < 0.01, "moved right by 5 from -1");
        assert!(board.undo());
        assert_eq!(ids(&board), [a, b]);
        assert!(board.redo());
        assert_eq!(ids(&board), moved);
        assert!(board.element(a).is_none());
    }

    #[test]
    fn moving_nothing_is_no_step() {
        let mut board = Board::new("d");
        assert_eq!(board.translate(&[7], [1.0, 1.0]), Vec::<u64>::new());
        assert!(!board.can_undo());
    }

    #[test]
    fn a_new_element_after_a_move_never_takes_a_name_in_use() {
        let mut board = Board::new("d");
        let a = rect(&mut board, 0.0);
        let moved = board.translate(&[a], [1.0, 1.0]);
        let fresh = rect(&mut board, 50.0);
        assert!(fresh > moved[0]);
        let bytes = board.saved().to_bytes().expect("serializes");
        let mut again = Board::parse(&bytes).expect("parses");
        assert!(rect(&mut again, 70.0) > fresh);
    }

    #[test]
    fn a_picture_is_resized_as_one_step() {
        let mut board = Board::new("d");
        let image = picture(&mut board, 10.0);
        let resized = board
            .resize_image(image, [10.0, 0.0], [110.0, 75.0])
            .expect("a picture");
        let (min, max) = board.element(resized).expect("there").bounds();
        assert_eq!((min, max), ([10.0, 0.0], [110.0, 75.0]));
        assert!(board.undo());
        let (_, max) = board.element(image).expect("back").bounds();
        assert_eq!(max, [50.0, 30.0]);
        assert_eq!(board.resize_image(404, [0.0, 0.0], [20.0, 20.0]), None);
    }

    #[test]
    fn the_files_of_the_pictures_are_listed() {
        let mut board = Board::new("d");
        rect(&mut board, 0.0);
        picture(&mut board, 0.0);
        assert_eq!(board.image_files(), ["a.png"]);
    }

    #[test]
    fn a_title_is_trimmed() {
        let mut board = Board::new("a");
        board.set_title("  Plan  ");
        assert_eq!(board.title(), "Plan");
    }
}
