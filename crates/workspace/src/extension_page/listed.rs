//! What the page of an extension adds when a registry lists it: how its publisher vouches for
//! it, the buttons that install, update and roll it back, and its versions.

use vireo_gallery::Trust;
use vireo_ui::form::{Button, ButtonKind};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{Icon, Theme, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, Styled as _, div,
};
use vireo_ui::zoom::zoomed;

use super::{ExtensionPage, PageEvent, line_of, pair, section};
use crate::extensions::gallery::GalleryPage;

impl ExtensionPage {
    /// The state of the extension, or for one that is not installed how it is vouched for.
    pub(super) fn render_status(
        &self,
        state_text: &'static str,
        state_color: Hsla,
        theme: &Theme,
    ) -> Vec<AnyElement> {
        let Some(gallery) = self.data.gallery.as_ref().filter(|_| self.is_listed()) else {
            let mut parts = vec![
                div()
                    .size(zoomed(7.0))
                    .rounded_full()
                    .bg(state_color)
                    .into_any_element(),
                div()
                    .text_color(state_color)
                    .child(state_text)
                    .into_any_element(),
            ];
            if let Some((icon, color, text)) = self
                .data
                .gallery
                .as_ref()
                .and_then(|gallery| trust_look(gallery.trust.as_ref(), theme))
            {
                parts.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(color)
                        .child("·")
                        .child(Icon::new(icon).size(zoomed(13.0)).text_color(color))
                        .child(text)
                        .into_any_element(),
                );
            }
            if let Some(withdrawn) = self
                .data
                .gallery
                .as_ref()
                .and_then(|gallery| gallery.installed_withdrawn.as_ref())
            {
                let text = withdrawn.reason.as_ref().map_or_else(
                    || "this version was withdrawn".to_owned(),
                    |reason| {
                        format!(
                            "this version was withdrawn: {}",
                            reason.trim_end_matches('.')
                        )
                    },
                );
                parts.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(theme.warning)
                        .child("·")
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(zoomed(13.0))
                                .text_color(theme.warning),
                        )
                        .child(SharedString::from(text))
                        .into_any_element(),
                );
            }
            if let Some(update) = self.data.gallery.as_ref().and_then(|g| g.update.as_ref()) {
                parts.push(
                    div()
                        .text_color(theme.primary)
                        .child(SharedString::from(format!(
                            "· Update to {update} available"
                        )))
                        .into_any_element(),
                );
            }
            return parts;
        };
        let (icon, color, text) = trust_look(gallery.trust.as_ref(), theme).unwrap_or((
            IconName::OctagonAlert,
            theme.danger,
            "Signature not valid",
        ));
        vec![
            Icon::new(icon)
                .size(zoomed(14.0))
                .text_color(color)
                .into_any_element(),
            div().text_color(color).child(text).into_any_element(),
        ]
    }

    /// The buttons of a page that shows an extension that is not installed.
    pub(super) fn render_listed_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(gallery) = &self.data.gallery else {
            return div().into_any_element();
        };
        let id = gallery.id.clone();
        let emit = |event: fn(String) -> PageEvent| {
            let id = id.clone();
            cx.listener(move |_, _, _, cx| cx.emit(event(id.clone())))
        };
        let refused = gallery.trust.is_none();
        let install = match &gallery.busy {
            Some(busy) => Button::new("extension-page-install", busy.text.clone())
                .kind(ButtonKind::Secondary)
                .busy(true),
            None => Button::new("extension-page-install", "Install")
                .kind(ButtonKind::Primary)
                .icon(IconName::Download)
                .disabled(refused)
                .on_click(emit(PageEvent::Install)),
        };
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(install)
            .children(
                gallery
                    .busy
                    .as_ref()
                    .filter(|busy| busy.fraction.is_some())
                    .map(|_| {
                        Button::new("extension-page-cancel", "Cancel")
                            .kind(ButtonKind::Ghost)
                            .on_click(emit(PageEvent::Cancel))
                    }),
            )
            .into_any_element()
    }

    /// The buttons an installed extension has because a registry lists it: updating it, going
    /// back to the version an update replaced, and having it update itself.
    pub(super) fn render_update_actions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(gallery) = &self.data.gallery else {
            return Vec::new();
        };
        let id = gallery.id.clone();
        let emit = |event: fn(String) -> PageEvent| {
            let id = id.clone();
            cx.listener(move |_, _, _, cx| cx.emit(event(id.clone())))
        };
        let mut buttons = Vec::new();
        if let Some(update) = &gallery.update {
            buttons.push(match &gallery.busy {
                Some(busy) => Button::new("extension-page-update", busy.text.clone())
                    .kind(ButtonKind::Secondary)
                    .busy(true)
                    .into_any_element(),
                None => Button::new("extension-page-update", format!("Update to {update}"))
                    .kind(ButtonKind::Primary)
                    .icon(IconName::Download)
                    .on_click(emit(PageEvent::Update))
                    .into_any_element(),
            });
        }
        if let Some(previous) = &gallery.previous {
            let newer = gallery
                .installed
                .as_deref()
                .and_then(|installed| installed.parse::<vireo_update::Version>().ok())
                .zip(previous.parse::<vireo_update::Version>().ok())
                .is_some_and(|(installed, previous)| previous > installed);
            buttons.push(
                Button::new(
                    "extension-page-rollback",
                    format!(
                        "{} {previous}",
                        if newer { "Switch to" } else { "Go back to" }
                    ),
                )
                .icon(IconName::Undo2)
                .on_click(emit(PageEvent::Rollback))
                .into_any_element(),
            );
        }
        if gallery.trust.is_some() && !gallery.registry.is_empty() {
            buttons.push(
                Button::new(
                    "extension-page-auto-update",
                    if gallery.auto_update {
                        "Auto-update on"
                    } else {
                        "Auto-update"
                    },
                )
                .kind(ButtonKind::Ghost)
                .icon(if gallery.auto_update {
                    IconName::Check
                } else {
                    IconName::RefreshCw
                })
                .on_click(emit(PageEvent::ToggleAutoUpdate))
                .into_any_element(),
            );
        }
        buttons
    }

    /// The versions, the publisher and the links of what a registry lists.
    pub(super) fn gallery_sections(&self, theme: &Theme) -> Vec<AnyElement> {
        let Some(gallery) = &self.data.gallery else {
            return Vec::new();
        };
        let (muted, color) = (theme.muted_foreground, theme.foreground);
        let mut sections = Vec::new();
        if !gallery.publisher.is_empty() {
            sections.push(section(
                "Published by",
                details(gallery, muted, color),
                muted,
            ));
        }
        if !gallery.versions.is_empty() {
            sections.push(section(
                "Versions",
                gallery
                    .versions
                    .iter()
                    .take(8)
                    .map(|line| version_line(line, muted, color))
                    .collect(),
                muted,
            ));
        }
        if let Some(notes) = gallery
            .notes
            .as_ref()
            .filter(|notes| !notes.trim().is_empty())
        {
            sections.push(section(
                "What changed",
                vec![line_of(notes.clone(), color)],
                muted,
            ));
        }
        if !gallery.links.is_empty() {
            sections.push(section(
                "Links",
                gallery
                    .links
                    .iter()
                    .map(|(label, url)| link_line(label, url, theme.primary))
                    .collect(),
                muted,
            ));
        }
        sections
    }
}

