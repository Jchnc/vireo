//! The first-run setup: a short card over the window that offers a theme and
//! a few preferences, each applied as it is chosen and kept in the settings
//! file. It can be skipped, is never shown by itself again once it was
//! finished or skipped, and "Help: Show Welcome / Onboarding" brings it back.
//!
//! The card is one calm column: a line of progress, a large title, and then
//! the choices of the step, which fade in as the step changes. A theme is
//! chosen from a picture of it, the preferences are pills that light up when
//! on, and the choices that exclude each other are segmented controls.
//!
//! There is one step for each kind of choice that exists. Key bindings come
//! in one flavor only, so they are not asked about.

mod preview;

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use vireo_ui::focus::FocusRing as _;
use vireo_ui::form::{Button, ButtonKind, FieldSize, Segment, SegmentedControl};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::dialog::DialogEntrance;
use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Animation, AnimationExt as _, App, AppContext as _, Context, Div, ElementId, Entity,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    Stateful, StatefulInteractiveElement as _, Styled, WeakEntity, Window, div, ease_out_quint,
    linear_color_stop, linear_gradient, px,
};
use vireo_ui::zoom::zoomed;

use super::Workspace;
use crate::actions::ShowOnboarding;
use crate::file_icons;
use crate::persist;
use crate::settings::{self, AutoSave, Settings, TabPosition};

/// Width of the card.
const WIDTH: f32 = 580.0;
/// Padding between the card's edge and what it holds.
const INSET: f32 = 40.0;
/// The file that says the setup was shown and finished or skipped.
const DONE_FILE: &str = "onboarding.json";
/// Files an earlier run leaves in the configuration folder.
const EARLIER_FILES: [&str; 3] = ["settings.json", "theme.json", "recent-folders.json"];
/// The most the choices of a step take before they scroll.
const BODY_HEIGHT: f32 = 520.0;
/// What the card needs besides the choices: its header, footer and the window's margin.
const CHROME_HEIGHT: f32 = 340.0;
/// How long the choices of a step take to fade in.
const STEP_FADE: Duration = Duration::from_millis(280);
/// What the line under the pills says while none is pointed at.
const DEFAULT_HINT: &str = "Switch on what you want. Each is a setting you can change later.";

/// Whether `config` is the folder of a Vireo that never ran: the setup was
/// not shown yet, and nothing an earlier version keeps is there either.
fn is_first_run(config: &Path) -> bool {
    !config.join(DONE_FILE).exists() && !EARLIER_FILES.iter().any(|file| config.join(file).exists())
}

/// Notes that the setup was shown, to be written in the background.
fn mark_done() {
    if let Some(file) = vireo_platform::config_dir().map(|dir| dir.join(DONE_FILE)) {
        persist::write(file, || Ok(b"{\n  \"completed\": true\n}\n".to_vec()));
    }
}

/// A switch among the preferences.
struct Toggle {
    /// Where it lives in the settings file.
    key: &'static str,
    icon: IconName,
    title: &'static str,
    hint: &'static str,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
    /// What the file holds for on and off.
    saved: fn(bool) -> Value,
}

fn flag(on: bool) -> Value {
    Value::Bool(on)
}

const TOGGLES: [Toggle; 5] = [
    Toggle {
        key: "files.format_on_save",
        icon: IconName::WandSparkles,
        title: "Format on save",
        hint: "Tidy a file with its language server each time it is saved.",
        get: |settings| settings.files.format_on_save,
        set: |settings, on| settings.files.format_on_save = on,
        saved: flag,
    },
    Toggle {
        key: "files.auto_save",
        icon: IconName::Save,
        title: "Auto save",
        hint: "Save a file a moment after you stop typing.",
        get: |settings| settings.files.auto_save != AutoSave::Off,
        set: |settings, on| {
            settings.files.auto_save = if on {
                AutoSave::AfterDelay
            } else {
                AutoSave::Off
            };
        },
        saved: |on| json!(if on { "after_delay" } else { "off" }),
    },
    Toggle {
        key: "editor.minimap",
        icon: IconName::PanelRight,
        title: "Minimap",
        hint: "An overview of the whole file along the right edge.",
        get: |settings| settings.editor.minimap,
        set: |settings, on| settings.editor.minimap = on,
        saved: flag,
    },
    Toggle {
        key: "workbench.file_icons",
        icon: IconName::FileCode,
        title: "File icons",
        hint: "A colored icon for each language in the tree and the tabs.",
        get: |settings| settings.workbench.file_icons,
        set: |settings, on| settings.workbench.file_icons = on,
        saved: flag,
    },
    Toggle {
        key: "editor.sticky_scroll",
        icon: IconName::Pin,
        title: "Sticky scroll",
        hint: "Keep the function or class you are in pinned above the code.",
        get: |settings| settings.editor.sticky_scroll,
        set: |settings, on| settings.editor.sticky_scroll = on,
        saved: flag,
    },
];

