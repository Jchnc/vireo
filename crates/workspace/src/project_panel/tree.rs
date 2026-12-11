//! A folder drawn as text: the tree a person pastes into a chat, an issue or
//! a README to show how a project is laid out.
//!
//! The drawing is a pure function of what the folders contain, so it does
//! not touch the disk itself: the caller says how to list a folder.

use std::path::Path;

use vireo_project::{DirEntry, EntryKind, sort_entries};

use super::names::printable;

/// Folders that hold nothing worth showing, in the tree and in what the
/// explorer opens on its own: version control data, installed packages and
/// build output.
pub(super) const NOISE: [&str; 3] = [".git", "node_modules", "target"];

/// Whether the explorer and the text tree pass over `entry` unless asked for it.
pub(super) fn is_noise(entry: &DirEntry) -> bool {
    entry.ignored || (entry.kind == EntryKind::Dir && NOISE.contains(&entry.name.as_str()))
}

/// What the text tree leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    /// Most files and folders drawn; the rest of a folder is counted instead.
    pub entries: usize,
    /// Deepest folder level drawn, the folder itself being level zero.
    pub depth: usize,
}

impl Limits {
    /// Enough for a whole project of ordinary size, and short enough to paste.
    pub(super) const DEFAULT: Self = Self {
        entries: 2_000,
        depth: 12,
    };
}

/// The drawn tree and what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Tree {
    pub text: String,
    /// Files and folders drawn, not counting the folder itself.
    pub items: usize,
    /// Files and folders that were left out of the drawing by the limits.
    pub omitted: usize,
}

impl Tree {
    /// The title and the message of the toast that reports the copy.
    pub(super) fn announcement(&self, name: &str) -> (String, String) {
        let noun = if self.items == 1 { "item" } else { "items" };
        let message = if self.omitted > 0 {
            format!("{} more left out to keep it short.", self.omitted)
        } else {
            format!("{name}/ is on the clipboard.")
        };
        (format!("Copied tree of {} {noun}", self.items), message)
    }
}

/// One drawn line below the top: a file or folder, or the note that some
/// entries of its folder were left out.
struct Node {
    label: String,
    children: Vec<Node>,
    /// Entries of this folder left out after its children.
    omitted: usize,
}

/// Draws the folder `dir`, named `name`, with the `├──` and `└──` connectors
/// of `tree`.
///
/// Folders come before files, each in the order of the explorer. Entries
/// that [`is_noise`] are left out, and so are the contents of folders that
/// are links, which may lead back up. `list` gives the children of a folder,
/// in any order.
pub(super) fn draw(
    name: &str,
    dir: &Path,
    list: &mut dyn FnMut(&Path) -> Vec<DirEntry>,
    limits: Limits,
) -> Tree {
    let mut budget = limits.entries;
    let (children, omitted) = collect(dir, 0, list, limits, &mut budget);
    let items = limits.entries - budget;
    let mut text = format!("{name}/");
    draw_children(&children, omitted, "", &mut text);
    Tree {
        text,
        items,
        omitted: count_omitted(&children) + omitted,
    }
}

fn collect(
    dir: &Path,
    depth: usize,
    list: &mut dyn FnMut(&Path) -> Vec<DirEntry>,
    limits: Limits,
    budget: &mut usize,
) -> (Vec<Node>, usize) {
    let mut entries: Vec<DirEntry> = list(dir)
        .into_iter()
        .filter(|entry| !is_noise(entry))
        .collect();
    sort_entries(&mut entries);
    let total = entries.len();
    let mut nodes = Vec::new();
    for entry in entries {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let is_dir = entry.kind == EntryKind::Dir;
        let (children, omitted) = match (is_dir && !entry.is_symlink, depth < limits.depth) {
            (true, true) => collect(&entry.path, depth + 1, list, limits, budget),
            // Too deep to draw, but worth saying that something is there.
            (true, false) => (
                Vec::new(),
                list(&entry.path).iter().filter(|e| !is_noise(e)).count(),
            ),
            (false, _) => (Vec::new(), 0),
        };
        nodes.push(Node {
            label: if is_dir {
                format!("{}/", printable(&entry.name))
            } else {
                printable(&entry.name)
            },
            children,
            omitted,
        });
    }
    let shown = nodes.len();
    (nodes, total - shown)
}

fn count_omitted(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| node.omitted + count_omitted(&node.children))
        .sum()
}

/// Appends the lines of `nodes`, each below `prefix`, which carries the
/// vertical lines of the folders above.
fn draw_children(nodes: &[Node], omitted: usize, prefix: &str, text: &mut String) {
    for (index, node) in nodes.iter().enumerate() {
        let last = index + 1 == nodes.len() && omitted == 0;
        text.push('\n');
        text.push_str(prefix);
        text.push_str(if last { "└── " } else { "├── " });
        text.push_str(&node.label);
        let below = format!("{prefix}{}", if last { "    " } else { "│   " });
        draw_children(&node.children, node.omitted, &below, text);
    }
    if omitted > 0 {
        text.push('\n');
        text.push_str(prefix);
        text.push_str("└── … ");
        text.push_str(&omitted.to_string());
        text.push_str(" more");
    }
}

#[cfg(test)]
mod tests {
    use super::super::disk::Disk;
    use super::*;

    /// The lines of a drawing, for comparing with its text.
    fn lines(lines: &[&str]) -> String {
        lines.join("\n")
    }

