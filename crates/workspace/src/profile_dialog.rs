//! The dialog of exporting, importing and resetting settings: what to
//! include, how to treat what is there, and what the change would be.
//!
//! It is the confirmation card of the interface with more in it, so it
//! looks and answers as that one does: [`ask`] opens it over the window and
//! resolves with what was chosen, or with nothing when it was cancelled.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use vireo_ui::confirm::Kind;
use vireo_ui::form::{Button, ButtonKind, CheckField, FieldSize, Segment, SegmentedControl};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};
use vireo_ui::popup_scrollbar;
use vireo_ui::surface;
use vireo_ui::zoom::zoomed;

use crate::profile::{
    Diff, ExtensionRef, Item, Kind as Change, Mode, Profile, Section, SectionDiff,
    diff as profile_diff,
};
use crate::settings::catalogue::{Scope, scope_of};

/// Width of the card.
const WIDTH: f32 = 660.0;

/// Room around the content of the card.
const INSET: f32 = 22.0;

/// Height from which the body of the card scrolls.
const BODY_MAX_HEIGHT: f32 = 440.0;

/// What the card takes besides its body: the heading, the buttons and the room above and below.
const CHROME_HEIGHT: f32 = 230.0;

/// Differences listed before the rest is counted. The settings that run a program are not among
/// them: those are always all listed.
const ITEMS_SHOWN: usize = 150;

/// Whether `item` sets something that makes Vireo run a program, such as the shell of the
/// terminal. A profile that sets one is a command, so it is shown whole and first, however many
/// other differences it has.
fn runs_a_program(item: &Item) -> bool {
    scope_of(&item.label) == Scope::Restricted
}

/// What the dialog is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Choose what goes into a profile file.
    Export,
    /// Choose what of a profile file to take, and see what it changes.
    Import,
    /// Choose what to put back to the defaults.
    Reset,
}

/// What the dialog is shown with.
pub(crate) struct Dialog {
    pub purpose: Purpose,
    /// The configuration as it is now.
    pub current: Profile,
    /// What would be written (export) or taken (import, reset).
    pub incoming: Profile,
    /// The extensions that are installed.
    pub installed: Vec<ExtensionRef>,
    /// What was odd about the file, which does not stop it being used.
    pub warnings: Vec<String>,
    /// Where the profile comes from, as a line under the title.
    pub origin: Option<String>,
}

/// What the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub sections: Vec<Section>,
    pub mode: Mode,
}

/// Opens the dialog over the window.
pub(crate) fn ask(window: &mut Window, cx: &mut App, dialog: Dialog) -> Task<Option<Outcome>> {
    let (sender, receiver) = oneshot::channel();
    let pending = Rc::new(Pending(RefCell::new(Some(sender))));
    let destructive = dialog.purpose == Purpose::Reset;
    let body = cx.new(|_| Body::new(dialog, pending.clone()));
    let on_ok = {
        let body = body.clone();
        move |_: &_, window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.accept(window, cx));
            // The card closes itself once there is an answer.
            false
        }
    };
    let on_cancel = {
        let pending = pending.clone();
        move |_: &_, _: &mut Window, _: &mut App| pending.send(None)
    };
    window.open_dialog(cx, move |dialog, _, cx| {
        let body = body.clone();
        surface::card(dialog, WIDTH, cx)
            .overlay_closable(!destructive)
            .on_ok(on_ok.clone())
            .on_cancel(on_cancel.clone())
            .content(move |content, _, _| content.child(body.clone()))
    });
    cx.spawn(async move |_| receiver.await.unwrap_or(None))
}

/// Where the answer goes, until it was given.
struct Pending(RefCell<Option<oneshot::Sender<Option<Outcome>>>>);

impl Pending {
    /// Delivers `answer`; whether it was the first, so that a button and a
    /// key pressed together answer once.
    fn send(&self, answer: Option<Outcome>) -> bool {
        let Some(sender) = self.0.borrow_mut().take() else {
            return false;
        };
        let _ = sender.send(answer);
        true
    }
}

/// The card: what is ticked, how a profile is treated, and the scroll
/// position.
struct Body {
    dialog: Dialog,
    pending: Rc<Pending>,
    selected: Vec<Section>,
    mode: Mode,
    scroll: ScrollHandle,
}

impl Body {
    fn new(dialog: Dialog, pending: Rc<Pending>) -> Self {
        let mode = if dialog.purpose == Purpose::Reset {
            Mode::Replace
        } else {
            Mode::Merge
        };
        let selected = Section::ALL
            .into_iter()
            .filter(|section| dialog.incoming.has(*section))
            .filter(|section| match dialog.purpose {
                Purpose::Export => section.exported_by_default(),
                Purpose::Import | Purpose::Reset => section.applies(),
            })
            .collect();
        Self {
            dialog,
            pending,
            selected,
            mode,
            scroll: ScrollHandle::new(),
        }
    }

