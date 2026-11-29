//! How the call stack of a thread is laid out: the frames of libraries and of code without a
//! file to show come in long runs (a test framework, a coroutine dispatcher, a web server), so a
//! run is folded into one quiet row that opens when it is clicked.

use std::collections::HashSet;

use super::model::FrameInfo;

/// The fewest frames a run has to be folded: one frame is no shorter than the row that would
/// stand for it.
const MIN_RUN: usize = 2;

/// A row of the call stack of a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// The frame at this position of the stack. `in_run` is for a frame of a run that is open,
    /// which stands under the row of the run.
    Frame { at: usize, in_run: bool },
    /// A run of `len` frames of libraries that starts at `first`. `run` names the run, by the id
    /// of its first frame, for what opens and closes it, and is `open` when its frames follow.
    Library {
        run: i64,
        first: usize,
        len: usize,
        open: bool,
    },
}

/// The rows of a call stack of `frames`: the runs of frames of libraries are folded unless
/// their `run` is in `opened`. The frame the program stopped in and the `selected` one are
/// always shown, so a run they are in is folded on either side of them.
pub(crate) fn fold(
    frames: &[FrameInfo],
    selected: Option<i64>,
    opened: &HashSet<i64>,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut at = 0;
    while at < frames.len() {
        if !frames[at].subtle {
            entries.push(Entry::Frame { at, in_run: false });
            at += 1;
            continue;
        }
        let end = at + frames[at..].iter().take_while(|frame| frame.subtle).count();
        let run = frames[at].id;
        if opened.contains(&run) && end - at >= MIN_RUN {
            entries.push(Entry::Library {
                run,
                first: at,
                len: end - at,
                open: true,
            });
            entries.extend((at..end).map(|at| Entry::Frame { at, in_run: true }));
        } else {
            fold_run(frames, at..end, run, selected, &mut entries);
        }
        at = end;
    }
    entries
}

/// Adds the rows of the run `span` of `frames`, which is folded: what stays shown is its own
/// row, and what is shown between the rows of the folds.
fn fold_run(
    frames: &[FrameInfo],
    span: std::ops::Range<usize>,
    run: i64,
    selected: Option<i64>,
    entries: &mut Vec<Entry>,
) {
    let shown = |at: usize| at == 0 || selected == Some(frames[at].id);
    let mut start = span.start;
    for at in span.clone() {
        if shown(at) {
            fold_between(run, start..at, entries);
            entries.push(Entry::Frame { at, in_run: false });
            start = at + 1;
        }
    }
    fold_between(run, start..span.end, entries);
}

/// The row of a stretch of folded frames, or the frame itself when it is alone.
fn fold_between(run: i64, stretch: std::ops::Range<usize>, entries: &mut Vec<Entry>) {
    match stretch.len() {
        0 => {}
        len if len < MIN_RUN => {
            entries.extend(stretch.map(|at| Entry::Frame { at, in_run: false }));
        }
        len => entries.push(Entry::Library {
            run,
            first: stretch.start,
            len,
            open: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stack whose frames are numbered from one, where `.` is a frame of the program and `l`
    /// one of a library.
    fn stack(shape: &str) -> Vec<FrameInfo> {
        shape
            .chars()
            .zip(1..)
            .map(|(kind, id)| FrameInfo {
                id,
                name: format!("frame {id}"),
                place: None,
                subtle: kind == 'l',
            })
            .collect()
    }

    fn frame(at: usize) -> Entry {
        Entry::Frame { at, in_run: false }
    }

    fn library(run: i64, first: usize, len: usize, open: bool) -> Entry {
        Entry::Library {
            run,
            first,
            len,
            open,
        }
    }

    #[test]
    fn a_stack_of_the_program_is_listed_whole() {
        let entries = fold(&stack("...."), None, &HashSet::new());
        assert_eq!(entries, (0..4).map(frame).collect::<Vec<_>>());
    }

    #[test]
    fn a_run_of_libraries_is_one_row() {
        let entries = fold(&stack(".lllll.l"), None, &HashSet::new());
        assert_eq!(
            entries,
            [frame(0), library(2, 1, 5, false), frame(6), frame(7)]
        );
    }

    #[test]
    fn a_lone_library_frame_stays_a_frame() {
        let entries = fold(&stack(".l.ll"), None, &HashSet::new());
        assert_eq!(
            entries,
            [frame(0), frame(1), frame(2), library(4, 3, 2, false)]
        );
    }

    #[test]
    fn the_top_frame_is_shown_even_when_it_is_a_library() {
        let entries = fold(&stack("lllll"), None, &HashSet::new());
        assert_eq!(entries, [frame(0), library(1, 1, 4, false)]);
    }

    #[test]
    fn the_selected_frame_splits_its_run() {
        let entries = fold(&stack(".lllllll."), Some(5), &HashSet::new());
        assert_eq!(
            entries,
            [
                frame(0),
                library(2, 1, 3, false),
                frame(4),
                library(2, 5, 3, false),
                frame(8),
            ]
        );
    }

    #[test]
    fn an_open_run_lists_its_frames_under_its_row() {
        let opened = HashSet::from([2]);
        let entries = fold(&stack(".lll."), None, &opened);
        assert_eq!(
            entries,
            [
                frame(0),
                library(2, 1, 3, true),
                Entry::Frame {
                    at: 1,
                    in_run: true
                },
                Entry::Frame {
                    at: 2,
                    in_run: true
                },
                Entry::Frame {
                    at: 3,
                    in_run: true
                },
                frame(4),
            ]
        );
    }

    #[test]
    fn a_run_opened_while_it_is_split_opens_whole() {
        let opened = HashSet::from([2]);
        let entries = fold(&stack(".lllll."), Some(4), &opened);
        assert_eq!(entries[1], library(2, 1, 5, true));
        assert_eq!(entries.len(), 8);
    }

    #[test]
    fn a_run_that_was_opened_and_is_gone_is_ignored() {
        let opened = HashSet::from([99]);
        assert_eq!(
            fold(&stack(".ll."), None, &opened),
            [frame(0), library(2, 1, 2, false), frame(3)]
        );
    }

    #[test]
    fn an_empty_stack_has_no_rows() {
        let entries = fold(&[], None, &HashSet::new());
        assert_eq!(entries.len(), 0);
    }
}
