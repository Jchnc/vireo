//! Tests of the lane layout: what a history of each shape draws, row by row.

use crate::lanes::{Edge, GraphRow, LaneLayout, MAX_LANES, PALETTE};

/// A commit and its parents, first parent first.
type Commit = (&'static str, &'static [&'static str]);

fn lay_out(history: &[Commit]) -> Vec<GraphRow> {
    let mut layout = LaneLayout::new();
    history
        .iter()
        .map(|(id, parents)| layout.push(id, parents))
        .collect()
}

/// A row as `lane pass[..] join[..] fork[..]`: the lanes that pass by and that join the node
/// from above, in lane order, and those the node forks to, in parent order.
fn show(row: &GraphRow) -> String {
    let (mut pass, mut join, mut fork) = (Vec::new(), Vec::new(), Vec::new());
    for edge in &row.edges {
        match *edge {
            Edge::Pass { lane, .. } => pass.push(lane),
            Edge::Join { from, .. } => join.push(from),
            Edge::Fork { to, .. } => fork.push(to),
        }
    }
    pass.sort_unstable();
    join.sort_unstable();
    format!("{} pass{pass:?} join{join:?} fork{fork:?}", row.lane)
}

fn shown(history: &[Commit]) -> Vec<String> {
    lay_out(history).iter().map(show).collect()
}

fn colors_of_forks(row: &GraphRow) -> Vec<u8> {
    row.edges
        .iter()
        .filter_map(|edge| match *edge {
            Edge::Fork { color, .. } => Some(color),
            _ => None,
        })
        .collect()
}

#[test]
fn a_linear_history_is_one_lane() {
    let rows = lay_out(&[("c", &["b"]), ("b", &["a"]), ("a", &[])]);
    let shown: Vec<_> = rows.iter().map(show).collect();
    assert_eq!(
        shown,
        [
            "0 pass[] join[] fork[0]",
            "0 pass[] join[0] fork[0]",
            "0 pass[] join[0] fork[]",
        ]
    );
    assert!(rows.iter().all(|row| row.color == rows[0].color));
    assert!(rows.iter().all(|row| row.width == 1));
}

#[test]
fn a_branch_that_merges_back_opens_a_lane_and_the_main_line_keeps_its_place() {
    // m merges f into a; both go back to b.
    let history: [Commit; 4] = [("m", &["a", "f"]), ("f", &["b"]), ("a", &["b"]), ("b", &[])];
    assert_eq!(
        shown(&history),
        [
            "0 pass[] join[] fork[0, 1]",
            "1 pass[0] join[1] fork[1]",
            "0 pass[1] join[0] fork[0]",
            // Both lanes wait for b: it takes the left one and the other curves in.
            "0 pass[] join[0, 1] fork[]",
        ]
    );
    let rows = lay_out(&history);
    // The merged branch has a color of its own, which its line keeps to the end.
    assert_ne!(rows[1].color, rows[0].color);
    assert_eq!(colors_of_forks(&rows[0]), [rows[0].color, rows[1].color]);
    assert_eq!(rows[2].color, rows[0].color);
}

#[test]
fn an_octopus_merge_forks_to_one_lane_per_parent() {
    let history: [Commit; 5] = [
        ("o", &["a", "b", "c"]),
        ("a", &["r"]),
        ("b", &["r"]),
        ("c", &["r"]),
        ("r", &[]),
    ];
    let rows = lay_out(&history);
    assert_eq!(
        rows.iter().map(show).collect::<Vec<_>>(),
        [
            "0 pass[] join[] fork[0, 1, 2]",
            "0 pass[1, 2] join[0] fork[0]",
            "1 pass[0, 2] join[1] fork[1]",
            "2 pass[0, 1] join[2] fork[2]",
            "0 pass[] join[0, 1, 2] fork[]",
        ]
    );
    // Three parents, three colors.
    let mut colors = colors_of_forks(&rows[0]);
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 3);
    assert_eq!(rows[0].width, 3);
    assert_eq!(rows[4].width, 3);
}

#[test]
fn a_lane_that_is_freed_is_used_again_by_the_next_branch() {
    let mut layout = LaneLayout::new();
    let merge = layout.push("m", &["a", "b"]);
    assert_eq!(show(&merge), "0 pass[] join[] fork[0, 1]");
    assert_eq!(layout.open_lanes(), 2);

    // b has no parent: its lane is freed, and trimmed since it is the rightmost.
    let root = layout.push("b", &[] as &[&str]);
    assert_eq!(show(&root), "1 pass[0] join[1] fork[]");
    assert_eq!(layout.open_lanes(), 1);

    // The next merge forks to the lane that was freed.
    let again = layout.push("a", &["c", "d"]);
    assert_eq!(show(&again), "0 pass[] join[0] fork[0, 1]");
    assert_eq!(layout.open_lanes(), 2);
}

#[test]
fn a_gap_in_the_middle_is_filled_before_a_new_lane_opens() {
    let rows = shown(&[
        ("t1", &["x"]),
        ("t2", &["y"]),
        // x ends the left lane while the right one stays open.
        ("x", &[]),
        // A new tip takes the gap.
        ("t3", &["z"]),
        ("y", &[]),
        ("z", &[]),
    ]);
    assert_eq!(
        rows,
        [
            "0 pass[] join[] fork[0]",
            "1 pass[0] join[] fork[1]",
            "0 pass[1] join[0] fork[]",
            "0 pass[1] join[] fork[0]",
            "1 pass[0] join[1] fork[]",
            "0 pass[] join[0] fork[]",
        ]
    );
}

#[test]
fn a_commit_no_child_has_reached_opens_a_lane_beside_the_others() {
    let rows = shown(&[("t1", &["r"]), ("t2", &["r"]), ("r", &[])]);
    assert_eq!(
        rows,
        [
            "0 pass[] join[] fork[0]",
            "1 pass[0] join[] fork[1]",
            "0 pass[] join[0, 1] fork[]",
        ]
    );
}

#[test]
fn a_merged_parent_that_a_lane_waits_for_is_joined_not_duplicated() {
    // u's second parent, r, is what the left lane waits for already.
    let history: [Commit; 4] = [("t", &["r"]), ("u", &["s", "r"]), ("s", &["r"]), ("r", &[])];
    let rows = lay_out(&history);
    assert_eq!(
        rows.iter().map(show).collect::<Vec<_>>(),
        [
            "0 pass[] join[] fork[0]",
            "1 pass[0] join[] fork[1, 0]",
            "1 pass[0] join[1] fork[1]",
            "0 pass[] join[0, 1] fork[]",
        ]
    );
    // The line into the waiting lane has that lane's color.
    assert_eq!(colors_of_forks(&rows[1])[1], rows[0].color);
}

#[test]
fn a_parent_listed_twice_forks_once() {
    let rows = shown(&[("a", &["b", "b"]), ("b", &[])]);
    assert_eq!(rows[0], "0 pass[] join[] fork[0]");
}

#[test]
fn colors_rotate_and_are_not_worn_twice_while_lanes_are_open() {
    let mut layout = LaneLayout::new();
    let tips: Vec<GraphRow> = (0..usize::from(PALETTE))
        .map(|at| layout.push(&format!("t{at}"), &[format!("p{at}")]))
        .collect();
    let mut colors: Vec<u8> = tips.iter().map(|row| row.color).collect();
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), usize::from(PALETTE));

    // Every color is worn: the next lane starts the cycle over.
    let ninth = layout.push("t8", &["p8"]);
    assert_eq!(ninth.color, tips[0].color);

    // Closing a lane makes its color available again, in turn.
    layout.push("p3", &[] as &[&str]);
    let next = layout.push("t9", &["p9"]);
    assert_eq!(next.color, tips[3].color);
}

