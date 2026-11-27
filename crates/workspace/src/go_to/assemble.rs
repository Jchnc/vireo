//! Putting the sections together: which sources answer what is typed, in
//! which order they are listed, and what each shows.

use vireo_git::Branch;
use vireo_ui::gpui::assets::IconName;

use super::entries::{
    CommandEntry, SymbolEntry, WorkspaceEntry, branch_hits, command_hits, grouped_symbol_hits,
    mixed_command_hits, prefix_hits, suggested_hits, symbol_hits, workspace_hits,
};
use super::list::{Group, Hit, Section, Target};
use super::query::{Jump, Mode, Query, parse_jump};
use super::tools::catalogue_hits;

/// What the sources hold at the moment.
pub(crate) struct Inputs<'a> {
    /// The name of the file being edited, if any.
    pub editing: Option<&'a str>,
    /// The files and places visited lately, best first.
    pub recent: &'a [Hit],
    /// The files found for the typed text, best first, with how many
    /// matched, and the line a query such as `main.rs:42` asks for.
    pub files: &'a [Hit],
    pub files_total: usize,
    pub jump: Option<Jump>,
    pub commands: &'a [CommandEntry],
    /// The commands and tools run most, and lately, before anything is typed.
    pub frequent: &'a [Hit],
    /// What the palette's tools answer to the typed text, as hits.
    pub tools: &'a [Hit],
    pub symbols: &'a [SymbolEntry],
    pub branches: &'a [Branch],
    pub workspace: &'a [WorkspaceEntry],
}

/// The sections for `query`, in the order they are listed. Those that
/// answer late come last, so that nothing moves under the selection when
/// they arrive: the files are found in the background, the workspace's
/// symbols by language servers. A prefix asks for one kind of hit.
pub(crate) fn assemble(query: &Query<'_>, inputs: &Inputs<'_>) -> Vec<Group> {
    let text = query.text.trim();
    match query.mode {
        Mode::Line => go_to_line(text, inputs.editing)
            .map(|hit| vec![Group::new(Section::Line, vec![hit])])
            .unwrap_or_default(),
        Mode::Commands => vec![Group::new(
            Section::Commands,
            command_hits(inputs.commands, text),
        )],
        Mode::Symbols => match query.symbol_search() {
            (text, true) => grouped_symbol_hits(inputs.symbols, text),
            (text, false) => vec![Group::new(
                Section::Symbols,
                symbol_hits(inputs.symbols, text),
            )],
        },
        Mode::Workspace => vec![Group::new(
            Section::Workspace,
            workspace_hits(inputs.workspace, text),
        )],
        Mode::Tools if text.is_empty() => vec![Group::new(Section::Tools, catalogue_hits())],
        Mode::Tools => vec![Group::new(Section::Tools, inputs.tools.to_vec())],
        Mode::Help => vec![
            Group::new(Section::Prefixes, prefix_hits()),
            Group::new(Section::Tools, catalogue_hits()),
        ],
        Mode::All if text.is_empty() => vec![
            Group::new(Section::Frequent, inputs.frequent.to_vec()),
            Group::new(Section::Recent, inputs.recent.to_vec()),
            Group::new(Section::Suggested, suggested_hits(inputs.commands)),
        ],
        Mode::All => {
            let hits = inputs
                .files
                .iter()
                .cloned()
                .map(|hit| with_jump(hit, inputs.jump))
                .collect();
            let mut files = Group::new(Section::Files, hits);
            files.total = inputs.files_total;
            // What a tool makes of the text is the likeliest thing wanted.
            let mut groups = vec![Group::new(Section::Tools, inputs.tools.to_vec()), files];
            // A line asked for belongs to a file, not to symbols.
            if inputs.jump.is_none() {
                groups.extend([
                    Group::new(Section::Symbols, symbol_hits(inputs.symbols, text)),
                    Group::new(Section::Commands, mixed_command_hits(inputs.commands, text)),
                    Group::new(Section::Branches, branch_hits(inputs.branches, text)),
                    Group::new(Section::Workspace, workspace_hits(inputs.workspace, text)),
                ]);
            }
            groups
        }
    }
}

/// The hit that goes to the line `text` names, in the file being edited.
fn go_to_line(text: &str, editing: Option<&str>) -> Option<Hit> {
    let name = editing?;
    let jump = parse_jump(text)?;
    let place = match jump.column {
        0 => format!("line {}", jump.line + 1),
        column => format!("line {}, column {}", jump.line + 1, column + 1),
    };
    Some(Hit::new(
        Target::Line(jump),
        IconName::CornerDownRight,
        format!("Go to {place}"),
        name.to_owned(),
    ))
}

