//! Language server features that act on code: rename, references,
//! formatting and signature help.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ropey::Rope;
use vireo_editor_core::Edit;
use vireo_editor_view::EditorView;
use vireo_extensions::{Provided, ProviderKind, Query};
use vireo_fs::Fs;
use vireo_lsp::lsp_types::{self, ParameterLabel, SignatureHelp, TextEdit};
use vireo_lsp::{FileEdits, PositionEncoding, offset_from_lsp, path_from_uri};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::ext_language::{Answer, GRACE, Round, place_of, position_at};
use super::snippets::word_around;
use crate::quick_input::{QuickInputOptions, QuickItem};

/// Text edits from a language server as byte edits of `rope`.
pub(super) fn byte_edits(rope: &Rope, edits: &[TextEdit], encoding: PositionEncoding) -> Vec<Edit> {
    edits
        .iter()
        .map(|edit| {
            let start = offset_from_lsp(rope, edit.range.start, encoding);
            let end = offset_from_lsp(rope, edit.range.end, encoding).max(start);
            Edit {
                range: start..end,
                text: edit.new_text.replace("\r\n", "\n"),
            }
        })
        .collect()
}

/// Whether a provider may send the user to `path`: not to a share on another machine, not
/// through `..`, and not outside the open folders unless `reaches_outside` says it may.
fn may_point_at(path: &Path, reaches_outside: bool) -> bool {
    reaches_outside
        && !vireo_fs::is_network_path(path)
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
}

impl Workspace {
    /// The view of the open file at `path`, the one in the focused group if
    /// it has one there.
    pub(super) fn editor_for_path(
        &self,
        path: &Path,
        cx: &Context<Self>,
    ) -> Option<Entity<EditorView>> {
        self.open_editor(path, cx)
    }