/// Where the tabs of an editor go, as the setup offers it.
const POSITIONS: [(TabPosition, &str, &str, IconName); 2] = [
    (TabPosition::Top, "top", "Along the top", IconName::PanelTop),
    (
        TabPosition::Side,
        "side",
        "Down the side",
        IconName::PanelLeft,
    ),
];

/// The parts of the setup, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Theme,
    Preferences,
}

impl Step {
    const ALL: [Self; 2] = [Self::Theme, Self::Preferences];

    fn index(self) -> usize {
        Self::ALL.iter().position(|step| *step == self).unwrap_or(0)
    }

    fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    fn previous(self) -> Option<Self> {
        self.index().checked_sub(1).map(|at| Self::ALL[at])
    }

    /// The small line over the title.
    fn eyebrow(self) -> &'static str {
        match self {
            Self::Theme => "Welcome to Vireo",
            Self::Preferences => "Almost there",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Theme => "Choose your look",
            Self::Preferences => "Make it yours",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Theme => "It applies as you choose, and you can change it any time.",
            Self::Preferences => {
                "A few choices to start with, all of them settings you can change later."
            }
        }
    }
}

/// The card's content and where it is in the setup.
pub(super) struct Onboarding {
    workspace: WeakEntity<Workspace>,
    step: Step,
    scroll: ScrollHandle,
    /// The preference the pointer is on, or was last switched, whose
    /// description shows under the pills.
    hint: Option<usize>,
}

impl Onboarding {
    fn new(workspace: WeakEntity<Workspace>) -> Self {
        Self {
            workspace,
            step: Step::Theme,
            scroll: ScrollHandle::new(),
            hint: None,
        }
    }

    /// Goes to the next step; at the last one, ends the setup. Returns whether it ended.
    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(next) = self.step.next() {
            self.go_to(next, cx);
            return false;
        }
        mark_done();
        window.close_dialog(cx);
        true
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.step.previous() {
            self.go_to(previous, cx);
        }
    }

    /// Shows `step`, from the top of its choices.
    fn go_to(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step;
        self.hint = None;
        self.scroll
            .set_offset(vireo_ui::gpui::point(px(0.0), px(0.0)));
        cx.notify();
    }

    /// Ends the setup with what was chosen so far.
    fn skip(window: &mut Window, cx: &mut App) {
        mark_done();
        window.close_dialog(cx);
    }

    /// Shows the theme called `name` and keeps it for the next run.
    fn choose_theme(name: &str, cx: &mut App) {
        vireo_ui::select_theme(name, cx);
        if let Some(dir) = vireo_platform::config_dir()
            && let Err(err) = vireo_ui::save_theme(&dir, name)
        {
            tracing::debug!("cannot save the theme choice: {err}");
        }
    }

    fn set_toggle(&mut self, index: usize, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.apply_setting(
                TOGGLES[index].key,
                (TOGGLES[index].saved)(on),
                |settings| (TOGGLES[index].set)(settings, on),
                window,
                cx,
            );
        });
        cx.notify();
    }

    /// Points the line under the pills at preference `index` while the
    /// pointer is `over` it.
    fn point_at(&mut self, index: usize, over: bool, cx: &mut Context<Self>) {
        let hint = over.then_some(index);
        if self.hint != hint {
            self.hint = hint;
            cx.notify();
        }
    }

    fn set_position(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let (value, name, ..) = POSITIONS[position];
        workspace.update(cx, |workspace, cx| {
            workspace.apply_setting(
                "workbench.tab_position",
                json!(name),
                |settings| settings.workbench.tab_position = value,
                window,
                cx,
            );
        });
        cx.notify();
    }

    /// Shows the icon theme called `name` and keeps it in the settings.
    fn set_icon_theme(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.apply_setting(
                "workbench.icon_theme",
                json!(name),
                |settings| name.clone_into(&mut settings.workbench.icon_theme),
                window,
                cx,
            );
        });
        file_icons::choose_theme(name, cx);
        cx.notify();
    }
}

