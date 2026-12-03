//! Chart colors. The only hard-coded colors of the app (with `themes/paraige.json`): a palette
//! validated for contrast and color blindness, in light, dark and Premium variants
//! (RUST/06-ui-kit.md §5).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, rgb};

/// Categorical series, in a fixed order: blue, orange, aqua, yellow, magenta, green, violet, red.
const SERIES_LIGHT: [u32; 8] = [
    0x2a78d6, 0xeb6834, 0x1baf7a, 0xeda100, 0xe87ba4, 0x008300, 0x6250d6, 0xe34948,
];
const SERIES_DARK: [u32; 8] = [
    0x3987e5, 0xd95926, 0x199e70, 0xc98500, 0xd55181, 0x008300, 0x9085e9, 0xe66767,
];

/// Premium theme: gold and copper first; checked with the dataviz validator on the Premium
/// background (#23211e). Silver is too grey to tell a series apart: it colours "Others".
const SERIES_PREMIUM: [u32; 8] = [
    0xb98a1c, 0x3a86de, 0xc4622d, 0x16998f, 0x8d74e0, 0xd4527e, 0x6d9a2a, 0xc46bc0,
];
/// Premium: "Others" in silver.
const OTHERS_PREMIUM: u32 = 0xaeb4bf;

/// Single-hue scale (blue), intensities 1 to 4.
const SEQUENTIAL_LIGHT: [u32; 4] = [0x86b6ef, 0x5598e7, 0x2a78d6, 0x184f95];
const SEQUENTIAL_DARK: [u32; 4] = [0x184f95, 0x256abf, 0x3987e5, 0x86b6ef];
/// Premium: gold scale.
const SEQUENTIAL_PREMIUM: [u32; 4] = [0x6e5626, 0x9a7a35, 0xc9a24a, 0xe6cd8a];

fn is_premium(cx: &App) -> bool {
    crate::themes::current_name(cx) == crate::themes::PREMIUM
}

/// Number of distinct series colors: beyond, group the smallest series into "Others".
pub const SERIES_COUNT: usize = 8;

pub fn is_dark(cx: &App) -> bool {
    cx.theme().mode.is_dark()
}

/// Color of series `index`. The index must be the **stable position of the entity** (e.g. the
/// account's position in the list sorted by id), not its rank: an account keeps its color when
/// a filter hides others.
pub fn series(index: usize, cx: &App) -> Hsla {
    let colors = if is_premium(cx) {
        SERIES_PREMIUM
    } else if is_dark(cx) {
        SERIES_DARK
    } else {
        SERIES_LIGHT
    };
    rgb(colors[index % SERIES_COUNT]).into()
}

/// Sequential intensity 1 to 4 (0 = nothing: use `theme.muted`).
pub fn sequential(level: u8, cx: &App) -> Hsla {
    let colors = if is_premium(cx) {
        SEQUENTIAL_PREMIUM
    } else if is_dark(cx) {
        SEQUENTIAL_DARK
    } else {
        SEQUENTIAL_LIGHT
    };
    let level = usize::from(level.clamp(1, 4)) - 1;
    rgb(colors[level]).into()
}

/// Color of the "Others" group.
pub fn others(cx: &App) -> Hsla {
    if is_premium(cx) {
        return rgb(OTHERS_PREMIUM).into();
    }
    cx.theme().muted_foreground.opacity(0.6)
}
