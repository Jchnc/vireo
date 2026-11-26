//! The "files to include / exclude" row of the search panel.

use std::path::Path;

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

    /// Narrows the search to `glob`, replacing what was typed to include,
    /// and shows the row so that the narrowing is in view.
    pub(super) fn include_only(
        &mut self,
        glob: String,
        window: &mut Window,
        cx: &mut Context<SearchPanel>,
    ) {
        self.shown = true;
        self.include
            .update(cx, |state, cx| state.set_value(glob, window, cx));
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
            .child(
                TextField::new("search-include", &self.include)
                    .size(FieldSize::Small)
                    .error(problem(&globs.include)),
            )
            .child(
                TextField::new("search-exclude", &self.exclude)
                    .size(FieldSize::Small)
                    .error(problem(&globs.exclude)),
            )
    }
}

/// The glob that matches everything inside the folder `relative` to the
/// searched one, which is how a search is limited to it.
///
/// Characters a glob would read as syntax are put in a class of their own,
/// so a folder called `[draft]` or `a,b` means itself.
pub(super) fn folder_glob(relative: &Path) -> String {
    let mut glob = String::new();
    for part in relative.components() {
        for ch in part.as_os_str().to_string_lossy().chars() {
            match ch {
                '*' | '?' | '[' | ']' | '{' | '}' | ',' => {
                    glob.push('[');
                    glob.push(ch);
                    glob.push(']');
                }
                _ => glob.push(ch),
            }
        }
        glob.push('/');
    }
    glob.push_str("**");
    if glob.starts_with(['!', '#']) {
        glob.insert(0, '\\');
    }
    glob
}

impl Globs {
    /// Whether every glob parses, which a search needs.
    pub(super) fn is_valid(&self) -> bool {
        problem(&self.include).is_none() && problem(&self.exclude).is_none()
    }
}

/// The button that folds the fields in and out. It reads as on while a glob is in effect, shown
/// or not.
pub(super) fn render_toggle(
    shown: bool,
    active: bool,
    cx: &mut Context<SearchPanel>,
) -> IconButton {
    IconButton::new("toggle-search-filters", IconName::ListFilter)
        .size(FieldSize::Small)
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
    fn a_folder_glob_matches_what_is_inside_it() {
        assert_eq!(folder_glob(Path::new("src")), "src/**");
        assert_eq!(folder_glob(Path::new("src/ui")), "src/ui/**");
        assert_eq!(folder_glob(Path::new("My Docs")), "My Docs/**");
    }

    #[test]
    fn a_folder_glob_keeps_odd_names_literal() {
        assert_eq!(folder_glob(Path::new("[draft]")), "[[]draft[]]/**");
        assert_eq!(folder_glob(Path::new("a,b")), "a[,]b/**");
        assert_eq!(folder_glob(Path::new("!new")), "\\!new/**");
        assert_eq!(folder_glob(Path::new("#1")), "\\#1/**");
        for name in ["[draft]", "a,b", "star*", "q?", "{x}"] {
            let glob = folder_glob(Path::new(name));
            assert_eq!(parse_globs(&glob), std::slice::from_ref(&glob), "{name}");
            assert_eq!(problem(std::slice::from_ref(&glob)), None, "{name}");
        }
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
