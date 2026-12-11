//! What a history graph lists: the commits with their parents, and the branches and tags that
//! point at them. [`GraphWalk`](crate::GraphWalk) reads them in pages.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::cli::{is_object_id, run_checked};
use crate::error::GitError;
use crate::repository::Repository;

/// Ends each commit in the log output. A NUL is the one byte that git never prints from a message,
/// where the other separators can be written into a subject to make a commit of its own.
pub(crate) const RECORD: u8 = 0;
const SEPARATOR: char = '\x1f';
/// What a graph needs of a commit. Records end with [`RECORD`] so that one is known to be
/// complete as soon as it has been read.
pub(crate) const FORMAT: &str = "--format=%H%x1f%h%x1f%P%x1f%an%x1f%at%x1f%s%x00";
/// [`FORMAT`] with the rest of the message, for a filter to look through.
pub(crate) const FILTER_FORMAT: &str = "--format=%H%x1f%h%x1f%P%x1f%an%x1f%at%x1f%s%x1f%b%x00";

/// `for-each-ref` fields: the object, what an annotated tag points at, and the reference.
const REF_FORMAT: &str = "--format=%(objectname)%1f%(*objectname)%1f%(refname)";

/// Which commits the graph reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphScope {
    /// Every local branch, remote branch and tag, and `HEAD`.
    #[default]
    AllBranches,
    /// Only what `HEAD` reaches.
    CurrentBranch,
}

impl GraphScope {
    /// What `git log` walks from.
    pub(crate) fn revisions(self) -> &'static [&'static str] {
        match self {
            Self::AllBranches => &["--branches", "--remotes", "--tags", "HEAD"],
            Self::CurrentBranch => &["HEAD"],
        }
    }
}

/// What a graph lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphQuery {
    /// The commits reached.
    pub scope: GraphScope,
    /// Text that the message, the author or the name of a branch or tag must hold, ignoring
    /// case, or that starts the id. Empty for every commit.
    pub filter: String,
}

impl GraphQuery {
    /// Whether only some of the commits are asked for, which leaves them unconnected.
    #[must_use]
    pub fn is_filtered(&self) -> bool {
        !self.filter.trim().is_empty()
    }
}

/// What a reference is, which is how it is told apart and colored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    /// `HEAD`, when it points at a commit instead of a branch.
    Head,
    /// A local branch.
    Branch,
    /// A branch of a remote, as last fetched.
    Remote,
    /// A tag.
    Tag,
}

/// A name that points at a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRef {
    /// The short name: `main`, `origin/main`, `v1.2` or `HEAD`.
    pub name: String,
    /// Where it lives.
    pub kind: RefKind,
    /// Whether it is the branch `HEAD` is on.
    pub current: bool,
}

/// A commit of the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphCommit {
    /// Full object id.
    pub id: String,
    /// Abbreviated object id.
    pub short_id: String,
    /// Full ids of the parents, the first being the one merged into.
    pub parents: Vec<String>,
    /// Name of the author.
    pub author: String,
    /// When it was authored, in seconds since the Unix epoch.
    pub time: i64,
    /// First line of the message.
    pub subject: String,
    /// The branches and tags at this commit.
    pub refs: Vec<GraphRef>,
}

/// A run of the history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphPage {
    /// The commits, newest first.
    pub commits: Vec<GraphCommit>,
    /// Whether commits follow the last of these.
    pub more: bool,
}

/// The branches, tags and remote branches by the commit they point at.
pub(crate) type Refs = HashMap<String, Vec<GraphRef>>;

impl Repository {
    /// A number that changes when a branch, a tag or `HEAD` moves, which is when a graph already
    /// shown is out of date. Changes to files and the index do not change it.
    ///
    /// # Errors
    /// Fails when git cannot run or cannot read the references.
    pub fn history_signature(&self) -> Result<u64, GitError> {
        let out = run_checked(
            self.target(),
            &[
                "for-each-ref",
                "--format=%(objectname) %(refname)",
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ],
            None,
            true,
        )?;
        let mut hasher = DefaultHasher::new();
        out.stdout.hash(&mut hasher);
        (self.head_id(), self.branch()).hash(&mut hasher);
        Ok(hasher.finish())
    }

