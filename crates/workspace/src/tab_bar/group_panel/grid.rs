//! Moving among the cells of a grid of choices with the arrow keys, and the
//! keys that do it.

use vireo_ui::gpui;
use vireo_ui::gpui::{App, KeyBinding, actions};

/// The key context of a grid of choices.
pub(super) const CHOICES_CONTEXT: &str = "TabGroupChoices";

/// The key context of the box a group's name is typed in.
pub(super) const NAME_CONTEXT: &str = "TabGroupName";

actions!(
    tab_group_panel,
    [MoveLeft, MoveRight, MoveUp, MoveDown, Pick, RevertName]
);

pub(crate) fn init(cx: &mut App) {
    let choices = Some(CHOICES_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("left", MoveLeft, choices),
        KeyBinding::new("right", MoveRight, choices),
        KeyBinding::new("up", MoveUp, choices),
        KeyBinding::new("down", MoveDown, choices),
        KeyBinding::new("enter", Pick, choices),
        KeyBinding::new("space", Pick, choices),
        KeyBinding::new("escape", RevertName, Some(NAME_CONTEXT)),
    ]);
}

/// A way the cursor moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// Where the cursor goes from cell `at` of `len` cells laid out `columns` to
/// a row; `None` where the grid ends, so that the keyboard can go on to
/// whatever is beyond it. Down from a cell with none below it lands on the
/// last cell of a row that is not full.
pub(super) fn step(at: usize, len: usize, columns: usize, step: Step) -> Option<usize> {
    let columns = columns.max(1);
    let next = match step {
        Step::Left => (!at.is_multiple_of(columns)).then(|| at - 1),
        Step::Right => (at + 1 < len && !(at + 1).is_multiple_of(columns)).then_some(at + 1),
        Step::Up => at.checked_sub(columns),
        Step::Down if at + columns < len => Some(at + columns),
        Step::Down => {
            let below = (at / columns + 1) * columns < len;
            below.then(|| len - 1)
        }
    };
    next.filter(|next| *next < len && *next != at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_cells_moves_sideways_and_stops_at_its_ends() {
        assert_eq!(step(0, 8, 8, Step::Right), Some(1));
        assert_eq!(step(7, 8, 8, Step::Right), None);
        assert_eq!(step(3, 8, 8, Step::Left), Some(2));
        assert_eq!(step(0, 8, 8, Step::Left), None);
        assert_eq!(step(3, 8, 8, Step::Up), None);
        assert_eq!(step(3, 8, 8, Step::Down), None);
    }

    #[test]
    fn a_grid_moves_by_rows_and_does_not_wrap_its_lines() {
        // 7 columns, 3 rows of 21.
        assert_eq!(step(6, 21, 7, Step::Right), None);
        assert_eq!(step(7, 21, 7, Step::Left), None);
        assert_eq!(step(2, 21, 7, Step::Down), Some(9));
        assert_eq!(step(9, 21, 7, Step::Up), Some(2));
        assert_eq!(step(9, 21, 7, Step::Down), Some(16));
        assert_eq!(step(16, 21, 7, Step::Down), None);
        assert_eq!(step(18, 21, 7, Step::Down), None);
        assert_eq!(step(5, 21, 7, Step::Up), None);
    }

    #[test]
    fn down_into_a_short_last_row_lands_on_its_last_cell() {
        // 5 columns, 8 cells: the second row has three.
        assert_eq!(step(4, 8, 5, Step::Down), Some(7));
        assert_eq!(step(2, 8, 5, Step::Down), Some(7));
        assert_eq!(step(7, 8, 5, Step::Right), None);
        assert_eq!(step(7, 8, 5, Step::Down), None);
    }

    #[test]
    fn no_cells_gives_nowhere_to_go() {
        assert_eq!(step(0, 0, 4, Step::Right), None);
        assert_eq!(step(0, 1, 4, Step::Down), None);
        // A column of cells never moves sideways.
        assert_eq!(step(0, 3, 0, Step::Right), None);
        assert_eq!(step(0, 3, 0, Step::Down), Some(1));
    }
}
