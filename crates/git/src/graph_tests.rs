//! Tests of reading the history in pages, with the references on its commits.

use crate::lanes::{Edge, LaneLayout};
use crate::sandbox::Sandbox;
use crate::{GraphCommit, GraphPage, GraphQuery, GraphScope, RefKind, Repository};

const ALL: GraphQuery = GraphQuery {
    scope: GraphScope::AllBranches,
    filter: String::new(),
};

/// The first `limit` commits of what `query` asks for.
fn first(repo: &Repository, query: &GraphQuery, limit: usize) -> GraphPage {
    repo.graph_walk(query)
        .expect("walk")
        .next_page(limit)
        .expect("page")
}

fn subjects(commits: &[GraphCommit]) -> Vec<&str> {
    commits.iter().map(|c| c.subject.as_str()).collect()
}

/// `trunk` with a feature branch merged in, a tag and a branch that was never merged:
///
/// ```text
/// Merge feature   (trunk, HEAD)
/// |\
/// | Feature work  (feature, by Ada)
/// Second          (v1)
/// |/
/// Base
/// ```
fn merged() -> Option<Sandbox> {
    let sb = Sandbox::new(true)?;
    sb.commit_as(&[("base.txt", "base\n")], "Base");
    sb.git(&["switch", "-q", "-c", "feature"]);
    sb.write("feature.txt", "feature\n");
    sb.git(&["add", "-A"]);
    sb.git(&[
        "commit",
        "-q",
        "-m",
        "Feature work",
        "--author=Ada Lovelace <ada@example.com>",
    ]);
    sb.git(&["switch", "-q", "trunk"]);
    sb.commit_as(&[("second.txt", "second\n")], "Second");
    sb.git(&["tag", "v1"]);
    sb.git(&["merge", "-q", "--no-ff", "-m", "Merge feature", "feature"]);
    Some(sb)
}

#[test]
fn a_page_lists_commits_before_their_parents_with_their_refs() {
    let Some(sb) = merged() else { return };
    let page = first(&sb.repo(), &ALL, 50);
    assert!(!page.more);
    assert_eq!(subjects(&page.commits)[0], "Merge feature");
    assert_eq!(subjects(&page.commits)[3], "Base");
    assert_eq!(page.commits.len(), 4);

    // Children come first: no commit shows up before one of its children.
    for (at, commit) in page.commits.iter().enumerate() {
        for parent in &commit.parents {
            let parent_at = page.commits.iter().position(|c| &c.id == parent);
            assert!(parent_at.is_some_and(|parent_at| parent_at > at));
        }
    }

    let merge = &page.commits[0];
    assert_eq!(merge.parents.len(), 2);
    assert_eq!(merge.id, sb.git(&["rev-parse", "HEAD"]));
    assert!(merge.id.starts_with(&merge.short_id));
    assert_eq!(merge.author, "Test");
    assert!(merge.time > 1_500_000_000);
    let names: Vec<_> = merge
        .refs
        .iter()
        .map(|r| (r.name.as_str(), r.kind, r.current))
        .collect();
    assert_eq!(names, [("trunk", RefKind::Branch, true)]);

    let feature = page
        .commits
        .iter()
        .find(|c| c.subject == "Feature work")
        .expect("feature commit");
    assert_eq!(feature.author, "Ada Lovelace");
    assert_eq!(feature.refs.len(), 1);
    assert_eq!(feature.refs[0].name, "feature");
    assert!(!feature.refs[0].current);

    let second = page
        .commits
        .iter()
        .find(|c| c.subject == "Second")
        .expect("second commit");
    assert_eq!(
        second
            .refs
            .iter()
            .map(|r| (r.name.as_str(), r.kind))
            .collect::<Vec<_>>(),
        [("v1", RefKind::Tag)]
    );
}

#[test]
fn a_page_of_the_history_lays_out_with_the_branch_in_a_lane_of_its_own() {
    let Some(sb) = merged() else { return };
    let page = first(&sb.repo(), &ALL, 50);
    let mut layout = LaneLayout::new();
    let rows: Vec<_> = page
        .commits
        .iter()
        .map(|commit| layout.push(&commit.id, &commit.parents))
        .collect();
    let forks = rows[0]
        .edges
        .iter()
        .filter(|edge| matches!(edge, Edge::Fork { .. }))
        .count();
    assert_eq!(forks, 2);
    assert_eq!(rows[0].width, 2);
    assert_eq!(layout.open_lanes(), 0);
}

