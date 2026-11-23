//! The bar under the tabs that shows where the cursor is: the path of the
//! file, then the symbols around the cursor. Each segment opens a list of
//! what is next to it.

mod trail;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use vireo_editor_view::EditorView;
use vireo_lsp::lsp_types::SymbolKind;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::tooltip::Tooltip;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

pub(crate) use self::trail::{Entry, Outline};
use crate::settings::settings;
use crate::workspace::{Workspace, file_name};

const HEIGHT: f32 = 22.0;
/// Space left and right of the segments.
const MARGIN: f32 = 12.0;
const SEGMENT_HEIGHT: f32 = 18.0;
/// Corner radius of a segment, the small one of the buttons.
const SEGMENT_RADIUS: f32 = 4.0;

/// What a segment opens when clicked.
#[derive(Clone)]
enum Target {
    /// The entries of a folder, starting on the one on the way to the file.
    Folder { dir: PathBuf, towards: PathBuf },
    /// The entries next to a file, starting on the file.
    Siblings(PathBuf),
    /// The symbols of the file, starting on the one at this place in the
    /// server's list.
    Symbol(usize),
    /// Nothing: the file has no place to list from.
    Nothing,
}

/// A small icon in front of a segment.
struct Glyph {
    icon: Lucide,
    color: Option<Hsla>,
}

struct Segment {
    label: SharedString,
    glyph: Option<Glyph>,
    target: Target,
}

/// The icon of a kind of symbol, and the syntax color it takes from the
/// theme.
fn glyph(kind: SymbolKind) -> (Lucide, Option<&'static str>) {
    match kind {
        SymbolKind::MODULE | SymbolKind::NAMESPACE | SymbolKind::PACKAGE => {
            (Lucide::Package, Some("type"))
        }
        SymbolKind::CLASS
        | SymbolKind::STRUCT
        | SymbolKind::INTERFACE
        | SymbolKind::ENUM
        | SymbolKind::OBJECT
        | SymbolKind::TYPE_PARAMETER => (Lucide::Braces, Some("type")),
        SymbolKind::METHOD
        | SymbolKind::FUNCTION
        | SymbolKind::CONSTRUCTOR
        | SymbolKind::OPERATOR
        | SymbolKind::EVENT => (Lucide::SquareFunction, Some("function")),
        SymbolKind::PROPERTY | SymbolKind::FIELD | SymbolKind::VARIABLE | SymbolKind::KEY => {
            (Lucide::Variable, Some("property"))
        }
        SymbolKind::CONSTANT
        | SymbolKind::ENUM_MEMBER
        | SymbolKind::NUMBER
        | SymbolKind::BOOLEAN
        | SymbolKind::NULL
        | SymbolKind::STRING
        | SymbolKind::ARRAY => (Lucide::Hash, Some("constant")),
        _ => (Lucide::Braces, None),
    }
}

/// The segments to show for the file of `editor`: its path, then the symbols
/// around the cursor.
fn segments(workspace: &Workspace, editor: &Entity<EditorView>, cx: &App) -> Vec<Segment> {
    let file_glyph = || Glyph {
        icon: Lucide::File,
        color: None,
    };
    let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
        return vec![Segment {
            label: file_name(None),
            glyph: Some(file_glyph()),
            target: Target::Nothing,
        }];
    };
    let parts = trail::path_segments(workspace.project_root(), home_dir(), &path);
    let mut segments: Vec<Segment> = parts
        .iter()
        .enumerate()
        .map(|(at, part)| match parts.get(at + 1) {
            Some(next) => Segment {
                label: part.name.clone().into(),
                glyph: None,
                target: Target::Folder {
                    dir: part.path.clone(),
                    towards: next.path.clone(),
                },
            },
            None => Segment {
                label: part.name.clone().into(),
                glyph: Some(file_glyph()),
                target: Target::Siblings(path.clone()),
            },
        })
        .collect();
    let theme = cx.vireo_theme();
    segments.extend(
        workspace
            .symbols_at_cursor(editor, cx)
            .into_iter()
            .map(|entry| {
                let (icon, key) = glyph(entry.kind);
                let color = key
                    .and_then(|key| theme.syntax.get(key)?.color)
                    .map(|color| vireo_ui::color(color).into());
                Segment {
                    label: entry.name.into(),
                    glyph: Some(Glyph { icon, color }),
                    target: Target::Symbol(entry.index),
                }
            }),
    );
    segments
}

