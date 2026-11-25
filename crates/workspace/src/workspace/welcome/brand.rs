//! What makes the page Vireo's own: the bird perched over the name, in the
//! accent color of the theme, on the flat surface of the editor. Nothing
//! else is drawn behind the page, so it follows a theme change and stays calm.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::{Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div};
use vireo_ui::zoom::zoomed;

use crate::workspace::Workspace;

/// What to show for the version: development builds carry no number.
pub(super) fn version_label(version: &str) -> String {
    if version == "0.0.0" {
        "Development build".to_owned()
    } else {
        format!("Version {version}")
    }
}

/// The name, in lower case, at `size`.
fn name(size: f32) -> impl IntoElement + use<> {
    div()
        .text_size(zoomed(size))
        .line_height(zoomed(size * 1.1))
        .font_weight(FontWeight::SEMIBOLD)
        .child("vireo")
}

/// The mark, the name, what Vireo is and the version. `compact` sets the
/// bird beside the name and the rest on one line, for a narrow page.
pub(super) fn render(compact: bool, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (primary, muted) = (theme.primary, theme.muted_foreground);
    let version = version_label(env!("CARGO_PKG_VERSION"));
    let bird = |size| {
        div()
            .flex_none()
            .text_color(primary)
            .child(Icon::new(IconName::Bird).with_size(zoomed(size)))
    };
    if compact {
        return v_flex()
            .gap(zoomed(6.0))
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .child(bird(24.0))
                    .child(name(34.0)),
            )
            .child(
                div()
                    .text_size(zoomed(13.0))
                    .text_color(muted)
                    .child(format!("A fast, native code editor · {version}")),
            );
    }
    v_flex()
        .gap(zoomed(2.0))
        .child(div().pl(zoomed(3.0)).child(bird(26.0)))
        .child(name(48.0))
        .child(
            div()
                .mt(zoomed(14.0))
                .text_size(zoomed(14.0))
                .text_color(theme.foreground.opacity(0.82))
                .child("A fast, native code editor."),
        )
        .child(
            div()
                .text_size(zoomed(12.0))
                .text_color(muted)
                .child(version),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_has_no_version_number() {
        assert_eq!(version_label("0.0.0"), "Development build");
        assert_eq!(version_label("0.28.0"), "Version 0.28.0");
    }
}