    fn draw_disk(disk: &Disk, limits: Limits) -> Tree {
        draw("app", Path::new("app"), &mut |dir| disk.list(dir), limits)
    }

    const ROOMY: Limits = Limits {
        entries: 100,
        depth: 10,
    };

    #[test]
    fn connectors_and_order_follow_the_explorer() {
        let mut disk = Disk::default();
        disk.file("app", "README.md");
        disk.file("app", "Cargo.toml");
        disk.dir("app", "src");
        disk.dir("app", "Docs");
        disk.file("app/src", "main.rs");
        disk.file("app/src", "lib.rs");
        disk.dir("app/src", "ui");
        disk.file("app/src/ui", "button.rs");
        disk.file("app/Docs", "guide.md");

        let tree = draw_disk(&disk, ROOMY);

        assert_eq!(
            tree.text,
            lines(&[
                "app/",
                "├── Docs/",
                "│   └── guide.md",
                "├── src/",
                "│   ├── ui/",
                "│   │   └── button.rs",
                "│   ├── lib.rs",
                "│   └── main.rs",
                "├── Cargo.toml",
                "└── README.md",
            ])
        );
        assert_eq!(tree.items, 9);
        assert_eq!(tree.omitted, 0);
    }

    #[test]
    fn names_sort_without_regard_to_case_or_digit_runs() {
        let mut disk = Disk::default();
        for name in ["file10.txt", "File2.txt", "Zed.txt", "alpha.txt"] {
            disk.file("app", name);
        }

        let tree = draw_disk(&disk, ROOMY);

        assert_eq!(
            tree.text,
            lines(&[
                "app/",
                "├── alpha.txt",
                "├── File2.txt",
                "├── file10.txt",
                "└── Zed.txt",
            ])
        );
    }

    #[test]
    fn an_empty_folder_is_a_single_line() {
        let tree = draw_disk(&Disk::default(), ROOMY);
        assert_eq!(tree.text, "app/");
        assert_eq!(tree.items, 0);
    }

    #[test]
    fn ignored_entries_and_noise_folders_are_left_out() {
        let mut disk = Disk::default();
        disk.file("app", "main.rs");
        disk.file("app", "debug.log").ignored = true;
        disk.dir("app", "build").ignored = true;
        disk.dir("app", "node_modules");
        disk.dir("app", "target");
        disk.dir("app", ".git");
        // A file called `target` is not build output.
        disk.file("app", "target");

        let tree = draw_disk(&disk, ROOMY);

        assert_eq!(tree.text, lines(&["app/", "├── main.rs", "└── target"]));
        assert_eq!(tree.items, 2);
        assert_eq!(tree.omitted, 0);
    }

    #[test]
    fn a_full_budget_counts_what_is_left_of_each_folder() {
        let mut disk = Disk::default();
        for name in ["a", "b", "c", "d", "e"] {
            disk.file("app", name);
        }
        let tree = draw_disk(
            &disk,
            Limits {
                entries: 3,
                depth: 10,
            },
        );
        assert_eq!(
            tree.text,
            lines(&["app/", "├── a", "├── b", "├── c", "└── … 2 more"])
        );
        assert_eq!((tree.items, tree.omitted), (3, 2));

        let mut disk = Disk::default();
        disk.dir("app", "a");
        disk.file("app", "b.txt");
        for name in ["x1", "x2", "x3", "x4", "x5"] {
            disk.file("app/a", name);
        }
        let tree = draw_disk(
            &disk,
            Limits {
                entries: 3,
                depth: 10,
            },
        );
        assert_eq!(
            tree.text,
            lines(&[
                "app/",
                "├── a/",
                "│   ├── x1",
                "│   ├── x2",
                "│   └── … 3 more",
                "└── … 1 more",
            ])
        );
        assert_eq!((tree.items, tree.omitted), (3, 4));
    }

    #[test]
    fn folders_past_the_depth_limit_say_how_much_they_hold() {
        let mut disk = Disk::default();
        disk.dir("app", "a");
        disk.dir("app/a", "b");
        disk.file("app/a/b", "one");
        disk.file("app/a/b", "two");
        disk.file("app/a/b", "ignored").ignored = true;

        let tree = draw_disk(
            &disk,
            Limits {
                entries: 100,
                depth: 1,
            },
        );

        assert_eq!(
            tree.text,
            lines(&["app/", "└── a/", "    └── b/", "        └── … 2 more"])
        );
        assert_eq!((tree.items, tree.omitted), (2, 2));
    }

    #[test]
    fn the_announcement_counts_what_was_drawn_and_what_was_left_out() {
        let mut disk = Disk::default();
        disk.file("app", "a");
        let tree = draw_disk(&disk, ROOMY);
        assert_eq!(
            tree.announcement("app"),
            (
                "Copied tree of 1 item".to_owned(),
                "app/ is on the clipboard.".to_owned()
            )
        );

        disk.file("app", "b");
        disk.file("app", "c");
        let tree = draw_disk(
            &disk,
            Limits {
                entries: 2,
                depth: 10,
            },
        );
        assert_eq!(
            tree.announcement("app"),
            (
                "Copied tree of 2 items".to_owned(),
                "1 more left out to keep it short.".to_owned()
            )
        );
    }

    #[test]
    fn links_to_folders_are_not_followed() {
        let mut disk = Disk::default();
        disk.dir("app", "link").is_symlink = true;
        disk.file("app/link", "loop.txt");

        let tree = draw_disk(&disk, ROOMY);

        assert_eq!(
            tree.text,
            "app/
└── link/"
        );
    }
}
