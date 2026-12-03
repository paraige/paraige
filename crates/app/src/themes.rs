//! Colour themes (`themes/paraige.json`, gpui-component theme format): a theme only lists the
//! colours it changes, the others come from gpui-component's light or dark theme.
//!
//! - "Paraige Light" / "Paraige Dark": the default themes, with a tinted table header;
//! - "Premium" (dark: gold and silver), "Océan" (dark blue), "Sable" (warm light).
//!
//! Gains and losses stay green and red in every theme.

use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeRegistry, ThemeSet};
use gpui_kit::{App, Hsla};
use paraige_core::settings::ThemePreference;

const THEMES_JSON: &str = include_str!("../themes/paraige.json");

pub const LIGHT: &str = "Paraige Light";
pub const DARK: &str = "Paraige Dark";
pub const PREMIUM: &str = "Premium";
pub const OCEAN: &str = "Océan";
pub const SAND: &str = "Sable";

thread_local! {
    /// The themes of `themes/paraige.json`, read once (UI thread only: `Rc`).
    static THEMES: Vec<Rc<ThemeConfig>> = {
        let set: ThemeSet =
            serde_json::from_str(THEMES_JSON).expect("themes/paraige.json is valid");
        set.themes.into_iter().map(Rc::new).collect()
    };
}

/// A theme of `themes/paraige.json` (a test checks they all load).
fn raw_config(name: &str) -> Rc<ThemeConfig> {
    THEMES.with(|themes| {
        themes
            .iter()
            .find(|theme| theme.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("theme {name} missing from themes/paraige.json"))
    })
}

/// `ours` over `base`: the colours `ours` lists replace those of `base`, the others stay.
fn merged(ours: &ThemeConfig, base: &ThemeConfig) -> ThemeConfig {
    let mut base = serde_json::to_value(base).expect("a theme serializes");
    let ours = serde_json::to_value(ours).expect("a theme serializes");
    if let (Some(base_colors), Some(our_colors)) =
        (base["colors"].as_object_mut(), ours["colors"].as_object())
    {
        for (key, value) in our_colors {
            if !value.is_null() {
                base_colors.insert(key.clone(), value.clone());
            }
        }
    }
    base["name"] = ours["name"].clone();
    serde_json::from_value(base).expect("a merged theme deserializes")
}

/// A theme of `themes/paraige.json` over gpui-component's default theme of the same mode: the
/// colours it does not list are those of the default theme (and not the component's
/// built-in fallbacks, which differ: e.g. the text of primary buttons).
fn config(name: &str, cx: &App) -> Rc<ThemeConfig> {
    let ours = raw_config(name);
    let registry = ThemeRegistry::global(cx);
    let base = if ours.mode.is_dark() {
        registry.default_dark_theme()
    } else {
        registry.default_light_theme()
    };
    Rc::new(merged(&ours, base))
}

/// (light theme, dark theme) used for a preference. The colour themes are only light or
/// dark: they are put in both places.
fn configs(preference: ThemePreference, cx: &App) -> (Rc<ThemeConfig>, Rc<ThemeConfig>) {
    let (light, dark) = match preference {
        ThemePreference::Light | ThemePreference::Dark | ThemePreference::System => (LIGHT, DARK),
        ThemePreference::Premium => (LIGHT, PREMIUM),
        ThemePreference::Ocean => (LIGHT, OCEAN),
        ThemePreference::Sand => (SAND, DARK),
    };
    (config(light, cx), config(dark, cx))
}

/// Light or dark, for the preferences that fix it (`None`: follow macOS).
fn mode(preference: ThemePreference) -> Option<ThemeMode> {
    match preference {
        ThemePreference::Light | ThemePreference::Sand => Some(ThemeMode::Light),
        ThemePreference::Dark | ThemePreference::Premium | ThemePreference::Ocean => {
            Some(ThemeMode::Dark)
        }
        ThemePreference::System => None,
    }
}

/// Applies a theme preference and repaints every window. `System` copies the current macOS
/// appearance; the shell keeps following it while that preference is active.
pub fn apply(preference: ThemePreference, cx: &mut App) {
    if !cx.has_global::<Theme>() {
        Theme::change(ThemeMode::Light, None, cx);
    }
    let (light, dark) = configs(preference, cx);
    {
        let theme = Theme::global_mut(cx);
        theme.light_theme = light;
        theme.dark_theme = dark;
    }
    match mode(preference) {
        Some(mode) => Theme::change(mode, None, cx),
        None => Theme::sync_system_appearance(None, cx),
    }
}

/// Colours shown on a theme's tile in the Settings.
#[derive(Debug, Clone, Copy)]
pub struct Preview {
    pub background: Hsla,
    pub sidebar: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub success: Hsla,
    pub danger: Hsla,
}

/// The colours of `preference` (its dark variant for `System`, its light one is shown too).
pub fn preview(preference: ThemePreference, dark: bool, cx: &App) -> Preview {
    let (light_config, dark_config) = configs(preference, cx);
    let config = match mode(preference) {
        Some(ThemeMode::Light) => light_config,
        Some(ThemeMode::Dark) => dark_config,
        None if dark => dark_config,
        None => light_config,
    };
    let mut theme = cx.global::<Theme>().clone();
    theme.apply_config(&config);
    Preview {
        background: theme.background,
        sidebar: theme.sidebar,
        foreground: theme.foreground,
        muted: theme.muted_foreground,
        primary: theme.primary,
        secondary: theme.secondary_foreground,
        success: theme.success,
        danger: theme.danger,
    }
}

/// Name of the theme applied now ("Premium"…), for theme-specific chart colours.
pub fn current_name(cx: &App) -> &str {
    cx.global::<Theme>().theme_name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_loads() {
        let set: ThemeSet = serde_json::from_str(THEMES_JSON).unwrap();
        let names: Vec<&str> = set.themes.iter().map(|theme| theme.name.as_ref()).collect();
        assert_eq!(names, [LIGHT, DARK, PREMIUM, OCEAN, SAND]);
        for name in names {
            let theme = raw_config(name);
            // A theme merged over itself is unchanged.
            assert_eq!(merged(&theme, &theme).name, theme.name);
        }
    }
}
