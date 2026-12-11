//! The diagnostics that extensions report with `vireo.diagnostics.create(name)`: underlined in
//! the editors that have the file open, with their quick fixes in the lightbulb, and listed in
//! the Problems panel beside those of language servers and tasks.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use ropey::Rope;
use vireo_editor_core::Edit;
use vireo_editor_view::{Diagnostic, DiagnosticDetails, EditorView, Fix, Severity};
use vireo_extensions::{DiagnosticSeverity, ExtensionDiagnostic};
use vireo_lsp::PositionEncoding;
use vireo_ui::gpui::{Context, Entity};

use super::Workspace;
use super::ext_language::{byte_range, lsp_position};
use crate::problems_panel::{Level, Problem};

/// What one collection of one extension reported for one file.
struct Reported {
    items: Vec<ExtensionDiagnostic>,
    /// The text and the version of it the positions are of, when the script read the active
    /// editor; else they are of the text the file has now.
    text: Option<(u64, Rope)>,
    /// The entries of the Problems panel, which the positions are turned into once.
    problems: Vec<Problem>,
}

/// Most files one extension has diagnostics for, over all its collections.
const MAX_FILES: usize = 2_000;

/// Most diagnostics one extension has, over all its files.
const MAX_ITEMS: usize = 50_000;

/// Most collections one extension makes.
const MAX_COLLECTIONS: usize = 64;

/// The diagnostics of extensions, by extension and collection, then by file.
#[derive(Default)]
pub(super) struct ExtensionDiagnostics {
    sets: HashMap<(String, String), HashMap<PathBuf, Reported>>,
}

impl ExtensionDiagnostics {
    /// Whether `extension` may report `items` diagnostics for `file` in `collection`, which
    /// replaces what the collection reported for that file. What is kept here is outside the
    /// memory the script is given, and is drawn again each time the Problems panel refreshes, so
    /// what one extension may have is limited.
    fn has_room(&self, (extension, collection): (&str, &str), file: &Path, items: usize) -> bool {
        let (mut files, mut total, mut collections) = (0, 0, 0);
        let mut known = false;
        for ((owner, name), reported) in &self.sets {
            if owner != extension {
                continue;
            }
            known |= name == collection;
            collections += 1;
            for (at, set) in reported {
                if name == collection && at == file {
                    continue;
                }
                files += 1;
                total += set.items.len();
            }
        }
        (known || collections < MAX_COLLECTIONS) && files < MAX_FILES && total + items <= MAX_ITEMS
    }
}

/// The name an editor keeps what a collection reported under, apart from the other origins.
fn origin(extension: &str, collection: &str) -> String {
    format!("{extension}:{collection}")
}

fn severity(severity: DiagnosticSeverity) -> Severity {
    match severity {
        DiagnosticSeverity::Error => Severity::Error,
        DiagnosticSeverity::Warning => Severity::Warning,
        DiagnosticSeverity::Info => Severity::Information,
        DiagnosticSeverity::Hint => Severity::Hint,
    }
}

fn level(severity: DiagnosticSeverity) -> Level {
    match severity {
        DiagnosticSeverity::Error => Level::Error,
        DiagnosticSeverity::Warning => Level::Warning,
        DiagnosticSeverity::Info | DiagnosticSeverity::Hint => Level::Info,
    }
}

/// `at` as a position of a language server: in UTF-16 units of `rope` when the text is known,
/// else as it is, which is right for text without characters outside the Basic Multilingual Plane.
fn place(rope: Option<&Rope>, at: vireo_extensions::Position) -> vireo_lsp::lsp_types::Position {
    match rope {
        Some(rope) => lsp_position(rope, at),
        None => vireo_lsp::lsp_types::Position::new(at.line, at.column),
    }
}

/// The entries of the Problems panel for `items`, whose positions are in `rope` when it is known.
fn problems_of(
    collection: &str,
    items: &[ExtensionDiagnostic],
    rope: Option<&Rope>,
) -> Vec<Problem> {
    items
        .iter()
        .map(|item| Problem {
            level: level(item.severity),
            message: item.message.clone(),
            source: Some(item.source.clone().unwrap_or_else(|| collection.to_owned())),
            code: item.code.clone(),
            code_url: None,
            range: vireo_lsp::lsp_types::Range::new(
                place(rope, item.span.from),
                place(rope, item.span.to),
            ),
            encoding: PositionEncoding::Utf16,
            related: Vec::new(),
        })
        .collect()
}

