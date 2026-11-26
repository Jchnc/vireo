//! What makes the page Vireo's own: the bird perched over the name, centered, in the
//! accent color of the theme, on the flat surface of the editor. Nothing
//! else is drawn behind the page, so it follows a theme change and stays calm.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, v_flex};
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

/// The mark, the name, what Vireo is and the version, centered over one another. `compact`
/// sets the name smaller, for a narrow page.
pub(super) fn render(compact: bool, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (primary, muted) = (theme.primary, theme.muted_foreground);
    let (bird, name_size) = if compact { (24.0, 38.0) } else { (28.0, 46.0) };
    v_flex()
        .items_center()
        .gap(zoomed(2.0))
        .child(
            div()
                .text_color(primary)
                .child(Icon::new(IconName::Bird).with_size(zoomed(bird))),
        )
        .child(name(name_size))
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
                .child(version_label(env!("CARGO_PKG_VERSION"))),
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
