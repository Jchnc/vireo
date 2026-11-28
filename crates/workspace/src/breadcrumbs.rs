//! The bar under the tabs that shows where the cursor is: the path of the
//! file, then the symbols around the cursor. Each segment opens a list of
//! what is next to it.

mod trail;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

use vireo_editor_view::EditorView;
use vireo_lsp::lsp_types::SymbolKind;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{Button, FieldSize};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div,
};
use vireo_ui::tip::{Tip, Tipped};

pub(crate) use self::trail::{Entry, Outline};
use crate::actions::{BREADCRUMBS_CONTEXT, BreadcrumbNext, BreadcrumbOpen, BreadcrumbPrevious};
use crate::file_icons;
use crate::workspace::{Workspace, file_name};
use vireo_ui::zoom::{crisp, zoomed};

/// Height of the bar. The header of the Markdown preview shares it, so that
/// the two line up.
pub(crate) const HEIGHT: f32 = 22.0;
/// Size of the text of the bar.
const TEXT_SIZE: f32 = 12.0;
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
    icon: Icon,
    color: Option<Hsla>,
}

impl Glyph {
    /// The icon of the file called `name`.
    fn of_file(name: &str, cx: &App) -> Self {
        let icon = file_icons::of_name(name, Lucide::File, cx);
        Self {
            color: icon.color(cx),
            icon: icon.glyph(),
        }
    }
}

struct Segment {
    label: SharedString,
    glyph: Option<Glyph>,
    target: Target,
}

/// The icon of a kind of symbol, and the syntax color it takes from the
/// theme.
pub(crate) fn glyph(kind: SymbolKind) -> (Lucide, Option<&'static str>) {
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
    let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
        let label = file_name(None);
        return vec![Segment {
            glyph: Some(Glyph::of_file(&label, cx)),
            label,
            target: Target::Nothing,
        }];
    };
    // With several folders the trail starts at the folder's own name, which tells them apart.
    let base = workspace.root_for(&path).and_then(|root| {
        if workspace.has_several_folders() {
            root.parent()
        } else {
            Some(root)
        }
    });
    let parts = trail::path_segments(base, home_dir(), &path);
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
                glyph: Some(Glyph::of_file(&part.name, cx)),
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
                    glyph: Some(Glyph {
                        icon: Icon::new(icon),
                        color,
                    }),
                    target: Target::Symbol(entry.index),
                }
            }),
    );
    segments
}

/// A control at the right end of the bar, such as the button of the
/// Markdown preview.
pub(crate) struct Trailing {
    pub element: AnyElement,
    /// How wide `element` is, so that the segments leave room for it.
    pub width: f32,
}

/// Height of a [`trailing_button`]: a little less than the bar it sits in.
const BUTTON_HEIGHT: f32 = 18.0;

/// A labelled button for the right end of the bar, so the controls that sit
/// there all look alike. While `lit` it is tinted with that color, as when
/// what it opens is showing.
pub(crate) fn trailing_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Lucide,
    lit: Option<Hsla>,
) -> Button {
    let button = Button::new(id, label)
        .icon(icon)
        .size(FieldSize::Small)
        .h(crisp(BUTTON_HEIGHT))
        .px_2()
        .rounded(zoomed(4.0))
        .text_size(zoomed(11.5));
    match lit {
        Some(color) => button
            .bg(color.opacity(0.18))
            .border_color(color.opacity(0.55)),
        None => button,
    }
}

/// The empty bar every variant is built from.
fn bar(theme: &Theme, background: Hsla) -> Div {
    h_flex()
        .flex_none()
        .w_full()
        .h(crisp(HEIGHT))
        .px(zoomed(MARGIN))
        .overflow_hidden()
        .bg(background)
        .text_size(zoomed(TEXT_SIZE))
        .text_color(theme.muted_foreground)
}

