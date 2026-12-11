//! Administration › Détenteurs: list, new owner, rename, delete (RUST/13); the groups of
//! owners and the owner filter's settings (`admin_owner_groups`).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div,
};
use paraige_core::admin;
use paraige_core::ids::OwnerId;
use paraige_core::text::search_key;

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::pages::admin_forms::OwnerForm;
use crate::ui::mini_table::{flex_col, mini_table_clickable, num_col};
use crate::ui::{feedback, layout};

pub struct AdminOwnersPage {
    _data: Subscription,
}

impl AdminOwnersPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminOwnersPage {
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for AdminOwnersPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let new_owner = Button::new("new-owner")
            .label(tr("admin.owner_new"))
            .icon(IconName::Plus)
            .primary()
            .small()
            .on_click(|_, window, cx| OwnerForm::open(None, window, cx));

        let mut owners: Vec<&paraige_core::model::Owner> = snapshot.owners.iter().collect();
        owners.sort_by_key(|owner| search_key(&owner.display_name));
        let ids: Vec<OwnerId> = owners.iter().map(|owner| owner.id).collect();
        let count = |n: usize| div().child(n.to_string()).into_any_element();
        let rows: Vec<Vec<AnyElement>> = owners
            .iter()
            .map(|owner| {
                let usage = admin::owner_usage(&snapshot, owner.id);
                vec![
                    div().child(owner.display_name.clone()).into_any_element(),
                    count(usage.accounts),
                    count(usage.trades),
                    count(usage.loans),
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            owner
                                .created_at
                                .strftime(paraige_core::format::date_pattern(crate::ui::locale(cx)))
                                .to_string(),
                        )
                        .into_any_element(),
                ]
            })
            .collect();

        let content = if rows.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Users,
                tr("admin.owners_empty"),
                tr("admin.owners_empty_text"),
                None,
            )
        } else {
            layout::card(
                cx,
                None,
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("admin.click_to_edit")),
                    )
                    .child(mini_table_clickable(
                        cx,
                        "owner-row",
                        &[
                            flex_col(tr("admin.owner_name")),
                            num_col(tr("admin.col_accounts"), 90.),
                            num_col(tr("admin.col_trades"), 130.),
                            num_col(tr("admin.col_loans"), 90.),
                            num_col(tr("admin.col_created"), 110.),
                        ],
                        rows,
                        move |index, window, cx| OwnerForm::open(Some(ids[index]), window, cx),
                    )),
            )
        };
        layout::page(
            cx,
            tr("nav.admin_owners"),
            new_owner,
            v_flex()
                .max_w(gpui_kit::px(900.))
                .gap_4()
                .child(content)
                .child(super::admin_owner_groups::groups_card(cx))
                .child(super::admin_owner_groups::filter_card(cx)),
        )
    }
}
