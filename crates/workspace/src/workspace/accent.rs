//! The accent of the window: the color that tells it from the others, and the commands that
//! choose it.
//!
//! The color lives in the folder's `.vireo/settings.json` (see [`crate::accent`]), so choosing
//! one writes that file, and the window takes it in as it does any change of the folder's
//! settings. The window draws it three ways: a border around the window (see
//! [`window_border`](super::window_border)), a dot beside the folder's name in the title bar that
//! opens the menu to choose it from (see [`menu`]), and the mark of the view showing in the rail.

mod hex_field;
mod menu;

use std::path::Path;

use serde_json::json;
use vireo_palette_tools::OsRng;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Hsla, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::remote::QuickInputHooks;
use crate::accent::{self, Accent, PALETTE, SETTING, Setting, is_dark};
use crate::actions::{AutoAccent, ChooseAccent, RandomAccent, ResetAccent};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::settings::catalogue;
use crate::settings::document;
use crate::settings::layers;
use crate::settings_view::Target;

/// What the accent looks like while a picker of it is open, which previews the highlighted
/// choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Preview {
    /// The accent the settings give.
    #[default]
    Settled,
    /// This color, or none at all.
    Shows(Option<Accent>),
}

/// The accent of the window as it is shown.
#[derive(Debug, Default)]
pub(super) struct Shown {
    /// The color the window's settings give it.
    settled: Option<Accent>,
    /// What a picker of it shows in its place while it is open.
    preview: Preview,
}

/// A choice of the picker.
#[derive(Clone, Copy)]
enum Pick {
    Color(Accent),
    Auto,
    Reset,
}

impl Pick {
    /// What the settings file says for it.
    fn value(self) -> String {
        match self {
            Self::Color(accent) => accent.hex(),
            Self::Auto => accent::AUTO.to_owned(),
            Self::Reset => String::new(),
        }
    }
}

impl Workspace {
    /// Works out the accent the window's settings give it, which a change of the settings or of
    /// the folders may have changed. `auto` reads the repository's remote, so this is not for
    /// every frame.
    pub(super) fn refresh_accent(&mut self) {
        let setting = Setting::parse(&self.window_settings.workbench.accent_color);
        self.accent.settled = setting.resolve(|| self.local_folder().map(accent::folder_seed));
    }

    /// The accent as it is drawn on the theme in use, previewed while a picker is open.
    pub(crate) fn accent_color(&self, cx: &App) -> Option<Hsla> {
        let accent = match self.accent.preview {
            Preview::Settled => self.accent.settled,
            Preview::Shows(accent) => accent,
        };
        accent.map(|accent| accent.color(is_dark(cx)))
    }

    /// Shows the window with `accent`, or with none, in place of the one it has, until the
    /// preview ends.
    fn preview_accent(&mut self, accent: Option<Accent>, cx: &mut Context<Self>) {
        self.accent.preview =
            accent.map_or(Preview::Settled, |accent| Preview::Shows(Some(accent)));
        cx.notify();
    }