/// A pill that switches one preference: ringed and tinted with a check when
/// on, plain with the preference's icon when off.
fn pill(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (primary, muted, foreground) = (theme.primary, theme.muted_foreground, theme.foreground);
    let (border, hover, ring) = (theme.border, theme.foreground.opacity(0.05), theme.ring);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .h(zoomed(36.0))
        .pl(zoomed(13.0))
        .pr(zoomed(16.0))
        .rounded_full()
        .border_1()
        .text_size(zoomed(13.5))
        .cursor_pointer()
        .tab_index(0)
        .focus_ring(ring)
        .when(on, |el| {
            el.border_color(primary.opacity(0.65))
                .bg(primary.opacity(0.14))
                .text_color(foreground)
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!on, |el| {
            el.border_color(border)
                .text_color(muted)
                .hover(move |style| style.bg(hover).text_color(foreground))
        })
        .child(
            div()
                .flex_none()
                .text_color(if on { primary } else { muted })
                .child(Icon::new(if on { IconName::Check } else { icon }).with_size(zoomed(15.0))),
        )
        .child(label)
}

/// A name on the left and, on the right, the control that sets it.
fn setting_row(label: &'static str, control: impl IntoElement) -> Div {
    h_flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .text_size(zoomed(13.5))
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        )
        .child(control)
}

impl Onboarding {
    /// A picture of each theme, to choose by.
    fn render_themes(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = vireo_ui::active_theme_name(cx);
        let cards: Vec<_> = vireo_ui::theme_names(cx)
            .into_iter()
            .enumerate()
            .filter_map(|(index, (name, _))| {
                let theme = vireo_ui::theme_named(&name, cx)?;
                let chosen = active.as_deref() == Some(name.as_str());
                Some(
                    preview::card(("theme", index), &theme, chosen, cx)
                        .on_click(move |_, _, cx| Self::choose_theme(&name, cx)),
                )
            })
            .collect();
        let mut rows = Vec::new();
        let mut cards = cards.into_iter();
        while let Some(first) = cards.next() {
            rows.push(
                h_flex()
                    .gap_3()
                    .child(first)
                    .child(cards.next().map_or_else(
                        || div().flex_1().into_any_element(),
                        IntoElement::into_any_element,
                    )),
            );
        }
        v_flex().gap_3().children(rows)
    }