    /// What taking the chosen sections would change.
    fn diff(&self) -> Diff {
        profile_diff(
            &self.dialog.current,
            &self.dialog.incoming,
            self.mode,
            &self.selected,
            &self.dialog.installed,
        )
    }

    /// How many things taking `section` alone would change.
    fn changes_in(&self, section: Section) -> usize {
        profile_diff(
            &self.dialog.current,
            &self.dialog.incoming,
            self.mode,
            &[section],
            &self.dialog.installed,
        )
        .of(section)
        .map_or(0, SectionDiff::count)
    }

    /// The sections the dialog offers, in order.
    fn offered(&self) -> Vec<Section> {
        Section::ALL
            .into_iter()
            .filter(|section| self.dialog.incoming.has(*section))
            .filter(|section| self.dialog.purpose == Purpose::Export || section.applies())
            .collect()
    }

    fn can_accept(&self) -> bool {
        match self.dialog.purpose {
            Purpose::Export => !self.selected.is_empty(),
            Purpose::Import | Purpose::Reset => !self.diff().is_empty(),
        }
    }

    /// Answers with what is chosen and closes the card, when there is
    /// something to do.
    fn accept(&self, window: &mut Window, cx: &mut App) {
        if !self.can_accept() {
            return;
        }
        let outcome = Outcome {
            sections: self.selected.clone(),
            mode: self.mode,
        };
        if self.pending.send(Some(outcome)) {
            window.close_dialog(cx);
        }
    }

    fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.pending.send(None) {
            window.close_dialog(cx);
        }
    }

    fn toggle(&mut self, section: Section, on: bool, cx: &mut Context<Self>) {
        self.selected.retain(|chosen| *chosen != section);
        if on {
            self.selected.push(section);
            self.selected.sort();
        }
        cx.notify();
    }

    fn heading(&self) -> (&'static str, String) {
        match self.dialog.purpose {
            Purpose::Export => (
                "Export Settings",
                "Choose what goes into the profile file. Import it in another Vireo to get the same setup."
                    .to_owned(),
            ),
            Purpose::Import => (
                "Import Settings",
                self.dialog
                    .origin
                    .clone()
                    .unwrap_or_else(|| "Review what the profile changes before it is applied.".to_owned()),
            ),
            Purpose::Reset => (
                "Reset Settings to Default",
                "Brings the parts you choose back to what a fresh install has.".to_owned(),
            ),
        }
    }

    // --- Rendering ---------------------------------------------------------

    fn header(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (title, message) = self.heading();
        let kind = if self.dialog.purpose == Purpose::Reset {
            Kind::Danger
        } else {
            Kind::Info
        };
        h_flex()
            .items_start()
            .gap_4()
            .px(zoomed(INSET))
            .pt(zoomed(INSET))
            .pb_3()
            .child(kind.badge(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_size(zoomed(15.0))
                            .line_height(zoomed(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(zoomed(13.0))
                            .line_height(zoomed(19.0))
                            .text_color(theme.muted_foreground)
                            .child(message),
                    ),
            )
            .into_any_element()
    }

    /// One part of the configuration with its box.
    fn section_row(&self, section: Section, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let checked = self.selected.contains(&section);
        let detail = match self.dialog.purpose {
            Purpose::Export => self.dialog.incoming.describe(section),
            Purpose::Import | Purpose::Reset => match self.changes_in(section) {
                0 => "No changes".to_owned(),
                1 => "1 change".to_owned(),
                count => format!("{count} changes"),
            },
        };
        h_flex()
            .items_start()
            .gap_3()
            .px_3()
            .py_2()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        CheckField::new(("profile-section", section as usize), checked)
                            .label(section.title())
                            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                this.toggle(section, *on, cx);
                            })),
                    )
                    .child(
                        div()
                            .pl(zoomed(24.0))
                            .text_size(zoomed(12.0))
                            .text_color(theme.muted_foreground)
                            .child(section.summary()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .pt(px(1.0))
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(detail),
            )
            .into_any_element()
    }

    /// The parts on offer, in a card with a hairline between each two.
    fn sections(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut card = v_flex()
            .w_full()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.03));
        for (index, section) in self.offered().into_iter().enumerate() {
            if index > 0 {
                card = card.child(div().h(zoomed(1.0)).mx_3().bg(theme.border.opacity(0.6)));
            }
            card = card.child(self.section_row(section, cx));
        }
        card.into_any_element()
    }

    /// The choice of how an import treats what is there.
    fn mode_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = usize::from(self.mode == Mode::Replace);
        let explanation = match self.mode {
            Mode::Merge => "Adds and changes what the profile has. Everything else of yours stays.",
            Mode::Replace => {
                "Makes the chosen parts exactly as the profile has them. What it lacks is removed."
            }
        };
        v_flex()
            .gap_1p5()
            .child(
                SegmentedControl::new(
                    "profile-mode",
                    [
                        Segment::new("Merge into mine"),
                        Segment::new("Replace mine"),
                    ],
                )
                .selected(selected)
                .size(FieldSize::Medium)
                .on_select(cx.listener(|this, index: &usize, _, cx| {
                    this.mode = if *index == 0 {
                        Mode::Merge
                    } else {
                        Mode::Replace
                    };
                    cx.notify();
                })),
            )
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(explanation),
            )
            .into_any_element()
    }

    /// A box that says something about the file, in a tone.
    fn notice(icon: Lucide, tone: Hsla, lines: &[String], theme: &Theme) -> AnyElement {
        v_flex()
            .gap_1()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(tone.opacity(0.4))
            .bg(tone.opacity(0.09))
            .children(lines.iter().take(6).map(|line| {
                h_flex()
                    .items_start()
                    .gap_2()
                    .text_size(zoomed(12.0))
                    .line_height(zoomed(17.0))
                    .text_color(theme.foreground.opacity(0.9))
                    .child(
                        div()
                            .flex_none()
                            .pt(px(1.0))
                            .child(Icon::new(icon).size(zoomed(13.0)).text_color(tone)),
                    )
                    .child(div().flex_1().min_w_0().child(line.clone()))
            }))
            .when(lines.len() > 6, |el| {
                el.child(
                    div()
                        .pl(zoomed(21.0))
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child(format!("and {} more", lines.len() - 6)),
                )
            })
            .into_any_element()
    }

    /// The settings that make Vireo run a program, which come before every other difference.
    fn programs(programs: &[&Item], theme: &Theme) -> AnyElement {
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(zoomed(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.warning)
                    .child("Programs this profile makes Vireo run"),
            )
            .children(programs.iter().map(|item| change_row(item, theme)))
            .into_any_element()
    }

    /// What the chosen parts would change, grouped by part.
    fn preview(diff: &Diff, theme: &Theme) -> AnyElement {
        let [added, changed, removed] = diff.totals();
        let programs: Vec<&Item> = diff
            .sections
            .iter()
            .flat_map(|section| &section.groups)
            .flat_map(|group| &group.items)
            .filter(|item| runs_a_program(item))
            .collect();
        let mut shown = 0;
        let mut body = v_flex().gap_3();
        if !programs.is_empty() {
            body = body.child(Self::programs(&programs, theme));
        }
        for section in &diff.sections {
            let mut group_list = v_flex().gap_2();
            for group in &section.groups {
                let mut rows = v_flex();
                for item in group.items.iter().filter(|item| !runs_a_program(item)) {
                    if shown >= ITEMS_SHOWN {
                        break;
                    }
                    shown += 1;
                    rows = rows.child(change_row(item, theme));
                }
                group_list = group_list.child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(zoomed(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(group.title.clone()),
                        )
                        .child(rows),
                );
            }
            body = body.child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(zoomed(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(format!(
                                "{} \u{b7} {}",
                                section.section.title(),
                                section.count()
                            )),
                    )
                    .child(group_list),
            );
        }
        let total = added + changed + removed;
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(
                        div()
                            .text_color(theme.success)
                            .child(format!("{added} added")),
                    )
                    .child(
                        div()
                            .text_color(theme.warning)
                            .child(format!("{changed} changed")),
                    )
                    .child(
                        div()
                            .text_color(theme.danger)
                            .child(format!("{removed} removed")),
                    ),
            )
            .child(
                div()
                    .p_3()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.foreground.opacity(0.03))
                    .child(body)
                    .when(total > shown + programs.len(), |el| {
                        el.child(
                            div()
                                .pt_2()
                                .text_size(zoomed(12.0))
                                .text_color(theme.muted_foreground)
                                .child(format!("and {} more", total - shown - programs.len())),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The body, which scrolls from `BODY_MAX_HEIGHT` or from what `window` has room for, as a
    /// zoomed card is taller than a small window.
    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let importing = self.dialog.purpose != Purpose::Export;
        let diff = self.diff();
        let nothing = importing && diff.is_empty();
        let content = v_flex()
            .id("profile-body")
            .max_h(zoomed(BODY_MAX_HEIGHT).min(window.viewport_size().height - zoomed(CHROME_HEIGHT)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_3()
            .px(zoomed(INSET))
            .pb_4()
            .when(self.dialog.purpose == Purpose::Import, |el| {
                el.child(self.mode_control(cx))
            })
            .children(
                (!self.dialog.warnings.is_empty()).then(|| {
                    Self::notice(Lucide::TriangleAlert, theme.warning, &self.dialog.warnings, &theme)
                }),
            )
            .child(self.sections(cx))
            .children(
                (!diff.notes.is_empty())
                    .then(|| Self::notice(Lucide::Info, theme.info, &diff.notes, &theme)),
            )
            .when(importing && !nothing, |el| el.child(Self::preview(&diff, &theme)))
            .when(nothing, |el| {
                el.child(
                    div()
                        .py_2()
                        .text_size(zoomed(12.5))
                        .text_color(theme.muted_foreground)
                        .child("Nothing would change: what is chosen is already as the profile has it."),
                )
            });
        div()
            .relative()
            .child(content)
            .child(popup_scrollbar("profile-body-bar", &self.scroll))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let radius = theme.radius_lg;
        let [added, changed, removed] = self.diff().totals();
        let total = added + changed + removed;
        let (label, kind) = match self.dialog.purpose {
            Purpose::Export => ("Export\u{2026}".to_owned(), ButtonKind::Primary),
            Purpose::Import => (
                match total {
                    0 => "Import".to_owned(),
                    1 => "Import 1 change".to_owned(),
                    count => format!("Import {count} changes"),
                },
                ButtonKind::Primary,
            ),
            Purpose::Reset => ("Reset".to_owned(), ButtonKind::Danger),
        };
        let note = match self.dialog.purpose {
            Purpose::Export => "Extensions are listed by id and version only.",
            Purpose::Import | Purpose::Reset => {
                "Your configuration is backed up first, and you can undo this."
            }
        };
        h_flex()
            .px(zoomed(INSET))
            .py_3p5()
            .gap_3()
            .justify_between()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.035))
            .rounded_b(radius)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(note),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("profile-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .size(FieldSize::Large)
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                    )
                    .child(
                        Button::new("profile-accept", label)
                            .kind(kind)
                            .size(FieldSize::Large)
                            .disabled(!self.can_accept())
                            .on_click(cx.listener(|this, _, window, cx| this.accept(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

/// One difference: how it changes, what it is and its values.
fn change_row(item: &Item, theme: &Theme) -> impl IntoElement {
    let (mark, tone) = match item.kind {
        Change::Added => ("+", theme.success),
        Change::Changed => ("~", theme.warning),
        Change::Removed => ("\u{2212}", theme.danger),
    };
    let values = match (&item.before, &item.after) {
        (Some(before), Some(after)) => Some(format!("{before}  \u{2192}  {after}")),
        (None, Some(after)) => Some(after.clone()),
        (Some(before), None) => Some(before.clone()),
        (None, None) => None,
    };
    h_flex()
        .items_baseline()
        .gap_2()
        .py(px(1.0))
        .child(
            div()
                .flex_none()
                .w(zoomed(12.0))
                .font_family(theme.mono_font_family.clone())
                .text_size(zoomed(12.0))
                .font_weight(FontWeight::BOLD)
                .text_color(tone)
                .child(mark),
        )
        .child(
            div()
                .min_w_0()
                .font_family(theme.mono_font_family.clone())
                .text_size(zoomed(12.0))
                .text_color(theme.foreground)
                .child(item.label.clone()),
        )
        .children(values.map(|values| {
            // Wrapped rather than cut: a value is only reviewed when all of it can be read.
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme.mono_font_family.clone())
                .text_size(zoomed(11.5))
                .text_color(theme.muted_foreground)
                .child(values)
        }))
}

impl Render for Body {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(self.header(cx))
            .child(self.body(window, cx))
            .child(self.footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Item {
        Item {
            kind: Change::Added,
            label: label.to_owned(),
            before: None,
            after: Some("\"x\"".to_owned()),
        }
    }

    #[test]
    fn the_settings_that_run_a_program_are_told_apart() {
        assert!(runs_a_program(&item("terminal.shell")));
        assert!(runs_a_program(&item("terminal.shell_args")));
        assert!(runs_a_program(&item("format.prefer_project_tool")));
        assert!(!runs_a_program(&item("editor.tab_size")));
        assert!(!runs_a_program(&item("aaa.unknown")));
    }
}
