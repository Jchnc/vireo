//! References inside a note or an idea, as the chips they are drawn as: a file, a line, shown
//! where the words are, with the menu that completes them as they are typed.
//!
//! A note keeps a reference as a Markdown link (see `vireo_scratchpad::FileRef`), which reads
//! as words anywhere. The editor draws each as a chip, passes the cursor over it as one
//! character and opens it on a click. Typing `@` asks for a file, a `:` after it for a line;
//! `@src/main.rs:42` typed or pasted whole becomes a chip when it names a file that is there.

use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vireo_editor_core::Edit;
use vireo_editor_view::{Chip, ChipLook, ChipTone, Completion, CompletionKind, EditorView};
use vireo_scratchpad::{FileRef, Found, Mention, find_mentions, link_mentions, mentions_of, spell};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::menu::Menu;

use super::Workspace;
use crate::file_icons;
use crate::go_to::standing;
use crate::scratchpad::chip_menu::{self, ChipAction, OnAction, removal};
use crate::scratchpad::{
    Asking, Candidate, CandidateKind, Folders, Mentioning, State, capture, mention_path,
    mentioning, offered_lines, tip_lines,
};

/// The most files the menu of an `@` lists.
const MAX_FILES_OFFERED: usize = 60;
/// The most of a file that is read to offer its lines.
const MAX_READ: u64 = 2 * 1024 * 1024;
/// How many characters of a line the menu shows after its number.
const LINE_SHOWN: usize = 90;
/// How long the states of the chips of a note are good for while the cursor moves in it.
const STATES_GOOD: Duration = Duration::from_secs(4);

impl Workspace {
    // --- The chips ------------------------------------------------------------

