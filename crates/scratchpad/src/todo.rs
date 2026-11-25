//! A checklist.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A place in a file a todo points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The file: relative to the project's folder when it is inside it, so that the list still
    /// works for a teammate who has the project somewhere else, and absolute otherwise.
    pub path: String,
    /// The line, counted from 1.
    pub line: u32,
}

impl Link {
    /// A link to `line` of `path`, kept relative to `root` when the file is inside it.
    pub fn new(path: &Path, line: u32, root: Option<&Path>) -> Self {
        let inside = root.and_then(|root| path.strip_prefix(root).ok());
        let path = inside.map_or_else(
            || path.to_string_lossy().into_owned(),
            |relative| {
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            },
        );
        Self { path, line }
    }

    /// The file the link points at, given the folder the list's project is in.
    pub fn resolve(&self, root: Option<&Path>) -> PathBuf {
        let path = Path::new(&self.path);
        match root {
            Some(root) if path.is_relative() => root.join(path),
            _ => path.to_path_buf(),
        }
    }

    /// The link as it is shown: the name of the file and the line.
    pub fn label(&self) -> String {
        let name = self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path);
        format!("{name}:{}", self.line)
    }
}

/// One line of a checklist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    /// Names the todo for as long as the list lives, so that a row keeps its identity while
    /// the ones around it move.
    pub id: u64,
    /// What there is to do.
    pub text: String,
    /// Whether it is done.
    #[serde(default)]
    pub done: bool,
    /// The place it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
}

/// A titled checklist, in the order the user keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoList {
    /// What the list is called.
    #[serde(default)]
    pub title: String,
    /// The todos, first to last.
    #[serde(default)]
    pub items: Vec<Todo>,
}

