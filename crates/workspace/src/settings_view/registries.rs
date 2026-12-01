//! The registries of the Extension Gallery as a list: each address with what it offers, found by
//! looking at it, in the order Browse prefers them, and a field to add one that is checked as it
//! is typed. The setting keeps them as one text, which is what this edits.

use std::collections::HashMap;
use std::time::Duration;

use vireo_gallery::{Location, Probe, join_list, parse_list};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};
use vireo_ui::list::ListRow;
use vireo_ui::zoom::zoomed;

use crate::extensions::gallery::probe_address;

/// How long the typing has to rest before the address is looked at.
const TYPING_PAUSE: Duration = Duration::from_millis(450);

/// How old a look at a registry in the list may be before it is made again.
const LIST_FRESH: Duration = Duration::from_secs(3600);

/// What the list tells the page.
pub(super) enum RegistriesEvent {
    /// The list changed; this is the text the setting keeps it as.
    Changed(String),
}

/// What looking at a registry found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Standing {
    Checking,
    Reachable(Probe),
    Failed(String),
}

/// What is typed in the field, judged before anything is fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Judged {
    /// Nothing, or only spaces.
    Empty,
    /// Not an address that can be added, and why.
    Refused(String),
    /// An address that can be added.
    Fine(String),
}

/// Whether `text` can be added to `list`: one address, readable as a link or a path, that is not
/// in the list yet.
pub(super) fn judge(text: &str, list: &[String]) -> Judged {
    let text = text.trim();
    if text.is_empty() {
        return Judged::Empty;
    }
    if text.contains([';', '\n']) {
        return Judged::Refused("Add one address at a time.".to_owned());
    }
    let location = match Location::parse(text) {
        Ok(location) => location,
        Err(error) => return Judged::Refused(error.to_string()),
    };
    if list
        .iter()
        .any(|known| Location::parse(known).is_ok_and(|known| known == location))
    {
        return Judged::Refused("It is in the list already.".to_owned());
    }
    Judged::Fine(text.to_owned())
}

/// The list of registries of the gallery.
pub(crate) struct RegistriesEditor {
    /// The addresses, in the order the setting has them.
    list: Vec<String>,
    /// What was found of each address.
    standing: HashMap<String, Standing>,
    input: Entity<InputState>,
    /// What looking at the address that is typed found; it is of the address it names.
    candidate: Option<(String, Standing)>,
    /// Waits for the typing to rest, then looks at the address.
    looking: Task<()>,
    _typing: Subscription,
}

impl EventEmitter<RegistriesEvent> for RegistriesEditor {}