    /// Every branch, remote branch and tag by the commit it points at, and `HEAD` when it is
    /// detached.
    pub(crate) fn graph_refs(&self) -> Result<Refs, GitError> {
        let out = run_checked(
            self.target(),
            &[
                "for-each-ref",
                REF_FORMAT,
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ],
            None,
            true,
        )?;
        let current = (!self.is_detached()).then(|| self.branch()).flatten();
        let mut refs = parse_refs(&String::from_utf8_lossy(&out.stdout), current.as_deref());
        if self.is_detached()
            && let Some(head) = self.head_id()
        {
            refs.entry(head).or_default().push(GraphRef {
                name: "HEAD".to_owned(),
                kind: RefKind::Head,
                current: true,
            });
        }
        for list in refs.values_mut() {
            // The checked out branch comes first among its kind.
            list.sort_by_key(|reference| (reference.kind, !reference.current));
        }
        Ok(refs)
    }
}

/// Whether a commit holds `needle`, which is lowercase, in its message, its author or the name
/// of a reference, or starts with it as an id.
pub(crate) fn matches_filter(commit: &GraphCommit, body: &str, needle: &str) -> bool {
    commit.id.starts_with(needle)
        || commit.subject.to_lowercase().contains(needle)
        || body.to_lowercase().contains(needle)
        || commit.author.to_lowercase().contains(needle)
        || commit
            .refs
            .iter()
            .any(|reference| reference.name.to_lowercase().contains(needle))
}

/// Parses one record of `git log` output made with [`FORMAT`] or [`FILTER_FORMAT`], without its
/// closing [`RECORD`]: the commit without its refs, and the message below its subject when the
/// output has it.
pub(crate) fn parse_record(record: &str) -> Option<(GraphCommit, String)> {
    let mut fields = record.trim_start_matches('\n').splitn(7, SEPARATOR);
    let (id, short_id, parents, author, time, subject) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let parents: Vec<&str> = parents.split_whitespace().collect();
    // The ids are given to git again, and a subject can hold anything, so what is not a full id
    // is not a commit of the history.
    if !is_object_id(id) || !parents.iter().all(|parent| is_object_id(parent)) {
        return None;
    }
    let commit = GraphCommit {
        id: id.to_owned(),
        short_id: short_id.to_owned(),
        parents: parents.into_iter().map(str::to_owned).collect(),
        author: author.to_owned(),
        time: time.parse().unwrap_or(0),
        subject: subject.trim_end().to_owned(),
        refs: Vec::new(),
    };
    Some((commit, fields.next().unwrap_or_default().trim().to_owned()))
}