    /// The preferences as pills, with what the one in view does under them.
    fn render_pills(&self, settings: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let pills = TOGGLES.iter().enumerate().map(|(index, toggle)| {
            let on = (toggle.get)(settings);
            pill(("preference", index), toggle.icon, toggle.title, on, cx)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.point_at(index, *over, cx);
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.hint = Some(index);
                    this.set_toggle(index, !on, window, cx);
                }))
        });
        let hint = self.hint.map_or(DEFAULT_HINT, |index| TOGGLES[index].hint);
        v_flex()
            .gap_3()
            .child(h_flex().flex_wrap().gap_2().children(pills))
            .child(
                div()
                    .min_h(zoomed(20.0))
                    .text_size(zoomed(12.5))
                    .text_color(muted)
                    .child(hint),
            )
    }

    /// Where the tabs go, and which icon theme to use when there is a choice.
    fn render_exclusive(position: TabPosition, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.6);
        let positions = SegmentedControl::new(
            "onboarding-tabs",
            POSITIONS
                .iter()
                .map(|(_, _, label, icon)| Segment::new(*label).icon(*icon)),
        )
        .size(FieldSize::Large)
        .selected(
            POSITIONS
                .iter()
                .position(|(value, ..)| *value == position)
                .unwrap_or(0),
        )
        .on_select(cx.listener(|this, index: &usize, window, cx| {
            this.set_position(*index, window, cx);
        }));
        let icon_themes = vireo_ui::icon_theme_names(cx);
        let active = vireo_ui::active_icon_theme_name(cx);
        let selected = icon_themes
            .iter()
            .position(|name| active.as_deref() == Some(name.as_str()))
            .unwrap_or(0);
        let picked = icon_themes.clone();
        let icons = (icon_themes.len() > 1).then(|| {
            setting_row(
                "Icon theme",
                SegmentedControl::new(
                    "onboarding-icon-theme",
                    icon_themes.into_iter().map(Segment::new),
                )
                .size(FieldSize::Large)
                .selected(selected)
                .on_select(cx.listener(move |this, index: &usize, window, cx| {
                    this.set_icon_theme(&picked[*index], window, cx);
                })),
            )
        });
        v_flex()
            .gap_4()
            .pt_5()
            .border_t_1()
            .border_color(border)
            .child(setting_row("Tabs", positions))
            .children(icons)
    }

    fn render_preferences(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = settings::settings(cx);
        v_flex()
            .gap_5()
            .child(self.render_pills(&settings, cx))
            .child(Self::render_exclusive(settings.workbench.tab_position, cx))
    }

    /// One line of progress for each step, the Skip button, and the title.
    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let step = self.step;
        let theme = cx.theme();
        let (muted, primary) = (theme.muted_foreground, theme.primary);
        let progress = h_flex().gap_1p5().children(Step::ALL.iter().map(|other| {
            div().h(zoomed(3.0)).w(zoomed(28.0)).rounded_full().bg(
                if other.index() <= step.index() {
                    primary
                } else {
                    muted.opacity(0.25)
                },
            )
        }));
        v_flex()
            .px(px(INSET))
            .pt(px(INSET - 8.0))
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .mb(zoomed(26.0))
                    .child(progress)
                    .child(
                        Button::new("onboarding-skip", "Skip")
                            .kind(ButtonKind::Ghost)
                            .tooltip("Use the defaults; ask again from the Help menu")
                            .on_click(|_, window, cx| Self::skip(window, cx)),
                    ),
            )
            .child(
                div()
                    .text_size(zoomed(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(primary)
                    .child(step.eyebrow()),
            )
            .child(
                div()
                    .text_size(zoomed(30.0))
                    .line_height(zoomed(36.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(step.title()),
            )
            .child(
                div()
                    .text_size(zoomed(14.0))
                    .text_color(muted)
                    .child(step.subtitle()),
            )
    }

    /// Back on the left, Continue on the right.
    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let step = self.step;
        h_flex()
            .items_center()
            .justify_between()
            .px(px(INSET))
            .pt_6()
            .pb(px(INSET - 8.0))
            .child(div().when(step.previous().is_some(), |el| {
                el.child(
                    Button::new("onboarding-back", "Back")
                        .kind(ButtonKind::Ghost)
                        .size(FieldSize::Large)
                        .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                )
            }))
            .child(
                Button::new(
                    "onboarding-next",
                    if step.next().is_none() {
                        "Get started"
                    } else {
                        "Continue"
                    },
                )
                .kind(ButtonKind::Primary)
                .size(FieldSize::Large)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.advance(window, cx);
                })),
            )
    }
}

impl Render for Onboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (primary, radius) = (theme.primary, theme.radius_lg);
        let step = self.step;
        let body = match step {
            Step::Theme => Self::render_themes(cx).into_any_element(),
            Step::Preferences => self.render_preferences(cx).into_any_element(),
        };
        // The choices fade in and rise a little as the step changes.
        let body = div().child(body).with_animation(
            ("onboarding-step", step.index()),
            Animation::new(STEP_FADE).with_easing(ease_out_quint()),
            |el, progress| {
                el.relative()
                    .top(zoomed(10.0 * (1.0 - progress)))
                    .opacity(progress)
            },
        );
        // A short window scrolls the choices rather than cutting the card off.
        let room = (window.viewport_size().height.as_f32() / vireo_ui::zoom::factor()
            - CHROME_HEIGHT)
            .clamp(120.0, BODY_HEIGHT);
        v_flex()
            .relative()
            .w_full()
            .overflow_hidden()
            .rounded(radius)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(zoomed(200.0))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(primary.opacity(0.11), 0.0),
                        linear_color_stop(primary.opacity(0.0), 1.0),
                    )),
            )
            .child(self.render_header(cx))
            .child(
                div()
                    .id("onboarding-body")
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .max_h(zoomed(room))
                    .mx(px(INSET))
                    .mt(zoomed(24.0))
                    .child(body),
            )
            .child(self.render_footer(cx))
    }
}

impl Workspace {
    /// Whether this run starts the setup by itself: only the first.
    pub(super) fn is_first_run() -> bool {
        vireo_platform::config_dir().is_some_and(|dir| is_first_run(&dir))
    }

