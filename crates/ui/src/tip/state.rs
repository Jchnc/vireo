//! What one trigger knows about its tip: whether the pointer rests on it,
//! whether the tip is up and whether the pointer went into it.

use gpui_kit::base::TextSelection;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, DispatchPhase, Entity, Global, Hitbox,
    HitboxBehavior, IntoElement as _, Keystroke, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    Pixels, Point, ScrollEvent, ScrollHandle, Styled as _, Subscription, WeakEntity, Window,
    canvas,
};

use crate::popup::{Delay, Pointer, Step, Sticky, Target, types_text};

/// The trigger, which a tip is for: there is only ever one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct OnTrigger;

impl Target for OnTrigger {
    fn same_as(&self, _: &Self) -> bool {
        true
    }
}

/// The tip that is up, so that it makes room for the next one.
#[derive(Default)]
struct Showing(Option<WeakEntity<TipState>>);

impl Global for Showing {}

/// What a keystroke means for an open tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyAction {
    /// Not the tip's business.
    Pass,
    /// Close it and let the key do its work.
    Dismiss,
    /// Close it and swallow the key: Escape.
    Escape,
    /// Copy what is selected in it, if it has the selection.
    Copy,
}

impl KeyAction {
    fn of(keystroke: &Keystroke, pinned: bool) -> Self {
        let modifiers = keystroke.modifiers;
        if keystroke.key == "escape" && !modifiers.modified() {
            Self::Escape
        } else if pinned
            && keystroke.key == "c"
            && (modifiers.control || modifiers.platform)
            && !modifiers.shift
            && !modifiers.alt
        {
            Self::Copy
        } else if types_text(keystroke) {
            Self::Dismiss
        } else {
            Self::Pass
        }
    }
}

/// The state of one trigger's tip, kept between frames.
#[derive(Default)]
pub(super) struct TipState {
    /// When the tip opens and closes, and where it was drawn.
    sticky: Sticky<OnTrigger>,
    /// Where the trigger was drawn last frame.
    trigger: Bounds<Pixels>,
    /// The tip was sent away, by a press or a key: it stays away until the
    /// pointer has left the trigger.
    suppressed: bool,
    /// The copy button was used.
    copied: bool,
    /// Watches the keyboard while the tip is up.
    keys: Option<Subscription>,
    /// How far a tip that is taller than it may be is scrolled.
    scroll: ScrollHandle,
}

impl TipState {
    pub(super) fn is_open(&self) -> bool {
        self.sticky.tracker.is_open()
    }

    pub(super) fn trigger(&self) -> Bounds<Pixels> {
        self.trigger
    }

    pub(super) fn copied(&self) -> bool {
        self.copied
    }

    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Remembers where the tip was drawn.
    pub(super) fn set_popup_bounds(&mut self, bounds: Bounds<Pixels>) {
        self.sticky.set_bounds(Some(bounds));
    }

    /// Whether the pointer has nothing to do with the tip: it is not over
    /// the trigger and nothing is waiting or up. Almost every trigger of a
    /// window is quiet almost all of the time.
    fn is_quiet(&self, hovered: bool) -> bool {
        !hovered && !self.suppressed && self.sticky.tracker.is_idle()
    }

    /// Where the pointer is, as far as the tip is concerned.
    fn classify(&self, position: Point<Pixels>, hovered: bool) -> Pointer<OnTrigger> {
        if self.sticky.over_popup(position) {
            Pointer::Popup
        } else if hovered && !self.suppressed {
            Pointer::Over(OnTrigger)
        } else if self.sticky.in_corridor(position, self.trigger) {
            Pointer::Corridor
        } else {
            Pointer::Away
        }
    }

    /// The pointer moved, to `position`; `hovered` is whether the trigger is
    /// under it.
    fn moved(
        &mut self,
        position: Point<Pixels>,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.trigger.contains(&position) {
            self.suppressed = false;
        }
        let step = self
            .sticky
            .tracker
            .pointer(self.classify(position, hovered));
        self.step(step, window, cx);
    }