impl TodoList {
    /// An empty list called `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            items: Vec::new(),
        }
    }

    /// Reads a list from the text of its file.
    pub fn parse(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }

    /// The text of the file.
    pub fn to_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(std::io::Error::from)
    }

    /// Adds a todo at the end and returns its id; blank text adds nothing.
    pub fn add(&mut self, text: &str) -> Option<u64> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let id = self
            .items
            .iter()
            .map(|todo| todo.id)
            .max()
            .map_or(1, |id| id + 1);
        self.items.push(Todo {
            id,
            text: text.to_owned(),
            done: false,
            link: None,
        });
        Some(id)
    }

    fn find(&mut self, id: u64) -> Option<&mut Todo> {
        self.items.iter_mut().find(|todo| todo.id == id)
    }

    /// Flips whether a todo is done.
    pub fn toggle(&mut self, id: u64) {
        if let Some(todo) = self.find(id) {
            todo.done = !todo.done;
        }
    }

    /// Changes the text of a todo. Blank text is refused, so a todo is never emptied by
    /// accident; delete it instead.
    pub fn set_text(&mut self, id: u64, text: &str) -> bool {
        let text = text.trim();
        match self.find(id) {
            Some(todo) if !text.is_empty() => {
                text.clone_into(&mut todo.text);
                true
            }
            _ => false,
        }
    }

    /// Points a todo at a place, or at none.
    pub fn set_link(&mut self, id: u64, link: Option<Link>) {
        if let Some(todo) = self.find(id) {
            todo.link = link;
        }
    }

    /// Removes a todo.
    pub fn remove(&mut self, id: u64) {
        self.items.retain(|todo| todo.id != id);
    }

    /// Moves the todo at `from` so that it ends up at index `to` of the list as it is after the
    /// move, the way a drop on a row's place reads.
    pub fn move_to(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || from == to {
            return;
        }
        let todo = self.items.remove(from);
        self.items.insert(to.min(self.items.len()), todo);
    }

    /// Removes the todos that are done and returns how many there were.
    pub fn clear_done(&mut self) -> usize {
        let before = self.items.len();
        self.items.retain(|todo| !todo.done);
        before - self.items.len()
    }

    /// How many todos are done and how many there are.
    pub fn counts(&self) -> (usize, usize) {
        let done = self.items.iter().filter(|todo| todo.done).count();
        (done, self.items.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(texts: &[&str]) -> TodoList {
        let mut list = TodoList::new("List");
        for text in texts {
            list.add(text);
        }
        list
    }

    fn texts(list: &TodoList) -> Vec<&str> {
        list.items.iter().map(|todo| todo.text.as_str()).collect()
    }

    #[test]
    fn a_link_inside_the_project_is_kept_relative_and_found_again() {
        let root = Path::new("/work/app");
        let link = Link::new(Path::new("/work/app/src/main.rs"), 12, Some(root));
        assert_eq!(link.path, "src/main.rs");
        assert_eq!(link.label(), "main.rs:12");
        assert_eq!(
            link.resolve(Some(Path::new("/elsewhere/app"))),
            Path::new("/elsewhere/app/src/main.rs")
        );
    }

    #[test]
    fn a_link_outside_the_project_stays_absolute() {
        let link = Link::new(Path::new("/other/lib.rs"), 3, Some(Path::new("/work/app")));
        assert_eq!(link.path, "/other/lib.rs");
        assert_eq!(
            link.resolve(Some(Path::new("/work/app"))),
            Path::new("/other/lib.rs")
        );
        assert_eq!(Link::new(Path::new("/a/b.rs"), 1, None).path, "/a/b.rs");
    }

    #[test]
    fn blank_text_adds_nothing() {
        let mut list = TodoList::default();
        assert_eq!(list.add("   "), None);
        assert_eq!(list.items, []);
    }

    #[test]
    fn ids_are_not_reused_while_the_list_has_a_later_one() {
        let mut list = list(&["a", "b"]);
        list.remove(1);
        assert_eq!(list.add("c"), Some(3));
    }

    #[test]
    fn a_todo_is_checked_and_unchecked() {
        let mut list = list(&["a"]);
        list.toggle(1);
        assert_eq!(list.counts(), (1, 1));
        list.toggle(1);
        assert_eq!(list.counts(), (0, 1));
    }

    #[test]
    fn a_todo_is_moved_to_the_place_it_is_dropped_on() {
        let mut list = list(&["a", "b", "c", "d"]);
        list.move_to(0, 2);
        assert_eq!(texts(&list), ["b", "c", "a", "d"]);
        list.move_to(3, 0);
        assert_eq!(texts(&list), ["d", "b", "c", "a"]);
        list.move_to(1, 1);
        list.move_to(9, 0);
        assert_eq!(texts(&list), ["d", "b", "c", "a"]);
        list.move_to(0, 99);
        assert_eq!(texts(&list), ["b", "c", "a", "d"]);
    }

    #[test]
    fn editing_never_leaves_a_todo_empty() {
        let mut list = list(&["a"]);
        assert!(!list.set_text(1, "  "));
        assert!(list.set_text(1, " better "));
        assert_eq!(texts(&list), ["better"]);
    }

    #[test]
    fn clearing_removes_what_is_done() {
        let mut list = list(&["a", "b", "c"]);
        list.toggle(1);
        list.toggle(3);
        assert_eq!(list.clear_done(), 2);
        assert_eq!(texts(&list), ["b"]);
    }

    #[test]
    fn a_list_round_trips_with_its_links() {
        let mut list = list(&["a", "b"]);
        list.toggle(2);
        list.set_link(
            1,
            Some(Link {
                path: "src/main.rs".into(),
                line: 12,
            }),
        );
        let back = TodoList::parse(&list.to_bytes().expect("serializes")).expect("parses");
        assert_eq!(back, list);
    }

    #[test]
    fn a_file_with_missing_fields_still_reads() {
        let list =
            TodoList::parse(br#"{ "items": [ { "id": 4, "text": "x" } ] }"#).expect("parses");
        assert_eq!(list.title, "");
        assert!(!list.items[0].done);
    }
}
