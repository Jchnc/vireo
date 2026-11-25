//! The notes a language server spreads over several diagnostics.
//!
//! `rust-analyzer` turns each note and help of a compiler message into a
//! diagnostic of its own, a hint or an information, which points back at the
//! message (`original diagnostic`), while the message lists the notes it has
//! among its related places. It does the same for the macro call an error
//! came from, with the words of the error itself. Shown as they come, one
//! problem fills the list with a row for every remark it makes. Here those
//! are put back under the diagnostic they belong to.

use std::path::{Path, PathBuf};

use vireo_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, Location, Position, Uri};
use vireo_lsp::path_from_uri;

/// A diagnostic with the remarks the server made of it as diagnostics of
/// their own.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Grouped<'a> {
    pub head: &'a Diagnostic,
    pub notes: Vec<&'a Diagnostic>,
}

impl Grouped<'_> {
    /// The places the head points at besides the notes, as they were
    /// listed: those that are not a note itself and not the way back.
    pub fn others(&self) -> impl Iterator<Item = (&Location, &str)> {
        self.head
            .related_information
            .iter()
            .flatten()
            .filter(|info| {
                !self
                    .notes
                    .iter()
                    .any(|note| note.range == info.location.range && note.message == info.message)
            })
            .map(|info| (&info.location, info.message.as_str()))
    }
}

/// A place a diagnostic points at, with what the server says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub path: PathBuf,
    pub position: Position,
    pub message: String,
}

impl Grouped<'_> {
    /// Every place the head points at, in the file `file` it was reported
    /// for: first its notes, as the head lists them, then what else it
    /// names. Places in files that are not on disk are left out.
    pub fn places(&self, file: &Path) -> Vec<Place> {
        // A remark that says what the head says adds nothing.
        let headline = |message: &str| message.trim().to_owned();
        let notes = self
            .notes
            .iter()
            .filter(|note| headline(&note.message) != headline(&self.head.message))
            .map(|note| Place {
                path: file.to_path_buf(),
                position: note.range.start,
                message: note.message.clone(),
            });
        let others = self.others().filter_map(|(location, message)| {
            Some(Place {
                path: path_from_uri(&location.uri)?,
                position: location.range.start,
                message: message.to_owned(),
            })
        });
        notes.chain(others).collect()
    }
}

/// How serious a diagnostic is, the most serious smallest.
fn rank(severity: Option<DiagnosticSeverity>) -> u8 {
    match severity {
        Some(DiagnosticSeverity::WARNING) => 2,
        Some(DiagnosticSeverity::INFORMATION) => 3,
        Some(DiagnosticSeverity::HINT) => 4,
        _ => 1,
    }
}

/// Whether a diagnostic is one of the remarks that are listed with another.
fn is_remark(diagnostic: &Diagnostic) -> bool {
    rank(diagnostic.severity) >= rank(Some(DiagnosticSeverity::INFORMATION))
}

/// The one of `all` that remark `at`, a diagnostic of the file `uri`, is
/// about: the more serious diagnostic that lists it, or else the one it
/// points back to, at its place in the file, with the same code.
fn parent_of(all: &[Diagnostic], at: usize, uri: &Uri) -> Option<usize> {
    let remark = &all[at];
    let more_serious = |other: &Diagnostic| rank(other.severity) < rank(remark.severity);
    let listed = all.iter().position(|other| {
        more_serious(other)
            && other.related_information.iter().flatten().any(|info| {
                info.location.uri == *uri
                    && info.location.range == remark.range
                    && info.message == remark.message
            })
    });
    listed.or_else(|| {
        remark
            .related_information
            .iter()
            .flatten()
            .filter(|info| info.location.uri == *uri)
            .find_map(|info| {
                all.iter().position(|other| {
                    more_serious(other)
                        && other.range == info.location.range
                        && other.code == remark.code
                })
            })
    })
}