    /// The trigger was drawn at `bounds`. A tip whose trigger moved from
    /// under the pointer goes away.
    fn painted(
        &mut self,
        bounds: Bounds<Pixels>,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trigger = bounds;
        if !hovered && !self.sticky.tracker.is_idle() {
            self.moved(window.mouse_position(), false, window, cx);
        }
    }

    /// A press at `position`: in the tip it pins it, anywhere else it sends
    /// it away, and on the trigger the tip stays away until the pointer
    /// leaves.
    fn pressed(
        &mut self,
        position: Point<Pixels>,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sticky.over_popup(position) {
            let step = self.sticky.tracker.pin();
            self.step(step, window, cx);
            return;
        }
        self.suppressed |= hovered;
        self.dismiss(cx);
    }

    /// Does what the tracker asked for.
    fn step(&mut self, step: Step<OnTrigger>, window: &mut Window, cx: &mut Context<Self>) {
        match self.sticky.settle(step, window, cx, Self::elapsed) {
            Some(Step::Open(_)) => self.open(window, cx),
            Some(Step::Close) => self.close(cx),
            _ => {}
        }
    }

    fn elapsed(&mut self, delay: Delay, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.sticky.elapsed(delay, window.mouse_position());
        self.step(step, window, cx);
    }

    fn open(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Typing with the pointer at rest is not asking for a tip.
        if window.last_input_was_keyboard() {
            self.dismiss(cx);
            return;
        }
        // One tip at a time: the one that was up gives way.
        let this = cx.weak_entity();
        let previous = cx
            .default_global::<Showing>()
            .0
            .replace(this.clone())
            .filter(|previous| previous.entity_id() != this.entity_id());
        if let Some(previous) = previous.and_then(|previous| previous.upgrade()) {
            previous.update(cx, TipState::dismiss);
        }
        self.keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if let Some(this) = this.upgrade() {
                Self::key(&this, &event.keystroke, window, cx);
            }
        }));
        cx.notify();
    }

    /// A key went down while the tip is up.
    fn key(this: &Entity<Self>, keystroke: &Keystroke, window: &mut Window, cx: &mut App) {
        let pinned = this.read(cx).sticky.tracker.is_pinned();
        match KeyAction::of(keystroke, pinned) {
            KeyAction::Pass => {}
            KeyAction::Dismiss => this.update(cx, TipState::dismiss),
            KeyAction::Escape => {
                this.update(cx, |this, cx| {
                    this.suppressed = true;
                    this.dismiss(cx);
                });
                cx.stop_propagation();
            }
            KeyAction::Copy => {
                let text = TextSelection::selected_text(window, cx);
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    cx.stop_propagation();
                }
            }
        }
    }

    /// Takes the tip away; it comes back once the pointer rests again.
    pub(super) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.sticky.reset() {
            self.close(cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.copied = false;
        self.keys = None;
        self.sticky.set_bounds(None);
        let this = cx.entity_id();
        let showing = cx.default_global::<Showing>();
        if showing
            .0
            .as_ref()
            .is_some_and(|showing| showing.entity_id() == this)
        {
            showing.0 = None;
        }
        cx.notify();
    }

    /// Puts `text` on the clipboard, for the copy button.
    pub(super) fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = true;
        cx.notify();
    }
}