    /// Applies a workspace edit: open files change in their editors, others
    /// on disk. Returns the number of edits and of files touched.
    pub(super) fn apply_workspace_edit(
        &mut self,
        files: Vec<FileEdits>,
        encoding: PositionEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(usize, usize), String> {
        let mut edits = 0;
        let mut touched = 0;
        for file in files {
            let Some(path) = path_from_uri(&file.uri) else {
                continue;
            };
            edits += file.edits.len();
            touched += 1;
            if let Some(editor) = self.editor_for_path(&path, cx) {
                let rope = editor.read(cx).editor().buffer().rope().clone();
                let changes = byte_edits(&rope, &file.edits, encoding);
                if !editor.update(cx, |view, cx| view.apply_edits(changes, window, cx)) {
                    return Err(format!("The edits do not fit {}.", path.display()));
                }
            } else if let Some(fs) = self.remote_fs(&path) {
                Self::apply_on_host(fs, path, file.edits, encoding, window, cx);
            } else {
                apply_on_disk(&path, &file.edits, encoding)?;
            }
        }
        Ok((edits, touched))
    }

    /// Applies edits to a file of a remote folder that is not open, in the background: the file
    /// is read, changed and written back, and a failure is told.
    fn apply_on_host(
        fs: Arc<dyn Fs>,
        path: PathBuf,
        edits: Vec<TextEdit>,
        encoding: PositionEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |_, cx| {
            let result = async {
                let bytes = fs.read(&path).await.map_err(|err| err.to_string())?;
                let text = String::from_utf8(bytes).map_err(|_| "It is not text.".to_owned())?;
                let result = edited_text(&text, &path, &edits, encoding)?;
                fs.write(&path, result.into_bytes())
                    .await
                    .map_err(|err| err.to_string())
            }
            .await;
            if let Err(message) = result {
                let _ = cx.update(|window, cx| {
                    window.push_notification(
                        Toast::error(message)
                            .title(format!("{} could not be changed", path.display())),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub(super) fn lsp_rename(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let Some((path, server)) = self.document_server(editor) else {
            window.push_notification(
                Toast::warning("No language server can rename in this file."),
                cx,
            );
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let rope = buffer.rope().clone();
        let point = buffer.offset_to_point(offset);
        drop(buffer);
        let word = word_around(&rope, offset);
        if word.is_empty() {
            return;
        }
        let options = QuickInputOptions {
            title: Some(format!("Rename {word}").into()),
            placeholder: "New name".into(),
            initial: word.clone(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |_, new_name, _, _, window, cx| {
            let new_name = new_name.trim().to_owned();
            if new_name.is_empty() || new_name == word {
                return;
            }
            let encoding = server.position_encoding();
            let request = server.rename(&path, &rope, point, &new_name);
            cx.spawn_in(window, async move |this, cx| {
                let result = request.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let outcome = result
                        .map_err(|err| err.to_string())
                        .and_then(|files| this.apply_workspace_edit(files, encoding, window, cx));
                    let note = match outcome {
                        Ok((0, _)) => Toast::warning("Nothing to rename here."),
                        Ok((edits, 1)) => Toast::success(format!("Renamed {edits} occurrences.")),
                        Ok((edits, files)) => {
                            Toast::success(format!("Renamed {edits} occurrences in {files} files."))
                        }
                        Err(err) => Toast::error(err).title("Rename failed"),
                    };
                    window.push_notification(note, cx);
                });
            })
            .detach();
        });
    }

    pub(super) fn lsp_references(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let (rope, point) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.rope().clone(), buffer.offset_to_point(offset))
        };
        let round = Round::ask(
            ProviderKind::References,
            editor,
            (Query::Position(position_at(&rope, offset)), None),
            cx,
        );
        let server = self.document_server(editor);
        if server.is_none() && round.is_none() {
            return;
        }
        let (request, encoding) = match server {
            Some((path, server)) => (
                Some(server.references(&path, &rope, point)),
                server.position_encoding(),
            ),
            None => (None, PositionEncoding::Utf16),
        };
        let grace = request.is_some().then_some(GRACE);
        let current = editor.read(cx).path().map(Path::to_path_buf);
        cx.spawn_in(window, async move |this, cx| {
            let from_server = match request {
                Some(request) => request.await.ok(),
                None => None,
            };
            let collected = Round::gather(round, grace, cx.background_executor()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let provided = collected.into_answers(cx);
                let mut found: Vec<(PathBuf, lsp_types::Range, PositionEncoding)> = from_server
                    .into_iter()
                    .flatten()
                    .filter_map(|location| {
                        Some((path_from_uri(&location.uri)?, location.range, encoding))
                    })
                    .collect();
                found.extend(
                    this.provided_places(provided, current.as_deref(), &rope, cx)
                        .into_iter()
                        .map(|(path, range)| (path, range, PositionEncoding::Utf16)),
                );
                this.show_places(found, "references", window, cx);
            });
        })
        .detach();
    }

    /// The places the answers of providers point at, in the order they came.
    pub(super) fn provided_places(
        &self,
        answers: Vec<Answer>,
        current: Option<&Path>,
        rope: &Rope,
        cx: &Context<Self>,
    ) -> Vec<(PathBuf, lsp_types::Range)> {
        let Some(current) = current else {
            return Vec::new();
        };
        let root = self
            .active_project(cx)
            .map(|project| project.root.as_path());
        answers
            .into_iter()
            .filter_map(|answer| match answer.provided {
                Provided::Locations(locations) => Some((answer.extension, locations)),
                _ => None,
            })
            .flat_map(|(extension, locations)| {
                let outside = crate::extensions::has_permission(
                    &extension,
                    vireo_extensions::Permission::FilesOutsideProject,
                    cx,
                );
                locations
                    .into_iter()
                    .map(|location| place_of(&location, (current, rope), root))
                    .filter(move |(path, _)| {
                        // Showing a place reads its line, and opening it reads the file: an
                        // extension may send the user only where it could read itself.
                        path == current
                            || may_point_at(path, self.project_for(path).is_some() || outside)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Lists places in a picker that opens the chosen one; each is a range in the columns of the
    /// encoding it names.
    pub(super) fn show_places(
        &mut self,
        found: Vec<(PathBuf, lsp_types::Range, PositionEncoding)>,
        noun: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if found.is_empty() {
            window.push_notification(Toast::info(format!("No {noun} found.")), cx);
            return;
        }
        let items = found
            .iter()
            .map(|(path, range, _)| {
                let name = self
                    .relative_to_project(path)
                    .unwrap_or_else(|| path.display().to_string());
                QuickItem {
                    label: format!("{name}:{}", range.start.line + 1).into(),
                    detail: self.line_text(path, range.start.line, cx).into(),
                    ..QuickItem::default()
                }
            })
            .collect();
        let count = found.len();
        let options = QuickInputOptions {
            title: Some(format!("{count} {noun}").into()),
            placeholder: format!("Filter {noun}").into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some((path, range, encoding)) = item.and_then(|index| found.get(index)) {
                this.open_lsp_location(path, *range, *encoding, window, cx);
            }
        });
    }

    /// A line of a file, from its editor when open, trimmed for display.
    fn line_text(&self, path: &Path, line: u32, cx: &Context<Self>) -> String {
        let row = line as usize;
        let text = match self.editor_for_path(path, cx) {
            Some(editor) => {
                let buffer = editor.read(cx).editor().buffer();
                (row < buffer.line_count()).then(|| buffer.line(row).to_string())
            }
            // A file on a host is not read to show a line of it.
            None if vireo_remote::is_remote_path(path) => None,
            None => std::fs::read_to_string(path)
                .ok()
                .and_then(|text| text.lines().nth(row).map(str::to_owned)),
        };
        text.unwrap_or_default().trim().chars().take(120).collect()
    }

    /// Formats the document with its language server; `then` runs after,
    /// whether or not anything changed.
    pub(super) fn lsp_format(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Option<super::Then>,
    ) {
        self.lsp_changed(editor, cx);
        let server = self.document_server(editor).filter(|(_, server)| {
            server
                .capabilities()
                .is_some_and(|caps| caps.document_formatting_provider.is_some())
        });
        let Some((path, server)) = server else {
            match then {
                Some(then) => then(self, window, cx),
                None => window.push_notification(
                    Toast::warning("No language server can format this file."),
                    cx,
                ),
            }
            return;
        };
        let settings = editor.read(cx).editor().settings().clone();
        let version = editor.read(cx).editor().buffer().version();
        let tab_size = u32::try_from(settings.tab_width).unwrap_or(4);
        let request = server.formatting(&path, tab_size, settings.insert_spaces);
        let encoding = server.position_encoding();
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    // Edits for an older text would land in the wrong places.
                    Ok(edits) if editor.read(cx).editor().buffer().version() == version => {
                        let rope = editor.read(cx).editor().buffer().rope().clone();
                        let changes = byte_edits(&rope, &edits, encoding);
                        editor.update(cx, |view, cx| view.apply_edits(changes, window, cx));
                    }
                    Ok(_) => {}
                    Err(err) => tracing::debug!("formatting failed: {err}"),
                }
                if let Some(then) = then {
                    then(this, window, cx);
                }
            });
        })
        .detach();
    }

    /// Formats `range` of the text at buffer `version` with the language server: as part of the
    /// undo step of the last change when `joined`, as the paste just made, else as one of its own.
    /// Does nothing when the server cannot format a range, and drops the answer if the text has
    /// changed since.
    pub(super) fn lsp_format_range(
        &mut self,
        editor: &Entity<EditorView>,
        range: std::ops::Range<usize>,
        version: u64,
        joined: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let server = self.document_server(editor).filter(|(_, server)| {
            server
                .capabilities()
                .is_some_and(|caps| caps.document_range_formatting_provider.is_some())
        });
        let Some((path, server)) = server else {
            return;
        };
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        if buffer.version() != version {
            return;
        }
        let settings = view.editor().settings();
        let (from, to) = (
            buffer.offset_to_point(range.start),
            buffer.offset_to_point(range.end),
        );
        let tab_size = u32::try_from(settings.tab_width).unwrap_or(4);
        let request = server.range_formatting(
            &path,
            buffer.rope(),
            from..to,
            tab_size,
            settings.insert_spaces,
        );
        let encoding = server.position_encoding();
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            let _ = this.update_in(cx, |_, window, cx| match result {
                Ok(edits) if editor.read(cx).editor().buffer().version() == version => {
                    let rope = editor.read(cx).editor().buffer().rope().clone();
                    let changes = byte_edits(&rope, &edits, encoding);
                    editor.update(cx, |view, cx| {
                        if joined {
                            view.apply_edits_joined(changes, version, window, cx);
                        } else {
                            view.apply_edits(changes, window, cx);
                        }
                    });
                }
                Ok(_) => {}
                Err(err) => tracing::debug!("formatting a range failed: {err}"),
            });
        })
        .detach();
    }

    /// Shows the signature of the call around `offset`: the language server's, or else the
    /// first a provider of an extension offers.
    pub(super) fn lsp_signature_help(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let (rope, point) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.rope().clone(), buffer.offset_to_point(offset))
        };
        let round = Round::ask(
            ProviderKind::SignatureHelp,
            editor,
            (Query::Position(position_at(&rope, offset)), None),
            cx,
        );
        let server = self.document_server(editor);
        if server.is_none() && round.is_none() {
            return;
        }
        let request = server.map(|(path, server)| server.signature_help(&path, &rope, point));
        let grace = request.is_some().then_some(GRACE);
        let editor = editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            let from_server = match request {
                Some(request) => request.await.ok().flatten().map(signature_parts),
                None => None,
            }
            .filter(|(label, _)| !label.is_empty());
            let round = round.filter(|_| from_server.is_none());
            let collected = Round::gather(round, grace, cx.background_executor()).await;
            editor.update(cx, |view, cx| {
                let (label, active) = from_server.unwrap_or_else(|| {
                    collected
                        .into_answers(cx)
                        .into_iter()
                        .find_map(|answer| match answer.provided {
                            Provided::Signature(Some(signature)) => {
                                Some((signature.label, signature.active))
                            }
                            _ => None,
                        })
                        .unwrap_or_default()
                });
                view.show_signature(offset, label, active, cx);
            });
        })
        .detach();
    }
}

