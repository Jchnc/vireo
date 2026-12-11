//! Pasting files and folders into a folder of the tree: where each item
//! lands, which ones need a decision because their name is taken, and which
//! can't be pasted at all.
//!
//! Planning works on names alone, so it is the same for local and remote
//! folders and can be tested without touching a disk.

use std::path::{Path, PathBuf};

use super::names::{Rules, check_name, duplicate_name, printable};

/// What pasting does to the items it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Put a copy in the folder; the originals stay.
    Copy,
    /// Move them into the folder, as after cutting.
    Move,
}

/// What was put on the file clipboard, and the text that stood for it on the
/// system clipboard at the time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Clipboard {
    pub paths: Vec<PathBuf>,
    pub mode: Mode,
    text: String,
}

impl Clipboard {
    pub(super) fn new(paths: Vec<PathBuf>, mode: Mode) -> Self {
        let text = paths
            .iter()
            .map(|path| printable(&path.display().to_string()))
            .collect::<Vec<_>>()
            .join("\n");
        Self { paths, mode, text }
    }

    /// The paths, one per line, as the system clipboard holds them: it is
    /// what other programs paste, and what tells whether the clipboard
    /// still is this one or was replaced since.
    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

/// A file or folder being pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub path: PathBuf,
    pub is_dir: bool,
}

/// One item and the path it ends up at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Landing {
    pub from: PathBuf,
    pub to: PathBuf,
    pub is_dir: bool,
    /// What is at `to` is removed first.
    pub replace: bool,
}

/// Why an item can't be pasted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// A folder can't go into itself or into a folder inside it.
    IntoItself,
    /// The path ends in `..` or is a root, so there is no name to give.
    NoName,
}

impl Refusal {
    pub(super) fn message(self, name: &str, mode: Mode) -> String {
        let verb = match mode {
            Mode::Copy => "copied",
            Mode::Move => "moved",
        };
        match self {
            Self::IntoItself => format!("\"{name}\" can't be {verb} into itself."),
            Self::NoName => format!("\"{name}\" has no name to {verb} under."),
        }
    }
}

/// What to do with the items whose name is taken in the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Resolution {
    /// Remove what is there and put the item in its place.
    Replace,
    /// Put the item beside what is there, under a name that is free.
    KeepBoth,
    /// Leave the item out.
    Skip,
}

/// Where the items of one paste go.
#[derive(Debug)]
pub(super) struct Plan {
    /// Items that go where they are going, with nothing in the way.
    pub landings: Vec<Landing>,
    /// Items whose name something else in the folder already has. Their
    /// `to` is that name, until [`Plan::resolve`] decides.
    pub conflicts: Vec<Landing>,
    /// Items that can't be pasted, by path.
    pub refused: Vec<(PathBuf, Refusal)>,
    dest: PathBuf,
    /// What the folder holds on disk.
    existing: Vec<String>,
    /// Names the items of this paste have been given.
    claimed: Vec<String>,
    rules: Rules,
}

impl Plan {
    /// The names of the items in conflict, for the question.
    pub(super) fn conflict_names(&self) -> Vec<String> {
        self.conflicts
            .iter()
            .map(|landing| name_of(&landing.from))
            .collect()
    }

    /// Everything that is going to land, with the conflicts settled as `how`
    /// says.
    pub(super) fn resolve(mut self, how: Resolution) -> Vec<Landing> {
        let mut landings = std::mem::take(&mut self.landings);
        for mut landing in std::mem::take(&mut self.conflicts) {
            match how {
                Resolution::Skip => continue,
                Resolution::Replace => landing.replace = true,
                Resolution::KeepBoth => {
                    let name = self.free_name(&name_of(&landing.from), landing.is_dir);
                    landing.to = self.dest.join(&name);
                    self.claimed.push(name);
                }
            }
            landings.push(landing);
        }
        landings
    }

    /// A name for a copy of `name` that nothing in the folder or in this paste has.
    fn free_name(&self, name: &str, is_dir: bool) -> String {
        let taken = self.existing.iter().chain(&self.claimed);
        duplicate_name(name, is_dir, taken.map(String::as_str), self.rules)
    }
}