/// `hit` with the line to land on, when it opens a file.
fn with_jump(mut hit: Hit, jump: Option<Jump>) -> Hit {
    if let Target::File { jump: at, .. } = &mut hit.target {
        *at = jump;
    }
    hit
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use vireo_git::BranchKind;
    use vireo_lsp::PositionEncoding;
    use vireo_lsp::lsp_types::{Range, SymbolKind};

    use super::*;
    use crate::go_to::entries::{CommandId, habit_hits};
    use crate::go_to::files::{Folders, file_hit};
    use crate::go_to::habits::{Kind, Ranked};
    use crate::go_to::kinds::Family;

    struct World {
        recent: Vec<Hit>,
        files: Vec<Hit>,
        commands: Vec<CommandEntry>,
        frequent: Vec<Hit>,
        symbols: Vec<SymbolEntry>,
        branches: Vec<Branch>,
        workspace: Vec<WorkspaceEntry>,
    }

    fn world() -> World {
        let command = |label: &'static str, frecency, suggested| CommandEntry {
            id: CommandId::Builtin(label),
            label: label.into(),
            keys: None,
            frecency,
            suggested,
            aliases: &[],
        };
        let commands = vec![
            command("Go to Parser", 0.0, true),
            command("Save", 2.0, false),
        ];
        let ran = [Ranked {
            kind: Kind::Command,
            name: "Save".into(),
            request: String::new(),
            score: 2.0,
        }];
        World {
            recent: vec![file_hit(
                &Folders::single(PathBuf::from("p")),
                "src/lib.rs",
                &[],
                None,
            )],
            files: vec![file_hit(
                &Folders::single(PathBuf::from("p")),
                "src/parser.rs",
                &[],
                None,
            )],
            frequent: habit_hits(&commands, &ran),
            commands,
            symbols: vec![SymbolEntry {
                name: "parse".into(),
                container: None,
                kind: SymbolKind::FUNCTION,
                offset: 4,
            }],
            branches: vec![Branch {
                name: "parser-fix".to_owned(),
                kind: BranchKind::Local,
                current: false,
                upstream: None,
                ahead: 0,
                behind: 0,
                id: "abc".into(),
                subject: String::new(),
                date: String::new(),
            }],
            workspace: vec![WorkspaceEntry {
                name: "Parser".into(),
                kind: SymbolKind::STRUCT,
                place: "src/parser.rs".into(),
                path: PathBuf::from("src/parser.rs"),
                range: Range::default(),
                encoding: PositionEncoding::default(),
            }],
        }
    }

    fn sections(input: &str, jump: Option<Jump>, editing: Option<&str>) -> Vec<(Section, usize)> {
        let world = world();
        let inputs = Inputs {
            editing,
            recent: &world.recent,
            files: &world.files,
            files_total: 40,
            jump,
            commands: &world.commands,
            frequent: &world.frequent,
            tools: &[],
            symbols: &world.symbols,
            branches: &world.branches,
            workspace: &world.workspace,
        };
        assemble(&Query::parse(input), &inputs)
            .into_iter()
            .filter(|group| !group.hits.is_empty())
            .map(|group| (group.section, group.hits.len()))
            .collect()
    }

    #[test]
    fn before_anything_is_typed_what_is_run_lately_leads_the_recent_files_and_some_commands() {
        assert_eq!(
            sections("", None, None),
            [
                (Section::Frequent, 1),
                (Section::Recent, 1),
                (Section::Suggested, 1)
            ]
        );
    }

    #[test]
    fn a_plain_query_lists_every_source_with_the_late_ones_last() {
        assert_eq!(
            sections("pars", None, None),
            [
                (Section::Files, 1),
                (Section::Symbols, 1),
                (Section::Commands, 1),
                (Section::Branches, 1),
                (Section::Workspace, 1)
            ]
        );
    }

    #[test]
    fn the_files_keep_the_count_of_all_that_matched() {
        let world = world();
        let inputs = Inputs {
            editing: None,
            recent: &[],
            files: &world.files,
            files_total: 40,
            jump: None,
            commands: &[],
            frequent: &world.frequent,
            tools: &[],
            symbols: &[],
            branches: &[],
            workspace: &[],
        };
        let groups = assemble(&Query::parse("pars"), &inputs);
        let files = &groups[1];
        assert_eq!(files.section, Section::Files);
        assert_eq!((files.hits.len(), files.total), (1, 40));
    }

    #[test]
    fn a_line_in_the_query_asks_for_files_alone_and_lands_on_the_line() {
        let jump = Some(Jump {
            line: 41,
            column: 0,
        });
        assert_eq!(sections("pars:42", jump, None), [(Section::Files, 1)]);
        let world = world();
        let inputs = Inputs {
            editing: None,
            recent: &[],
            files: &world.files,
            files_total: 1,
            jump,
            commands: &[],
            frequent: &world.frequent,
            tools: &[],
            symbols: &[],
            branches: &[],
            workspace: &[],
        };
        let groups = assemble(&Query::parse("pars:42"), &inputs);
        assert!(matches!(
            groups[1].hits[0].target,
            Target::File {
                jump: Some(Jump { line: 41, .. }),
                ..
            }
        ));
    }

    #[test]
    fn a_prefix_asks_for_one_kind_of_hit() {
        assert_eq!(sections(">pars", None, None), [(Section::Commands, 1)]);
        assert_eq!(sections("@pars", None, None), [(Section::Symbols, 1)]);
        assert_eq!(sections("#Pars", None, None), [(Section::Workspace, 1)]);
        let help = sections("?", None, None);
        assert_eq!(help[0], (Section::Prefixes, 5));
        assert_eq!(help[1].0, Section::Tools);
        assert!(help[1].1 > 10);
    }

    fn tool_hit(text: &str) -> Hit {
        Hit::new(
            Target::Answer {
                text: text.to_owned().into(),
                fresh: false,
            },
            IconName::Calculator,
            text.to_owned(),
            "",
        )
    }

    #[test]
    fn what_a_tool_answers_comes_before_the_files() {
        let world = world();
        let tools = [tool_hit("14")];
        let inputs = Inputs {
            editing: None,
            recent: &world.recent,
            files: &world.files,
            files_total: 1,
            jump: None,
            commands: &[],
            frequent: &world.frequent,
            tools: &tools,
            symbols: &[],
            branches: &[],
            workspace: &[],
        };
        let sections: Vec<_> = assemble(&Query::parse("2+3*4"), &inputs)
            .into_iter()
            .filter(|group| !group.hits.is_empty())
            .map(|group| group.section)
            .collect();
        assert_eq!(sections, [Section::Tools, Section::Files]);
        // With `=` only the tools are listed, or what they can do when
        // nothing is typed after it.
        let only: Vec<_> = assemble(&Query::parse("=2+3*4"), &inputs)
            .into_iter()
            .map(|group| (group.section, group.hits.len()))
            .collect();
        assert_eq!(only, [(Section::Tools, 1)]);
        let catalogue = assemble(&Query::parse("="), &inputs);
        assert_eq!(catalogue[0].section, Section::Tools);
        assert!(catalogue[0].hits.len() > 10);
    }

    #[test]
    fn at_colon_lists_the_symbols_of_the_file_grouped_by_kind() {
        assert_eq!(
            sections("@:", None, None),
            [(Section::Kind(Family::Functions), 1)]
        );
        assert_eq!(sections("@:zzz", None, None), Vec::new());
        assert_eq!(
            sections("@: pars", None, None),
            [(Section::Kind(Family::Functions), 1)]
        );
    }

    #[test]
    fn commands_run_lately_come_first_after_a_bare_prefix() {
        let world = world();
        let inputs = Inputs {
            editing: None,
            recent: &[],
            files: &[],
            files_total: 0,
            jump: None,
            commands: &world.commands,
            frequent: &world.frequent,
            tools: &[],
            symbols: &[],
            branches: &[],
            workspace: &[],
        };
        let groups = assemble(&Query::parse(">"), &inputs);
        let labels: Vec<_> = groups[0]
            .hits
            .iter()
            .map(|hit| hit.label.as_ref())
            .collect();
        assert_eq!(labels, ["Save", "Go to Parser"]);
    }

    #[test]
    fn a_line_is_gone_to_in_the_file_being_edited() {
        let line = sections(":42", None, Some("main.rs"));
        assert_eq!(line, [(Section::Line, 1)]);
        assert_eq!(sections(":42", None, None), Vec::new());
        assert_eq!(sections(":x", None, Some("main.rs")), Vec::new());
    }

    #[test]
    fn a_line_hit_names_the_line_and_the_file_it_is_in() {
        let hit = go_to_line("42", Some("main.rs")).expect("a line");
        assert_eq!(hit.label, "Go to line 42");
        assert_eq!(hit.detail, "main.rs");
        assert_eq!(
            hit.target,
            Target::Line(Jump {
                line: 41,
                column: 0
            })
        );
        let hit = go_to_line("7:3", Some("main.rs")).expect("a line");
        assert_eq!(hit.label, "Go to line 7, column 3");
        assert!(go_to_line("", Some("main.rs")).is_none());
    }
}