/// The active signature's label and the active parameter's byte range.
fn signature_parts(help: SignatureHelp) -> (String, Option<std::ops::Range<usize>>) {
    let index = help.active_signature.unwrap_or(0) as usize;
    let Some(signature) = help.signatures.into_iter().nth(index) else {
        return (String::new(), None);
    };
    let parameter = signature
        .active_parameter
        .or(help.active_parameter)
        .and_then(|index| signature.parameters.as_ref()?.get(index as usize).cloned());
    let label = signature.label;
    let active = parameter.and_then(|parameter| match parameter.label {
        // Searched after the opening parenthesis, so a parameter named like
        // the function is not found in the name.
        ParameterLabel::Simple(text) => {
            let from = label.find('(').unwrap_or(0);
            label[from..]
                .find(&text)
                .map(|at| from + at..from + at + text.len())
        }
        ParameterLabel::LabelOffsets([start, end]) => {
            let to_byte = |units: u32| {
                let mut seen = 0;
                for (byte, c) in label.char_indices() {
                    if seen >= units as usize {
                        return byte;
                    }
                    seen += c.len_utf16();
                }
                label.len()
            };
            Some(to_byte(start)..to_byte(end))
        }
    });
    (label, active)
}

/// Applies edits to a file that is not open.
fn apply_on_disk(
    path: &Path,
    edits: &[TextEdit],
    encoding: PositionEncoding,
) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let result = edited_text(&text, path, edits, encoding)?;
    std::fs::write(path, result).map_err(|err| format!("{}: {err}", path.display()))
}

