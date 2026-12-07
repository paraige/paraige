//! Shared UI building blocks, so that every page looks the same and stays short to write.
//! They wrap gpui-component; no business logic here (RUST/06-ui-kit.md).

pub mod charts;
pub mod feedback;
pub mod filters;
pub mod forms;
pub mod help;
pub mod kpi;
pub mod layout;
pub mod mini_table;
pub mod palette;
pub mod selection;
pub mod table;
pub mod tx_actions;
pub mod tx_details;
pub mod tx_list;
pub mod values;

use gpui_kit::App;
use paraige_core::settings::Locale;

/// Current UI language (for formatting amounts and dates).
pub fn locale(cx: &App) -> Locale {
    crate::app_state::settings(cx).locale
}
