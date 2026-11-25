//! Language server features that act on code: rename, references,
//! formatting and signature help.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ropey::Rope;
use vireo_editor_core::Edit;
use vireo_editor_view::EditorView;
use vireo_fs::Fs;
use vireo_lsp::lsp_types::{self, ParameterLabel, SignatureHelp, TextEdit};
use vireo_lsp::{FileEdits, PositionEncoding, offset_from_lsp, path_from_uri};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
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
        let Some((path, server)) = self.document_server(editor) else {
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let request = server.references(&path, buffer.rope(), buffer.offset_to_point(offset));
        let encoding = server.position_encoding();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(locations) = request.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.show_locations(locations, encoding, window, cx);
            });
        })
        .detach();
    }

    /// Lists locations in a picker that opens the chosen one.
    fn show_locations(
        &mut self,
        locations: Vec<lsp_types::Location>,
        encoding: PositionEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found: Vec<(PathBuf, lsp_types::Range)> = locations
            .into_iter()
            .filter_map(|location| Some((path_from_uri(&location.uri)?, location.range)))
            .collect();
        if found.is_empty() {
            window.push_notification(Toast::info("No references found."), cx);
            return;
        }
        let items = found
            .iter()
            .map(|(path, range)| {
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
            title: Some(format!("{count} references").into()),
            placeholder: "Filter references".into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some((path, range)) = item.and_then(|index| found.get(index)) {
                this.open_lsp_location(path, *range, encoding, window, cx);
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

    pub(super) fn lsp_code_actions(
        &mut self,
        editor: &Entity<EditorView>,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        // Tasks suggest fixes of their own, which need no language server.
        let fixes = editor.read(cx).fixes_in(&range);
        let Some((path, server)) = self.document_server(editor) else {
            if fixes.is_empty() {
                window.push_notification(
                    Toast::warning("No language server offers actions for this file."),
                    cx,
                );
            } else {
                self.choose_code_action(Vec::new(), fixes, None, editor.clone(), window, cx);
            }
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let (from, to) = (
            buffer.offset_to_point(range.start),
            buffer.offset_to_point(range.end),
        );
        // The diagnostics on the selected lines tell the server what to fix.
        let rows = from.row..=to.row;
        let diagnostics: Vec<lsp_types::Diagnostic> = self
            .lsp
            .raw_diagnostics
            .get(&path)
            .map(|all| {
                all.iter()
                    .filter(|d| {
                        let (start, end) = (d.range.start.line as usize, d.range.end.line as usize);
                        start <= *rows.end() && *rows.start() <= end
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let request = server.code_actions(&path, buffer.rope(), from..to, diagnostics);
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let actions = request.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.choose_code_action(actions, fixes, Some(server), editor, window, cx);
            });
        })
        .detach();
    }

    /// Offers the actions of the language server and the fixes tasks
    /// suggested, and carries out the one chosen.
    fn choose_code_action(
        &mut self,
        mut actions: Vec<lsp_types::CodeAction>,
        fixes: Vec<vireo_editor_view::Fix>,
        server: Option<Arc<vireo_lsp::LanguageServer>>,
        editor: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        actions.retain(|action| action.disabled.is_none());
        if actions.is_empty() && fixes.is_empty() {
            window.push_notification(Toast::info("No code actions available here."), cx);
            return;
        }
        // Preferred fixes first, then quick fixes, then the rest.
        actions.sort_by_key(|action| {
            let quick_fix = action
                .kind
                .as_ref()
                .is_some_and(|kind| kind.as_str().starts_with("quickfix"));
            (!action.is_preferred.unwrap_or(false), !quick_fix)
        });
        let from_server = actions.len();
        let items = actions
            .iter()
            .map(|action| QuickItem {
                label: action.title.clone().into(),
                detail: action
                    .kind
                    .as_ref()
                    .map(|kind| kind_label(kind.as_str()))
                    .unwrap_or_default()
                    .into(),
                ..QuickItem::default()
            })
            .chain(fixes.iter().map(|fix| QuickItem {
                label: fix.title.clone().into(),
                detail: "quick fix".into(),
                ..QuickItem::default()
            }))
            .collect();
        let options = QuickInputOptions {
            placeholder: "Choose an action".into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |_, _, item, _, window, cx| {
            if let Some(fix) = item
                .and_then(|index| index.checked_sub(from_server))
                .and_then(|index| fixes.get(index))
            {
                editor.update(cx, |view, cx| view.apply_fix(fix, window, cx));
                return;
            }
            let (Some(action), Some(server)) = (
                item.and_then(|index| actions.get(index)).cloned(),
                server.clone(),
            ) else {
                return;
            };
            let encoding = server.position_encoding();
            let resolve = (action.edit.is_none() && action.data.is_some())
                .then(|| server.resolve_code_action(action.clone()));
            cx.spawn_in(window, async move |this, cx| {
                let action = match resolve {
                    Some(request) => request.await.unwrap_or(action),
                    None => action,
                };
                let command = action.command.clone();
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(edit) = action.edit
                        && let Err(err) = this.apply_workspace_edit(
                            vireo_lsp::file_edits(edit),
                            encoding,
                            window,
                            cx,
                        )
                    {
                        window.push_notification(Toast::error(err), cx);
                    }
                });
                if let Some(command) = command {
                    let _ = server.execute_command(command).await;
                }
            })
            .detach();
        });
    }

    pub(super) fn lsp_signature_help(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let Some((path, server)) = self.document_server(editor) else {
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let request = server.signature_help(&path, buffer.rope(), buffer.offset_to_point(offset));
        let editor = editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(help) = request.await else {
                return;
            };
            let (label, active) = help.map(signature_parts).unwrap_or_default();
            editor.update(cx, |view, cx| {
                view.show_signature(offset, label, active, cx);
            });
        })
        .detach();
    }
}

/// A short name for a code action kind, shown beside its title.
fn kind_label(kind: &str) -> &'static str {
    match kind.split('.').next().unwrap_or_default() {
        "quickfix" => "quick fix",
        "refactor" => "refactor",
        "source" => "source",
        _ => "",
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
    fn words_stop_at_punctuation() {
        let rope = Rope::from_str("let value_1 = other;");
        assert_eq!(word_around(&rope, 6), "value_1");
        assert_eq!(word_around(&rope, 12), "");
    }
}