    /// Puts the window back to the accent its settings give it.
    fn end_accent_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_accent(None, cx);
    }

    /// The folder whose settings file holds the accent, or a word to the user that there is
    /// none: only a folder on this computer can have settings of its own.
    fn accent_folder(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<&Path> {
        let folder = self.local_folder();
        if folder.is_none() {
            let message = "Open a folder on this computer to give its window an accent color.";
            window.push_notification(Toast::info(message), cx);
        }
        folder
    }

    /// Writes `value` as the accent into the folder's settings file, which takes it in at once.
    /// An empty value takes the setting out of the file.
    fn save_accent(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.accent.preview = Preview::Settled;
        let Some(root) = self.accent_folder(window, cx).map(Path::to_path_buf) else {
            return;
        };
        let file = layers::folder_settings_path(&root);
        let saved = catalogue::spec(SETTING)
            .ok_or_else(|| "the setting is not listed".to_owned())
            .and_then(|spec| document::save_value(&file, spec, &json!(value)))
            .and_then(|()| std::fs::read_to_string(&file).map_err(|err| err.to_string()));
        match saved {
            Ok(text) => {
                self.apply_written_settings(Target::Folder, &text, window, cx);
                // The welcome page's list wears the new color too.
                Self::load_recent_folders(cx);
            }
            Err(err) => window.push_notification(
                Toast::error(err).title("The accent color could not be saved"),
                cx,
            ),
        }
        cx.notify();
    }

    /// Gives the window a color picked by chance.
    pub(super) fn random_accent(
        &mut self,
        _: &RandomAccent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = Accent::random(&mut OsRng).hex();
        self.save_accent(&value, window, cx);
    }

    /// Has the window follow its repository's remote, or its folder's name.
    pub(super) fn auto_accent(
        &mut self,
        _: &AutoAccent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_accent(accent::AUTO, window, cx);
    }

    /// Takes the accent off the folder, which leaves what the user's own settings say.
    pub(super) fn reset_accent(
        &mut self,
        _: &ResetAccent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_accent("", window, cx);
    }

    /// Lists the palette with the other ways to choose a color, previewing each choice on the
    /// window as it is highlighted; a hex code that is typed is taken as it is. Escape goes
    /// back to the color from before.
    pub(super) fn choose_accent(
        &mut self,
        _: &ChooseAccent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accent_folder(window, cx).is_none() {
            return;
        }
        let dark = is_dark(cx);
        let current = self.accent.settled;
        let seed = self.local_folder().map(accent::folder_seed);
        let auto = seed.as_deref().map(Accent::derived);

        let (choices, items): (Vec<_>, Vec<_>) = picks(
            current,
            self.window_settings.workbench.accent_color == accent::AUTO,
            auto,
            dark,
        )
        .into_iter()
        .unzip();
        let highlighted = current.and_then(|current| {
            choices
                .iter()
                .position(|pick| matches!(pick, Pick::Color(color) if *color == current))
        });
        let options = QuickInputOptions {
            title: Some("Window Accent".into()),
            placeholder: "Pick a color, or type a hex code such as #5b8def".into(),
            items,
            highlighted,
            free_text: Some("Use this color".into()),
            empty_text: Some("No matching colors".into()),
            ..QuickInputOptions::default()
        };
        let previews = choices.clone();
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |this, text, item, _, window, cx| {
                let Some(value) = item
                    .and_then(|index| choices.get(index))
                    .map(|pick| pick.value())
                    .or_else(|| typed_value(&text))
                else {
                    this.accent.preview = Preview::Settled;
                    let message = format!(
                        "“{}” is not a color. Type a hex code such as #5b8def.",
                        text.trim()
                    );
                    window.push_notification(Toast::warning(message), cx);
                    return;
                };
                this.save_accent(&value, window, cx);
            },
            QuickInputHooks {
                dismissed: Some(Box::new(|this, _, cx| {
                    this.accent.preview = Preview::Settled;
                    cx.notify();
                })),
                highlighted: Some(Box::new(move |this, index, window, cx| {
                    let shown = match previews.get(index) {
                        Some(Pick::Color(color)) => Some(*color),
                        Some(Pick::Auto) => auto,
                        Some(Pick::Reset) | None => None,
                    };
                    this.accent.preview = Preview::Shows(shown);
                    window.refresh();
                    cx.notify();
                })),
                ..QuickInputHooks::default()
            },
        );
    }
}