#[test]
fn a_color_stays_with_its_lane_down_the_graph() {
    let rows = lay_out(&[
        ("t1", &["a"]),
        ("t2", &["b"]),
        ("a", &["c"]),
        ("b", &["d"]),
        ("c", &[]),
        ("d", &[]),
    ]);
    let passing = |row: &GraphRow, lane: u16| {
        row.edges.iter().find_map(|edge| match *edge {
            Edge::Pass { lane: at, color } if at == lane => Some(color),
            _ => None,
        })
    };
    // The right lane passes the commits of the left one in the color of its tip.
    assert_eq!(passing(&rows[2], 1), Some(rows[1].color));
    assert_eq!(passing(&rows[3], 0), Some(rows[0].color));
}

#[test]
fn rows_are_as_wide_as_the_lanes_they_touch() {
    let rows = lay_out(&[("a", &["b", "c", "d"]), ("b", &[]), ("c", &[]), ("d", &[])]);
    assert_eq!(
        rows.iter().map(|row| row.width).collect::<Vec<_>>(),
        [3, 3, 3, 3]
    );
    assert_eq!(GraphRow::bare().width, 1);
}

#[test]
fn laying_out_in_pages_gives_the_rows_of_laying_out_at_once() {
    let history: Vec<(String, Vec<String>)> = (0..400)
        .map(|at| {
            let parents = match at % 7 {
                0 if at + 5 < 400 => vec![format!("c{}", at + 1), format!("c{}", at + 5)],
                _ if at + 1 < 400 => vec![format!("c{}", at + 1)],
                _ => Vec::new(),
            };
            (format!("c{at}"), parents)
        })
        .collect();
    let mut whole = LaneLayout::new();
    let all: Vec<GraphRow> = history
        .iter()
        .map(|(id, parents)| whole.push(id, parents))
        .collect();

    let mut paged = LaneLayout::new();
    let mut rows = Vec::new();
    for page in history.chunks(37) {
        // A page is laid out from the state the last one left, possibly on another thread.
        let mut state = paged.clone();
        rows.extend(page.iter().map(|(id, parents)| state.push(id, parents)));
        paged = state;
    }
    assert_eq!(rows, all);
}