    /// Shows the setup once the window has its root to show dialogs in.
    pub(super) fn show_onboarding_soon(window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.open_onboarding(window, cx))
                .ok();
        });
    }

    pub(super) fn show_onboarding(
        &mut self,
        _: &ShowOnboarding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_onboarding(window, cx);
    }

    /// Opens the setup card over the window.
    fn open_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .onboarding
            .as_ref()
            .is_some_and(|open| open.upgrade().is_some())
        {
            return;
        }
        let workspace = cx.entity().downgrade();
        let onboarding: Entity<Onboarding> = cx.new(|_| Onboarding::new(workspace));
        self.onboarding = Some(onboarding.downgrade());
        let shown = onboarding.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let theme = cx.theme();
            let (surface, radius) = (theme.popover, theme.radius_lg);
            let (next, content) = (shown.clone(), shown.clone());
            dialog
                .w(zoomed(WIDTH))
                .p_0()
                .bg(surface)
                .rounded(radius)
                .centered()
                .close_button(false)
                .overlay_closable(false)
                .entrance(DialogEntrance::FadeSlide)
                .on_ok(move |_, window, cx| next.update(cx, |this, cx| this.advance(window, cx)))
                .on_cancel(|_, _, _| {
                    mark_done();
                    true
                })
                .content(move |card, _, _| card.child(content.clone()))
        });
    }

    /// Applies one setting at once and writes it to the settings file.
    pub(super) fn apply_setting(
        &mut self,
        key: &str,
        value: Value,
        change: impl Fn(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window's own, and the user's that the other windows start from.
        change(&mut self.window_settings);
        let mut settings = settings::settings(cx);
        change(&mut settings);
        cx.set_global(settings);
        self.apply_view_settings(window, cx);
        Self::save_setting(key, value, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::catalogue;

    #[test]
    fn a_new_configuration_folder_is_a_first_run() {
        let dir = tempfile::tempdir().expect("a directory");
        assert!(is_first_run(dir.path()));
    }

    #[test]
    fn a_folder_an_earlier_run_used_is_not() {
        for file in EARLIER_FILES.iter().chain(&[DONE_FILE]) {
            let dir = tempfile::tempdir().expect("a directory");
            std::fs::write(dir.path().join(file), "{}").expect("written");
            assert!(!is_first_run(dir.path()), "{file}");
        }
    }

    #[test]
    fn the_steps_follow_each_other_and_come_back() {
        assert_eq!(Step::Theme.previous(), None);
        assert_eq!(Step::Theme.next(), Some(Step::Preferences));
        assert_eq!(Step::Preferences.previous(), Some(Step::Theme));
        assert_eq!(Step::Preferences.next(), None);
    }

    #[test]
    fn every_step_says_what_it_asks() {
        for step in Step::ALL {
            assert_ne!(step.eyebrow(), "");
            assert_ne!(step.title(), "");
            assert!(step.subtitle().ends_with('.'), "{}", step.subtitle());
        }
    }

    #[test]
    fn every_preference_is_a_listed_setting_that_the_file_accepts() {
        for toggle in &TOGGLES {
            assert!(catalogue::spec(toggle.key).is_some(), "{}", toggle.key);
            for on in [true, false] {
                let mut settings = Settings::default();
                (toggle.set)(&mut settings, on);
                assert_eq!((toggle.get)(&settings), on, "{}", toggle.key);
                // What the file would hold reads back as the same choice.
                let mut document = settings::document::Document::default();
                document.set(
                    catalogue::spec(toggle.key).expect("listed"),
                    (toggle.saved)(on),
                );
                let read = Settings::parse(&document.to_text()).expect("the file is valid");
                assert_eq!((toggle.get)(&read), on, "{}", toggle.key);
            }
        }
    }

    #[test]
    fn every_preference_has_a_description_that_reads_as_a_sentence() {
        for toggle in &TOGGLES {
            assert!(toggle.hint.ends_with('.'), "{}", toggle.title);
        }
        assert!(DEFAULT_HINT.ends_with('.'));
    }

    #[test]
    fn the_tab_positions_are_the_settings_values() {
        assert!(catalogue::spec("workbench.tab_position").is_some());
        for (position, name, ..) in POSITIONS {
            let text = format!("{{ \"workbench\": {{ \"tab_position\": \"{name}\" }} }}");
            let read = Settings::parse(&text).expect("a valid file");
            assert_eq!(read.workbench.tab_position, position);
        }
    }
}