/// `text`, the content of the file at `path`, with `edits` made in it, keeping its line breaks.
fn edited_text(
    text: &str,
    path: &Path,
    edits: &[TextEdit],
    encoding: PositionEncoding,
) -> Result<String, String> {
    let crlf = text.contains("\r\n");
    let rope = Rope::from_str(&text.replace("\r\n", "\n"));
    let mut changes = byte_edits(&rope, edits, encoding);
    changes.sort_by_key(|edit| std::cmp::Reverse(edit.range.start));
    let mut result = rope.to_string();
    for change in changes {
        if change.range.end > result.len() || !result.is_char_boundary(change.range.start) {
            return Err(format!("The edits do not fit {}.", path.display()));
        }
        result.replace_range(change.range, &change.text);
    }
    if crlf {
        result = result.replace('\n', "\r\n");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use vireo_lsp::lsp_types::{ParameterInformation, SignatureInformation};

    use super::*;

    #[test]
    fn active_parameter_is_found_in_the_label() {
        let help = SignatureHelp {
            signatures: vec![SignatureInformation {
                label: "fn add(a: u32, b: u32) -> u32".to_owned(),
                documentation: None,
                parameters: Some(vec![
                    ParameterInformation {
                        label: ParameterLabel::Simple("a: u32".to_owned()),
                        documentation: None,
                    },
                    ParameterInformation {
                        label: ParameterLabel::LabelOffsets([15, 21]),
                        documentation: None,
                    },
                ]),
                active_parameter: None,
            }],
            active_signature: Some(0),
            active_parameter: Some(1),
        };
        let (label, active) = signature_parts(help);
        assert_eq!(&label[active.expect("found")], "b: u32");
    }

    #[test]
    fn a_provider_points_only_where_it_may_read() {
        assert!(may_point_at(Path::new("src/main.rs"), true));
        assert!(!may_point_at(Path::new("src/main.rs"), false));
        assert!(!may_point_at(Path::new("src/../../secret"), true));
    }

    #[cfg(windows)]
    #[test]
    fn a_provider_never_points_at_a_share() {
        for path in [
            r"\\host\share\file.rs",
            r"\\.\UNC\host\share\file.rs",
            r"\\?\GLOBALROOT\Device\Mup\host\share\file.rs",
        ] {
            assert!(!may_point_at(Path::new(path), true), "{path}");
        }
    }

    #[test]
    fn words_stop_at_punctuation() {
        let rope = Rope::from_str("let value_1 = other;");
        assert_eq!(word_around(&rope, 6), "value_1");
        assert_eq!(word_around(&rope, 12), "");
    }
}
