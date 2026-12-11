//! Formatting the document, the lines of a selection and what was just pasted.
//!
//! Who formats comes from the settings of the file: Vireo's own formatters for the kinds of file
//! they know, the `prettier` or `biome` a project has installed, or the language server. The
//! formatters run on a thread of their own and answer with the changes to make, which are
//! applied as one undo step, in the places they are needed, so that cursors, selections and
//! marks stay where they were; text that does not parse is left alone and the editor says so.

use std::ops::Range;
use std::path::{Path, PathBuf};

use vireo_editor_core::Edit;
use vireo_editor_view::{EditorEvent, EditorView};
use vireo_extensions::ProviderInfo;
use vireo_format::external::{self, Tool};
use vireo_format::{Change, Engine, Error, Job, Language, config};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::ext_format::formatter_for;
use super::{Then, Workspace};
use crate::settings::{FormatSettings, Formatter};
use crate::trust::Limit;

/// The notice that formatting did not happen, which a newer one replaces.
pub(super) struct FormatNotice;

/// A configuration of the project that is a program, which formatting did not read.
struct UnreadProgram {
    /// The file.
    path: PathBuf,
    /// Whether it was not read because there is no Node to run it, and not because the user
    /// has not allowed it.
    no_node: bool,
}

/// What of the text is formatted.
#[derive(Clone)]
pub(super) enum Part {
    /// All of it.
    Whole,
    /// The lines that these bytes touch.
    Lines(Range<usize>),
    /// The text just pasted, `range` of the text at buffer `version`, as part of the undo step
    /// of the paste.
    Pasted { range: Range<usize>, version: u64 },
}

/// Who formats a file.
enum Plan {
    /// A formatter that runs here, or in the project.
    Engine(Engine),
    /// The language server of the file.
    Server,
    /// A formatter an extension registered, and whether it formats ranges.
    Provider((ProviderInfo, bool)),
    /// The settings say no one.
    Off,
    /// No one can, and why.
    Missing(&'static str),
}

/// Whether the configuration of a project that is a program may be run with Node: when the user
/// asked for the project's own tool, and the folder is trusted.
fn may_run_programs(format: &FormatSettings, trusted: bool) -> bool {
    trusted && (format.prefer_project_tool || format.formatter == Formatter::Prettier)
}

/// The configuration of the project that is a program, when formatting did not read it:
/// `allowed` is whether the user has let programs of the project run, and `job` says whether
/// there was a Node to run it.
fn unread_program(job: &Job, allowed: bool) -> Option<UnreadProgram> {
    if !job.project_config || !matches!(job.engine, Engine::Builtin(_)) || job.node.is_some() {
        return None;
    }
    let found = config::discover(job.path.as_deref()?)?;
    found.unread.then_some(UnreadProgram {
        path: found.path,
        no_node: allowed,
    })
}

impl Workspace {
    /// What the editor asks of formatting: the document, the lines of the selection, or text
    /// just pasted, which is formatted only when the settings of the file say so.
    pub(super) fn formatting_event(
        &mut self,
        editor: &Entity<EditorView>,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let EditorEvent::Pasted { range, version } = &event {
            self.link_pasted_mentions(editor, range.clone(), *version, window, cx);
        }
        match event {
            EditorEvent::FormatRequested => self.format_document(editor, window, cx, None),
            EditorEvent::FormatSelectionRequested { start, end } => {
                self.format_selection(editor, start..end, window, cx);
            }
            EditorEvent::Pasted { range, version }
                if self
                    .editor_settings(editor, cx)
                    .settings
                    .editor
                    .format_on_paste =>
            {
                self.format_pasted(editor, range, version, window, cx);
            }
            _ => {}
        }
    }

    /// Formats the document; `then` runs after, whether or not anything changed.
    pub(super) fn format_document(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Option<Then>,
    ) {
        self.format_part(editor, Part::Whole, window, cx, then);
    }

    /// Formats the lines that the bytes `range` of the text touch.
    pub(super) fn format_selection(
        &mut self,
        editor: &Entity<EditorView>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.format_part(editor, Part::Lines(range), window, cx, None);
    }

