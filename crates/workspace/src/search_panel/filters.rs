//! The "files to include / exclude" row of the search panel.

use vireo_search::{SearchError, check_glob, parse_globs};
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::v_flex;
use vireo_ui::gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString,
    Styled as _, Subscription, Window,
};

use super::SearchPanel;

/// The globs that narrow a search to some files, typed as comma separated
/// lists. The row is folded away until asked for, and keeps its text while
/// folded.
pub(super) struct Filters {
    pub(super) shown: bool,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
}

/// The two glob lists of a search, as `SearchOptions` takes them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Globs {
    pub(super) include: Vec<String>,
    pub(super) exclude: Vec<String>,
}

impl Filters {
    /// The fields, and subscriptions that search again, after a typing
    /// pause, whenever either is edited.
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<SearchPanel>,
    ) -> (Self, [Subscription; 2]) {
        let include = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Files to include, e.g. src/**, *.rs")
        });
        let exclude =
            cx.new(|cx| InputState::new(window, cx).placeholder("Files to exclude, e.g. target/"));
        let subscribe =
            |input: &Entity<InputState>, window: &mut Window, cx: &mut Context<SearchPanel>| {
                cx.subscribe_in(input, window, |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.schedule(false, cx);
                    }
                })
            };
        let subscriptions = [
            subscribe(&include, window, cx),
            subscribe(&exclude, window, cx),
        ];
        (
            Self {
                shown: false,
                include,
                exclude,
            },
            subscriptions,
        )
    }

    /// Whether any glob is typed, shown or not, so a folded row cannot hide
    /// a filter that is still in effect.
    pub(super) fn is_active(&self, cx: &App) -> bool {
        let globs = self.globs(cx);
        !globs.include.is_empty() || !globs.exclude.is_empty()
    }

    pub(super) fn globs(&self, cx: &App) -> Globs {
        Globs {
            include: parse_globs(self.include.read(cx).value().as_ref()),
            exclude: parse_globs(self.exclude.read(cx).value().as_ref()),
        }
    }

    /// The fields, each in the frame of the query field and with its own
    /// message under it while its globs do not parse.
    pub(super) fn render(&self, cx: &App) -> impl IntoElement + use<> {
        let globs = self.globs(cx);
        v_flex()
            .gap_1()
            .child(TextField::new("search-include", &self.include).error(problem(&globs.include)))
            .child(TextField::new("search-exclude", &self.exclude).error(problem(&globs.exclude)))
    }
}

impl Globs {
    /// Whether every glob parses, which a search needs.
    pub(super) fn is_valid(&self) -> bool {
        problem(&self.include).is_none() && problem(&self.exclude).is_none()
    }
}

/// The button that folds the row in and out, drawn inside the query field.
/// It reads as on while a glob is in effect, shown or not.
pub(super) fn render_toggle(
    shown: bool,
    active: bool,
    cx: &mut Context<SearchPanel>,
) -> IconButton {
    IconButton::new("toggle-search-filters", IconName::ListFilter)
        .inside(FieldSize::Medium)
        .tooltip("Toggle Files to Include / Exclude")
        .toggled(shown || active)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_filters(cx)))
}

/// Why the first of `globs` cannot be used, in a line that fits under a field.
fn problem(globs: &[String]) -> Option<SharedString> {
    globs.iter().find_map(|glob| {
        check_glob(glob)
            .err()
            .map(|error| describe(glob, &error).into())
    })
}

// The glob library words its message after the pattern it was given, which
// would repeat the field's own text; only the reason is kept.
fn describe(glob: &str, error: &SearchError) -> String {
    let message = error.to_string();
    let reason = message
        .rsplit_once("': ")
        .map_or(message.as_str(), |(_, reason)| reason);
    format!("Invalid glob \u{201c}{glob}\u{201d}: {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn globs(text: &[&str]) -> Vec<String> {
        text.iter().map(|glob| (*glob).to_owned()).collect()
    }

    #[test]
    fn valid_globs_have_no_problem() {
        assert_eq!(problem(&globs(&["src/**", "*.{rs,toml}"])), None);
        assert_eq!(problem(&[]), None);
    }

    #[test]
    fn the_first_bad_glob_is_named() {
        let message = problem(&globs(&["src/**", "[", "{"])).expect("an unclosed class is bad");
        assert!(
            message.starts_with("Invalid glob \u{201c}[\u{201d}: "),
            "{message}"
        );
        assert!(!message.contains('\n'), "{message}");
    }

    #[test]
    fn globs_are_valid_when_every_list_is() {
        let good = Globs {
            include: globs(&["*.rs"]),
            exclude: globs(&["target/"]),
        };
        assert!(good.is_valid());
        let bad = Globs {
            include: globs(&["*.rs"]),
            exclude: globs(&["["]),
        };
        assert!(!bad.is_valid());
        assert!(Globs::default().is_valid());
    }
}