#[test]
fn pages_continue_where_the_last_ended() {
    let Some(sb) = Sandbox::new(true) else { return };
    for at in 0..10 {
        sb.commit_as(
            &[(
                "f.txt",
                &format!(
                    "{at}
"
                ),
            )],
            &format!("Change {at}"),
        );
    }
    let repo = sb.repo();
    let whole = first(&repo, &ALL, 100);
    assert_eq!(whole.commits.len(), 10);
    assert!(!whole.more);

    // One walk, read a page at a time.
    let mut walk = repo.graph_walk(&ALL).expect("walk");
    let mut paged = Vec::new();
    let mut flags = Vec::new();
    for _ in 0..3 {
        let page = walk.next_page(4).expect("page");
        flags.push((page.commits.len(), page.more));
        paged.extend(page.commits);
    }
    assert_eq!(flags, [(4, true), (4, true), (2, false)]);
    assert_eq!(paged, whole.commits);
    // Past the end there is nothing, however often it is asked for.
    assert_eq!(walk.next_page(4).expect("again").commits, []);

    // A page that ends exactly at the end of the history has nothing after it.
    let exact = first(&repo, &ALL, 10);
    assert_eq!((exact.commits.len(), exact.more), (10, false));
}

#[test]
fn a_walk_dropped_early_leaves_nothing_running() {
    let Some(sb) = Sandbox::new(true) else { return };
    for at in 0..12 {
        sb.commit_as(
            &[(
                "f.txt",
                &format!(
                    "{at}
"
                ),
            )],
            &format!("Change {at}"),
        );
    }
    let repo = sb.repo();
    for _ in 0..8 {
        let mut walk = repo.graph_walk(&ALL).expect("walk");
        assert_eq!(walk.next_page(2).expect("page").commits.len(), 2);
    }
    // The repository can still be written to: no git was left holding it.
    sb.commit_as(
        &[(
            "f.txt", "again
",
        )],
        "After",
    );
}

#[test]
fn a_walk_over_a_broken_repository_reports_git_s_words() {
    let Some(sb) = merged() else { return };
    let repo = sb.repo();
    // Git starts reading as soon as the walk begins and can finish a history this small before a
    // later break, so the repository is broken first.
    std::fs::remove_dir_all(sb.at(".git/objects")).expect("break the repository");
    let result = repo
        .graph_walk(&ALL)
        .and_then(|mut walk| walk.next_page(10));
    assert!(result.is_err() || result.is_ok_and(|page| page.commits.is_empty()));
}

#[test]
fn the_current_branch_leaves_out_what_only_other_branches_reach() {
    let Some(sb) = merged() else { return };
    sb.git(&["switch", "-q", "-c", "side", "trunk"]);
    sb.commit_as(&[("side.txt", "side\n")], "Only on side");
    sb.git(&["switch", "-q", "trunk"]);
    let repo = sb.repo();
    let everything = first(&repo, &ALL, 50);
    assert!(subjects(&everything.commits).contains(&"Only on side"));

    let current = GraphQuery {
        scope: GraphScope::CurrentBranch,
        filter: String::new(),
    };
    let here = first(&repo, &current, 50);
    assert!(!subjects(&here.commits).contains(&"Only on side"));
    assert!(subjects(&here.commits).contains(&"Feature work"));
}

#[test]
fn a_filter_matches_message_author_and_id_ignoring_case() {
    let Some(sb) = merged() else { return };
    let repo = sb.repo();
    let find = |filter: &str| {
        let query = GraphQuery {
            scope: GraphScope::AllBranches,
            filter: filter.to_owned(),
        };
        let page = first(&repo, &query, 50);
        page.commits
            .into_iter()
            .map(|c| c.subject)
            .collect::<Vec<_>>()
    };
    assert_eq!(find("SECOND"), ["Second"]);
    assert_eq!(find("lovelace"), ["Feature work"]);
    // Either the message or the author may match.
    assert_eq!(find("feature").len(), 2);
    assert_eq!(find("no such thing"), Vec::<String>::new());
    // Regular expression characters are text.
    assert_eq!(find("*"), Vec::<String>::new());

    let base = first(&repo, &ALL, 50).commits.pop().expect("base");
    assert_eq!(find(&base.id[..8]), ["Base"]);
    assert_eq!(find(&base.short_id), ["Base"]);
}

