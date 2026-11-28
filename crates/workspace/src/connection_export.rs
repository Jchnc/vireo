//! The card that exports connections to a `.vireo-remote` file: which ones, and whether their
//! passwords and key passphrases go along, which takes a passphrase of the file's own.
//!
//! [`ask`] opens it over the window and resolves with what was chosen, or with nothing when it was
//! cancelled. Writing the file is the caller's: the card only decides what goes into it.

use std::collections::HashSet;
use std::rc::Rc;

use vireo_remote::Connection;
use vireo_remote::exchange::{MIN_PASSPHRASE, Strength};
use vireo_ui::form::{Button, ButtonKind, CheckField, FieldSize, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
};
use vireo_ui::popup_scrollbar;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;
use zeroize::Zeroizing;

use crate::card::{self, Answer, INSET};
use crate::connections;
use crate::secret_field;

/// Width of the card.
const WIDTH: f32 = 560.0;

/// Height from which the list of connections scrolls.
const LIST_MAX_HEIGHT: f32 = 210.0;

/// Width of one step of the meter of a passphrase's strength.
const STEP_WIDTH: f32 = 30.0;

/// What the card is opened with.
pub(crate) struct Form {
    /// Every connection that is saved.
    pub connections: Vec<Connection>,
    /// The ids ticked to begin with; all of them when this is empty.
    pub chosen: Vec<String>,
}

/// What was chosen.
pub(crate) struct Outcome {
    /// The ids of the connections to export, in the order they are saved.
    pub ids: Vec<String>,
    /// The passphrase to seal their passwords with, when they are to go along.
    pub passphrase: Option<Zeroizing<String>>,
}

/// Opens the card over the window.
pub(crate) fn ask(window: &mut Window, cx: &mut App, form: Form) -> Task<Option<Outcome>> {
    let (answer, receiver) = Answer::channel();
    let body = cx.new(|cx| Body::new(form, answer.clone(), window, cx));
    let accept = {
        let body = body.clone();
        move |window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.export(window, cx));
        }
    };
    let cancel = {
        let body = body.clone();
        move |window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.dismiss(window, cx))
        }
    };
    card::open(window, cx, WIDTH, &body, accept, cancel);
    cx.spawn(async move |_| receiver.await.unwrap_or(None))
}

/// The connections of one group, as they are listed.
struct Group {
    /// The group's name; empty for what is in none.
    name: String,
    /// The positions of its connections in the list of the card.
    members: Vec<usize>,
}

struct Body {
    connections: Vec<Connection>,
    groups: Vec<Group>,
    chosen: HashSet<String>,
    /// Which connections the keychain holds a secret for, once it was looked at.
    kept: Option<HashSet<String>>,
    with_secrets: bool,
    passphrase: Entity<InputState>,
    again: Entity<InputState>,
    answer: Rc<Answer<Outcome>>,
    scroll: ScrollHandle,
    list: ScrollHandle,
    _typing: [Subscription; 2],
}

impl Body {
    fn new(
        form: Form,
        answer: Rc<Answer<Outcome>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chosen: HashSet<String> = if form.chosen.is_empty() {
            form.connections.iter().map(|c| c.id.clone()).collect()
        } else {
            form.chosen.into_iter().collect()
        };
        let passphrase = secret_field::new("A passphrase for this file", window, cx);
        let again = secret_field::new("The same passphrase again", window, cx);
        let typing = [&passphrase, &again].map(|input| {
            cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
        });
        let body = Self {
            groups: groups_of(&form.connections),
            connections: form.connections,
            chosen,
            kept: None,
            with_secrets: false,
            passphrase,
            again,
            answer,
            scroll: ScrollHandle::new(),
            list: ScrollHandle::new(),
            _typing: typing,
        };
        body.look_in_keychain(cx);
        body
    }