impl RegistriesEditor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://example.org/index.json, or a folder")
        });
        let typing =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.typed(cx),
                    InputEvent::PressEnter { .. } => this.add(window, cx),
                    _ => {}
                },
            );
        Self {
            list: Vec::new(),
            standing: HashMap::new(),
            input,
            candidate: None,
            looking: Task::ready(()),
            _typing: typing,
        }
    }

    /// Takes in the text the setting has, which changes when the file does. The registries that
    /// were not looked at are looked at.
    pub(super) fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let wanted: Vec<String> = parse_list(text)
            .into_iter()
            .map(|(address, _)| address)
            .collect();
        if wanted == self.list {
            return;
        }
        self.list = wanted;
        self.standing
            .retain(|address, _| self.list.contains(address));
        self.look_at_the_list(cx);
        cx.notify();
    }

    /// Looks at each registry of the list that has not been looked at. Registries are fetched
    /// away from the interface thread, from the copy kept an hour at most.
    fn look_at_the_list(&mut self, cx: &mut Context<Self>) {
        let unseen: Vec<String> = self
            .list
            .iter()
            .filter(|address| !self.standing.contains_key(*address))
            .cloned()
            .collect();
        for address in unseen {
            self.standing.insert(address.clone(), Standing::Checking);
            cx.spawn(async move |this, cx| {
                let asked = address.clone();
                let found = cx
                    .background_spawn(async move { probe_address(&asked, LIST_FRESH) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(slot) = this.standing.get_mut(&address) {
                        *slot = found.into();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The field changed: the address is judged now and, once the typing rests, looked at.
    fn typed(&mut self, cx: &mut Context<Self>) {
        self.candidate = None;
        let text = self.input.read(cx).value().to_string();
        if let Judged::Fine(address) = judge(&text, &self.list) {
            self.candidate = Some((address.clone(), Standing::Checking));
            self.looking = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPING_PAUSE).await;
                let asked = address.clone();
                let found = cx
                    .background_spawn(async move { probe_address(&asked, Duration::ZERO) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this
                        .candidate
                        .as_ref()
                        .is_some_and(|(typed, _)| *typed == address)
                    {
                        this.candidate = Some((address, found.into()));
                        cx.notify();
                    }
                });
            });
        } else {
            self.looking = Task::ready(());
        }
        cx.notify();
    }

    /// Adds the address that is typed to the end of the list.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let Judged::Fine(address) = judge(&text, &self.list) else {
            return;
        };
        if let Some((typed, standing)) = self.candidate.take()
            && typed == address
        {
            self.standing.insert(address.clone(), standing);
        }
        self.list.push(address);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.looking = Task::ready(());
        self.look_at_the_list(cx);
        self.changed(cx);
    }

    fn remove(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.list.len() {
            let address = self.list.remove(at);
            self.standing.remove(&address);
            self.changed(cx);
        }
    }

    /// Moves the address at `at` one place towards the start, or towards the end when `later`.
    fn shift(&mut self, at: usize, later: bool, cx: &mut Context<Self>) {
        let to = if later { at + 1 } else { at.wrapping_sub(1) };
        if at < self.list.len() && to < self.list.len() {
            self.list.swap(at, to);
            self.changed(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(RegistriesEvent::Changed(join_list(&self.list)));
        cx.notify();
    }

    /// One registry of the list.
    fn row(&self, at: usize, address: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let standing = self.standing.get(address);
        let (icon, color, text) = match standing {
            None | Some(Standing::Checking) => (
                IconName::Globe,
                theme.muted_foreground,
                "Looking…".to_owned(),
            ),
            Some(Standing::Reachable(probe)) => {
                (IconName::CircleCheck, theme.success, probe.summary())
            }
            Some(Standing::Failed(message)) => (
                IconName::TriangleAlert,
                theme.warning,
                crate::extensions_panel::first_line(message).to_owned(),
            ),
        };
        let last = self.list.len().saturating_sub(1);
        ListRow::new(("registry", at))
            .w_full()
            .clickable(false)
            .icon(icon)
            .icon_color(color)
            .label(SharedString::from(address.to_owned()))
            .subtitle(SharedString::from(text))
            .actions([
                IconButton::new(("registry-up", at), IconName::ChevronUp)
                    .size(FieldSize::Small)
                    .tooltip("Move up")
                    .disabled(at == 0)
                    .on_click(cx.listener(move |this, _, _, cx| this.shift(at, false, cx))),
                IconButton::new(("registry-down", at), IconName::ChevronDown)
                    .size(FieldSize::Small)
                    .tooltip("Move down")
                    .disabled(at == last)
                    .on_click(cx.listener(move |this, _, _, cx| this.shift(at, true, cx))),
                IconButton::new(("registry-remove", at), IconName::Trash)
                    .size(FieldSize::Small)
                    .tooltip("Remove")
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(at, cx))),
            ])
            .into_any_element()
    }

    /// The line under the field that says what is known of the address typed in it.
    fn feedback(&self, judged: &Judged, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let (icon, color, text) = match (judged, &self.candidate) {
            (Judged::Empty, _) => return None,
            (Judged::Refused(why), _) => (IconName::CircleAlert, theme.danger, why.clone()),
            (Judged::Fine(_), None | Some((_, Standing::Checking))) => (
                IconName::Globe,
                theme.muted_foreground,
                "Looking…".to_owned(),
            ),
            (Judged::Fine(_), Some((_, Standing::Reachable(probe)))) => {
                (IconName::CircleCheck, theme.success, probe.summary())
            }
            (Judged::Fine(_), Some((_, Standing::Failed(message)))) => (
                IconName::TriangleAlert,
                theme.warning,
                format!(
                    "{}. It can still be added.",
                    crate::extensions_panel::first_line(message).trim_end_matches('.')
                ),
            ),
        };
        Some(
            h_flex()
                .gap_1p5()
                .items_start()
                .text_size(zoomed(12.0))
                .text_color(color)
                .child(
                    div()
                        .flex_none()
                        .pt(zoomed(1.5))
                        .child(Icon::new(icon).size(zoomed(13.0)).text_color(color)),
                )
                .child(div().flex_1().min_w_0().child(SharedString::from(text)))
                .into_any_element(),
        )
    }
}

impl From<Result<Probe, String>> for Standing {
    fn from(found: Result<Probe, String>) -> Self {
        match found {
            Ok(probe) => Self::Reachable(probe),
            Err(message) => Self::Failed(message),
        }
    }
}

impl Render for RegistriesEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let typed = self.input.read(cx).value().to_string();
        let judged = judge(&typed, &self.list);
        let can_add = matches!(judged, Judged::Fine(_));
        let refused = matches!(judged, Judged::Refused(_));
        let rows: Vec<AnyElement> = self
            .list
            .clone()
            .iter()
            .enumerate()
            .map(|(at, address)| self.row(at, address, cx))
            .collect();
        v_flex()
            .w_full()
            .gap_2()
            .child(if rows.is_empty() {
                div()
                    .text_size(zoomed(12.5))
                    .text_color(theme.muted_foreground)
                    .child("No registries added. The starters built into Vireo are always listed.")
                    .into_any_element()
            } else {
                v_flex().w_full().children(rows).into_any_element()
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_start()
                    .child(
                        div().flex_1().min_w_0().child(
                            TextField::new("registries-address", &self.input)
                                .leading(IconName::Plus)
                                .invalid(refused),
                        ),
                    )
                    .child(
                        Button::new("registries-add", "Add")
                            .kind(ButtonKind::Primary)
                            .disabled(!can_add)
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
            .children(self.feedback(&judged, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<String> {
        vec!["https://a.example/index.json".to_owned()]
    }

    #[test]
    fn what_is_typed_is_judged_before_anything_is_fetched() {
        assert_eq!(judge("  ", &list()), Judged::Empty);
        assert_eq!(
            judge(" https://b.example/index.json ", &list()),
            Judged::Fine("https://b.example/index.json".to_owned())
        );
        assert_eq!(
            judge("C:\\registries\\mine", &list()),
            Judged::Fine("C:\\registries\\mine".to_owned())
        );
    }

    #[test]
    fn an_address_that_cannot_be_used_says_why() {
        let Judged::Refused(why) = judge("http://example.org/index.json", &list()) else {
            panic!("refused");
        };
        assert!(why.to_lowercase().contains("https"), "{why}");
        assert!(matches!(
            judge("https://a.example/index.json; https://b.example/index.json", &list()),
            Judged::Refused(why) if why.contains("one address")
        ));
        assert!(matches!(
            judge("https://a.example/index.json", &list()),
            Judged::Refused(why) if why.contains("already")
        ));
    }

    #[test]
    fn a_probe_becomes_what_a_row_shows() {
        assert_eq!(
            Standing::from(Err("it is down".to_owned())),
            Standing::Failed("it is down".to_owned())
        );
        let probe = Probe {
            name: String::new(),
            extensions: 2,
            skipped: 0,
            publishers: Vec::new(),
            offline: false,
        };
        assert_eq!(
            Standing::from(Ok(probe.clone())),
            Standing::Reachable(probe)
        );
    }
}
