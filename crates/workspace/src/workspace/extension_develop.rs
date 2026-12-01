//! Writing extensions: creating one from a template, loading a folder to work on it, and the
//! mistakes in it, shown where they are.

use std::path::{Path, PathBuf};

use vireo_editor_core::{Buffer, Point};
use vireo_editor_view::{Diagnostic, DiagnosticDetails, EditorView, Severity};
use vireo_extensions::{MANIFEST_FILE, Template, id_for, scaffold};
use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types::{Position, Range};
use vireo_ui::confirm::alert;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AppContext as _, Context, Entity, PathPromptOptions, Window};
use vireo_ui::toast::Toast;

use super::{Workspace, restricted};
use crate::actions::{DevelopExtension, NewExtension};
use crate::extensions::{self, Problem};
use crate::problems_panel::{self, Level};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::trust::Limit;

/// What the Problems panel lists of an extension under development: its mistakes, by file.
pub(super) fn problems_by_file(
    found: Vec<(PathBuf, Vec<Problem>)>,
) -> Vec<(PathBuf, Vec<problems_panel::Problem>)> {
    found
        .into_iter()
        .map(|(file, problems)| (file, problems.iter().map(problem_of).collect()))
        .collect()
}

/// The origin of the diagnostics an extension under development gets in its files, and the
/// source they are shown with.
const DIAGNOSTICS_ORIGIN: &str = "extension";

/// The text of the line `row` without the white space around it, as the bytes it spans. `None`
/// for a line the file does not have and for one with nothing on it.
fn line_span(buffer: &Buffer, row: usize) -> Option<std::ops::Range<usize>> {
    if row >= buffer.line_count() {
        return None;
    }
    let line = buffer.line(row).to_string();
    let line = line.trim_end_matches(['\n', '\r']);
    let text = line.trim();
    if text.is_empty() {
        return None;
    }
    let start = line.len() - line.trim_start().len();
    Some(
        buffer.point_to_offset(Point { row, column: start })..buffer.point_to_offset(Point {
            row,
            column: start + text.len(),
        }),
    )
}