    /// Formats the text just pasted, `range` of the text at buffer `version`.
    pub(super) fn format_pasted(
        &mut self,
        editor: &Entity<EditorView>,
        range: Range<usize>,
        version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.format_part(editor, Part::Pasted { range, version }, window, cx, None);
    }

    /// Whether something can format the document of `editor`, which decides whether its menu
    /// offers to.
    pub(super) fn can_format(&self, editor: &Entity<EditorView>, cx: &App) -> bool {
        let resolved = self.editor_settings(editor, cx);
        let view = editor.read(cx);
        let known = Language::detect(view.path(), view.language().map(|language| language.name()))
            .is_some();
        match resolved.settings.format.formatter {
            Formatter::Off => false,
            Formatter::Builtin => known,
            Formatter::Auto => {
                known
                    || self.server_can_format(editor)
                    || formatter_for(editor, false, cx).is_some()
                    || view
                        .language()
                        .and_then(|language| external::install_hint(language.name()))
                        .is_some()
            }
            Formatter::LanguageServer => self.server_can_format(editor),
            Formatter::Extension => formatter_for(editor, false, cx).is_some(),
            Formatter::Prettier | Formatter::Biome => view.path().is_some(),
        }
    }

    fn server_can_format(&self, editor: &Entity<EditorView>) -> bool {
        self.document_server(editor).is_some_and(|(_, server)| {
            server
                .capabilities()
                .is_some_and(|caps| caps.document_formatting_provider.is_some())
        })
    }

    /// Who formats the document of `editor`.
    fn format_plan(&self, editor: &Entity<EditorView>, ranged: bool, cx: &App) -> Plan {
        let resolved = self.editor_settings(editor, cx);
        let format = &resolved.settings.format;
        let view = editor.read(cx);
        let path = view.path();
        let local = path.is_some_and(|path| !vireo_remote::is_remote_path(path));
        // The formatters a project installs are its code, so a restricted folder gets Vireo's.
        let trusted = path.is_some_and(|path| crate::trust::standing(cx, path).is_trusted());
        let builtin = Language::detect(path, view.language().map(|language| language.name()))
            .map(Engine::Builtin);
        let project_tool = |tool: Tool| {
            path.filter(|_| local && trusted)
                .and_then(|path| external::find(tool, path, self.tool_scope(path, true)))
                .map(Engine::External)
        };
        let language_name = view.language().map(|language| language.name());
        // The tools of the languages Vireo has no formatter for, which are on the machine.
        let system_tool = |trusted: bool| {
            path.filter(|_| local)
                .zip(language_name)
                .and_then(|(path, name)| {
                    external::find_for_language(name, path, self.tool_scope(path, trusted))
                })
                .map(Engine::External)
        };
        // Whether a tool of the language was not looked for because it runs code of the project.
        let held_back = |path: Option<&Path>, name: Option<&str>| {
            path.zip(name).is_some_and(|(path, name)| {
                external::tools_for(name, path)
                    .iter()
                    .any(|tool| tool.runs_project_code())
            })
        };
        let missing_tool =
            |tool: &'static str| Plan::Missing(if trusted { tool } else { Limit::Tools.reason() });
        match format.formatter {
            Formatter::Off => Plan::Off,
            Formatter::Builtin => builtin.map_or(
                Plan::Missing("Vireo has no formatter for this kind of file."),
                Plan::Engine,
            ),
            Formatter::LanguageServer if self.server_can_format(editor) => Plan::Server,
            Formatter::LanguageServer => Plan::Missing("No language server can format this file."),
            Formatter::Extension => formatter_for(editor, ranged, cx).map_or(
                Plan::Missing("No extension formats this kind of file."),
                Plan::Provider,
            ),
            Formatter::Prettier => project_tool(Tool::Prettier).map_or_else(
                || missing_tool("This project has no prettier installed."),
                Plan::Engine,
            ),
            Formatter::Biome => project_tool(Tool::Biome).map_or_else(
                || missing_tool("This project has no biome installed."),
                Plan::Engine,
            ),
            Formatter::Auto => {
                let preferred = (format.prefer_project_tool && builtin.is_some())
                    .then(|| self.preferred_tool(path.filter(|_| local && trusted)))
                    .flatten();
                if let Some(engine) = preferred.or(builtin) {
                    Plan::Engine(engine)
                } else if self.server_can_format(editor) {
                    Plan::Server
                } else if let Some(provider) = formatter_for(editor, ranged, cx) {
                    Plan::Provider(provider)
                } else if let Some(engine) = system_tool(trusted) {
                    Plan::Engine(engine)
                } else {
                    Plan::Missing(match language_name.and_then(external::install_hint) {
                        // Tools of the project that were not tried, as the folder is restricted.
                        Some(_) if local && !trusted && held_back(path, language_name) => {
                            Limit::Tools.reason()
                        }
                        Some(hint) if local => hint,
                        _ => "Nothing can format this kind of file.",
                    })
                }
            }
        }
    }