    /// Finds out which connections have a secret in the keychain, without holding up the card.
    fn look_in_keychain(&self, cx: &mut Context<Self>) {
        let wanted: Vec<Connection> = self.connections.clone();
        cx.spawn(async move |this, cx| {
            let kept = cx
                .background_spawn(async move {
                    let vault = connections::vault();
                    wanted
                        .iter()
                        .filter(|connection| {
                            vireo_remote::Secret::of(&connection.auth)
                                .is_some_and(|kind| vault.has(&connection.id, kind))
                        })
                        .map(|connection| connection.id.clone())
                        .collect::<HashSet<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.kept = Some(kept);
                cx.notify();
            });
        })
        .detach();
    }

    /// The strength of the passphrase typed.
    fn strength(&self, cx: &App) -> Strength {
        Strength::of(&secret_field::typed(&self.passphrase, cx))
    }

    /// Whether a secret of the connections chosen is saved, which is what there is to include;
    /// true while the keychain is still being looked at.
    fn has_secrets(&self) -> bool {
        self.kept
            .as_ref()
            .is_none_or(|kept| self.chosen.iter().any(|id| kept.contains(id)))
    }

    /// Whether the secrets go into the file: asked for, and there are some.
    fn including(&self) -> bool {
        self.with_secrets && self.has_secrets()
    }