/// Parses `git for-each-ref` output made with [`REF_FORMAT`]: the references by the commit they
/// reach. `current` is the short name of the branch `HEAD` is on.
fn parse_refs(text: &str, current: Option<&str>) -> Refs {
    let mut refs: Refs = HashMap::new();
    for line in text.lines() {
        let mut fields = line.split(SEPARATOR);
        let (Some(object), Some(peeled), Some(refname)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Some((name, kind)) = classify(refname) else {
            continue;
        };
        // An annotated tag points at its own object, and through it at the commit.
        let target = if peeled.is_empty() { object } else { peeled };
        refs.entry(target.to_owned()).or_default().push(GraphRef {
            current: kind == RefKind::Branch && current == Some(name),
            name: name.to_owned(),
            kind,
        });
    }
    refs
}

/// The short name and kind of a full reference name; `None` for what a graph does not show,
/// such as the alias a remote's `HEAD` is.
fn classify(refname: &str) -> Option<(&str, RefKind)> {
    if let Some(name) = refname.strip_prefix("refs/heads/") {
        Some((name, RefKind::Branch))
    } else if let Some(name) = refname.strip_prefix("refs/remotes/") {
        (!name.ends_with("/HEAD")).then_some((name, RefKind::Remote))
    } else {
        refname
            .strip_prefix("refs/tags/")
            .map(|name| (name, RefKind::Tag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccc";

    #[test]
    fn a_record_parses_with_its_parents() {
        let text = format!(
            "\n{A}\u{1f}aaaaaaa\u{1f}{B} {C}\u{1f}Ada Lovelace\u{1f}1700000000\u{1f}Merge: a | b"
        );
        let (commit, body) = parse_record(&text).expect("a record");
        assert_eq!(commit.parents, [B, C]);
        assert_eq!(commit.subject, "Merge: a | b");
        assert_eq!(commit.time, 1_700_000_000);
        assert_eq!(commit.short_id, "aaaaaaa");
        assert_eq!(commit.author, "Ada Lovelace");
        assert_eq!(body, "");

        let root = format!("{B}\u{1f}bbbbbbb\u{1f}\u{1f}Grace Hopper\u{1f}1690000000\u{1f}Root");
        assert_eq!(
            parse_record(&root).expect("a root").0.parents,
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_message_below_the_subject_is_kept_for_filters() {
        let text = format!(
            "{A}\u{1f}aaaaaaa\u{1f}\u{1f}Ada\u{1f}5\u{1f}Subject\u{1f}Body line\nsecond | line\n\n"
        );
        let (commit, body) = parse_record(&text).expect("a record");
        assert_eq!(commit.subject, "Subject");
        assert_eq!(body, "Body line\nsecond | line");
    }

    #[test]
    fn filters_look_in_messages_authors_ids_and_reference_names() {
        let text =
            format!("{A}\u{1f}aaaaaaa\u{1f}\u{1f}Ada Lovelace\u{1f}5\u{1f}Fix the Parser\u{1f}\n");
        let (mut commit, _) = parse_record(&text).expect("a record");
        commit.refs.push(GraphRef {
            name: "release/2.0".to_owned(),
            kind: RefKind::Branch,
            current: false,
        });
        for needle in ["parser", "lovelace", "aaaa", "release", "2.0"] {
            assert!(matches_filter(&commit, "", needle), "{needle}");
        }
        assert!(matches_filter(&commit, "see ISSUE 42", "issue"));
        assert!(!matches_filter(&commit, "", "bbbb"));
        // An id is matched at its start only.
        assert!(!matches_filter(&commit, "", &format!("{A}a")));
    }

    #[test]
    fn a_record_whose_id_or_parent_is_not_an_object_id_is_not_a_commit() {
        let forged = "--output=/tmp/x\u{1f}aaaaaaa\u{1f}\u{1f}Eve\u{1f}5\u{1f}Subject";
        assert!(parse_record(forged).is_none());
        let parent = format!("{A}\u{1f}aaaaaaa\u{1f}--output=x\u{1f}Eve\u{1f}5\u{1f}Subject");
        assert!(parse_record(&parent).is_none());
    }

    #[test]
    fn nothing_parses_from_nothing() {
        assert!(parse_record("").is_none());
        assert!(parse_record("fatal: bad revision").is_none());
        assert!(parse_refs("", None).is_empty());
    }

    #[test]
    fn references_group_by_commit_and_peel_annotated_tags() {
        let text = format!(
            "{A}\u{1f}\u{1f}refs/heads/main\n\
             {A}\u{1f}\u{1f}refs/remotes/origin/main\n\
             {A}\u{1f}\u{1f}refs/remotes/origin/HEAD\n\
             {C}\u{1f}{B}\u{1f}refs/tags/v1.0\n\
             {B}\u{1f}\u{1f}refs/heads/feature/x\n"
        );
        let refs = parse_refs(&text, Some("main"));
        let at_a: Vec<_> = refs[A]
            .iter()
            .map(|r| (r.name.as_str(), r.kind, r.current))
            .collect();
        assert_eq!(
            at_a,
            [
                ("main", RefKind::Branch, true),
                ("origin/main", RefKind::Remote, false)
            ]
        );
        // The tag object is C; the commit it tags is B.
        assert!(!refs.contains_key(C));
        assert_eq!(refs[B].len(), 2);
        assert!(
            refs[B]
                .iter()
                .any(|r| r.kind == RefKind::Tag && r.name == "v1.0")
        );
        assert!(refs[B].iter().any(|r| r.name == "feature/x" && !r.current));
    }
}