/// What is wrong in a file of an extension under development as an editor shows it: each
/// problem that has a line underlines that line.
fn diagnostics_of(problems: &[Problem], buffer: &Buffer) -> Vec<Diagnostic> {
    problems
        .iter()
        .filter_map(|problem| {
            let range = line_span(buffer, problem.line?.checked_sub(1)?)?;
            Some(Diagnostic {
                range,
                severity: if problem.error {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                message: problem.message.clone(),
                source: Some(DIAGNOSTICS_ORIGIN.to_owned()),
                code: None,
                code_url: None,
                details: DiagnosticDetails::default(),
            })
        })
        .collect()
}

fn problem_of(problem: &Problem) -> problems_panel::Problem {
    let line = problem
        .line
        .map_or(0, |line| u32::try_from(line.saturating_sub(1)).unwrap_or(0));
    problems_panel::Problem {
        level: if problem.error {
            Level::Error
        } else {
            Level::Warning
        },
        message: problem.message.clone(),
        source: Some("extension".to_owned()),
        code: None,
        code_url: None,
        range: Range::new(Position::new(line, 0), Position::new(line, 1)),
        encoding: PositionEncoding::Utf16,
        related: Vec::new(),
    }
}

impl Workspace {
    /// The problems of the extensions under development in the file at `path`.
    fn extension_problems_in<'a>(
        problems: &'a [(PathBuf, Vec<Problem>)],
        path: &Path,
    ) -> &'a [Problem] {
        problems
            .iter()
            .find(|(file, _)| file == path)
            .map_or(&[], |(_, found)| found.as_slice())
    }

    /// Underlines in `editor` what is wrong in its file of an extension under development: a
    /// mistake of the manifest or of a script, as `vireo ext check` finds it, or a script that
    /// failed while it ran. Replaces what the file was marked with before.
    pub(super) fn apply_extension_diagnostics(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let problems = Self::extension_problems_in(&self.extensions_ui.raw_problems, &path);
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let version = buffer.version();
            let diagnostics = diagnostics_of(problems, &buffer);
            drop(buffer);
            view.set_diagnostics_from(DIAGNOSTICS_ORIGIN, version, diagnostics, cx);
        });
    }

    /// The problems of the extensions under development changed from `before`: the editors with
    /// a file they touch show what it is now, and lose what it no longer has.
    pub(super) fn mark_extension_problems(
        &self,
        before: &[(PathBuf, Vec<Problem>)],
        cx: &mut Context<Self>,
    ) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
                continue;
            };
            let now = Self::extension_problems_in(&self.extensions_ui.raw_problems, &path);
            if !now.is_empty() || !Self::extension_problems_in(before, &path).is_empty() {
                self.apply_extension_diagnostics(editor, cx);
            }
        }
    }

    pub(super) fn new_extension(
        &mut self,
        _: &NewExtension,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_new_extension(window, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn develop_extension(
        &mut self,
        _: &DevelopExtension,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::choose_extension_to_develop(window, cx);
    }

    /// Asks for the name of a new extension, then for a template and the folder to create it in.
    pub(super) fn start_new_extension(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = QuickInputOptions {
            title: Some("New extension".into()),
            placeholder: "Name, such as acme.word-count".into(),
            free_text: Some("Choose Template".into()),
            plain: true,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, |this, text, _, _, window, cx| {
            let name = text.trim().to_owned();
            if name.is_empty() {
                return;
            }
            match id_for(&name) {
                Ok(id) => this.choose_extension_template(name, &id, window, cx),
                Err(error) => alert(
                    window,
                    cx,
                    "Cannot create the extension",
                    &error.to_string(),
                ),
            }
        });
    }

    fn choose_extension_template(
        &mut self,
        name: String,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            title: Some(format!("Template for {id}").into()),
            placeholder: "Choose a template".into(),
            items: Template::ALL
                .iter()
                .map(|template| QuickItem {
                    icon: Some(IconName::Blocks),
                    label: template.name().into(),
                    detail: template.description().into(),
                    ..QuickItem::default()
                })
                .collect(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |_, _, item, _, window, cx| {
            if let Some(template) = item.and_then(|item| Template::ALL.get(item)) {
                Self::choose_extension_parent(name, *template, window, cx);
            }
        });
    }

    /// Asks which folder to create the extension in, which gets a folder of its own inside.
    fn choose_extension_parent(
        name: String,
        template: Template,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Create Here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(parent) = paths.into_iter().next() else {
                return;
            };
            let made = cx
                .background_spawn(async move { scaffold(&parent, &name, template) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(made) => {
                    this.add_folder(made.dir.clone(), window, cx);
                    this.open_path(made.entry, window, cx);
                    this.begin_developing(made.dir, window, cx);
                }
                Err(error) => alert(
                    window,
                    cx,
                    "Cannot create the extension",
                    &error.to_string(),
                ),
            });
        })
        .detach();
    }

    /// Asks for a folder with an extension in it and loads it for development.
    pub(super) fn choose_extension_to_develop(window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Develop".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.begin_developing(folder, window, cx);
            });
        })
        .detach();
    }

    /// Loads the folder in place: its extension runs from where it is, and reloads when a file
    /// in the folder is saved.
    pub(crate) fn begin_developing(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A folder the user picked from anywhere is theirs to run; one inside a folder of this
        // window that is restricted is not, until that is trusted.
        if let Some(root) = self.root_for(&folder).map(Path::to_path_buf)
            && restricted::blocked(&mut self.restricted, &root, Limit::Extensions, window, cx)
        {
            return;
        }
        if !folder.join(MANIFEST_FILE).is_file() {
            alert(
                window,
                cx,
                "This folder is not an extension",
                &format!(
                    "{} has no {MANIFEST_FILE}. Choose the folder that contains it, or create an \
                     extension with Extensions: New Extension.",
                    folder.display()
                ),
            );
            return;
        }
        let key = folder.display().to_string();
        let loaded = extensions::begin_develop(folder, cx);
        self.show_sidebar_view(super::sidebar::SidebarView::Extensions, window, cx);
        cx.spawn_in(window, async move |_, cx| {
            loaded.await;
            let _ = cx.update(|window, cx| {
                let name = extensions::items(cx)
                    .into_iter()
                    .find(|item| item.key == key)
                    .map_or_else(|| "The extension".to_owned(), |item| item.name);
                window.push_notification(
                    Toast::info(format!("{name} is loaded from its folder."))
                        .title("Developing")
                        .fading(),
                    cx,
                );
            });
        })
        .detach();
    }

    /// Stops reloading the folder; it stays where it is.
    pub(super) fn stop_developing(key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = extensions::items(cx)
            .into_iter()
            .find(|item| item.key == key)
            .map(|item| item.name);
        let stopped = extensions::end_develop(key, cx);
        cx.spawn_in(window, async move |_, cx| {
            stopped.await;
            if let Some(name) = name {
                let _ = cx.update(|window, cx| {
                    window.push_notification(
                        Toast::info(format!("{name} is no longer loaded from its folder."))
                            .fading(),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Opens `file` at the 1-based `line`.
    pub(crate) fn open_at_line(
        &mut self,
        file: &Path,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = line.map_or(0, |line| u32::try_from(line.saturating_sub(1)).unwrap_or(0));
        let at = Position::new(line, 0);
        self.open_lsp_location(
            file,
            Range::new(at, at),
            PositionEncoding::Utf16,
            window,
            cx,
        );
    }

    /// Shows the failure of an extension's script. For one under development the toast says
    /// where, and its button goes there.
    pub(super) fn script_failed(
        id: &str,
        name: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let site = extensions::develop_site(id, message, cx);
        let mut toast = Toast::error(extensions::tidy(message, id)).title(format!("{name} failed"));
        if let Some((file, line)) = site {
            toast = toast.action("Go to Line", ButtonKind::Secondary, move |_, cx| {
                let file = file.clone();
                // The window is being updated while its button is pressed.
                cx.defer(move |cx| {
                    if let Some(target) = crate::windows::last_used(cx) {
                        target.update(cx, |this, window, cx| {
                            this.open_at_line(&file, Some(line), window, cx);
                        });
                    }
                });
            });
        }
        window.push_notification(toast, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(line: Option<usize>, error: bool) -> Problem {
        Problem {
            file: PathBuf::from("init.luau"),
            line,
            error,
            message: "boom".to_owned(),
        }
    }

    fn text(buffer: &Buffer, range: std::ops::Range<usize>) -> String {
        buffer.slice(range).to_string()
    }

    #[test]
    fn a_line_is_underlined_without_the_white_space_around_it() {
        let buffer = Buffer::new("a = 1\n  \tprint(x)  \r\n\n");

        let span = line_span(&buffer, 1).expect("a span");

        assert_eq!(text(&buffer, span), "print(x)");
        assert_eq!(
            line_span(&buffer, 2),
            None,
            "an empty line has nothing to underline"
        );
        assert_eq!(line_span(&buffer, 9), None, "the file has no such line");
    }

    #[test]
    fn a_problem_with_a_line_is_underlined_there_and_one_without_is_left_to_the_panel() {
        let buffer = Buffer::new("local x = 1\nlocal y = nope(\n");
        let found = [
            problem(Some(2), true),
            problem(Some(1), false),
            problem(None, true),
        ];

        let diagnostics = diagnostics_of(&found, &buffer);

        let shown: Vec<_> = diagnostics
            .iter()
            .map(|diagnostic| (text(&buffer, diagnostic.range.clone()), diagnostic.severity))
            .collect();
        assert_eq!(
            shown,
            [
                ("local y = nope(".to_owned(), Severity::Error),
                ("local x = 1".to_owned(), Severity::Warning),
            ]
        );
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.source.as_deref() == Some("extension"))
        );
    }
}