    /// Where the tools of the project of `path` are looked for.
    fn tool_scope<'a>(&'a self, path: &'a Path, trusted: bool) -> external::Scope<'a> {
        external::Scope {
            root: self
                .root_for(path)
                .or_else(|| path.parent())
                .unwrap_or(path),
            trusted,
        }
    }

    /// The tool the project formats with, when it has one installed: Biome if a `biome.json` is
    /// the nearest configuration, else Prettier, else Biome.
    fn preferred_tool(&self, path: Option<&Path>) -> Option<Engine> {
        let path = path?;
        let tools = match config::discover(path).map(|found| found.tool) {
            Some(config::Tool::Biome) => [Tool::Biome, Tool::Prettier],
            _ => [Tool::Prettier, Tool::Biome],
        };
        tools
            .into_iter()
            .find_map(|tool| external::find(tool, path, self.tool_scope(path, true)))
            .map(Engine::External)
    }

    fn format_part(
        &mut self,
        editor: &Entity<EditorView>,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Option<Then>,
    ) {
        let asked = then.is_none() && !matches!(part, Part::Pasted { .. });
        let plan = self.format_plan(editor, !matches!(part, Part::Whole), cx);
        match plan {
            Plan::Engine(engine) => self.format_with(engine, editor, part, window, cx, then),
            Plan::Provider(provider) => {
                Self::format_with_provider(provider, editor, part, window, cx, then);
            }
            Plan::Server => match part {
                Part::Whole => self.lsp_format(editor, window, cx, then),
                Part::Lines(range) => {
                    let version = editor.read(cx).editor().buffer().version();
                    self.lsp_format_range(editor, range, version, false, window, cx);
                }
                Part::Pasted { range, version } => {
                    self.lsp_format_range(editor, range, version, true, window, cx);
                }
            },
            Plan::Off | Plan::Missing(_) => {
                if asked {
                    let message = match plan {
                        Plan::Missing(message) => message,
                        _ => "Formatting is turned off for this kind of file.",
                    };
                    window.push_notification(Toast::info(message).replacing::<FormatNotice>(), cx);
                }
                if let Some(then) = then {
                    then(self, window, cx);
                }
            }
        }
    }