/// The choices of the picker: the palette, the one that follows the repository or the folder,
/// and none, each with the row that offers it, which are as many as the list shows without
/// scrolling. `current` is the color in use, `following` whether it is the one that follows and
/// `auto` the color that would be.
fn picks(
    current: Option<Accent>,
    following: bool,
    auto: Option<Accent>,
    dark: bool,
) -> Vec<(Pick, QuickItem)> {
    let in_use = |is: bool| if is { "Current" } else { "" };
    let mut picks: Vec<(Pick, QuickItem)> = PALETTE
        .iter()
        .map(|swatch| {
            let color = swatch.accent();
            let item = QuickItem {
                label: swatch.name.into(),
                swatch: Some(color.color(dark)),
                detail: in_use(!following && current == Some(color)).into(),
                ..QuickItem::default()
            };
            (Pick::Color(color), item)
        })
        .collect();
    picks.push((
        Pick::Auto,
        QuickItem {
            label: "Match Repository or Folder Name".into(),
            swatch: auto.map(|auto| auto.color(dark)),
            icon: auto.is_none().then_some(IconName::GitBranch),
            detail: in_use(following).into(),
            ..QuickItem::default()
        },
    ));
    picks.push((
        Pick::Reset,
        QuickItem {
            label: "No Accent".into(),
            icon: Some(IconName::CircleSlash),
            ..QuickItem::default()
        },
    ));
    picks
}

/// What the settings file keeps of a hex code that was typed: the code with its `#`, or nothing
/// when it is no color.
fn typed_value(text: &str) -> Option<String> {
    Accent::from_hex(text)?;
    Some(format!("#{}", text.trim().trim_start_matches('#')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_written_as_the_setting_says_it() {
        let blue = PALETTE[6].accent();
        assert_eq!(Pick::Color(blue).value(), blue.hex());
        assert!(Pick::Color(blue).value().starts_with('#'));
        assert_eq!(Pick::Auto.value(), "auto");
        assert_eq!(Pick::Reset.value(), "");
        // What is written is what the setting reads back.
        assert_eq!(Setting::parse(&Pick::Auto.value()), Setting::Auto);
        assert_eq!(Setting::parse(&Pick::Reset.value()), Setting::Off);
        assert_eq!(
            Setting::parse(&Pick::Color(blue).value()).resolve(|| None),
            Some(blue)
        );
    }

    #[test]
    fn a_typed_code_is_kept_with_its_hash_or_refused() {
        assert_eq!(typed_value("5b8def").as_deref(), Some("#5b8def"));
        assert_eq!(typed_value(" #5B8DEF ").as_deref(), Some("#5B8DEF"));
        assert_eq!(typed_value("#f60").as_deref(), Some("#f60"));
        assert_eq!(typed_value("sky"), None);
        assert_eq!(typed_value(""), None);
    }

    #[test]
    fn the_picker_lists_the_palette_then_the_other_ways_and_marks_the_one_in_use() {
        let current = PALETTE[3].accent();
        let rows = picks(Some(current), false, None, true);
        let labels: Vec<_> = rows
            .iter()
            .map(|(_, item)| item.label.to_string())
            .collect();
        assert_eq!(rows.len(), PALETTE.len() + 2);
        assert_eq!(labels[0], "Coral");
        assert_eq!(
            &labels[PALETTE.len()..],
            ["Match Repository or Folder Name", "No Accent"]
        );
        let in_use: Vec<_> = rows
            .iter()
            .filter(|(_, item)| !item.detail.is_empty())
            .collect();
        assert_eq!(in_use.len(), 1);
        assert_eq!(in_use[0].1.label.to_string(), PALETTE[3].name);
        // Every color is shown as a dot of itself, and the ones without one as an icon.
        assert!(
            rows[..PALETTE.len()]
                .iter()
                .all(|(_, item)| item.swatch.is_some())
        );
        assert!(rows.last().is_some_and(|(_, item)| item.icon.is_some()));
        // Following the repository is what is in use, and not the color it came to.
        let following = picks(Some(current), true, Some(current), false);
        assert_eq!(following[PALETTE.len()].1.detail, "Current");
        assert!(following[3].1.detail.is_empty());
    }

    #[test]
    fn the_setting_is_listed_for_folders() {
        let spec = catalogue::spec(SETTING).expect("listed");
        assert!(spec.scope.allows_folder());
    }
}