/// `diagnostics`, which a server reported for the file `uri`, without the
/// remarks that belong to another of them, each with its remarks.
pub(crate) fn group<'a>(diagnostics: &'a [Diagnostic], uri: &Uri) -> Vec<Grouped<'a>> {
    let parents: Vec<Option<usize>> = (0..diagnostics.len())
        .map(|at| {
            is_remark(&diagnostics[at])
                .then(|| parent_of(diagnostics, at, uri))
                .flatten()
        })
        .collect();
    let mut groups: Vec<Grouped<'a>> = Vec::new();
    let mut slot: Vec<Option<usize>> = vec![None; diagnostics.len()];
    for (at, diagnostic) in diagnostics.iter().enumerate() {
        if parents[at].is_none() {
            slot[at] = Some(groups.len());
            groups.push(Grouped {
                head: diagnostic,
                notes: Vec::new(),
            });
        }
    }
    for (at, parent) in parents.iter().enumerate() {
        if let Some(group) = parent.and_then(|parent| slot[parent]) {
            groups[group].notes.push(&diagnostics[at]);
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use std::str::FromStr as _;

    use vireo_lsp::lsp_types::{DiagnosticRelatedInformation, NumberOrString, Position, Range};

    use super::*;

    fn uri() -> Uri {
        Uri::from_str("file:///C:/w/src/main.rs").expect("a uri")
    }

    fn range(line: u32, from: u32, to: u32) -> Range {
        Range::new(Position::new(line, from), Position::new(line, to))
    }

    fn info(at: Range, message: &str) -> DiagnosticRelatedInformation {
        DiagnosticRelatedInformation {
            location: Location::new(uri(), at),
            message: message.to_owned(),
        }
    }

    fn diagnostic(
        severity: DiagnosticSeverity,
        at: Range,
        message: &str,
        related: Vec<DiagnosticRelatedInformation>,
    ) -> Diagnostic {
        Diagnostic {
            range: at,
            severity: Some(severity),
            code: Some(NumberOrString::String("E0382".to_owned())),
            message: message.to_owned(),
            related_information: (!related.is_empty()).then_some(related),
            ..Diagnostic::default()
        }
    }

    /// What `rust-analyzer` sends for a moved value: the error, which lists
    /// the notes among its related places, and a hint for each, which
    /// points back.
    fn analyzer() -> Vec<Diagnostic> {
        let error = range(10, 15, 19);
        let moved = range(9, 15, 19);
        let help = range(9, 19, 19);
        vec![
            diagnostic(
                DiagnosticSeverity::ERROR,
                error,
                "borrow of moved value: `name`",
                vec![
                    info(moved, "value moved here"),
                    info(help, "consider cloning the value"),
                ],
            ),
            diagnostic(
                DiagnosticSeverity::HINT,
                moved,
                "value moved here",
                vec![info(error, "original diagnostic")],
            ),
            diagnostic(
                DiagnosticSeverity::HINT,
                help,
                "consider cloning the value",
                vec![info(error, "original diagnostic")],
            ),
            diagnostic(
                DiagnosticSeverity::WARNING,
                range(3, 0, 5),
                "unused import",
                Vec::new(),
            ),
        ]
    }

    #[test]
    fn the_hints_of_an_error_are_its_notes_and_not_problems() {
        let all = analyzer();

        let groups = group(&all, &uri());

        let heads: Vec<_> = groups
            .iter()
            .map(|grouped| grouped.head.message.as_str())
            .collect();
        assert_eq!(heads, ["borrow of moved value: `name`", "unused import"]);
        let notes: Vec<_> = groups[0]
            .notes
            .iter()
            .map(|note| note.message.as_str())
            .collect();
        assert_eq!(notes, ["value moved here", "consider cloning the value"]);
        assert_eq!(groups[1].notes.len(), 0);
    }

    #[test]
    fn what_the_head_lists_beyond_its_notes_is_kept() {
        let mut all = analyzer();
        let elsewhere = info(range(1, 0, 3), "defined here");
        all[0]
            .related_information
            .get_or_insert_with(Vec::new)
            .push(elsewhere);

        let groups = group(&all, &uri());

        let others: Vec<_> = groups[0].others().map(|(_, message)| message).collect();
        assert_eq!(others, ["defined here"]);
    }

    #[test]
    fn the_places_of_a_group_are_its_notes_and_then_what_else_its_head_names() {
        let mut all = analyzer();
        all[0]
            .related_information
            .get_or_insert_with(Vec::new)
            .push(info(range(1, 4, 7), "defined here"));

        let groups = group(&all, &uri());
        let places = groups[0].places(Path::new("/w/src/main.rs"));

        let seen: Vec<_> = places
            .iter()
            .map(|place| (place.position.line, place.message.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (9, "value moved here"),
                (9, "consider cloning the value"),
                (1, "defined here")
            ]
        );
    }

    #[test]
    fn a_hint_that_points_back_is_a_note_even_when_the_head_does_not_list_it() {
        let mut all = analyzer();
        all[0].related_information = None;

        let groups = group(&all, &uri());

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].notes.len(), 2);
    }

    #[test]
    fn a_hint_that_nothing_relates_is_a_problem_of_its_own() {
        let all = vec![
            diagnostic(
                DiagnosticSeverity::ERROR,
                range(1, 0, 4),
                "an error",
                Vec::new(),
            ),
            diagnostic(
                DiagnosticSeverity::HINT,
                range(5, 0, 4),
                "a hint",
                Vec::new(),
            ),
        ];

        let groups = group(&all, &uri());

        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|grouped| grouped.notes.is_empty()));
    }

    #[test]
    fn a_hint_never_takes_a_hint_as_its_head() {
        let at = range(2, 0, 4);
        let all = vec![
            diagnostic(
                DiagnosticSeverity::HINT,
                at,
                "first",
                vec![info(at, "second")],
            ),
            diagnostic(
                DiagnosticSeverity::HINT,
                at,
                "second",
                vec![info(at, "original diagnostic")],
            ),
        ];

        assert_eq!(group(&all, &uri()).len(), 2);
    }

    #[test]
    fn a_back_pointer_into_another_file_does_not_fold_the_hint() {
        let mut all = analyzer();
        let other = Uri::from_str("file:///C:/w/src/lib.rs").expect("a uri");
        for hint in &mut all[1..3] {
            for info in hint.related_information.iter_mut().flatten() {
                info.location.uri = other.clone();
            }
        }
        all[0].related_information = None;

        // The hints are told apart by the file the head is in, not guessed at.
        assert_eq!(group(&all, &uri()).len(), 4);
    }

    /// What rust-analyzer 1.99.1 published for a moved value, with the
    /// paths shortened: the error, a hint for each of its notes and one for
    /// the macro call, which repeats the error's own words.
    fn real() -> Vec<Diagnostic> {
        serde_json::from_str(include_str!("../fixtures/rust_analyzer_moved.json"))
            .expect("what the server sent")
    }

    #[test]
    fn what_rust_analyzer_really_sends_is_one_problem_with_its_notes() {
        let all = real();
        assert_eq!(all.len(), 5);

        let groups = group(&all, &uri());

        assert_eq!(groups.len(), 1, "{groups:#?}");
        let head = groups[0].head;
        assert_eq!(head.severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(groups[0].notes.len(), 4);
        let places = groups[0].places(Path::new("C:/w/src/main.rs"));
        let said: Vec<&str> = places.iter().map(|place| place.message.as_str()).collect();
        // The macro call's hint says the error again and is left out; what
        // the error lists of the macro's own file is kept.
        assert!(said[0].starts_with("value moved here"), "{said:?}");
        assert!(
            said.iter()
                .any(|message| message.starts_with("consider cloning")),
            "{said:?}"
        );
        assert!(
            !said
                .iter()
                .any(|message| message.starts_with("borrow of moved value")),
            "{said:?}"
        );
    }
}
