//! Actions on transactions shared by the pages that show a `TxList` (Transactions, Cash flow…).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::select::Select;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{App, ClickEvent, Div, FontWeight, ParentElement as _, Styled as _, Window, div};
use paraige_core::ids::{CategoryId, TxId};

use crate::app_state;
use crate::i18n::tr;
use crate::ui::feedback;
use crate::ui::forms::ChoiceSelect;

/// Sets the category of `ids` (`None` = uncategorized), then reloads the data and confirms.
pub fn apply_category(ids: Vec<TxId>, category: Option<CategoryId>, cx: &mut App) {
    let count = ids.len();
    app_state::run_write_then(
        cx,
        tr("transactions.category_failed"),
        move |db| db.write(|conn| paraige_store::txs::set_category(conn, &ids, category)),
        move |_, cx| {
            let message = rust_i18n::t!("transactions.category_done", count = count).into_owned();
            feedback::notify_success(cx, message);
        },
    );
}

/// "3 sélectionné(s) · Catégorie [▾] [Appliquer] … [Désélectionner]", under a list with a
/// selection. `on_apply` reads the select and calls `apply_category`.
pub fn category_bar(
    cx: &App,
    selected: usize,
    select: &ChoiceSelect,
    on_apply: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let text = rust_i18n::t!("transactions.selected", count = selected).into_owned();
    h_flex()
        // Wraps in a narrow column (Categorization adds a button).
        .flex_wrap()
        .gap_3()
        .gap_y_2()
        .px_4()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().primary)
        .bg(cx.theme().muted)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(text))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("transactions.category")),
        )
        .child(
            div().w_56().child(
                Select::new(select)
                    .small()
                    .placeholder(tr("transactions.choose_category")),
            ),
        )
        .child(
            Button::new("apply-category")
                .label(tr("transactions.apply"))
                .primary()
                .small()
                .on_click(on_apply),
        )
        .child(div().flex_1())
        .child(
            Button::new("clear-selection")
                .label(tr("transactions.deselect"))
                .ghost()
                .small()
                .on_click(on_clear),
        )
}
