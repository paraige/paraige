//! One file per page. `build` creates the view shown for a route.

mod accounts;
mod admin_account_detail;
mod admin_accounts;
mod admin_alerts;
mod admin_asset_detail;
mod admin_assets;
mod admin_banks;
mod admin_budgets;
mod admin_categories;
mod admin_forms;
mod admin_loans;
mod admin_owner_groups;
mod admin_owners;
mod assets;
mod cashflow;
mod categorization;
mod categorization_rules;
mod csv_format;
mod gallery;
mod holiday_detail;
mod holidays;
mod home;
mod home_financial;
mod import;
mod import_preview;
mod loan_forms;
mod loans;
mod projection;
mod recap;
mod recap_holdings;
mod recurring;
pub mod settings;
mod settings_bank_sync;
mod settings_encryption;
mod settings_scripts;
mod settings_secrets;
mod settings_themes;
mod transactions;
mod welcome;

use gpui_kit::{AnyView, App, AppContext as _, Window};

pub use admin_forms::open_sheet;
pub use import::import_files;

use crate::nav::Route;

/// Creates the view of `route`. Pages are rebuilt on each navigation (cheap: they hold
/// only filters and an already computed view model).
pub fn build(route: &Route, window: &mut Window, cx: &mut App) -> AnyView {
    match route {
        Route::Home => cx.new(home::HomePage::new).into(),
        Route::Cashflow => cx.new(|cx| cashflow::CashflowPage::new(window, cx)).into(),
        Route::Transactions { filter } => cx
            .new(|cx| transactions::TransactionsPage::new(filter.clone(), window, cx))
            .into(),
        Route::Assets { filter } => cx
            .new(|cx| assets::AssetsPage::new(*filter, window, cx))
            .into(),
        Route::Accounts { filter } => cx
            .new(|cx| accounts::AccountsPage::new(*filter, window, cx))
            .into(),
        Route::Recap { filter } => cx
            .new(|cx| recap::RecapPage::new(*filter, window, cx))
            .into(),
        Route::RecapHoldings { filter } => cx
            .new(|cx| recap_holdings::RecapHoldingsPage::new(*filter, window, cx))
            .into(),
        Route::AdminOwners => cx.new(admin_owners::AdminOwnersPage::new).into(),
        Route::AdminAlerts => cx.new(admin_alerts::AdminAlertsPage::new).into(),
        Route::AdminBanks => cx.new(admin_banks::AdminBanksPage::new).into(),
        Route::AdminBankDetail { id } => cx
            .new(|cx| admin_banks::AdminBankDetailPage::new(*id, cx))
            .into(),
        Route::CsvFormatEditor { bank_id, row_id } => cx
            .new(|cx| csv_format::CsvFormatPage::editor(*bank_id, *row_id, window, cx))
            .into(),
        Route::CsvFormatWizard { bank_id, sample } => cx
            .new(|cx| csv_format::CsvFormatPage::wizard(*bank_id, sample.clone(), window, cx))
            .into(),
        Route::Import => cx.new(|cx| import::ImportPage::new(window, cx)).into(),
        Route::ImportPreview { path } => cx
            .new(|cx| import_preview::ImportPreviewPage::new(path.clone(), window, cx))
            .into(),
        Route::AdminAccounts => cx.new(admin_accounts::AdminAccountsPage::new).into(),
        Route::AdminAccountDetail { id } => cx
            .new(|cx| admin_account_detail::AdminAccountDetailPage::new(*id, window, cx))
            .into(),
        Route::AdminCategories => cx.new(admin_categories::AdminCategoriesPage::new).into(),
        Route::AdminBudgets => cx.new(admin_budgets::AdminBudgetsPage::new).into(),
        Route::AdminAssets => cx.new(admin_assets::AdminAssetsPage::new).into(),
        Route::AdminAssetDetail { asset_id, owner } => cx
            .new(|cx| admin_asset_detail::AdminAssetDetailPage::new(*asset_id, *owner, window, cx))
            .into(),
        Route::Loans => cx.new(loans::LoansPage::new).into(),
        Route::LoanDetail { id } => cx
            .new(|cx| loans::LoanDetailPage::new(*id, window, cx))
            .into(),
        Route::AdminLoans => cx.new(admin_loans::AdminLoansPage::new).into(),
        Route::AdminLoanDetail { id } => cx
            .new(|cx| admin_loans::AdminLoanDetailPage::new(*id, window, cx))
            .into(),
        Route::Categorization { prefill } => cx
            .new(|cx| categorization::CategorizationPage::new(prefill.clone(), window, cx))
            .into(),
        Route::Holidays => cx.new(|cx| holidays::HolidaysPage::new(window, cx)).into(),
        Route::HolidayDetail { id } => cx
            .new(|cx| holiday_detail::HolidayDetailPage::new(*id, window, cx))
            .into(),
        Route::Projection => cx
            .new(|cx| projection::ProjectionPage::new(window, cx))
            .into(),
        Route::Recurring => cx
            .new(|cx| recurring::RecurringPage::new(window, cx))
            .into(),
        Route::Settings => cx.new(|cx| settings::SettingsPage::new(window, cx)).into(),
        Route::Gallery => cx.new(|cx| gallery::GalleryPage::new(window, cx)).into(),
    }
}
