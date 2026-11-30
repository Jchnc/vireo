//! Writing extensions: creating one from a template, loading a folder to work on it, and the
//! mistakes in it, shown where they are.

use std::path::{Path, PathBuf};

use vireo_extensions::{MANIFEST_FILE, Template, id_for, scaffold};
use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types::{Position, Range};
use vireo_ui::confirm::alert;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AppContext as _, Context, PathPromptOptions, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{DevelopExtension, NewExtension};
use crate::extensions::{self, Problem};
use crate::problems_panel::{self, Level};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// What the Problems panel lists of an extension under development: its mistakes, by file.
pub(super) fn problems_by_file(
    found: Vec<(PathBuf, Vec<Problem>)>,
) -> Vec<(PathBuf, Vec<problems_panel::Problem>)> {
    found
        .into_iter()
        .map(|(file, problems)| (file, problems.iter().map(problem_of).collect()))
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
