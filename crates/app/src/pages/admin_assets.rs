//! Administration › Actifs: assets grouped by type, holders, last price (orange when old),
//! price source and the result of its last update, "Mettre à jour les cours", new asset
//! (RUST/15, RUST/17).

use gpui_kit::assets::IconName;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};
use paraige_core::analytics::valuation;
use paraige_core::assets_admin;
use paraige_core::model::{Asset, AssetType};
use paraige_core::{dates, format};

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::AssetForm;
use crate::price_fetcher;
use crate::ui::mini_table::{flex_col, mini_table, num_col, text_col};
use crate::ui::{feedback, layout, locale};

/// A quoted asset whose last price is older than this is shown in orange.
const STALE_PRICE_DAYS: i64 = 7;

pub struct AdminAssetsPage {
    _data: Subscription,
}

impl AdminAssetsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminAssetsPage {
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for AdminAssetsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let today = dates::today();
        let locale = locale(cx);
        let stale_before = dates::add_days(today, -STALE_PRICE_DAYS);
        let muted = cx.theme().muted_foreground;
        let mut groups = v_flex().gap_4();
        for asset_type in AssetType::ALL {
            let assets: Vec<&Asset> = snapshot
                .assets
                .iter()
                .filter(|asset| asset.asset_type == asset_type)
                .collect();
            if assets.is_empty() {
                continue;
            }
            let rows: Vec<Vec<AnyElement>> = assets
                .iter()
                .map(|asset| {
                    let asset_id = asset.id;
                    let holders = assets_admin::holders(&snapshot, asset.id, today)
                        .into_iter()
                        .filter(|holder| !holder.quantity.is_zero())
                        .filter_map(|holder| {
                            let owner = snapshot.owner(holder.owner_id)?;
                            Some(format!(
                                "{} {}",
                                owner.display_name,
                                format::decimal(holder.quantity, 4, locale)
                            ))
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let price = valuation::latest_quote_at(&snapshot, asset.id, today);
                    let last_price = match price {
                        Some(point) => {
                            let stale =
                                asset.price_source.is_automatic() && point.date < stale_before;
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if stale { cx.theme().warning } else { muted })
                                        .child(format::date(point.date, locale)),
                                )
                                .child(div().child(format::price_in(
                                    point.price,
                                    4,
                                    &point.currency,
                                    locale,
                                )))
                        }
                        None => h_flex().justify_end().text_color(muted).child("—"),
                    };
                    let failed = snapshot
                        .fetch_status(asset.id)
                        .and_then(|status| status.last_error.clone());
                    let source = div()
                        .w_full()
                        .truncate()
                        .text_color(if failed.is_some() {
                            cx.theme().danger
                        } else {
                            muted
                        })
                        .child(match &failed {
                            Some(_) => {
                                format!("⚠ {}", price_fetcher::source_label(&asset.price_source))
                            }
                            None => price_fetcher::source_label(&asset.price_source),
                        })
                        .into_any_element();
                    vec![
                        div()
                            .w_full()
                            .truncate()
                            .text_color(muted)
                            .child(asset.code.clone())
                            .into_any_element(),
                        Button::new(ElementId::NamedInteger(
                            "asset-open".into(),
                            asset.id as u64,
                        ))
                        .label(asset.label.clone())
                        .link()
                        .small()
                        .on_click(move |_, _, cx| {
                            app_state::navigate_to(
                                Route::AdminAssetDetail {
                                    asset_id,
                                    owner: None,
                                },
                                cx,
                            )
                        })
                        .into_any_element(),
                        div()
                            .w_full()
                            .truncate()
                            .text_color(muted)
                            .child(holders)
                            .into_any_element(),
                        source,
                        last_price.into_any_element(),
                    ]
                })
                .collect();
            groups = groups.child(layout::card(
                cx,
                Some(tr(asset_type.i18n_key())),
                mini_table(
                    cx,
                    &[
                        text_col(tr("asset.code"), 220.),
                        flex_col(tr("asset.label")),
                        text_col(tr("admin.owners"), 260.),
                        text_col(tr("asset.price_source"), 150.),
                        num_col(tr("asset.last_price"), 200.),
                    ],
                    rows,
                    None,
                ),
            ));
        }
        let running = app_state::data(cx).fetch_running;
        let actions = h_flex()
            .gap_2()
            .child(
                Button::new("fetch-prices")
                    .label(if running {
                        tr("fetch.running")
                    } else {
                        tr("fetch.update_all")
                    })
                    .icon(IconName::RefreshCw)
                    .loading(running)
                    .disabled(running)
                    .small()
                    .on_click(|_, _, cx| price_fetcher::run_now(cx, None)),
            )
            .child(
                Button::new("new-asset")
                    .label(tr("asset.new"))
                    .icon(IconName::Plus)
                    .primary()
                    .small()
                    .on_click(|_, window, cx| AssetForm::open(None, window, cx)),
            );
        let content = if snapshot.assets.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Package,
                tr("asset.empty"),
                tr("asset.empty_text"),
                None,
            )
            .into_any_element()
        } else {
            groups.into_any_element()
        };
        layout::page(cx, tr("nav.admin_assets"), actions, content)
    }
}
