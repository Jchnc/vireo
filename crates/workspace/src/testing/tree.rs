//! The tests as a tree of groups: packages, files and modules above the
//! tests themselves.
//!
//! The cases are sorted, so every group covers a run of them. The tree is a
//! flat list of nodes in display order, each knowing the cases below it and
//! where its subtree ends; hiding a group skips that many nodes.

use std::collections::HashSet;
use std::ops::Range;

use super::model::{Group, GroupKind, TestCase};

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeKind {
    Group(GroupKind),
    Test,
}

/// A group or a test.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub label: String,
    pub kind: NodeKind,
    pub depth: usize,
    /// The cases at and below it.
    pub cases: Range<usize>,
    /// One past the last node of its subtree.
    pub end: usize,
    /// What names it across rebuilds, for what the panel remembers of it.
    pub key: String,
}

impl Node {
    pub fn is_group(&self) -> bool {
        matches!(self.kind, NodeKind::Group(_))
    }
}

/// The nodes of a suite's cases.
#[derive(Default)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    /// Each case's full name in lowercase, which the filter searches.
    names: Vec<String>,
}

/// Which cases a filter keeps, answering for a run of them at once.
pub(crate) struct Keep {
    /// `kept[i]` is how many of the cases before `i` are kept.
    kept: Vec<usize>,
}

impl Keep {
    pub fn new(len: usize, keep: impl Fn(usize) -> bool) -> Self {
        let mut kept = Vec::with_capacity(len + 1);
        kept.push(0);
        for index in 0..len {
            kept.push(kept[index] + usize::from(keep(index)));
        }
        Self { kept }
    }

    /// Whether any case in `range` is kept.
    pub fn any(&self, range: &Range<usize>) -> bool {
        self.kept[range.end] > self.kept[range.start]
    }
}