/// Plans pasting `sources` into `dest`, which holds `existing` names.
///
/// Items already in `dest` that are moved there stay where they are. Copying
/// an item into the folder it is in makes a copy beside it, as Duplicate does,
/// and so does an item that shares its name with another of the paste. An
/// item whose name something else in the folder has is in conflict, unless
/// replacing it would remove the item itself.
pub(super) fn plan(
    sources: &[Source],
    dest: &Path,
    mode: Mode,
    existing: Vec<String>,
    rules: Rules,
) -> Plan {
    let mut plan = Plan {
        landings: Vec::new(),
        conflicts: Vec::new(),
        refused: Vec::new(),
        dest: dest.to_path_buf(),
        existing,
        claimed: Vec::new(),
        rules,
    };
    for source in sources {
        let from = &source.path;
        let Some(name) = from.file_name().and_then(|name| name.to_str()) else {
            plan.refused.push((from.clone(), Refusal::NoName));
            continue;
        };
        if source.is_dir && dest.starts_with(from) {
            plan.refused.push((from.clone(), Refusal::IntoItself));
            continue;
        }
        let in_place = from.parent() == Some(dest);
        if in_place && mode == Mode::Move {
            continue;
        }
        let landing = |to: PathBuf| Landing {
            from: from.clone(),
            to,
            is_dir: source.is_dir,
            replace: false,
        };
        let claimed = check_name(name, plan.claimed.iter().map(String::as_str), rules).is_some();
        let on_disk = check_name(name, plan.existing.iter().map(String::as_str), rules).is_some();
        // Replacing the folder that holds the item would remove the item.
        let replaceable = !in_place && !from.starts_with(dest.join(name));
        if !claimed && !on_disk {
            plan.claimed.push(name.to_owned());
            plan.landings.push(landing(dest.join(name)));
        } else if !claimed && replaceable {
            plan.claimed.push(name.to_owned());
            plan.conflicts.push(landing(dest.join(name)));
        } else {
            let name = plan.free_name(name, source.is_dir);
            plan.landings.push(landing(dest.join(&name)));
            plan.claimed.push(name);
        }
    }
    plan
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: Rules = Rules {
        case_insensitive: false,
        windows_names: false,
    };
    const WINDOWS: Rules = Rules {
        case_insensitive: true,
        windows_names: true,
    };

    fn file(path: &str) -> Source {
        Source {
            path: PathBuf::from(path),
            is_dir: false,
        }
    }

    fn dir(path: &str) -> Source {
        Source {
            path: PathBuf::from(path),
            is_dir: true,
        }
    }

    fn names(existing: &[&str]) -> Vec<String> {
        existing.iter().map(ToString::to_string).collect()
    }

    fn nothing_to_do(plan: &Plan) -> bool {
        plan.landings.is_empty() && plan.conflicts.is_empty()
    }

    fn targets(landings: &[Landing]) -> Vec<PathBuf> {
        landings.iter().map(|landing| landing.to.clone()).collect()
    }

    fn plan_for(sources: &[Source], dest: &str, mode: Mode, existing: &[&str]) -> Plan {
        plan(sources, Path::new(dest), mode, names(existing), LINUX)
    }

    #[test]
    fn items_with_free_names_land_under_them() {
        let plan = plan_for(
            &[file("p/a.txt"), dir("p/src")],
            "p/out",
            Mode::Copy,
            &["other"],
        );
        assert_eq!(
            targets(&plan.landings),
            [PathBuf::from("p/out/a.txt"), PathBuf::from("p/out/src")]
        );
        assert_eq!(plan.conflicts, []);
        assert_eq!(plan.refused, []);
        assert!(plan.landings.iter().all(|landing| !landing.replace));
    }

    #[test]
    fn copying_into_the_folder_it_is_in_makes_a_copy_beside_it() {
        let plan = plan_for(
            &[file("p/a.txt")],
            "p",
            Mode::Copy,
            &["a.txt", "a copy.txt"],
        );
        assert_eq!(targets(&plan.landings), [PathBuf::from("p/a copy 2.txt")]);
        assert_eq!(plan.conflicts, []);
    }

    #[test]
    fn moving_into_the_folder_it_is_in_does_nothing() {
        let plan = plan_for(&[file("p/a.txt")], "p", Mode::Move, &["a.txt"]);
        assert!(nothing_to_do(&plan));
        assert_eq!(plan.refused, []);
    }

    #[test]
    fn a_folder_cannot_go_into_itself_or_below_itself() {
        for dest in ["p/src", "p/src/ui", "p/src/ui/deep"] {
            for mode in [Mode::Copy, Mode::Move] {
                let plan = plan_for(&[dir("p/src")], dest, mode, &[]);
                assert!(nothing_to_do(&plan), "{dest}");
                assert_eq!(
                    plan.refused,
                    [(PathBuf::from("p/src"), Refusal::IntoItself)],
                    "{dest}"
                );
            }
        }
    }

    #[test]
    fn a_folder_can_go_beside_one_named_alike() {
        let plan = plan_for(&[dir("p/src")], "p/src2", Mode::Move, &[]);
        assert_eq!(targets(&plan.landings), [PathBuf::from("p/src2/src")]);
        assert_eq!(plan.refused, []);
    }

    #[test]
    fn a_file_may_go_into_the_folder_it_is_in_for_other_items() {
        // The refusal belongs to the folder, not to the paste: the file
        // beside it still goes.
        let plan = plan_for(&[dir("p/src"), file("p/a.txt")], "p/src", Mode::Move, &[]);
        assert_eq!(targets(&plan.landings), [PathBuf::from("p/src/a.txt")]);
        assert_eq!(plan.refused.len(), 1);
    }

    #[test]
    fn a_taken_name_is_a_conflict_to_decide() {
        let plan = plan_for(
            &[file("p/a.txt"), file("p/b.txt")],
            "q",
            Mode::Copy,
            &["a.txt"],
        );
        assert_eq!(targets(&plan.landings), [PathBuf::from("q/b.txt")]);
        assert_eq!(plan.conflict_names(), ["a.txt"]);
        assert_eq!(targets(&plan.conflicts), [PathBuf::from("q/a.txt")]);
    }

    #[test]
    fn the_answer_decides_what_happens_to_the_conflicts() {
        let paste = || {
            plan_for(
                &[file("p/a.txt"), file("p/b.txt")],
                "q",
                Mode::Copy,
                &["a.txt"],
            )
        };

        let landings = paste().resolve(Resolution::Replace);
        assert_eq!(
            landings
                .iter()
                .map(|landing| (landing.to.clone(), landing.replace))
                .collect::<Vec<_>>(),
            [
                (PathBuf::from("q/b.txt"), false),
                (PathBuf::from("q/a.txt"), true)
            ]
        );

        let landings = paste().resolve(Resolution::KeepBoth);
        assert_eq!(
            targets(&landings),
            [PathBuf::from("q/b.txt"), PathBuf::from("q/a copy.txt")]
        );
        assert!(landings.iter().all(|landing| !landing.replace));

        let landings = paste().resolve(Resolution::Skip);
        assert_eq!(targets(&landings), [PathBuf::from("q/b.txt")]);
    }

    #[test]
    fn keeping_both_avoids_names_the_paste_gives_out() {
        let plan = plan_for(
            &[file("p/a.txt"), file("r/a.txt"), file("s/a.txt")],
            "q",
            Mode::Copy,
            &["a.txt"],
        );
        // The first is the conflict; the others share its name and are renamed at once.
        assert_eq!(plan.conflict_names(), ["a.txt"]);
        assert_eq!(
            targets(&plan.landings),
            [
                PathBuf::from("q/a copy.txt"),
                PathBuf::from("q/a copy 2.txt")
            ]
        );
        let landings = plan.resolve(Resolution::KeepBoth);
        assert_eq!(
            targets(&landings),
            [
                PathBuf::from("q/a copy.txt"),
                PathBuf::from("q/a copy 2.txt"),
                PathBuf::from("q/a copy 3.txt")
            ]
        );
    }

    #[test]
    fn two_items_with_one_name_do_not_overwrite_each_other() {
        let plan = plan_for(&[file("p/a.txt"), file("r/a.txt")], "q", Mode::Copy, &[]);
        assert_eq!(
            targets(&plan.landings),
            [PathBuf::from("q/a.txt"), PathBuf::from("q/a copy.txt")]
        );
        assert_eq!(plan.conflicts, []);
    }

    #[test]
    fn what_holds_the_item_is_not_replaced_by_it() {
        // `p/out/out` pasted into `p`: `p/out` exists, and replacing it
        // would remove the item being pasted.
        let plan = plan_for(&[dir("p/out/out")], "p", Mode::Move, &["out"]);
        assert_eq!(plan.conflicts, []);
        assert_eq!(targets(&plan.landings), [PathBuf::from("p/out copy")]);
    }

    #[test]
    fn names_collide_by_the_case_rules_of_the_file_system() {
        let paste = |rules| {
            plan(
                &[file("p/README.md")],
                Path::new("q"),
                Mode::Copy,
                names(&["readme.md"]),
                rules,
            )
        };
        assert_eq!(paste(WINDOWS).conflict_names(), ["README.md"]);
        assert_eq!(paste(LINUX).conflicts, []);
    }

    #[test]
    fn a_path_without_a_name_is_refused() {
        let plan = plan_for(&[dir("p/..")], "q", Mode::Copy, &[]);
        assert_eq!(plan.refused, [(PathBuf::from("p/.."), Refusal::NoName)]);
    }

    #[test]
    fn refusals_say_what_was_asked() {
        assert_eq!(
            Refusal::IntoItself.message("src", Mode::Move),
            "\"src\" can't be moved into itself."
        );
        assert_eq!(
            Refusal::IntoItself.message("src", Mode::Copy),
            "\"src\" can't be copied into itself."
        );
    }

    #[test]
    fn the_clipboard_text_lists_one_path_per_line() {
        let clipboard = Clipboard::new(vec![PathBuf::from("a"), PathBuf::from("b")], Mode::Move);
        assert_eq!(clipboard.text(), "a\nb");
    }
}
