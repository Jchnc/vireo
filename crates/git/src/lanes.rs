//! Lays a history out in lanes, the vertical lines of a commit graph.
//!
//! Commits arrive newest first, children before their parents (`git log --topo-order`). Each
//! open lane waits for one commit, the parent its line leads to. A commit takes the lane that
//! waits for it, or a free one when no child has reached it yet, and hands that lane on to its
//! first parent; any other parent gets a lane of its own, or joins the one already waiting for
//! it. Two lanes may wait for one commit, and meet in it. Lanes freed on the way are reused, lowest first, so the graph stays narrow.
//!
//! The layout is incremental: [`LaneLayout::push`] costs one pass over the open lanes and the
//! state it keeps is only those lanes, so a history of any length can be laid out in pages, and
//! off the thread that draws it.

use std::collections::HashSet;

/// How many line colors there are before they repeat. A [`GraphRow`] names its colors by index.
pub const PALETTE: u8 = 8;

/// How many lanes a layout opens at most. A history has nowhere near so many branches at once; a
/// crafted one with a commit of thousands of parents would make every row after it as wide.
pub(crate) const MAX_LANES: usize = 256;

/// A line drawn in one row of the graph. A row is cut in two halves at its commit's node: what
/// reaches the node from above, what leaves it below, and what passes by on both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// A lane that does not touch the commit, from the top of the row to its bottom.
    Pass {
        /// The lane's place, 0 being the leftmost.
        lane: u16,
        /// Index into the palette.
        color: u8,
    },
    /// A lane that ends at the node: the line from a child, in the top half of the row.
    Join {
        /// The lane the line comes from.
        from: u16,
        /// Index into the palette.
        color: u8,
    },
    /// A lane that leaves the node: the line to a parent, in the bottom half of the row.
    Fork {
        /// The lane the line goes to.
        to: u16,
        /// Index into the palette.
        color: u8,
    },
}

/// Where a commit sits in the graph, and the lines drawn around it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphRow {
    /// The lane of the commit's node.
    pub lane: u16,
    /// Index into the palette of the node's color.
    pub color: u8,
    /// Every line of the row: passing, joining and forking.
    pub edges: Vec<Edge>,
    /// How many lanes the row touches, counting from the leftmost.
    pub width: u16,
}

impl GraphRow {
    /// A row that only holds a node, for a list that is not a graph: filtered commits are not
    /// connected to the ones around them.
    #[must_use]
    pub fn bare() -> Self {
        Self {
            width: 1,
            ..Self::default()
        }
    }
}

/// A lane, and the commit it waits for.
#[derive(Clone, Debug)]
struct Lane {
    waits_for: Box<str>,
    color: u8,
}

/// The open lanes after the commits laid out so far.
#[derive(Clone, Debug, Default)]
pub struct LaneLayout {
    lanes: Vec<Option<Lane>>,
    next_color: u8,
}

impl LaneLayout {
    /// A layout before the first commit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many lanes are open below the commits laid out so far.
    #[must_use]
    pub fn open_lanes(&self) -> usize {
        self.lanes.len()
    }