    /// The chips of the references a note or an idea holds, with how each is drawn: its file
    /// has the icon of its name, one that is gone is struck through, one in a folder that is not
    /// open is dimmed.
    fn note_chips(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) -> Vec<Chip> {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return Vec::new();
        };
        let found = Self::note_references(editor, cx);
        if found.is_empty() {
            return Vec::new();
        }
        let home = self.note_home(&path, cx);
        let muted = cx.theme().muted_foreground;
        found
            .into_iter()
            .map(|one| {
                let state = self.scratch.tracker.update(cx, |tracker, cx| {
                    tracker.state(&one.reference, home.as_deref(), cx)
                });
                chip_of(&one, &state, muted, cx)
            })
            .collect()
    }

    /// Draws the references of `editor`'s note as chips, as of its text now.
    pub(super) fn refresh_note_chips(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        self.sync_ref_roots(cx);
        let chips = self.note_chips(editor, cx);
        let version = editor.read(cx).editor().buffer().version();
        self.scratch
            .chips_seen
            .insert(editor.entity_id(), Instant::now());
        editor.update(cx, |view, cx| view.set_chips(version, chips, cx));
    }

    /// Readies a note or an idea that was just opened: references are drawn as chips and copied
    /// as the words that make them again.
    pub(super) fn setup_note_editor(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        if !editor.read(cx).path().is_some_and(Self::is_scratch_note) {
            return;
        }
        let (workspace, own) = (cx.entity().downgrade(), editor.downgrade());
        editor.update(cx, |view, _| {
            view.set_copy_filter(Some(Arc::new(|text| mentions_of(text).into_owned())));
            view.set_chip_menu(Some(Rc::new(move |words, _, cx| {
                let (Some(workspace), Some(editor)) = (workspace.upgrade(), own.upgrade()) else {
                    return Menu::new();
                };
                workspace.update(cx, |this, cx| this.note_chip_menu(&editor, &words, cx))
            })));
        });
        self.refresh_note_chips(editor, cx);
    }

    /// The editors of the notes and ideas that are open.
    fn note_editors(&self, cx: &App) -> Vec<Entity<EditorView>> {
        let mut seen = Vec::new();
        for group in self.area.groups.groups() {
            for key in &group.tabs {
                let Some(editor) = self.editor_for(*key) else {
                    continue;
                };
                if editor.read(cx).path().is_some_and(Self::is_scratch_note)
                    && !seen.contains(editor)
                {
                    seen.push(editor.clone());
                }
            }
        }
        seen
    }

    /// What the chips of every open note show changed: a file was found gone, or moved.
    pub(super) fn refresh_all_note_chips(&mut self, cx: &mut Context<Self>) {
        for editor in self.note_editors(cx) {
            self.refresh_note_chips(&editor, cx);
        }
    }

    /// The cursor moved in a note: the files its chips point at are looked at again when it
    /// has been a while.
    pub(super) fn note_cursor_moved(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        if !editor.read(cx).path().is_some_and(Self::is_scratch_note) {
            return;
        }
        let stale = self
            .scratch
            .chips_seen
            .get(&editor.entity_id())
            .is_none_or(|at| at.elapsed() >= STATES_GOOD);
        if stale {
            self.refresh_note_chips(editor, cx);
        }
    }

    // --- Clicks ---------------------------------------------------------------

    /// The chip over `words` of a note was clicked: the file opens at its line, beside the
    /// others when `alternate`.
    pub(super) fn note_chip_clicked(
        &mut self,
        editor: &Entity<EditorView>,
        words: &Range<usize>,
        alternate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = Self::note_references(editor, cx)
            .into_iter()
            .find(|found| found.range.start == words.start)
        else {
            return;
        };
        let home = self.note_home_of(&editor.downgrade(), cx);
        let relink = Self::relink_of(&editor.downgrade(), &found, cx);
        self.open_file_ref(
            &found.reference,
            home.as_deref(),
            Some(relink),
            alternate,
            window,
            cx,
        );
    }

    /// The menu of the chip over `words` of a note: what is offered for a place, and what is
    /// done with a reference in a note.
    fn note_chip_menu(
        &mut self,
        editor: &Entity<EditorView>,
        words: &Range<usize>,
        cx: &mut Context<Self>,
    ) -> Menu {
        let Some(found) = Self::note_references(editor, cx)
            .into_iter()
            .find(|found| found.range.start == words.start)
        else {
            return Menu::new();
        };
        let home = self.note_home_of(&editor.downgrade(), cx);
        let state = self.scratch.tracker.update(cx, |tracker, cx| {
            tracker.state(&found.reference, home.as_deref(), cx)
        });
        let (workspace, own) = (cx.entity().downgrade(), editor.downgrade());
        let on: OnAction = Rc::new(move |action, window, cx| {
            let (Some(workspace), Some(editor)) = (workspace.upgrade(), own.upgrade()) else {
                return;
            };
            workspace.update(cx, |this, cx| {
                this.note_chip_acted(&editor, &found, action, window, cx);
            });
        });
        chip_menu::menu(&state, &on)
    }

    /// The menu of the chip `found` of a note was used.
    fn note_chip_acted(
        &mut self,
        editor: &Entity<EditorView>,
        found: &Found,
        action: ChipAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ChipAction::Edit => {
                let reference = &found.reference;
                let shown = self
                    .shown_path(editor, reference, cx)
                    .unwrap_or_else(|| reference.path.clone());
                let raw = spell(&shown, reference.line, reference.end_line);
                self.write_mention(editor, found.range.clone(), raw, window, cx);
            }
            ChipAction::Remove => {
                let text = editor.read(cx).editor().buffer().rope().to_string();
                if let Some(cut) = removal(&text, found.range.clone()) {
                    editor.update(cx, |view, cx| {
                        view.apply_edits(
                            vec![Edit {
                                range: cut,
                                text: String::new(),
                            }],
                            window,
                            cx,
                        )
                    });
                }
            }
            _ => {
                let home = self.note_home_of(&editor.downgrade(), cx);
                let relink = Self::relink_of(&editor.downgrade(), found, cx);
                self.chip_action(
                    &found.reference,
                    home.as_deref(),
                    action,
                    Some(relink),
                    window,
                    cx,
                );
            }
        }
    }

    // --- Typing ---------------------------------------------------------------

    /// What a note does after an edit: its chips are made again, and a mention that was
    /// typed whole and then followed by a space, as in `fix @src/lib.rs:12 now`, becomes a
    /// reference when it names a file.
    pub(super) fn note_edited(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !editor.read(cx).path().is_some_and(Self::is_scratch_note) {
            return;
        }
        let version = editor.read(cx).editor().buffer().version();
        let before = self.scratch.edits_seen.insert(editor.entity_id(), version);
        if let Some(finished) = before.and_then(|before| Self::mention_finished(editor, before, cx))
        {
            self.link_mentions_in(editor, std::slice::from_ref(&finished), None, window, cx);
        }
        self.refresh_note_chips(editor, cx);
    }

    /// The mention that the edit made since buffer `version` ended, when that edit was a space
    /// or a line break typed right after one.
    fn mention_finished(editor: &Entity<EditorView>, version: u64, cx: &App) -> Option<Mention> {
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        let changes = buffer.changes_since(version)?;
        let [change] = changes.as_slice() else {
            return None;
        };
        let typed = buffer.rope().get_byte_slice(change.start..change.new_end)?;
        let pure_insertion = change.old_end == change.start;
        if !pure_insertion || !typed.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
        let rope = buffer.rope();
        let row_start = rope.line_to_byte(rope.byte_to_line(change.start));
        let line = rope.get_byte_slice(row_start..change.start)?.to_string();
        let mention = find_mentions(&line)
            .into_iter()
            .next_back()
            .filter(|mention| mention.range.end == line.len())?;
        Some(Mention {
            range: row_start + mention.range.start..row_start + mention.range.end,
            ..mention
        })
    }

    /// Writes as references the `mentions` of a note (`range` of it) that name files, and
    /// leaves what does not as it was typed. `joined` is the version of the paste they came
    /// with, when they did, so that one undo takes the paste and the references away together.
    fn link_mentions_in(
        &mut self,
        editor: &Entity<EditorView>,
        mentions: &[Mention],
        joined: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(home) = editor.read(cx).path().map(|path| self.note_home(path, cx)) else {
            return;
        };
        let edits: Vec<Edit> = mentions
            .iter()
            .filter_map(|mention| {
                let reference = self.mention_reference(mention, home.as_deref(), cx)?;
                Some(Edit {
                    range: mention.range.clone(),
                    text: reference.markdown(),
                })
            })
            .collect();
        if edits.is_empty() {
            return;
        }
        editor.update(cx, |view, cx| match joined {
            Some(version) => {
                view.apply_edits_joined(edits, version, window, cx);
            }
            None => {
                view.apply_edits(edits, window, cx);
            }
        });
    }

    /// Reads what was just pasted into a note: each `@file:line` in it that names a file is
    /// written as a reference.
    pub(super) fn link_pasted_mentions(
        &mut self,
        editor: &Entity<EditorView>,
        range: Range<usize>,
        version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !editor.read(cx).path().is_some_and(Self::is_scratch_note) {
            return;
        }
        let text = {
            let view = editor.read(cx);
            let buffer = view.editor().buffer();
            if buffer.version() != version {
                return;
            }
            let Some(text) = buffer.rope().get_byte_slice(range.clone()) else {
                return;
            };
            text.to_string()
        };
        let mentions: Vec<Mention> = find_mentions(&text)
            .into_iter()
            .map(|mention| Mention {
                range: range.start + mention.range.start..range.start + mention.range.end,
                ..mention
            })
            .collect();
        if !mentions.is_empty() {
            self.link_mentions_in(editor, &mentions, Some(version), window, cx);
        }
    }

    /// `text` with each mention in it that names a file written as the reference to it, as the
    /// words of a todo or of a drawing are when they are kept; `None` when there is none.
    pub(super) fn linked_mentions(
        &self,
        text: &str,
        home: Option<&Path>,
        cx: &Context<Self>,
    ) -> Option<String> {
        match link_mentions(text, |mention| self.mention_reference(mention, home, cx)) {
            Cow::Owned(linked) => Some(linked),
            Cow::Borrowed(_) => None,
        }
    }

    /// The reference a mention that was typed names: its file among those of the folders that
    /// are open, or by its whole path, and the text of its line to find it by again.
    pub(super) fn mention_reference(
        &self,
        mention: &Mention,
        home: Option<&Path>,
        cx: &Context<Self>,
    ) -> Option<FileRef> {
        let (paths, picker) = (self.picker_paths(), self.picker_folders());
        let file = mention_path(&mention.path, &paths)
            .map(|shown| picker.absolute(shown))
            .or_else(|| {
                let whole = PathBuf::from(&mention.path);
                (whole.is_absolute() && whole.is_file()).then_some(whole)
            })?;
        let text = mention
            .line
            .and_then(|line| self.line_of_file(&file, usize::try_from(line - 1).ok()?, cx));
        let (open, renames) = (self.open_roots(), vireo_scratchpad::RenameLog::default());
        let folders = Folders {
            open: &open,
            home,
            renames: &renames,
        };
        Some(capture(&file, mention.line, text.as_deref(), &folders).through(mention.end_line))
    }

    // --- The menu -------------------------------------------------------------

    /// Offers files after an `@` typed in a note, and lines after the `:` that follows a file,
    /// and says whether it did. The menu is the editor's, anchored at the cursor.
    pub(super) fn scratch_mention_complete(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        trigger: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !editor.read(cx).path().is_some_and(Self::is_scratch_note) {
            return false;
        }
        if let Some(asked) = Self::mention_asked(editor, offset, cx) {
            self.offer_mention(editor, offset, &asked, cx);
            return true;
        }
        trigger == Some(':') && self.reopen_chip_for_line(editor, offset, window, cx)
    }

    /// The mention being typed at `offset` of a note, from the text of its line before the
    /// cursor.
    fn mention_asked(
        editor: &Entity<EditorView>,
        offset: usize,
        cx: &App,
    ) -> Option<(Mentioning, usize)> {
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        let rope = buffer.rope();
        let row_start = rope.line_to_byte(rope.byte_to_line(offset.min(rope.len_bytes())));
        let before = rope.get_byte_slice(row_start..offset)?.to_string();
        Some((mentioning(&before)?, row_start))
    }

    /// Shows the menu for what is being asked: the files that fit what was typed, or the lines
    /// of the file.
    fn offer_mention(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        (asked, row_start): &(Mentioning, usize),
        cx: &mut Context<Self>,
    ) {
        let replace = row_start + asked.at..offset;
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let home = self.note_home(&path, cx);
        let typed = match &asked.asking {
            Asking::File(typed) | Asking::Line { typed, .. } => typed.len(),
        };
        let items = self
            .candidates(&asked.asking, home.as_deref(), cx)
            .iter()
            .map(|candidate| completion_of(candidate, &replace))
            .collect();
        editor.update(cx, |view, cx| {
            view.show_token_completions(items, offset - typed, cx);
        });
    }

    /// What the menu of an `@` lists for what is asked: the files that fit what was typed,
    /// best first with the ones used lately ahead, or the lines of the file that fit.
    pub(super) fn candidates(
        &mut self,
        asking: &Asking,
        home: Option<&Path>,
        cx: &Context<Self>,
    ) -> Vec<Candidate> {
        match asking {
            Asking::File(typed) => self.file_candidates(typed, home, cx),
            Asking::Line { path, typed } => self.line_candidates(path, typed, home, cx),
        }
    }

    /// The files that fit `typed`.
    fn file_candidates(
        &mut self,
        typed: &str,
        home: Option<&Path>,
        cx: &Context<Self>,
    ) -> Vec<Candidate> {
        let (paths, picker) = (self.picker_paths(), self.picker_folders());
        let visits = self.ranked_visits();
        let boosts = standing::boosts(&paths, &visits, &self.open_files(cx));
        let found = self
            .scratch
            .mention_search
            .search(typed, &paths, &boosts, MAX_FILES_OFFERED);
        let (open, renames) = (self.open_roots(), vireo_scratchpad::RenameLog::default());
        let folders = Folders {
            open: &open,
            home,
            renames: &renames,
        };
        found
            .into_iter()
            .map(|hit| {
                let shown = &paths[hit.index];
                let (dir, name) = shown.rsplit_once('/').unwrap_or(("", shown));
                Candidate {
                    label: name.to_owned(),
                    detail: (!dir.is_empty()).then(|| dir.to_owned()),
                    kind: CandidateKind::File,
                    place: capture(&picker.absolute(shown), None, None, &folders),
                }
            })
            .collect()
    }

    /// The lines of the file `typed_path` names that fit what was typed after the colon, and
    /// the file as a whole first.
    fn line_candidates(
        &self,
        typed_path: &str,
        typed: &str,
        home: Option<&Path>,
        cx: &Context<Self>,
    ) -> Vec<Candidate> {
        let (paths, picker) = (self.picker_paths(), self.picker_folders());
        let Some(file) = mention_path(typed_path, &paths).map(|shown| picker.absolute(shown))
        else {
            return Vec::new();
        };
        let Some(text) = self.file_text(&file, cx) else {
            return Vec::new();
        };
        let lines: Vec<&str> = text.lines().collect();
        let (open, renames) = (self.open_roots(), vireo_scratchpad::RenameLog::default());
        let folders = Folders {
            open: &open,
            home,
            renames: &renames,
        };
        let name = file
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let line_of = |line: usize| u32::try_from(line).ok();
        let mut items = Vec::new();
        if let Some((first, last)) = line_range(typed) {
            let at = lines.get(first - 1).copied();
            items.push(Candidate {
                label: format!("{first}-{last}"),
                detail: Some(format!("Lines of {name}")),
                kind: CandidateKind::Line,
                place: capture(&file, line_of(first), at, &folders).through(line_of(last)),
            });
        }
        if typed.is_empty() {
            items.push(Candidate {
                label: name,
                detail: Some("The whole file".to_owned()),
                kind: CandidateKind::File,
                place: capture(&file, None, None, &folders),
            });
        }
        for line in offered_lines(&lines, typed) {
            let shown: String = lines[line - 1].trim().chars().take(LINE_SHOWN).collect();
            items.push(Candidate {
                label: line.to_string(),
                detail: Some(shown).filter(|shown| !shown.is_empty()),
                kind: CandidateKind::Line,
                place: capture(&file, line_of(line), Some(lines[line - 1]), &folders),
            });
        }
        items
    }

    /// The text of the file, from its editor when it is open, else from the disk when it is a
    /// small one on this computer.
    fn file_text(&self, file: &Path, cx: &Context<Self>) -> Option<String> {
        if let Some(editor) = self.open_editor(file, cx) {
            return Some(editor.read(cx).editor().buffer().rope().to_string());
        }
        if vireo_remote::is_remote_path(file) || std::fs::metadata(file).ok()?.len() > MAX_READ {
            return None;
        }
        std::fs::read_to_string(file).ok()
    }

    /// A `:` typed right after a chip of a file: the chip goes back to the words it is made
    /// of, `@path:`, which the menu of lines then completes.
    fn reopen_chip_for_line(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(colon) = offset.checked_sub(1) else {
            return false;
        };
        let Some(found) = Self::note_references(editor, cx)
            .into_iter()
            .find(|found| found.range.end == colon && found.reference.line.is_none())
        else {
            return false;
        };
        let Some(shown) = self.shown_path(editor, &found.reference, cx) else {
            return false;
        };
        let raw = format!("{}:", spell(&shown, None, None));
        self.write_mention(editor, found.range.start..offset, raw, window, cx)
    }

    /// How the menu of `@` names the file a reference of a note leads to: its path in the
    /// folders that are open.
    fn shown_path(
        &self,
        editor: &Entity<EditorView>,
        reference: &FileRef,
        cx: &App,
    ) -> Option<String> {
        let path = editor.read(cx).path()?.to_path_buf();
        let home = self.note_home(&path, cx);
        let (open, renames) = (self.open_roots(), vireo_scratchpad::RenameLog::default());
        let folders = Folders {
            open: &open,
            home: home.as_deref(),
            renames: &renames,
        };
        let file = Self::reference_file(reference, &folders)?;
        self.picked_path(&file)
    }

    /// Writes `raw` in a note in place of `replace`, as the mention it would be typed as, with
    /// the cursor after it, and offers what it asks. Whether it could.
    fn write_mention(
        &mut self,
        editor: &Entity<EditorView>,
        replace: Range<usize>,
        raw: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let end = replace.start + raw.len();
        let done = editor.update(cx, |view, cx| {
            let done = view.apply_edits(
                vec![Edit {
                    range: replace,
                    text: raw,
                }],
                window,
                cx,
            );
            if done {
                view.select_range(end..end, window, cx);
            }
            done
        });
        if !done {
            return false;
        }
        let Some(asked) = Self::mention_asked(editor, end, cx) else {
            return false;
        };
        self.offer_mention(editor, end, &asked, cx);
        true
    }

    /// The file a reference leads to now.
    fn reference_file(reference: &FileRef, folders: &Folders<'_>) -> Option<PathBuf> {
        match crate::scratchpad::resolve(reference, folders, Path::is_file) {
            crate::scratchpad::Resolved::Found { path, .. }
            | crate::scratchpad::Resolved::Missing { path } => Some(path),
            _ => None,
        }
    }
}

