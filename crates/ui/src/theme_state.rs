//! The installed themes and which one is showing, shared by the whole
//! application: startup picks one, the theme picker switches, hot reload
//! and extensions add more.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::{App, Global};
use vireo_theme::{Appearance, Theme, ThemeRegistry};

use crate::theme::apply_theme;

const SETTINGS_FILE: &str = "theme.json";

struct ThemeState {
    registry: ThemeRegistry,
    active: String,
}

impl Global for ThemeState {}

/// Installs `registry` and shows `preferred` when it exists, otherwise the
/// default theme for `appearance`.
pub fn install_themes(
    registry: ThemeRegistry,
    preferred: Option<&str>,
    appearance: Appearance,
    cx: &mut App,
) {
    let theme = preferred
        .and_then(|name| registry.get(name))
        .unwrap_or_else(|| registry.default_for(appearance));
    let active = theme.name.clone();
    apply_theme(Arc::clone(theme), cx);
    cx.set_global(ThemeState { registry, active });
}

/// Names and appearance of every installed theme, sorted by name.
pub fn theme_names(cx: &App) -> Vec<(String, Appearance)> {
    let Some(state) = cx.try_global::<ThemeState>() else {
        return Vec::new();
    };
    let mut names: Vec<(String, Appearance)> = state
        .registry
        .names()
        .filter_map(|name| {
            let theme = state.registry.get(name)?;
            Some((name.to_owned(), theme.appearance))
        })
        .collect();
    names.sort_by_key(|(name, _)| name.to_lowercase());
    names
}

/// The installed theme called `name`, for drawing a preview of it.
pub fn theme_named(name: &str, cx: &App) -> Option<Arc<Theme>> {
    cx.try_global::<ThemeState>()?
        .registry
        .get(name)
        .map(Arc::clone)
}

/// The theme showing now.
pub fn active_theme_name(cx: &App) -> Option<String> {
    cx.try_global::<ThemeState>()
        .map(|state| state.active.clone())
}

/// Shows the theme called `name`; returns whether it exists.
pub fn select_theme(name: &str, cx: &mut App) -> bool {
    let Some(theme) = cx
        .try_global::<ThemeState>()
        .and_then(|state| state.registry.get(name))
        .map(Arc::clone)
    else {
        return false;
    };
    apply_theme(theme, cx);
    name.clone_into(&mut cx.global_mut::<ThemeState>().active);
    true
}

/// Shows the default theme for `appearance`, as at a start without a theme
/// chosen; returns its name.
pub fn select_default_theme(appearance: Appearance, cx: &mut App) -> Option<String> {
    let theme = Arc::clone(
        cx.try_global::<ThemeState>()?
            .registry
            .default_for(appearance),
    );
    let name = theme.name.clone();
    apply_theme(theme, cx);
    name.clone_into(&mut cx.global_mut::<ThemeState>().active);
    Some(name)
}

/// Changes the installed themes, then shows the active one again so edits
/// to it take effect. Returns the theme now showing.
pub fn update_themes(cx: &mut App, update: impl FnOnce(&mut ThemeRegistry)) -> Option<Arc<Theme>> {
    let state = cx.try_global::<ThemeState>()?;
    let active = state.active.clone();
    let mut registry = std::mem::replace(
        &mut cx.global_mut::<ThemeState>().registry,
        ThemeRegistry::with_builtins(),
    );
    update(&mut registry);
    let theme = registry.get(&active).map(Arc::clone);
    cx.global_mut::<ThemeState>().registry = registry;
    if let Some(theme) = &theme {
        apply_theme(Arc::clone(theme), cx);
    }
    theme
}

/// Replaces the font overrides from the user's settings and shows the
/// active theme with them.
pub fn set_font_overrides(overrides: crate::theme::FontOverrides, cx: &mut App) {
    cx.set_global(overrides);
    if let Some(name) = active_theme_name(cx) {
        select_theme(&name, cx);
    }
}

/// Zooms the whole interface to `factor` and shows the active theme again at that size; returns
/// the zoom that was set, which is `factor` kept within the limits.
pub fn set_zoom(factor: f32, cx: &mut App) -> f32 {
    let factor = crate::zoom::set(factor);
    if let Some(name) = active_theme_name(cx) {
        select_theme(&name, cx);
    }
    factor
}

/// The points the text of the editors is larger than the fonts say, or smaller when negative.
pub fn editor_font_offset(cx: &App) -> f32 {
    cx.try_global::<crate::theme::FontOverrides>()
        .map_or(0.0, |overrides| overrides.editor_size_offset)
}

/// Makes the text of the editors `offset` points larger than the fonts say, within limits, and
/// shows the active theme again at that size; returns the offset that was set.
pub fn set_editor_font_offset(offset: f32, cx: &mut App) -> f32 {
    let offset = if offset.is_finite() {
        offset.clamp(-12.0, 40.0)
    } else {
        0.0
    };
    let mut overrides = cx
        .try_global::<crate::theme::FontOverrides>()
        .cloned()
        .unwrap_or_default();
    overrides.editor_size_offset = offset;
    set_font_overrides(overrides, cx);
    offset
}

/// The theme chosen last time, saved in `config_dir`.
pub fn saved_theme(config_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(config_dir.join(SETTINGS_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("theme")?.as_str().map(str::to_owned)
}

/// Remembers `name` as the chosen theme in `config_dir`.
pub fn save_theme(config_dir: &Path, name: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let text = serde_json::to_string_pretty(&serde_json::json!({ "theme": name }))
        .map_err(std::io::Error::other)?;
    std::fs::write(config_dir.join(SETTINGS_FILE), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_theme_round_trips() {
        let dir = std::env::temp_dir().join(format!("vireo-theme-test-{}", std::process::id()));
        save_theme(&dir, "Night \"Owl\"").expect("writable");
        assert_eq!(saved_theme(&dir).as_deref(), Some("Night \"Owl\""));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(saved_theme(&dir), None);
    }
}