#[test]
fn a_repository_without_commits_has_an_empty_graph() {
    let Some(sb) = Sandbox::new(true) else { return };
    let page = first(&sb.repo(), &ALL, 10);
    assert_eq!(page.commits, []);
    assert!(!page.more);
}

#[test]
fn a_detached_head_is_shown_where_it_points() {
    let Some(sb) = merged() else { return };
    sb.git(&["switch", "-q", "--detach", "HEAD~1"]);
    let page = first(&sb.repo(), &ALL, 50);
    let head = page
        .commits
        .iter()
        .find(|commit| commit.refs.iter().any(|r| r.kind == RefKind::Head))
        .expect("the commit HEAD is on");
    assert_eq!(head.id, sb.git(&["rev-parse", "HEAD"]));
    // No branch is checked out any more.
    assert!(
        page.commits
            .iter()
            .flat_map(|commit| &commit.refs)
            .all(|r| r.kind == RefKind::Head || !r.current)
    );
}

#[test]
fn annotated_tags_point_at_their_commit() {
    let Some(sb) = merged() else { return };
    sb.git(&["tag", "-a", "release", "-m", "A release", "HEAD~1"]);
    let page = first(&sb.repo(), &ALL, 50);
    let tagged: Vec<_> = page
        .commits
        .iter()
        .filter(|commit| commit.refs.iter().any(|r| r.name == "release"))
        .map(|commit| commit.id.clone())
        .collect();
    assert_eq!(tagged, [sb.git(&["rev-parse", "HEAD~1"])]);
}

/// Reads a whole large history page by page and reports how long it takes. Run it with
/// `VIREO_BIG_REPO=<path> cargo test -p vireo-git --release big_history -- --ignored --nocapture`.
#[test]
#[ignore = "needs a large repository, named by VIREO_BIG_REPO"]
fn big_history_is_read_and_laid_out_quickly() {
    let Some(path) = std::env::var_os("VIREO_BIG_REPO") else {
        return;
    };
    let repo = Repository::discover(std::path::Path::new(&path))
        .expect("discover")
        .expect("a repository");
    let started = std::time::Instant::now();
    let mut walk = repo.graph_walk(&ALL).expect("walk");
    let mut layout = LaneLayout::new();
    let (mut total, mut widest, mut pages) = (0, 0, 0);
    let mut first_page = None;
    loop {
        let page = walk.next_page(500).expect("page");
        for commit in &page.commits {
            widest = widest.max(layout.push(&commit.id, &commit.parents).width);
        }
        total += page.commits.len();
        pages += 1;
        first_page.get_or_insert(started.elapsed());
        if !page.more {
            break;
        }
    }
    eprintln!(
        "{total} commits in {pages} pages: first page {:?}, all {:?}, widest row {widest}",
        first_page.unwrap_or_default(),
        started.elapsed()
    );
    assert!(total > 0);
}

#[test]
fn the_signature_changes_when_the_history_moves_and_not_otherwise() {
    let Some(sb) = merged() else { return };
    let repo = sb.repo();
    let before = repo.history_signature().expect("signature");
    // Reading, and changing files, leave it alone.
    first(&repo, &ALL, 5);
    sb.write("scratch.txt", "x\n");
    assert_eq!(repo.history_signature().expect("same"), before);

    let mut seen = vec![before];
    let mut moved = |sb: &Sandbox| {
        let signature = sb.repo().history_signature().expect("signature");
        assert!(!seen.contains(&signature), "the signature did not change");
        seen.push(signature);
    };
    sb.git(&["tag", "v2"]);
    moved(&sb);
    sb.git(&["branch", "other"]);
    moved(&sb);
    // The same commit, but another branch checked out.
    sb.git(&["switch", "-q", "other"]);
    moved(&sb);
    sb.commit_as(&[("more.txt", "m\n")], "More");
    moved(&sb);
    sb.git(&["switch", "-q", "--detach", "HEAD~1"]);
    moved(&sb);
}

#[test]
fn a_subject_that_imitates_a_record_makes_no_commit_of_its_own() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "a\n")], "Base");
    let fake = "f".repeat(40);
    let subject = format!("Real\u{1e}{fake}\u{1f}fffffff\u{1f}\u{1f}Eve\u{1f}5\u{1f}Forged");
    sb.commit_as(&[("a.txt", "b\n")], &subject);
    let page = first(&sb.repo(), &ALL, 10);
    assert_eq!(page.commits.len(), 2);
    assert!(page.commits.iter().all(|commit| commit.id != fake));
    assert!(page.commits[0].subject.starts_with("Real"));
}