#[test]
fn a_ladder_of_merges_stays_narrow() {
    // Each merge takes a one-commit branch, as a busy history does for thousands of commits.
    let mut history: Vec<(String, Vec<String>)> = Vec::new();
    let steps = 2000;
    for step in 0..steps {
        history.push((
            format!("m{step}"),
            vec![format!("m{}", step + 1), format!("f{step}")],
        ));
        history.push((format!("f{step}"), vec![format!("m{}", step + 1)]));
    }
    history.push((format!("m{steps}"), Vec::new()));
    let mut layout = LaneLayout::new();
    let widest = history
        .iter()
        .map(|(id, parents)| layout.push(id, parents).width)
        .max();
    assert_eq!(widest, Some(2));
    assert_eq!(layout.open_lanes(), 0);
}

#[test]
fn a_missing_parent_leaves_its_lane_open() {
    // A shallow clone ends at commits whose parents it does not have.
    let mut layout = LaneLayout::new();
    layout.push("a", &["gone"]);
    assert_eq!(layout.open_lanes(), 1);
}

#[test]
fn a_commit_with_thousands_of_parents_opens_a_bounded_number_of_lanes() {
    let parents: Vec<String> = (0..20_000).map(|n| format!("p{n}")).collect();
    let mut layout = LaneLayout::new();
    let row = layout.push("octopus", &parents);
    assert!(layout.open_lanes() <= MAX_LANES, "{}", layout.open_lanes());
    assert!(row.edges.len() <= MAX_LANES + 1, "{}", row.edges.len());
    // The rows after it hold one line for each open lane, and no more.
    let next = layout.push("p0", &["root"]);
    assert!(next.edges.len() <= MAX_LANES + 1, "{}", next.edges.len());
    assert!(next.width <= u16::try_from(MAX_LANES).unwrap());
}

#[test]
fn more_tips_than_lanes_share_the_last_lane() {
    let mut layout = LaneLayout::new();
    for n in 0..(MAX_LANES + 50) {
        let row = layout.push(&format!("tip{n}"), &[format!("base{n}")]);
        assert!(usize::from(row.lane) < MAX_LANES);
    }
    assert_eq!(layout.open_lanes(), MAX_LANES);
}