    /// Lays out the next commit, `id`, whose parents are `parents`, first parent first.
    pub fn push<S: AsRef<str>>(&mut self, id: &str, parents: &[S]) -> GraphRow {
        let waiting: Vec<usize> = (0..self.lanes.len())
            .filter(|&at| self.waits_for(at, id))
            .collect();
        let mut edges: Vec<Edge> = self
            .lanes
            .iter()
            .enumerate()
            .filter(|(at, _)| !waiting.contains(at))
            .filter_map(|(at, lane)| {
                Some(Edge::Pass {
                    lane: place(at),
                    color: lane.as_ref()?.color,
                })
            })
            .collect();
        let (node, color) = match waiting
            .first()
            .and_then(|&at| Some((at, self.lanes[at].as_ref()?)))
        {
            Some((at, lane)) => (at, lane.color),
            // With every lane taken a commit that nothing waits for takes the last one over.
            None => (
                self.free_slot().unwrap_or(MAX_LANES - 1),
                self.fresh_color(),
            ),
        };
        for &at in &waiting {
            if let Some(lane) = self.lanes[at].take() {
                edges.push(Edge::Join {
                    from: place(at),
                    color: lane.color,
                });
            }
        }
        self.hand_on(node, color, parents, &mut edges);
        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }
        let width = edges
            .iter()
            .map(|edge| match *edge {
                Edge::Pass { lane, .. } => lane,
                Edge::Join { from, .. } => from,
                Edge::Fork { to, .. } => to,
            })
            .chain([place(node)])
            .max()
            .map_or(1, |widest| widest + 1);
        GraphRow {
            lane: place(node),
            color,
            edges,
            width,
        }
    }

    /// Sends the lines of a commit at lane `node` on to its parents.
    fn hand_on<S: AsRef<str>>(
        &mut self,
        node: usize,
        color: u8,
        parents: &[S],
        edges: &mut Vec<Edge>,
    ) {
        let mut seen: HashSet<&str> = HashSet::new();
        // A commit can name as many parents as its author likes, and each would open a lane.
        for parent in parents.iter().take(MAX_LANES).map(AsRef::as_ref) {
            if !seen.insert(parent) {
                continue;
            }
            let first = seen.len() == 1;
            let edge = match (first, self.lane_waiting_for(parent)) {
                // The first parent carries on in the lane of the commit and in its color, even
                // when another child waits for it too: the lines meet there, and the main line
                // keeps its place on the left.
                (true, _) => {
                    self.set(node, parent, color);
                    Edge::Fork {
                        to: place(node),
                        color,
                    }
                }
                // Another parent that a lane waits for already: the line joins that lane.
                (false, Some(at)) => Edge::Fork {
                    to: place(at),
                    color: self.lanes[at].as_ref().map_or(color, |lane| lane.color),
                },
                // Another parent starts a lane, and a color, of its own, unless every lane is
                // taken: then its line is not drawn.
                (false, None) => {
                    let Some(at) = self.free_slot() else {
                        continue;
                    };
                    let fresh = self.fresh_color();
                    self.set(at, parent, fresh);
                    Edge::Fork {
                        to: place(at),
                        color: fresh,
                    }
                }
            };
            edges.push(edge);
        }
    }

    fn waits_for(&self, at: usize, id: &str) -> bool {
        self.lanes[at]
            .as_ref()
            .is_some_and(|lane| &*lane.waits_for == id)
    }

    fn lane_waiting_for(&self, id: &str) -> Option<usize> {
        (0..self.lanes.len()).find(|&at| self.waits_for(at, id))
    }

    fn set(&mut self, at: usize, waits_for: &str, color: u8) {
        self.lanes[at] = Some(Lane {
            waits_for: waits_for.into(),
            color,
        });
    }

    /// The leftmost lane nothing waits in, opening one at the right when all are taken; `None`
    /// when [`MAX_LANES`] are open and taken.
    fn free_slot(&mut self) -> Option<usize> {
        if let Some(free) = self.lanes.iter().position(Option::is_none) {
            return Some(free);
        }
        (self.lanes.len() < MAX_LANES).then(|| {
            self.lanes.push(None);
            self.lanes.len() - 1
        })
    }

    /// The next color in turn that no open lane wears, or the next in turn when all are worn.
    fn fresh_color(&mut self) -> u8 {
        let worn: Vec<u8> = self.lanes.iter().flatten().map(|lane| lane.color).collect();
        let start = self.next_color;
        let color = (0..PALETTE)
            .map(|step| (start + step) % PALETTE)
            .find(|color| !worn.contains(color))
            .unwrap_or(start);
        self.next_color = (color + 1) % PALETTE;
        color
    }
}

/// A lane index as the rows store it. A history this wide does not exist; the cast saturates.
fn place(lane: usize) -> u16 {
    u16::try_from(lane).unwrap_or(u16::MAX)
}