    /// Why the card cannot export yet, in a few words; `None` when it can.
    fn problem(&self, cx: &App) -> Option<&'static str> {
        if self.chosen.is_empty() {
            return Some("Choose at least one connection.");
        }
        if !self.including() {
            return None;
        }
        let typed = secret_field::typed(&self.passphrase, cx);
        if !Strength::of(&typed).is_allowed() {
            return Some("The passphrase needs at least 8 characters.");
        }
        (typed != secret_field::typed(&self.again, cx)).then_some("The two passphrases differ.")
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.problem(cx).is_some() {
            return;
        }
        let ids = self
            .connections
            .iter()
            .filter(|connection| self.chosen.contains(&connection.id))
            .map(|connection| connection.id.clone())
            .collect();
        let passphrase = self
            .including()
            .then(|| secret_field::typed(&self.passphrase, cx));
        self.wipe(window, cx);
        if self.answer.send(Some(Outcome { ids, passphrase })) {
            vireo_ui::gpui::component::WindowExt::close_dialog(window, cx);
        }
    }

    /// Gives up: what was typed is forgotten, and the answer is nothing. Whether the card may
    /// close, which it may unless it answered already.
    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.wipe(window, cx);
        self.answer.send(None)
    }

    fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.dismiss(window, cx) {
            vireo_ui::gpui::component::WindowExt::close_dialog(window, cx);
        }
    }

    /// Forgets the passphrase and its repetition.
    fn wipe(&self, window: &mut Window, cx: &mut App) {
        secret_field::wipe(&[&self.passphrase, &self.again], window, cx);
    }

    fn set_all(&mut self, on: bool, cx: &mut Context<Self>) {
        self.chosen = if on {
            self.connections.iter().map(|c| c.id.clone()).collect()
        } else {
            HashSet::new()
        };
        cx.notify();
    }

    fn set_group(&mut self, group: usize, on: bool, cx: &mut Context<Self>) {
        for &member in &self.groups[group].members {
            let id = self.connections[member].id.clone();
            if on {
                self.chosen.insert(id);
            } else {
                self.chosen.remove(&id);
            }
        }
        cx.notify();
    }

    // --- Rendering ---------------------------------------------------------

    /// The row of one connection: a box to tick, its name and where it is.
    fn row(&self, at: usize, indent: bool, cx: &mut Context<Self>) -> AnyElement {
        let connection = &self.connections[at];
        let theme = cx.theme().clone();
        let id = connection.id.clone();
        let saved = self.kept.as_ref().is_some_and(|kept| kept.contains(&id));
        h_flex()
            .gap_2()
            .items_center()
            .h(zoomed(26.0))
            .when(indent, |row| row.pl(zoomed(22.0)))
            .child(
                div().flex_1().min_w_0().child(
                    CheckField::new(("export-row", at), self.chosen.contains(&id))
                        .label(connection.name.clone())
                        .on_change(cx.listener(move |this, on: &bool, _, cx| {
                            if *on {
                                this.chosen.insert(id.clone());
                            } else {
                                this.chosen.remove(&id);
                            }
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(connection.address()),
            )
            .when(saved && self.including(), |row| {
                row.child(Tipped::new(
                    ("export-secret", at),
                    Tip::new("Its saved secret goes into the file"),
                    div().id(("export-key", at)).child(
                        Icon::new(IconName::KeyRound)
                            .size(zoomed(12.0))
                            .text_color(theme.warning),
                    ),
                ))
            })
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let headed = self.groups.len() > 1 || self.groups.iter().any(|g| !g.name.is_empty());
        let mut rows = v_flex().gap_0p5();
        for (at, group) in self.groups.iter().enumerate() {
            if headed {
                let on = group
                    .members
                    .iter()
                    .all(|&member| self.chosen.contains(&self.connections[member].id));
                let title = if group.name.is_empty() {
                    "Other".to_owned()
                } else {
                    group.name.clone()
                };
                rows = rows.child(
                    h_flex().h(zoomed(26.0)).items_center().child(
                        CheckField::new(("export-group", at), on)
                            .label(title)
                            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                this.set_group(at, *on, cx);
                            })),
                    ),
                );
            }
            for &member in &group.members {
                rows = rows.child(self.row(member, headed, cx));
            }
        }
        let bounded = div()
            .id("export-list")
            .max_h(zoomed(LIST_MAX_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.list)
            .pl_2()
            .pr_3()
            .py_1p5()
            .child(rows);
        div()
            .relative()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(bounded)
            .child(popup_scrollbar("export-list-bar", &self.list))
            .into_any_element()
    }

    fn picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let link = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .cursor_pointer()
                .text_size(zoomed(12.0))
                .text_color(theme.muted_foreground)
                .hover(|style| style.text_color(theme.foreground))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_all(on, cx)))
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(zoomed(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child("Connections"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(link("export-all", "All", true, cx))
                            .child(link("export-none", "None", false, cx)),
                    ),
            )
            .child(self.list(cx))
            .into_any_element()
    }

    /// What the file holds, and what it does not, in the tone the choice calls for.
    fn contents_note(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        if self.including() {
            card::finding(
                IconName::ShieldAlert,
                theme.warning,
                "Passwords and key passphrases are encrypted with the passphrase below, and \
                 cannot be recovered without it. The rest (hosts, users, key file paths, notes) \
                 stays readable. Anyone who has the file and the passphrase can sign in as you, \
                 so keep both private.",
                cx,
            )
        } else {
            card::finding(
                IconName::ShieldCheck,
                theme.success,
                "The file lists hosts, users, key file paths and notes in plain text. Passwords \
                 and key passphrases are not in it; they stay in your keychain.",
                cx,
            )
        }
    }

    /// The meter under the passphrase: how well it holds up, in four steps.
    fn meter(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let strength = self.strength(cx);
        let color = match strength {
            Strength::TooShort | Strength::Weak => theme.danger,
            Strength::Fair => theme.warning,
            Strength::Good | Strength::Strong => theme.success,
        };
        let typed = !secret_field::typed(&self.passphrase, cx).is_empty();
        let steps = (0..4).map(|step| {
            div()
                .w(zoomed(STEP_WIDTH))
                .h(zoomed(3.0))
                .rounded_full()
                .bg(if typed && step < strength.steps() {
                    color
                } else {
                    theme.border
                })
        });
        let word = if typed {
            strength.label().to_owned()
        } else {
            format!("At least {MIN_PASSPHRASE} characters")
        };
        let advice = typed.then(|| strength.advice()).flatten();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(h_flex().gap_1().children(steps))
                    .child(
                        div()
                            .text_size(zoomed(12.0))
                            .text_color(if typed { color } else { theme.muted_foreground })
                            .child(word),
                    ),
            )
            .children(advice.map(|advice| {
                div()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(advice)
            }))
            .into_any_element()
    }

    fn secrets_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let count = self
            .kept
            .as_ref()
            .map(|kept| self.chosen.iter().filter(|id| kept.contains(*id)).count());
        let help: SharedString = match count {
            None => "Looking in your keychain…".into(),
            Some(0) => "None of the connections chosen has a password or passphrase saved.".into(),
            Some(1) => "1 of the connections chosen has a secret saved.".into(),
            Some(n) => format!("{n} of the connections chosen have a secret saved.").into(),
        };
        let mut section = v_flex().gap_2p5().child(
            v_flex()
                .gap_0p5()
                .child(
                    CheckField::new("export-secrets", self.including())
                        .label("Include passwords and key passphrases")
                        .disabled(!self.has_secrets())
                        .on_change(cx.listener(|this, on: &bool, window, cx| {
                            this.with_secrets = *on;
                            if *on {
                                let first = this.passphrase.focus_handle(cx);
                                window.focus(&first, cx);
                            } else {
                                // The fields go out of sight, and what they hold with them.
                                this.wipe(window, cx);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .pl(zoomed(24.0))
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child(help),
                ),
        );
        if self.including() {
            let mismatch = {
                let again = secret_field::typed(&self.again, cx);
                (!again.is_empty() && again != secret_field::typed(&self.passphrase, cx))
                    .then_some("The two passphrases differ.")
            };
            section = section
                .child(card::labeled(
                    "Passphrase for the file",
                    None,
                    TextField::new("export-passphrase", &self.passphrase).size(FieldSize::Medium),
                    cx,
                ))
                .child(self.meter(cx))
                .child(card::labeled(
                    "Repeat the passphrase",
                    None,
                    TextField::new("export-again", &self.again)
                        .size(FieldSize::Medium)
                        .error(mismatch),
                    cx,
                ));
        }
        section.into_any_element()
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let content = v_flex()
            .id("export-body")
            .max_h(zoomed(560.0).min(window.viewport_size().height - zoomed(190.0)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_4()
            .px(zoomed(INSET))
            .pb_4()
            .child(self.picker(cx))
            .child(self.secrets_section(cx))
            .child(self.contents_note(cx));
        div()
            .relative()
            .child(content)
            .child(popup_scrollbar("export-body-bar", &self.scroll))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let problem = self.problem(cx);
        let note = problem.map_or_else(
            || match self.chosen.len() {
                1 => "1 connection will be exported.".to_owned(),
                n => format!("{n} connections will be exported."),
            },
            str::to_owned,
        );
        let buttons = h_flex()
            .gap_2()
            .child(
                Button::new("export-cancel", "Cancel")
                    .size(FieldSize::Large)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
            )
            .child(
                Button::new("export-go", "Export…")
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Large)
                    .icon(IconName::FileDown)
                    .disabled(problem.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
            );
        card::footer(note, buttons, cx)
    }
}

/// The connections gathered by group, the groups by name and what is in none last.
fn groups_of(connections: &[Connection]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (at, connection) in connections.iter().enumerate() {
        match groups
            .iter_mut()
            .find(|group| group.name.eq_ignore_ascii_case(&connection.group))
        {
            Some(group) => group.members.push(at),
            None => groups.push(Group {
                name: connection.group.clone(),
                members: vec![at],
            }),
        }
    }
    groups.sort_by_key(|group| (group.name.is_empty(), group.name.to_lowercase()));
    for group in &mut groups {
        group
            .members
            .sort_by_key(|&member| connections[member].name.to_lowercase());
    }
    groups
}

impl Render for Body {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(card::header(
                "Export Connections",
                "Save machines to a .vireo-remote file, to keep them or to open them in another Vireo.",
                cx,
            ))
            .child(self.body(window, cx))
            .child(self.footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(name: &str, group: &str) -> Connection {
        Connection {
            id: name.to_lowercase(),
            name: name.into(),
            group: group.into(),
            ..Connection::default()
        }
    }

    #[test]
    fn connections_are_listed_by_group_with_what_is_in_none_last() {
        let all = [
            connection("Zeta", ""),
            connection("Web", "work"),
            connection("Api", "Work"),
            connection("Nas", "Home"),
        ];
        let groups = groups_of(&all);
        let names: Vec<_> = groups.iter().map(|group| group.name.as_str()).collect();
        assert_eq!(names, ["Home", "work", ""]);
        // The members of a group are by name.
        assert_eq!(
            groups[1].members,
            [1, 2].iter().rev().copied().collect::<Vec<_>>()
        );
        assert_eq!(groups[2].members, [0]);
    }
}