    /// Formats with `engine` on a thread of its own and applies what comes back.
    fn format_with(
        &mut self,
        engine: Engine,
        editor: &Entity<EditorView>,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Option<Then>,
    ) {
        let resolved = self.editor_settings(editor, cx);
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        let version = buffer.version();
        if matches!(&part, Part::Pasted { version: pasted, .. } if *pasted != version) {
            return;
        }
        // The indentation the file has, which may be what its text showed when it was opened.
        let indentation = view.editor().settings();
        let path = view
            .path()
            .filter(|path| !vireo_remote::is_remote_path(path))
            .map(Path::to_path_buf);
        let job = Job {
            engine,
            project_config: resolved.settings.format.project_config && path.is_some(),
            path,
            range: match &part {
                Part::Whole => None,
                Part::Lines(range) | Part::Pasted { range, .. } => Some(range.clone()),
            },
            text: buffer.rope().to_string(),
            options: resolved.settings.format.options(
                indentation.insert_spaces,
                indentation.tab_width,
                resolved.max_line_length,
            ),
            node: None,
        };
        // Running the program that is a configuration is running code of the project, so it
        // takes the same say-so as running the project's own formatter does: the user's, and the
        // folder's trust.
        let trusted = job
            .path
            .as_deref()
            .is_some_and(|path| crate::trust::standing(cx, path).is_trusted());
        let runs_programs = may_run_programs(&resolved.settings.format, trusted);
        let task = cx.background_executor().spawn(async move {
            let mut job = job;
            if runs_programs {
                job.node = config::find_node();
            }
            let unread = unread_program(&job, runs_programs);
            (vireo_format::run(&job), unread)
        });
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (result, unread) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let formatted = result.is_ok();
                Self::apply_formatting(&editor, result, &part, version, window, cx);
                if formatted && !matches!(part, Part::Pasted { .. }) {
                    this.say_program_unread(unread, window, cx);
                }
                if let Some(then) = then {
                    then(this, window, cx);
                }
            });
        })
        .detach();
    }

    /// Says, once for each file, that the configuration of the project is a program that was not
    /// read, and what to do about it.
    fn say_program_unread(
        &mut self,
        unread: Option<UnreadProgram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(UnreadProgram { path, no_node }) = unread else {
            return;
        };
        let restricted = !crate::trust::standing(cx, &path).is_trusted();
        if !self.told.programs.insert(path.clone()) {
            return;
        }
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let message = if restricted {
            format!(
                "{name} was not read: it is a program, and this folder is restricted. Trust the \
                 folder to have Node run it."
            )
        } else if no_node {
            format!("{name} was not read: it is a program, and Node is not on the PATH.")
        } else {
            format!(
                "{name} was not read: it is a program. Turn on Prefer the Project's Tool in the \
                 settings to have Node run it."
            )
        };
        window.push_notification(Toast::info(message).replacing::<FormatNotice>(), cx);
    }

    /// Makes the changes a formatter answered with, if the text is still the one it formatted,
    /// or says why there are none.
    fn apply_formatting(
        editor: &Entity<EditorView>,
        result: Result<Vec<Change>, Error>,
        part: &Part,
        version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changes = match result {
            Ok(changes) => changes,
            Err(err) => {
                // Text pasted in the middle of something is often not the whole of anything.
                if !matches!(part, Part::Pasted { .. }) {
                    let notice =
                        Toast::info(format!("Not formatted: {err}")).replacing::<FormatNotice>();
                    window.push_notification(notice, cx);
                }
                return;
            }
        };
        // Changes for an older text would land in the wrong places.
        if editor.read(cx).editor().buffer().version() != version {
            return;
        }
        let edits: Vec<Edit> = vireo_format::edits(&changes)
            .map(|edit| Edit {
                range: edit.range.clone(),
                text: edit.text.clone(),
            })
            .collect();
        if edits.is_empty() {
            return;
        }
        editor.update(cx, |view, cx| match part {
            Part::Pasted { version, .. } => {
                view.apply_edits_joined(edits, *version, window, cx);
            }
            _ => {
                view.apply_edits(edits, window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use vireo_format::XML_EXTENSIONS;
    use vireo_language::LanguageRegistry;

    use super::{Language, may_run_programs};
    use crate::settings::{FormatSettings, Formatter};

    #[test]
    fn a_configuration_that_is_a_program_runs_only_in_a_trusted_folder() {
        let asked = FormatSettings {
            prefer_project_tool: true,
            ..FormatSettings::default()
        };
        let prettier = FormatSettings {
            formatter: Formatter::Prettier,
            ..FormatSettings::default()
        };
        assert!(may_run_programs(&asked, true));
        assert!(may_run_programs(&prettier, true));
        assert!(!may_run_programs(&asked, false));
        assert!(!may_run_programs(&prettier, false));
        assert!(!may_run_programs(&FormatSettings::default(), true));
    }

    /// The editor and the built-in formatter must agree on which files are
    /// XML, or highlighting and formatting would each skip some of them.
    #[test]
    fn every_file_the_formatter_takes_as_xml_is_xml_to_the_editor() {
        let registry = LanguageRegistry::new();
        for extension in XML_EXTENSIONS {
            // A DTD is not XML to the grammar.
            if *extension == "dtd" {
                continue;
            }
            let path = PathBuf::from(format!("file.{extension}"));
            let language = registry
                .for_path(&path, None)
                .unwrap_or_else(|| panic!(".{extension} has no language"));
            assert_eq!(language.name(), "XML", ".{extension}");
            assert_eq!(
                Language::detect(Some(&path), Some(language.name())),
                Some(Language::Xml)
            );
        }
    }
}