/// The bar for the file of `editor`, `width` pixels wide, with `trailing` at
/// its right end. It is `None` when there is nothing to show: breadcrumbs are
/// off or the tab holds no file, and there is no `trailing` either.
/// `focused` is whether the bar is the one the keyboard can move into.
pub(crate) fn render(
    workspace: &Workspace,
    editor: &Entity<EditorView>,
    focused: bool,
    width: f32,
    trailing: Option<Trailing>,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let segments = if workspace.window_settings().editor.breadcrumbs {
        segments(workspace, editor, cx)
    } else {
        Vec::new()
    };
    let theme = cx.theme().clone();
    let background = Hsla::from(vireo_ui::color(cx.vireo_theme().colors.editor_background));
    if segments.is_empty() {
        return trailing
            .map(|end| bar(&theme, background).justify_end().child(end.element))
            .map(IntoElement::into_any_element);
    }
    let reserved = trailing.as_ref().map_or(0.0, |end| end.width + MARGIN);

    // Segments that do not fit are left out from the left.
    let crumbs = workspace.crumbs();
    let family = theme.font_family.clone();
    let measure = |label: &str| crumbs.text_width(label, TEXT_SIZE, &family);
    let widths: Vec<f32> = segments
        .iter()
        .map(|segment| trail::segment_width(measure(&segment.label), segment.glyph.is_some()))
        .collect();
    let ellipsis = trail::segment_width(measure("…"), false);
    let hidden = trail::hidden_count(&widths, ellipsis, width - 2.0 * MARGIN - reserved);
    let hidden_names = segments[..hidden]
        .iter()
        .map(|segment| segment.label.as_ref())
        .collect::<Vec<_>>()
        .join(" › ");

    let last = segments.len() - 1;
    let active = crumbs.active.clamp(hidden, last);
    let lit = focused && crumbs.focused;
    let targets: Rc<[Target]> = segments
        .iter()
        .map(|segment| segment.target.clone())
        .collect();
    let mut row = bar(&theme, background);
    if focused {
        row = row
            .key_context(BREADCRUMBS_CONTEXT)
            .track_focus(&crumbs.handle)
            .on_action(cx.listener(move |this, _: &BreadcrumbPrevious, _, cx| {
                this.crumbs_mut().active = trail::step(active, hidden, last, false);
                cx.notify();
            }))
            .on_action(cx.listener(move |this, _: &BreadcrumbNext, _, cx| {
                this.crumbs_mut().active = trail::step(active, hidden, last, true);
                cx.notify();
            }))
            .on_action(cx.listener({
                let targets = Rc::clone(&targets);
                move |this, _: &BreadcrumbOpen, window, cx| {
                    this.open_crumb(&targets[active], window, cx);
                }
            }))
            .on_action(cx.listener(Workspace::exit_breadcrumbs));
    }
    if hidden > 0 {
        row = row
            .child(Tipped::new(
                "breadcrumb-hidden",
                Tip::new(hidden_names),
                frame("breadcrumb-hidden").child("…"),
            ))
            .child(separator(&theme));
    }
    for (at, segment) in segments.into_iter().enumerate().skip(hidden) {
        if at > hidden {
            row = row.child(separator(&theme));
        }
        let state = Look {
            last: at == last,
            lit: lit && at == active,
        };
        row = row.child(render_segment(at, segment, state, &theme, cx));
    }
    if let Some(end) = trailing {
        row = row.child(div().flex_1()).child(end.element);
    }
    Some(row.into_any_element())
}

/// The shape every segment shares.
fn frame(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .h(crisp(SEGMENT_HEIGHT))
        .px_1()
        .gap_1()
        .rounded(zoomed(SEGMENT_RADIUS))
}

fn separator(theme: &Theme) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .w(zoomed(trail::SEPARATOR))
        .flex()
        .justify_center()
        .text_color(theme.muted_foreground.opacity(0.6))
        .child(Icon::new(Lucide::ChevronRight).with_size(zoomed(12.0)))
}

/// How a segment is drawn besides its content.
#[derive(Clone, Copy)]
struct Look {
    /// The innermost segment, drawn in the full text color.
    last: bool,
    /// The one the keyboard is on.
    lit: bool,
}

fn render_segment(
    at: usize,
    segment: Segment,
    look: Look,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let Segment {
        label,
        glyph,
        target,
    } = segment;
    let (hover, foreground, active) = (theme.list_hover, theme.foreground, theme.list_active);
    let muted = theme.muted_foreground;
    let full = label.clone();
    let clickable = !matches!(target, Target::Nothing);
    let is_symbol = matches!(target, Target::Symbol(_));
    let segment = frame(("breadcrumb", at))
        .text_color(if look.last || look.lit {
            foreground
        } else {
            muted
        })
        .when(look.lit, |el| el.bg(active))
        .when(clickable, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(hover).text_color(foreground))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.crumbs_mut().active = at;
                    this.open_crumb(&target, window, cx);
                }))
        })
        .when_some(glyph, |el, glyph| {
            el.child(
                glyph
                    .icon
                    .with_size(zoomed(12.0))
                    .text_color(glyph.color.unwrap_or(muted)),
            )
        })
        .child(
            div()
                .min_w_0()
                .max_w(zoomed(trail::MAX_SEGMENT))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        );
    // A long name may be cut off; the tip has all of it.
    if is_symbol {
        Tipped::new(("breadcrumb", at), Tip::new(full).copyable(), segment).into_any_element()
    } else {
        segment.into_any_element()
    }
}

impl Workspace {
    /// Lists what `target` leads to.
    fn open_crumb(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Folder { dir, towards } => {
                self.show_folder_entries(dir.clone(), Some(towards.clone()), window, cx);
            }
            Target::Siblings(file) => {
                if let Some(dir) = file.parent() {
                    self.show_folder_entries(dir.to_path_buf(), Some(file.clone()), window, cx);
                }
            }
            Target::Symbol(index) => self.show_outline_symbols(*index, window, cx),
            Target::Nothing => {}
        }
    }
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