/// The icon, color and words that say how an extension is vouched for; `None` for one that is
/// not known to come from a registry.
fn trust_look(trust: Option<&Trust>, theme: &Theme) -> Option<(IconName, Hsla, &'static str)> {
    Some(match trust? {
        Trust::Verified { .. } => (IconName::ShieldCheck, theme.success, "Verified publisher"),
        Trust::Unsigned => (IconName::ShieldAlert, theme.warning, "Unsigned"),
        Trust::Bundled => (IconName::Package, theme.muted_foreground, "Built in"),
    })
}

fn details(gallery: &GalleryPage, muted: Hsla, color: Hsla) -> Vec<AnyElement> {
    let mut lines = vec![pair("Publisher", gallery.publisher.clone(), muted, color)];
    if !gallery.registry.is_empty() {
        lines.push(pair("Registry", gallery.registry.clone(), muted, color));
    }
    if gallery.size > 0 {
        lines.push(pair(
            "Size",
            crate::extensions::details::size_text(
                usize::try_from(gallery.size).unwrap_or(usize::MAX),
            ),
            muted,
            color,
        ));
    }
    if let Some(license) = &gallery.license {
        lines.push(pair("License", license.clone(), muted, color));
    }
    lines
}

fn version_line(
    line: &crate::extensions::gallery::VersionLine,
    muted: Hsla,
    color: Hsla,
) -> AnyElement {
    let mut text = line.version.clone();
    if let Some(date) = &line.date {
        text = format!("{text} · {date}");
    }
    if line.installed {
        text.push_str(" · installed");
    }
    if let Some(withdrawn) = &line.withdrawn {
        text.push_str(" · withdrawn");
        if let Some(reason) = &withdrawn.reason {
            text.push_str(": ");
            text.push_str(reason.trim_end_matches('.'));
        }
    }
    line_of(
        text,
        if line.withdrawn.is_some() {
            muted
        } else {
            color
        },
    )
}

/// A line that opens `url` in the browser.
fn link_line(label: &'static str, url: &str, color: Hsla) -> AnyElement {
    let target = url.to_owned();
    v_flex()
        .child(
            div()
                .id(SharedString::from(format!("extension-link-{label}")))
                .text_size(zoomed(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx: &mut App| {
                    vireo_ui::link::open(&target, cx);
                })
                .child(label),
        )
        .into_any_element()
}