/// The key of a node: the labels from the top down to it.
fn key_of(groups: &[Group], leaf: Option<&str>) -> String {
    groups
        .iter()
        .map(|group| group.label.as_str())
        .chain(leaf)
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

impl Tree {
    /// The tree of `cases`, which must be sorted by their groups and names.
    pub fn build(cases: &[TestCase]) -> Self {
        let mut nodes: Vec<Node> = Vec::new();
        // The nodes of the groups around the case being added, outermost
        // first.
        let mut open: Vec<usize> = Vec::new();
        for (index, case) in cases.iter().enumerate() {
            let common = open
                .iter()
                .zip(&case.groups)
                .take_while(|(node, group)| {
                    nodes[**node].kind == NodeKind::Group(group.kind)
                        && nodes[**node].label == group.label
                })
                .count();
            for node in open.drain(common..) {
                nodes[node].cases.end = index;
                nodes[node].end = nodes.len();
            }
            for (depth, group) in case.groups.iter().enumerate().skip(common) {
                open.push(nodes.len());
                nodes.push(Node {
                    label: group.label.clone(),
                    kind: NodeKind::Group(group.kind),
                    depth,
                    cases: index..index,
                    end: 0,
                    key: key_of(&case.groups[..=depth], None),
                });
            }
            nodes.push(Node {
                label: case.name.clone(),
                kind: NodeKind::Test,
                depth: case.groups.len(),
                cases: index..index + 1,
                end: nodes.len() + 1,
                key: key_of(&case.groups, Some(&case.name)),
            });
        }
        for node in open {
            nodes[node].cases.end = cases.len();
            nodes[node].end = nodes.len();
        }
        let names = cases
            .iter()
            .map(|case| case.full_name().to_lowercase())
            .collect();
        Self { nodes, names }
    }

    pub fn node(&self, index: usize) -> Option<&Node> {
        self.nodes.get(index)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// The index of the node with `key`.
    pub fn find(&self, key: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.key == key)
    }

    /// The keys of the groups, for folding them all.
    pub fn group_keys(&self) -> impl Iterator<Item = &str> {
        self.nodes
            .iter()
            .filter(|node| node.is_group())
            .map(|node| node.key.as_str())
    }

    /// The cases whose full name holds `query`, which is already lowercase.
    pub fn matching(&self, query: &str, extra: impl Fn(usize) -> bool) -> Keep {
        Keep::new(self.names.len(), |index| {
            extra(index) && self.names[index].contains(query)
        })
    }

    /// The nodes to list, in order: all of them except what hides in a
    /// folded group; with a filter, only the nodes that hold a kept case,
    /// whatever is folded.
    pub fn visible(&self, folded: &HashSet<String>, keep: Option<&Keep>) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            if keep.is_some_and(|keep| !keep.any(&node.cases)) {
                index = node.end;
                continue;
            }
            rows.push(index);
            index = if node.is_group() && keep.is_none() && folded.contains(&node.key) {
                node.end
            } else {
                index + 1
            };
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::Suite;

    fn case(groups: &[(GroupKind, &str)], name: &str) -> TestCase {
        TestCase {
            runner: "rust",
            groups: groups
                .iter()
                .map(|(kind, label)| Group::new(*kind, *label))
                .collect(),
            name: name.to_owned(),
            project: String::new(),
            unit: "core".to_owned(),
            scope: None,
            filter: name.to_owned(),
            location: None,
        }
    }

    const PKG: (GroupKind, &str) = (GroupKind::Package, "core");
    const LIB: (GroupKind, &str) = (GroupKind::File, "src/lib.rs");
    const TESTS: (GroupKind, &str) = (GroupKind::Module, "tests");

    fn tree() -> (Suite, Tree) {
        let suite = Suite::new(
            vec![
                case(&[PKG, LIB, TESTS], "adds"),
                case(&[PKG, LIB, TESTS], "subtracts"),
                case(&[PKG, LIB], "root_works"),
                case(&[(GroupKind::Package, "app"), LIB], "starts"),
            ],
            &Suite::default(),
        );
        let tree = Tree::build(suite.cases());
        (suite, tree)
    }

    fn labels(tree: &Tree, rows: &[usize]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                let node = tree.node(*row).expect("a node");
                format!("{}{}", " ".repeat(node.depth), node.label)
            })
            .collect()
    }

    #[test]
    fn groups_cover_the_tests_below_them() {
        let (_, tree) = tree();

        let rows = tree.visible(&HashSet::new(), None);

        assert_eq!(
            labels(&tree, &rows),
            [
                "app",
                " src/lib.rs",
                "  starts",
                "core",
                " src/lib.rs",
                "  root_works",
                "  tests",
                "   adds",
                "   subtracts",
            ]
        );
        let package = tree.node(rows[3]).expect("core");
        assert_eq!(package.cases, 1..4);
        assert_eq!(package.end, rows.len());
        let module = tree.node(rows[6]).expect("tests");
        assert_eq!(module.cases, 2..4);
        assert_eq!(module.end, rows.len());
    }

    #[test]
    fn a_folded_group_hides_everything_below_it() {
        let (_, tree) = tree();
        let module = tree.node(6).expect("tests").key.clone();

        let rows = tree.visible(&HashSet::from([module]), None);

        assert_eq!(rows.len(), 7);
        assert_eq!(labels(&tree, &rows)[5], "  root_works");
        assert_eq!(labels(&tree, &rows)[6], "  tests");
    }

    #[test]
    fn a_filter_keeps_the_matches_with_their_groups_and_unfolds_them() {
        let (_, tree) = tree();
        let folded: HashSet<String> = tree.group_keys().map(str::to_owned).collect();

        let keep = tree.matching("subtr", |_| true);
        let rows = tree.visible(&folded, Some(&keep));

        assert_eq!(
            labels(&tree, &rows),
            ["core", " src/lib.rs", "  tests", "   subtracts"]
        );
    }

    #[test]
    fn a_group_name_in_the_filter_keeps_all_its_tests() {
        let (_, tree) = tree();

        let keep = tree.matching("tests", |_| true);
        let rows = tree.visible(&HashSet::new(), Some(&keep));

        assert_eq!(
            labels(&tree, &rows),
            ["core", " src/lib.rs", "  tests", "   adds", "   subtracts"]
        );
    }

    /// What a listing costs the interface thread, which does it when the tools answer: a
    /// project of thousands of tests must not be felt.
    #[test]
    fn a_listing_of_twenty_thousand_tests_is_worked_out_at_once() {
        let started = std::time::Instant::now();
        let cases: Vec<TestCase> = (0..200)
            .flat_map(|file| {
                (0..100).map(move |test| {
                    let name = format!("case {test}");
                    let file = format!("src/module{file:03}.test.js");
                    let groups = [PKG, (GroupKind::File, file.as_str())];
                    case(&groups, &name)
                })
            })
            .collect();
        let suite = Suite::new(cases, &Suite::default());
        let tree = Tree::build(suite.cases());
        let rows = tree.visible(&HashSet::new(), None);
        let keep = tree.matching("case 7", |_| true);
        let filtered = tree.visible(&HashSet::new(), Some(&keep));

        assert_eq!(rows.len(), 1 + 200 + 20_000);
        assert!(filtered.len() < rows.len());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn no_cases_make_no_nodes() {
        let tree = Tree::build(&[]);

        assert_eq!(tree.len(), 0);
        assert_eq!(tree.visible(&HashSet::new(), None), Vec::<usize>::new());
    }
}