/// The entry of the editor's menu for `candidate`: it replaces what was typed, `replace`, with
/// the chip.
fn completion_of(candidate: &Candidate, replace: &Range<usize>) -> Completion {
    Completion {
        label: candidate.label.clone(),
        detail: candidate.detail.clone(),
        documentation: None,
        kind: match candidate.kind {
            CandidateKind::File => CompletionKind::File,
            CandidateKind::Line => CompletionKind::Line,
        },
        filter_text: candidate.label.clone(),
        insert_text: candidate.place.markdown(),
        replace: replace.clone(),
        stops: Vec::new(),
        additional_edits: Vec::new(),
        resolve: None,
        preselect: false,
    }
}

/// The first and last line of a range typed as `12-20`.
fn line_range(typed: &str) -> Option<(usize, usize)> {
    let (first, last) = typed.split_once('-')?;
    let (first, last): (usize, usize) = (first.parse().ok()?, last.parse().ok()?);
    (first > 0 && last > first).then_some((first, last))
}

/// The chip of the reference `found` of a note, whose file is in `state`.
fn chip_of(found: &Found, state: &State, muted: vireo_ui::gpui::Hsla, cx: &App) -> Chip {
    let reference = &found.reference;
    // A file Vireo renamed is shown by the name it has now.
    let name = match state {
        State::Renamed(name) => name.to_string(),
        _ => reference.name().to_owned(),
    };
    let icon = file_icons::of_name(&name, IconName::File, cx);
    let tone = match state {
        State::Fine | State::Renamed(_) => ChipTone::Normal,
        State::Missing => ChipTone::Missing,
        State::Closed => ChipTone::Dimmed,
    };
    let (title, detail) = tip_lines(reference, state);
    let label = match (reference.line, reference.end_line) {
        (Some(line), Some(end)) => format!("{name}:{line}-{end}"),
        (Some(line), None) => format!("{name}:{line}"),
        _ => name,
    };
    Chip {
        offset: found.range.start,
        len: found.range.len(),
        label,
        look: ChipLook {
            icon: icon.path().to_owned().into(),
            tint: icon.color(cx).unwrap_or(muted),
            tone,
            tip: if detail.is_empty() {
                title.into()
            } else {
                format!("{title}\n{detail}").into()
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_typed_after_the_colon_is_two_lines() {
        assert_eq!(line_range("12-20"), Some((12, 20)));
        assert_eq!(line_range("12-"), None);
        assert_eq!(line_range("12"), None);
        assert_eq!(line_range("20-12"), None);
        assert_eq!(line_range("0-5"), None);
    }
}
