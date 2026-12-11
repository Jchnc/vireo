//! The source of a definition, shown in the hover popup while Ctrl is held: the language server
//! says where the symbol is defined, and the lines there are read from the open editor or the file.

use std::path::Path;

use vireo_editor_view::{EditorView, languages};
use vireo_fs::{FileKind, Fs};
use vireo_lsp::{path_from_uri, uri_from_path};
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;

/// Lines of a definition shown at most.
const MAX_LINES: usize = 14;
/// Files larger than this are not read for it.
const MAX_FILE_BYTES: u64 = 2 << 20;

impl Workspace {
    /// Asks the server where the symbol at `offset` is defined and hands the lines there to the
    /// view, as Markdown for its hover popup.
    pub(super) fn lsp_definition_peek(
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
        let request = server.definition(&path, buffer.rope(), buffer.offset_to_point(offset));
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Some(location) = request
                .await
                .ok()
                .and_then(|found| found.into_iter().next())
            else {
                return;
            };
            let Some(target) = path_from_uri(&location.uri) else {
                return;
            };
            let line = location.range.start.line as usize;
            // The definition may be in a file that is open, with edits not saved.
            let open = this
                .update(cx, |this, cx| {
                    this.editor_for_path(&target, cx)
                        .map(|open| open.read(cx).editor().buffer().rope().to_string())
                })
                .ok()
                .flatten();
            let from = target.clone();
            let fs = this
                .update(cx, |this, _| {
                    this.remote_fs(&target).unwrap_or_else(vireo_fs::local)
                })
                .ok();
            let text = match (open, fs) {
                (Some(text), _) => Some(text),
                (None, Some(fs)) => {
                    cx.background_executor()
                        .spawn(async move { read_small(&*fs, &from).await })
                        .await
                }
                (None, None) => None,
            };
            let Some(text) = text else { return };
            let language = this
                .update(cx, |_, cx| {
                    languages(cx)
                        .for_path(&target, None)
                        .map(|language| language.name().to_lowercase())
                })
                .ok()
                .flatten();
            let markdown = peek_markdown(&target, line, &text, language.as_deref());
            editor.update(cx, |view, cx| view.show_peek(offset, &markdown, cx));
        })
        .detach();
    }
}

/// The text of `path`, unless it is too large or not text. A device or a pipe reports no size,
/// so only a regular file is read.
async fn read_small(fs: &dyn Fs, path: &Path) -> Option<String> {
    let metadata = fs.metadata(path).await.ok()?;
    if metadata.kind != FileKind::File || metadata.len > MAX_FILE_BYTES {
        return None;
    }
    String::from_utf8(fs.read(path).await.ok()?).ok()
}

/// Markdown for the definition that starts on `line` of `text`: a link to it, and its lines as
/// code in `language`.
fn peek_markdown(path: &Path, line: usize, text: &str, language: Option<&str>) -> String {
    let code = excerpt(text, line);
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let label = format!("{name}:{}", line + 1);
    let target = match uri_from_path(path) {
        Ok(uri) => format!("[{label}]({}#L{})", uri.as_str(), line + 1),
        Err(_) => label,
    };
    let fence = if code.contains("```") { "````" } else { "```" };
    format!(
        "{target}\n\n{fence}{}\n{code}\n{fence}",
        language.unwrap_or("")
    )
}

/// The lines of the definition that starts on `line`: those after it that are indented deeper,
/// blank, or close what it opened, up to [`MAX_LINES`], without the indentation they share.
fn excerpt(text: &str, line: usize) -> String {
    let mut lines = text.lines().skip(line);
    let Some(first) = lines.next() else {
        return String::new();
    };
    let indent = |line: &str| line.len() - line.trim_start().len();
    let base = indent(first);
    let mut taken = vec![first];
    for next in lines.take(MAX_LINES - 1) {
        let trimmed = next.trim_start();
        let closes = trimmed.starts_with(['}', ')', ']']) || trimmed == "end";
        if trimmed.is_empty() || indent(next) > base {
            taken.push(next);
        } else if closes && indent(next) == base {
            taken.push(next);
            break;
        } else {
            break;
        }
    }
    while taken.len() > 1 && taken.last().is_some_and(|line| line.trim().is_empty()) {
        taken.pop();
    }
    let shared = taken
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| indent(line))
        .min()
        .unwrap_or(0);
    taken
        .iter()
        .map(|line| line.get(shared..).unwrap_or("").trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_regular_file_of_a_small_size_is_read() {
        use futures::executor::block_on;

        let dir = tempfile::tempdir().expect("temp dir");
        let local = vireo_fs::local();
        let small = dir.path().join("small.txt");
        std::fs::write(&small, "text").expect("a file");
        let large = dir.path().join("large.txt");
        let size = usize::try_from(MAX_FILE_BYTES).expect("a size");
        std::fs::write(&large, vec![b'a'; size + 1]).expect("a file");

        assert_eq!(
            block_on(read_small(local.as_ref(), &small)).as_deref(),
            Some("text")
        );
        assert_eq!(block_on(read_small(local.as_ref(), &large)), None);
        assert_eq!(block_on(read_small(local.as_ref(), dir.path())), None);
    }

    #[test]
    fn a_block_is_taken_to_its_closing_line() {
        let text =
            "const a = 1;\nfunction add(a, b) {\n  return a + b;\n}\n\nfunction other() {}\n";
        assert_eq!(excerpt(text, 1), "function add(a, b) {\n  return a + b;\n}");
    }

    #[test]
    fn an_indented_definition_loses_the_indentation_it_shares() {
        let text = "class A {\n    add(a, b) {\n        return a + b;\n    }\n    sub() {}\n}\n";
        assert_eq!(excerpt(text, 1), "add(a, b) {\n    return a + b;\n}");
    }

    #[test]
    fn a_one_line_definition_stops_at_the_next_line() {
        assert_eq!(excerpt("const a = 1;\nconst b = 2;\n", 0), "const a = 1;");
        assert_eq!(excerpt("def f(): pass\nx = 1\n", 0), "def f(): pass");
    }

    #[test]
    fn python_bodies_are_taken_by_their_indentation() {
        let text = "def add(a, b):\n    total = a + b\n\n    return total\n\nx = 1\n";
        assert_eq!(
            excerpt(text, 0),
            "def add(a, b):\n    total = a + b\n\n    return total"
        );
    }

    #[test]
    fn long_definitions_are_cut() {
        let body = "  x;\n".repeat(40);
        let text = format!("function f() {{\n{body}}}\n");
        assert_eq!(excerpt(&text, 0).lines().count(), MAX_LINES);
    }

    #[test]
    fn lines_past_the_end_give_nothing() {
        assert_eq!(excerpt("a\n", 5), "");
        assert_eq!(excerpt("", 0), "");
    }

    #[test]
    fn the_markdown_links_to_the_line_and_fences_the_code() {
        let path = std::env::temp_dir().join("lib.ts");
        let markdown = peek_markdown(&path, 1, "x\nexport const f = 1;\n", Some("typescript"));
        assert!(markdown.starts_with("[lib.ts:2](file:///"), "{markdown}");
        assert!(markdown.contains("#L2)"), "{markdown}");
        assert!(
            markdown.ends_with("```typescript\nexport const f = 1;\n```"),
            "{markdown}"
        );
    }
}