/// The bar for the file of `editor`, `width` pixels wide, or `None` when
/// there is nothing to show: breadcrumbs are off, or the tab holds no file.
pub(crate) fn render(
    workspace: &Workspace,
    editor: &Entity<EditorView>,
    width: f32,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    if !settings(cx).editor.breadcrumbs {
        return None;
    }
    let segments = segments(workspace, editor, cx);
    if segments.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    let background = vireo_ui::color(cx.vireo_theme().colors.editor_background);

    // Segments that do not fit are left out from the left.
    let widths: Vec<f32> = segments
        .iter()
        .map(|segment| trail::segment_width(&segment.label, segment.glyph.is_some()))
        .collect();
    let ellipsis = trail::segment_width("…", false);
    let hidden = trail::hidden_count(&widths, ellipsis, width - 2.0 * MARGIN);
    let hidden_names = segments[..hidden]
        .iter()
        .map(|segment| segment.label.as_ref())
        .collect::<Vec<_>>()
        .join(" › ");

    let last = segments.len() - 1;
    let mut row = h_flex()
        .flex_none()
        .w_full()
        .h(px(HEIGHT))
        .px(px(MARGIN))
        .overflow_hidden()
        .bg(background)
        .text_size(px(12.0))
        .text_color(theme.muted_foreground);
    if hidden > 0 {
        let tip: SharedString = hidden_names.into();
        row = row
            .child(
                frame("breadcrumb-hidden")
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child("…"),
            )
            .child(separator(&theme));
    }
    for (at, segment) in segments.into_iter().enumerate().skip(hidden) {
        if at > hidden {
            row = row.child(separator(&theme));
        }
        row = row.child(render_segment(at, segment, at == last, &theme, cx));
    }
    Some(row.into_any_element())
}

/// The shape every segment shares.
fn frame(id: impl Into<ElementId>) -> vireo_ui::gpui::Stateful<vireo_ui::gpui::Div> {
    h_flex()
        .id(id)
        .flex_none()
        .h(px(SEGMENT_HEIGHT))
        .px_1()
        .gap_1()
        .rounded(px(SEGMENT_RADIUS))
}

fn separator(theme: &Theme) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .w(px(trail::SEPARATOR))
        .flex()
        .justify_center()
        .text_color(theme.muted_foreground.opacity(0.6))
        .child(Icon::new(Lucide::ChevronRight).with_size(px(12.0)))
}

fn render_segment(
    at: usize,
    segment: Segment,
    last: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let Segment {
        label,
        glyph,
        target,
    } = segment;
    let (hover, foreground) = (theme.list_hover, theme.foreground);
    let muted = theme.muted_foreground;
    let full = label.clone();
    let clickable = !matches!(target, Target::Nothing);
    let is_symbol = matches!(target, Target::Symbol(_));
    frame(("breadcrumb", at))
        .text_color(if last { foreground } else { muted })
        .when(clickable, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(hover).text_color(foreground))
                .on_click(cx.listener(move |this, _, window, cx| match &target {
                    Target::Folder { dir, towards } => {
                        this.show_folder_entries(dir.clone(), Some(towards.clone()), window, cx);
                    }
                    Target::Siblings(file) => {
                        if let Some(dir) = file.parent() {
                            this.show_folder_entries(
                                dir.to_path_buf(),
                                Some(file.clone()),
                                window,
                                cx,
                            );
                        }
                    }
                    Target::Symbol(index) => this.show_outline_symbols(*index, window, cx),
                    Target::Nothing => {}
                }))
        })
        .when_some(glyph, |el, glyph| {
            el.child(
                Icon::new(glyph.icon)
                    .with_size(px(12.0))
                    .text_color(glyph.color.unwrap_or(muted)),
            )
        })
        .child(
            div()
                .min_w_0()
                .max_w(px(trail::MAX_SEGMENT))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
        // A long name may be cut off; the tooltip has all of it.
        .when(is_symbol, |el| {
            el.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        })
}

/// The user's home folder, looked up once.
fn home_dir() -> Option<&'static Path> {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    HOME.get_or_init(std::env::home_dir).as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_take_their_icon_and_color() {
        let (icon, key) = glyph(SymbolKind::METHOD);
        assert!(matches!(icon, Lucide::SquareFunction));
        assert_eq!(key, Some("function"));
        assert_eq!(glyph(SymbolKind::STRUCT).1, Some("type"));
        assert_eq!(glyph(SymbolKind::FIELD).1, Some("property"));
        assert_eq!(glyph(SymbolKind::ENUM_MEMBER).1, Some("constant"));
        assert_eq!(glyph(SymbolKind::FILE).1, None);
    }
}
