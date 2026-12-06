//! "Détentions": first and last value of every account, position and loan of the recap
//! period (RUST/12-recap.md).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use paraige_core::analytics::recap::{
    self, EntityEvolution, EntityKind, Recap, RecapFilter, RecapPeriod,
};
use paraige_core::snapshot::Snapshot;
use paraige_core::{dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::recap::{filter_bar, total_label};
use crate::ui::forms::owners_label;
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::{layout, locale};

pub struct RecapHoldingsPage {
    filter: RecapFilter,
    years: Vec<i16>,
    /// Data and language the cached content was built with.
    key: ViewKey,
    table: Entity<TableState<SimpleTable>>,
    /// Page opened by a click on each row (account, asset or loan). Shared with the table's click handler.
    row_routes: Rc<RefCell<Vec<Option<Route>>>>,
    _data: Subscription,
}

/// The holdings table; a click opens the row's page, if it has one.
fn holdings_table(
    routes: Rc<RefCell<Vec<Option<Route>>>>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TableState<SimpleTable>> {
    SimpleTable::new(columns(), Vec::new())
        .empty_message(tr("recap.empty"))
        .on_row_click(move |index, _, cx| {
            let route = routes.borrow().get(index).cloned().flatten();
            if let Some(route) = route {
                app_state::navigate_to(route, cx);
            }
        })
        .into_state(window, cx)
}

impl RecapHoldingsPage {
    pub fn new(filter: RecapFilter, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let row_routes = Rc::new(RefCell::new(Vec::new()));
        let table = holdings_table(row_routes.clone(), window, cx);
        let mut page = RecapHoldingsPage {
            filter,
            years: Vec::new(),
            key: app_state::view_key(cx),
            table,
            row_routes,
            _data: cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    // Rebuilt: the column titles follow the language.
                    this.table = holdings_table(this.row_routes.clone(), window, cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
        };
        page.refresh(cx);
        page
    }

    fn period(&self) -> RecapPeriod {
        self.filter
            .period
            .unwrap_or(RecapPeriod::Year(dates::today().year()))
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        self.years = recap::recap_years(&snapshot);
        let recap = recap::recap(&snapshot, self.period(), self.filter.owner, dates::today());
        let (rows, footer) = match &recap {
            Some(recap) => (
                recap
                    .entities
                    .iter()
                    .map(|entity| row(&snapshot, entity, cx))
                    .collect(),
                Some(footer(recap)),
            ),
            None => (Vec::new(), None),
        };
        *self.row_routes.borrow_mut() = recap
            .iter()
            .flat_map(|recap| &recap.entities)
            .map(|entity| match (entity.account_id, entity.asset_id) {
                (Some(id), _) => Some(Route::AdminAccountDetail { id }),
                (_, Some(asset_id)) => Some(Route::AdminAssetDetail {
                    asset_id,
                    owner: entity.owner_id,
                }),
                _ => entity.loan_id.map(|id| Route::LoanDetail { id }),
            })
            .collect();
        self.table.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows, footer);
            state.refresh(cx);
        });
        cx.notify();
    }
}

impl Render for RecapHoldingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let back_filter = self.filter;
        let actions =
            h_flex()
                .gap_6()
                .child(filter_bar(&self.years, self.filter, self.period(), cx, {
                    let page = cx.entity().downgrade();
                    move |filter, cx| {
                        let _ = page.update(cx, |this, cx| {
                            this.filter = filter;
                            this.refresh(cx);
                        });
                    }
                }));
        let back = Button::new("back-to-recap")
            .label(tr("nav.recap"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(move |_, _, cx| app_state::navigate_to(Route::recap(back_filter), cx));
        let height = (window.viewport_size().height - px(200.)).max(px(320.));
        let content = v_flex()
            .gap_3()
            .child(h_flex().child(back))
            .child(div().h(height).child(DataTable::new(&self.table)));
        layout::page(cx, tr("nav.recap_holdings"), actions, content)
    }
}

fn columns() -> Vec<ColumnDef> {
    vec![
        // 1 100 px in all: fits the page at the default window width. Dates and labels are
        // the longest texts ("2026-01-03 → 2026-12-03" in English).
        ColumnDef::text("owner", tr("recap.owner"), 115.),
        ColumnDef::text("label", tr("recap.label"), 225.),
        ColumnDef::text("type", tr("recap.type"), 140.),
        ColumnDef::text("dates", tr("recap.dates"), 200.),
        ColumnDef::number("amounts", tr("recap.amounts"), 230.),
        ColumnDef::number("diff", tr("cashflow.difference"), 110.),
        ColumnDef::number("pct", tr("recap.pct"), 78.),
    ]
}

fn row(s: &Snapshot, entity: &EntityEvolution, cx: &App) -> Vec<Cell> {
    let locale = locale(cx);
    let (owner, label) = match entity.kind {
        EntityKind::Account => {
            let account = entity.account_id.and_then(|id| s.account(id));
            (
                account.map(|account| owners_label(s, &account.owners, locale)),
                entity.account_id.map(|id| s.account_label(id)),
            )
        }
        EntityKind::Asset => (
            entity
                .owner_id
                .and_then(|id| s.owner(id))
                .map(|owner| owner.display_name.clone()),
            entity
                .asset_id
                .and_then(|id| s.asset(id))
                .map(|asset| asset.label.clone()),
        ),
        EntityKind::Loan => {
            let loan = entity
                .loan_id
                .and_then(|id| s.loans.iter().find(|loan| loan.id == id));
            (
                loan.map(|loan| owners_label(s, &loan.owners, locale)),
                loan.map(|loan| loan.name.clone()),
            )
        }
    };
    let dates = format!(
        "{} → {}",
        format::date(entity.first_date, locale),
        format::date(entity.last_date, locale)
    );
    vec![
        Cell::Muted(owner.unwrap_or_default().into()),
        Cell::Text(label.unwrap_or_default().into()),
        Cell::Muted(tr(entity.kind_type.i18n_key())),
        Cell::Muted(SharedString::from(dates)),
        Cell::Evolution {
            first: entity.first_value,
            last: entity.last_value,
        },
        Cell::MoneyColored(entity.diff),
        Cell::Percent(entity.pct),
    ]
}

fn footer(recap: &Recap) -> Vec<Cell> {
    vec![
        Cell::Text(total_label(recap)),
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Evolution {
            first: recap.total.first_value,
            last: recap.total.last_value,
        },
        Cell::MoneyColored(recap.total.diff),
        Cell::Percent(recap.total.pct),
    ]
}