/// An invisible layer over the trigger that reports where it is and what
/// the pointer does.
pub(super) fn watch(state: Entity<TipState>) -> AnyElement {
    canvas(
        |bounds, window, _| (bounds, window.insert_hitbox(bounds, HitboxBehavior::Normal)),
        move |_, (bounds, hitbox), window, cx| {
            let hovered = hitbox.is_hovered(window);
            state.update(cx, |this, cx| this.painted(bounds, hovered, window, cx));
            listen(&state, &hitbox, window);
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// Passes the pointer's moves, presses and wheel turns to the tip. They are
/// heard in the capture phase, before anything under the pointer can keep
/// them.
fn listen(state: &Entity<TipState>, hitbox: &Hitbox, window: &mut Window) {
    let (moves, trigger) = (state.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        let hovered = trigger.is_hovered(window);
        if phase == DispatchPhase::Capture && !moves.read(cx).is_quiet(hovered) {
            moves.update(cx, |this, cx| {
                this.moved(event.position, hovered, window, cx);
            });
        }
    });
    let exits = state.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && !exits.read(cx).is_quiet(false) {
            let position = window.mouse_position();
            exits.update(cx, |this, cx| this.moved(position, false, window, cx));
        }
    });
    let (clicks, trigger) = (state.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        let hovered = trigger.is_hovered(window);
        if phase == DispatchPhase::Capture && !clicks.read(cx).is_quiet(hovered) {
            clicks.update(cx, |this, cx| {
                this.pressed(event.position, hovered, window, cx);
            });
        }
    });
    // The content moves under a tip that stays where it was.
    let scrolls = state.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && !scrolls.read(cx).is_quiet(false) {
            scrolls.update(cx, |this, cx| {
                if !this.sticky.over_popup(event.position) {
                    this.dismiss(cx);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, px, size};

    use super::*;

    fn state() -> TipState {
        TipState {
            trigger: Bounds::new(point(px(100.0), px(100.0)), size(px(24.0), px(24.0))),
            ..TipState::default()
        }
    }

    fn key(text: &'static str) -> Keystroke {
        Keystroke::parse(text).expect("a keystroke")
    }

    #[test]
    fn the_pointer_on_the_trigger_is_over_it() {
        let state = state();
        let on = point(px(110.0), px(110.0));
        assert_eq!(state.classify(on, true), Pointer::Over(OnTrigger));
        assert_eq!(state.classify(on, false), Pointer::Away);
    }

    #[test]
    fn a_suppressed_tip_ignores_the_trigger() {
        let mut state = state();
        state.suppressed = true;
        assert_eq!(
            state.classify(point(px(110.0), px(110.0)), true),
            Pointer::Away
        );
    }

    #[test]
    fn a_trigger_nobody_is_at_is_quiet() {
        let mut state = state();
        assert!(state.is_quiet(false));
        assert!(!state.is_quiet(true));
        state.suppressed = true;
        assert!(!state.is_quiet(false));
        state.suppressed = false;
        state.sticky.tracker.pointer(Pointer::Over(OnTrigger));
        assert!(!state.is_quiet(false));
    }

    #[test]
    fn the_tip_and_the_strip_to_it_are_not_away() {
        let mut state = state();
        // Nothing is up yet, so there is no strip.
        let gap = point(px(110.0), px(128.0));
        assert_eq!(state.classify(gap, false), Pointer::Away);
        state.set_popup_bounds(Bounds::new(
            point(px(80.0), px(132.0)),
            size(px(100.0), px(30.0)),
        ));
        assert_eq!(state.classify(gap, false), Pointer::Corridor);
        assert_eq!(
            state.classify(point(px(90.0), px(140.0)), false),
            Pointer::Popup
        );
        assert_eq!(
            state.classify(point(px(500.0), px(500.0)), false),
            Pointer::Away
        );
    }

    #[test]
    fn escape_closes_and_is_taken() {
        assert_eq!(KeyAction::of(&key("escape"), false), KeyAction::Escape);
        assert_eq!(KeyAction::of(&key("shift-escape"), false), KeyAction::Pass);
    }

    #[test]
    fn copying_is_taken_only_once_the_tip_was_clicked() {
        assert_eq!(KeyAction::of(&key("ctrl-c"), true), KeyAction::Copy);
        assert_eq!(KeyAction::of(&key("ctrl-c"), false), KeyAction::Pass);
        assert_eq!(KeyAction::of(&key("ctrl-shift-c"), true), KeyAction::Pass);
    }

    #[test]
    fn typing_closes_the_tip_without_being_taken() {
        let typed = Keystroke {
            key_char: Some("a".into()),
            ..key("a")
        };
        assert_eq!(KeyAction::of(&typed, false), KeyAction::Dismiss);
        assert_eq!(KeyAction::of(&key("backspace"), true), KeyAction::Dismiss);
        assert_eq!(KeyAction::of(&key("ctrl-s"), false), KeyAction::Pass);
        assert_eq!(KeyAction::of(&key("f5"), false), KeyAction::Pass);
    }
}
