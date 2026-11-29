//! Keeping a value of a request in the keychain by choice. A value named `password` or `token` is
//! kept there by its name; any other, such as the signature a header carries or a field of a
//! body, is kept when it is picked: its text is swapped for a placeholder (see
//! [`vireo_chirp::secrets`]), and the value itself goes to the keychain. The mark is the
//! placeholder, so it goes where the text goes: into the history, the tabs of the next start and
//! a `.http` file, none of which then holds the value. The request that is sent has every
//! placeholder filled in again.

use std::ops::Range;
use std::rc::Rc;

use vireo_chirp::Request;
use vireo_chirp::secrets::{self, is_plain_secret, placeholder, placeholder_id};
use vireo_editor_view::{Chip, ChipLook, ChipTone};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, WindowExt as _};
use vireo_ui::gpui::{AppContext as _, Context, Entity, Window};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::toast::Toast;

use super::table::PairTable;
use super::vault::Owner;
use super::view::ChirpView;

/// What a placeholder in the body is drawn as.
const CHIP_LABEL: &str = "Secret";

impl ChirpView {
    /// Keeps `secret` in the keychain, off the thread that draws, and then runs `then` with the
    /// placeholder that stands for it. Says so when the keychain refuses it.
    fn keep_value(
        &mut self,
        secret: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let vault = self.hub.read(cx).vault();
        cx.spawn_in(window, async move |this, cx| {
            let id = cx
                .background_spawn(async move { vault.keep(&Owner::Session, &secret) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match id {
                Some(id) => then(this, &placeholder(&id), window, cx),
                None => window.push_notification(
                    Toast::error(
                        "The keychain of the system did not take it, so it stays as it is",
                    )
                    .title("Could not keep it"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Keeps the value picked in the body in the keychain: the command of the menu of the body,
    /// of the button under it and of the palette.
    pub(crate) fn keep_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.body_kind.is_text() {
            window.push_notification(
                Toast::info("Use the lock at the end of a row to keep its value in your keychain")
                    .title("Pick a value in a JSON, XML or text body"),
                cx,
            );
            return;
        }
        let (range, text) = {
            let editor = self.body.read(cx).editor();
            let range = editor.selections().newest().range();
            let text = editor.buffer().rope().to_string();
            (
                range.clone(),
                text.get(range).unwrap_or_default().to_owned(),
            )
        };
        if range.is_empty() {
            window.push_notification(
                Toast::info("Select the value first, then keep it").title("Nothing is selected"),
                cx,
            );
            return;
        }
        if !is_plain_secret(&text) {
            window.push_notification(
                Toast::info("It is a variable, or it is kept in your keychain already")
                    .title("There is nothing to keep"),
                cx,
            );
            return;
        }
        self.keep_value(
            text.clone(),
            window,
            cx,
            move |this, stand_in, window, cx| {
                this.put_in_body(&range, &text, stand_in, window, cx);
            },
        );
    }

    /// Writes `with` over `range` of the body, when it still holds `expected` there.
    fn put_in_body(
        &mut self,
        range: &Range<usize>,
        expected: &str,
        with: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let still = self
            .body
            .read(cx)
            .editor()
            .buffer()
            .rope()
            .to_string()
            .get(range.clone())
            == Some(expected);
        if !still {
            return;
        }
        self.body.update(cx, |view, cx| {
            view.select_range(range.clone(), window, cx);
            view.insert_text(with, window, cx);
        });
    }

    /// Takes the value in the words of a chip of the body out of the keychain: the placeholder
    /// gives way to the value it stood for.
    fn release_words(&mut self, words: &Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.body.read(cx).editor().buffer().rope().to_string();
        let Some(id) = text.get(words.clone()).and_then(placeholder_id) else {
            return;
        };
        let Some(secret) = self.hub.read(cx).vault().known(id) else {
            Self::tell_missing(window, cx);
            return;
        };
        self.body.update(cx, |view, cx| {
            view.select_range(words.clone(), window, cx);
            view.insert_text(&secret, window, cx);
        });
    }

    pub(super) fn tell_missing(window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(
            Toast::warning("The keychain of this computer does not hold that value")
                .title("The secret is not here"),
            cx,
        );
    }

    /// Keeps the value of row `index` of `table` in the keychain.
    pub(super) fn keep_row(
        &mut self,
        table: &Entity<PairTable>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(value) = table.read(cx).value_at(index, cx) else {
            return;
        };
        if !is_plain_secret(&value) {
            return;
        }
        let table = table.clone();
        self.keep_value(value.clone(), window, cx, move |_, stand_in, window, cx| {
            // Only when the row was not edited meanwhile.
            if table.read(cx).value_at(index, cx).as_deref() == Some(value.as_str()) {
                table.update(cx, |table, cx| {
                    table.set_value_at(index, stand_in, window, cx);
                });
            }
        });
    }

    /// Takes the value of row `index` of `table` out of the keychain.
    pub(super) fn release_row(
        &mut self,
        table: &Entity<PairTable>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = table.read(cx).value_at(index, cx).unwrap_or_default();
        let Some(id) = placeholder_id(&value) else {
            return;
        };
        let Some(secret) = self.hub.read(cx).vault().known(id) else {
            Self::tell_missing(window, cx);
            return;
        };
        table.update(cx, |table, cx| {
            table.set_value_at(index, &secret, window, cx);
        });
    }

    /// The request with every placeholder filled in from the keychain, as it is sent. `Err` has
    /// how many are not in it: the request was written where another keychain held them.
    pub(super) fn with_secrets(
        &self,
        request: &Request,
        cx: &Context<Self>,
    ) -> Result<Request, usize> {
        let vault = self.hub.read(cx).vault();
        let mut filled = request.clone();
        secrets::resolve(&mut filled, &mut |id| vault.known(id));
        match secrets::ids(&filled).len() {
            0 => Ok(filled),
            lost => Err(lost),
        }
    }

    /// Asks the keychain for the secrets that `request` has placeholders for and this run does
    /// not hold yet, as when a request of a file is opened, and draws what they are again.
    pub(super) fn read_secrets_of(&mut self, request: &Request, cx: &mut Context<Self>) {
        let vault = self.hub.read(cx).vault();
        let ids: Vec<String> = secrets::ids(request)
            .into_iter()
            .filter(|id| vault.known(id).is_none())
            .collect();
        if ids.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move { vault.read(&Owner::Session, &ids) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_secret_chips(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Draws each placeholder of the body as a small lock, and each one the keychain of this
    /// computer does not hold as a missing one.
    pub(super) fn refresh_secret_chips(&mut self, cx: &mut Context<Self>) {
        let vault = self.hub.read(cx).vault();
        let muted = cx.theme().muted_foreground;
        let (version, text) = {
            let buffer = self.body.read(cx).editor().buffer();
            (buffer.version(), buffer.rope().to_string())
        };
        let chips = secrets::placeholders(&text)
            .into_iter()
            .map(|range| {
                let held = placeholder_id(&text[range.clone()])
                    .is_some_and(|id| vault.known(id).is_some());
                Chip {
                    offset: range.start,
                    len: range.len(),
                    label: CHIP_LABEL.to_owned(),
                    look: ChipLook {
                        icon: IconName::Lock.path(),
                        tint: muted,
                        tone: if held {
                            ChipTone::Normal
                        } else {
                            ChipTone::Missing
                        },
                        tip: if held {
                            "Kept in your keychain, not in Vireo's files".into()
                        } else {
                            "The keychain of this computer does not hold this value".into()
                        },
                    },
                }
            })
            .collect();
        self.body
            .update(cx, |view, cx| view.set_chips(version, chips, cx));
    }

    /// Gives the editor of the body what keeping a value needs: the placeholders drawn as locks,
    /// a menu to take one out again, and the command in the menu of the text.
    pub(super) fn equip_body(&mut self, cx: &mut Context<Self>) {
        let (chirp, own) = (cx.entity().downgrade(), self.body.downgrade());
        self.body.update(cx, |view, _| {
            let extra = chirp.clone();
            view.set_menu_extra(Some(Rc::new(move |menu: Menu, editor, cx| {
                let selected = editor
                    .read(cx)
                    .editor()
                    .selections()
                    .iter()
                    .any(|selection| !selection.is_empty());
                menu.separator()
                    .item(
                        MenuItem::new("Keep in Keychain")
                            .icon(IconName::Lock)
                            .disabled(!selected)
                            .on_view(&extra, ChirpView::keep_selection),
                    )
                    .separator()
            })));
            view.set_chip_menu(Some(Rc::new(move |words, _, _| {
                if own.upgrade().is_none() {
                    return Menu::new();
                }
                Menu::new().item(
                    MenuItem::new("Take Out of Keychain")
                        .icon(IconName::LockOpen)
                        .on_view(&chirp, move |this, window, cx| {
                            this.release_words(&words, window, cx);
                        }),
                )
            })));
        });
        self.refresh_secret_chips(cx);
    }
}