/// What the editor draws for `items`, whose positions are in `rope`.
fn diagnostics_of(collection: &str, items: &[ExtensionDiagnostic], rope: &Rope) -> Vec<Diagnostic> {
    items
        .iter()
        .map(|item| Diagnostic {
            range: byte_range(rope, item.span.from, item.span.to),
            severity: severity(item.severity),
            message: item.message.clone(),
            source: Some(item.source.clone().unwrap_or_else(|| collection.to_owned())),
            code: item.code.clone(),
            code_url: None,
            details: DiagnosticDetails {
                fixes: item
                    .fixes
                    .iter()
                    .map(|fix| Fix {
                        title: fix.title.clone(),
                        edits: fix
                            .edits
                            .iter()
                            .map(|edit| Edit {
                                range: byte_range(rope, edit.start, edit.end),
                                text: edit.text.clone(),
                            })
                            .collect(),
                    })
                    .collect(),
                ..DiagnosticDetails::default()
            },
        })
        .collect()
}

impl Workspace {
    /// Takes in what a collection reported for `file`: replaces what it reported before, shows
    /// it in the editors that have the file, and lists it as problems.
    pub(super) fn set_extension_diagnostics(
        &mut self,
        (extension, collection): (&str, &str),
        file: &str,
        text: Option<(u64, Rope)>,
        items: Vec<ExtensionDiagnostic>,
        cx: &mut Context<Self>,
    ) {
        let path = PathBuf::from(file);
        let key = (extension.to_owned(), collection.to_owned());
        if !self
            .extension_diagnostics
            .has_room((extension, collection), &path, items.len())
        {
            tracing::warn!(
                extension,
                collection,
                "too many diagnostics; `{file}` was left out"
            );
            return;
        }
        if items.is_empty() {
            let files = self.extension_diagnostics.sets.get_mut(&key);
            if let Some(files) = files {
                files.remove(&path);
            }
        } else {
            // The positions are read in the text the script read; the problems of a file that
            // is not open are read in what the file holds, which is not known here, so their
            // columns count characters.
            let problems = problems_of(collection, &items, text.as_ref().map(|(_, rope)| rope));
            self.extension_diagnostics
                .sets
                .entry(key)
                .or_default()
                .insert(
                    path.clone(),
                    Reported {
                        items,
                        text,
                        problems,
                    },
                );
        }
        self.show_extension_diagnostics(&path, cx);
        self.schedule_problems_refresh(cx);
    }

    /// Takes away what a collection reported for `file`, or for every file.
    pub(super) fn clear_extension_collection(
        &mut self,
        (extension, collection): (&str, &str),
        file: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let key = (extension.to_owned(), collection.to_owned());
        let Some(files) = self.extension_diagnostics.sets.get_mut(&key) else {
            return;
        };
        let gone: Vec<PathBuf> = match file {
            Some(file) => files
                .remove(&PathBuf::from(file))
                .map(|_| vec![PathBuf::from(file)])
                .unwrap_or_default(),
            None => files.drain().map(|(path, _)| path).collect(),
        };
        for path in gone {
            self.show_extension_diagnostics(&path, cx);
        }
        self.schedule_problems_refresh(cx);
    }

    /// Takes away everything every extension reported.
    pub(super) fn clear_all_extension_diagnostics(&mut self, cx: &mut Context<Self>) {
        for owner in self.extension_diagnostics_owners() {
            self.clear_extension_diagnostics(&owner, cx);
        }
    }

    /// Takes away everything the extension `extension` reported.
    pub(super) fn clear_extension_diagnostics(&mut self, extension: &str, cx: &mut Context<Self>) {
        let collections: Vec<String> = self
            .extension_diagnostics
            .sets
            .keys()
            .filter(|(owner, _)| owner == extension)
            .map(|(_, collection)| collection.clone())
            .collect();
        for collection in collections {
            self.clear_extension_collection((extension, &collection), None, cx);
        }
    }

    /// Draws what collections reported for `path` in the editors that have it open, each
    /// collection under its own origin so that they replace only themselves.
    fn show_extension_diagnostics(&mut self, path: &Path, cx: &mut Context<Self>) {
        let editors: Vec<_> = self
            .hosts()
            .filter(|editor| editor.read(cx).path() == Some(path))
            .cloned()
            .collect();
        for editor in editors {
            self.draw_extension_diagnostics(&editor, cx);
        }
    }

    /// Draws every collection's diagnostics of the file of `editor`, and takes down those of
    /// collections that report nothing for it now.
    pub(super) fn draw_extension_diagnostics(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let (rope, version) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.rope().clone(), buffer.version())
        };
        for ((extension, collection), files) in &self.extension_diagnostics.sets {
            let (items, at, rope) = match files.get(&path) {
                Some(reported) => match &reported.text {
                    Some((version, text)) => (&reported.items[..], *version, text.clone()),
                    None => (&reported.items[..], version, rope.clone()),
                },
                None => (&[][..], version, rope.clone()),
            };
            let drawn = diagnostics_of(collection, items, &rope);
            editor.update(cx, |view, cx| {
                view.set_diagnostics_from(&origin(extension, collection), at, drawn, cx);
            });
        }
    }

    /// The ids of the extensions that reported something.
    pub(super) fn extension_diagnostics_owners(&self) -> Vec<String> {
        let mut owners: Vec<String> = self
            .extension_diagnostics
            .sets
            .keys()
            .map(|(owner, _)| owner.clone())
            .collect();
        owners.sort();
        owners.dedup();
        owners
    }

    /// The problems extensions reported, by file.
    pub(super) fn extension_problems(&self) -> BTreeMap<PathBuf, Vec<Problem>> {
        let mut files: BTreeMap<PathBuf, Vec<Problem>> = BTreeMap::new();
        for set in self.extension_diagnostics.sets.values() {
            for (path, reported) in set {
                files
                    .entry(path.clone())
                    .or_default()
                    .extend(reported.problems.iter().cloned());
            }
        }
        files
    }
}

