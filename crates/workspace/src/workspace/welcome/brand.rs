//! What makes the page Vireo's own: the bird perched over the name, a
//! hairline branch under it that fades away, and behind everything a wash of
//! the accent that thins out from the top corner, with the bird again, very
//! faint, in the bottom one. All of it is drawn from the colors of the theme,
//! so it follows a theme change.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::{
    Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div, linear_color_stop,
    linear_gradient, px,
};
use vireo_ui::zoom::zoomed;

use crate::workspace::Workspace;

/// How wide the branch under the name is.
const BRANCH: f32 = 168.0;
/// Side of the faint bird in the corner.
const WATERMARK: f32 = 440.0;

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
                .mt(zoomed(10.0))
                .h(px(1.0))
                .w(zoomed(BRANCH))
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(primary.opacity(0.85), 0.0),
                    linear_color_stop(primary.opacity(0.0), 1.0),
                )),
        )
        .child(
            div()
                .mt(zoomed(12.0))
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

/// The layer behind the page, as large as its parent, which must clip it.
pub(super) fn backdrop(cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (primary, foreground) = (theme.primary, theme.foreground);
    div()
        .absolute()
        .size_full()
        .bg(linear_gradient(
            158.0,
            linear_color_stop(primary.opacity(0.11), 0.0),
            linear_color_stop(primary.opacity(0.0), 0.62),
        ))
        .child(
            div()
                .absolute()
                .right(zoomed(-84.0))
                .bottom(zoomed(-96.0))
                .text_color(foreground.opacity(0.02))
                .child(Icon::new(IconName::Bird).with_size(zoomed(WATERMARK))),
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