#[cfg(test)]
mod tests {
    use vireo_extensions::{DiagnosticFix, Position, Span, TextEdit};

    use super::*;

    fn item() -> ExtensionDiagnostic {
        ExtensionDiagnostic {
            span: Span {
                from: Position::new(1, 0),
                to: Position::new(1, 4),
            },
            severity: DiagnosticSeverity::Warning,
            message: "Resolve this".to_owned(),
            source: None,
            code: Some("T1".to_owned()),
            fixes: vec![DiagnosticFix {
                title: "Remove".to_owned(),
                edits: vec![TextEdit {
                    start: Position::new(1, 0),
                    end: Position::new(1, 4),
                    text: String::new(),
                }],
            }],
        }
    }

    fn reported(items: usize) -> Reported {
        Reported {
            items: vec![item(); items],
            text: None,
            problems: Vec::new(),
        }
    }

    #[test]
    fn one_extension_may_not_hold_more_than_its_share_of_diagnostics() {
        let mut held = ExtensionDiagnostics::default();
        let mut set = |extension: &str, collection: &str, file: &str, items: usize| {
            held.sets
                .entry((extension.to_owned(), collection.to_owned()))
                .or_default()
                .insert(PathBuf::from(file), reported(items));
        };
        for index in 0..MAX_FILES {
            set("a.b", "lint", &format!("f{index}.rs"), 1);
        }
        set("c.d", "lint", "x.rs", 1);
        let room = |extension: &str, collection: &str, file: &str, items: usize| {
            held.has_room((extension, collection), Path::new(file), items)
        };
        // A file it has is replaced, a new one is refused, and another extension is not affected.
        assert!(room("a.b", "lint", "f0.rs", 5));
        assert!(!room("a.b", "lint", "new.rs", 1));
        assert!(!room("a.b", "other", "new.rs", 1));
        assert!(room("c.d", "lint", "new.rs", 1));
        // The items are counted over the files, and a file's own are given back when it is set.
        assert!(room("c.d", "lint", "x.rs", MAX_ITEMS));
        assert!(!room("c.d", "lint", "x.rs", MAX_ITEMS + 1));
        assert!(!room("c.d", "lint", "y.rs", MAX_ITEMS));
    }

    #[test]
    fn the_collections_of_one_extension_are_limited() {
        let mut held = ExtensionDiagnostics::default();
        for index in 0..MAX_COLLECTIONS {
            held.sets
                .entry(("a.b".to_owned(), format!("c{index}")))
                .or_default();
        }
        assert!(held.has_room(("a.b", "c0"), Path::new("f.rs"), 1));
        assert!(!held.has_room(("a.b", "new"), Path::new("f.rs"), 1));
        assert!(held.has_room(("c.d", "new"), Path::new("f.rs"), 1));
    }

    #[test]
    fn a_diagnostic_is_placed_in_bytes_and_carries_its_fixes_and_source() {
        let rope = Rope::from_str("é\nTODO: x\n");
        let drawn = diagnostics_of("todo", &[item()], &rope);
        assert_eq!(drawn[0].range, 3..7);
        assert_eq!(drawn[0].severity, Severity::Warning);
        assert_eq!(drawn[0].source.as_deref(), Some("todo"));
        assert_eq!(drawn[0].code.as_deref(), Some("T1"));
        assert_eq!(drawn[0].details.fixes[0].edits[0].range, 3..7);
    }

    #[test]
    fn a_problem_is_placed_in_utf16_units() {
        let rope = Rope::from_str("a😀b\n");
        let mut diagnostic = item();
        diagnostic.span = Span {
            from: Position::new(0, 2),
            to: Position::new(0, 3),
        };
        let problems = problems_of("todo", &[diagnostic], Some(&rope));
        assert_eq!(problems[0].range.start.character, 3);
        assert_eq!(problems[0].range.end.character, 4);
        assert_eq!(problems[0].level, Level::Warning);
    }

    #[test]
    fn origins_keep_extensions_and_collections_apart() {
        assert_ne!(origin("a.b", "x"), origin("a.b", "y"));
        assert_ne!(origin("a.b", "x"), origin("a.c", "x"));
        assert_ne!(origin("a.b", "x"), "");
    }
}
