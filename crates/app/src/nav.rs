//! Application routes (one per page) and how they appear in the sidebar.
//!
//! Detail routes (`AdminAccountDetail(id)`, `HolidayDetail(id)`…) are added by their fiches.

use gpui_kit::assets::IconName;
use paraige_core::analytics::accounts::AccountsFilter;
use paraige_core::analytics::assets::AssetsFilter;
use paraige_core::analytics::recap::RecapFilter;
use paraige_core::analytics::tx_query::TxFilter;
use paraige_core::ids::{AccountId, AssetId, BankId, CsvFormatRowId, HolidayId, LoanId, OwnerId};
use paraige_core::ownership::Holder;

/// The three groups of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Pages,
    Transactions,
    Admin,
}

impl NavSection {
    pub const ALL: [NavSection; 3] = [
        NavSection::Pages,
        NavSection::Transactions,
        NavSection::Admin,
    ];

    pub fn title_key(self) -> &'static str {
        match self {
            NavSection::Pages => "nav.section.pages",
            NavSection::Transactions => "nav.section.transactions",
            NavSection::Admin => "nav.section.admin",
        }
    }
}

/// A page of the application.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    // Pages
    Home,
    Cashflow,
    /// Period and owner preset by the caller (e.g. back from Holdings).
    Recap {
        filter: RecapFilter,
    },
    /// "Détentions": every account, position and loan of the recap (not in the sidebar).
    RecapHoldings {
        filter: RecapFilter,
    },
    /// "Et dans X ans ?" (RUST/26a).
    Projection,
    /// Filters preset by the caller (e.g. a row of the Home page).
    Accounts {
        filter: AccountsFilter,
    },
    /// Filters preset by the caller (e.g. a row of the Home page).
    Assets {
        filter: AssetsFilter,
    },
    Holidays,
    /// A stay: cost, transactions, adjustments (not in the sidebar).
    HolidayDetail {
        id: HolidayId,
    },
    Recurring,
    Loans,
    /// Tracking of one loan: progress, chart, payments, schedule (not in the sidebar).
    LoanDetail {
        id: LoanId,
    },
    // Mouvements
    /// Optional initial filter (from Categories, Cash flow…).
    Transactions {
        filter: Option<TxFilter>,
    },
    /// `prefill`: pattern of a new rule (from a transaction's details).
    Categorization {
        prefill: Option<String>,
    },
    Import,
    /// Preview of a statement before import (not in the sidebar).
    ImportPreview {
        path: std::path::PathBuf,
    },
    // Administration
    AdminOwners,
    AdminBanks,
    /// A bank: its accounts and CSV formats (not in the sidebar).
    AdminBankDetail {
        id: BankId,
    },
    /// Editor of a CSV format of a bank (`row_id`: `None` = new format). Not in the sidebar.
    CsvFormatEditor {
        bank_id: BankId,
        row_id: Option<CsvFormatRowId>,
    },
    /// Wizard creating a CSV format for a bank, from a sample file if given. Not in the sidebar.
    CsvFormatWizard {
        bank_id: BankId,
        sample: Option<std::path::PathBuf>,
    },
    AdminAccounts,
    /// An account: details, balances, last transactions (not in the sidebar).
    AdminAccountDetail {
        id: AccountId,
    },
    AdminAssets,
    /// An asset: position, chart, trades, prices; `owner` filters on one holder.
    AdminAssetDetail {
        asset_id: AssetId,
        owner: Option<OwnerId>,
    },
    AdminLoans,
    /// A loan's characteristics and its recorded payments (not in the sidebar).
    AdminLoanDetail {
        id: LoanId,
    },
    AdminCategories,
    AdminBudgets,
    AdminAlerts,
    Settings,
    /// Debug builds only: every UI building block (`cmd-shift-g`). Not in the sidebar.
    Gallery,
}

/// The page shown, readable by every page (breadcrumb of `layout::page`). Set by the shell;
/// a separate global so that changing it does not wake the observers of `AppData`.
pub struct CurrentRoute(pub Route);

impl gpui_kit::Global for CurrentRoute {}

impl Route {
    /// The page a detail page belongs to: before it in the breadcrumb, highlighted in the
    /// sidebar in its place.
    pub fn parent(&self) -> Option<Route> {
        match self {
            Route::RecapHoldings { filter } => Some(Route::Recap { filter: *filter }),
            Route::LoanDetail { .. } => Some(Route::Loans),
            Route::HolidayDetail { .. } => Some(Route::Holidays),
            Route::AdminBankDetail { .. } => Some(Route::AdminBanks),
            Route::ImportPreview { .. } => Some(Route::Import),
            Route::CsvFormatEditor { bank_id, .. } | Route::CsvFormatWizard { bank_id, .. } => {
                Some(Route::AdminBankDetail { id: *bank_id })
            }
            Route::AdminAccountDetail { .. } => Some(Route::AdminAccounts),
            Route::AdminAssetDetail { .. } => Some(Route::AdminAssets),
            Route::AdminLoanDetail { .. } => Some(Route::AdminLoans),
            _ => None,
        }
    }

    /// Parents of this page, the farthest first ("Banques", "Crédit Mutuel" for a format).
    pub fn ancestors(&self) -> Vec<Route> {
        let mut ancestors = Vec::new();
        let mut current = self.parent();
        while let Some(route) = current {
            current = route.parent();
            ancestors.insert(0, route);
        }
        ancestors
    }

    /// The sidebar entry highlighted for this page: itself, or its farthest parent.
    pub fn sidebar_entry(&self) -> Route {
        self.ancestors()
            .into_iter()
            .next()
            .unwrap_or_else(|| self.clone())
    }

    /// Routes listed in the sidebar, in display order.
    /// "Enable Banking" is added when its fiche (27) is done.
    pub const SIDEBAR: [Route; 21] = [
        Route::Home,
        Route::Cashflow,
        Route::Recap {
            filter: RecapFilter {
                period: None,
                owner: None,
            },
        },
        Route::Projection,
        Route::Accounts {
            filter: AccountsFilter {
                account_type: None,
                owner: None,
            },
        },
        Route::Assets {
            filter: AssetsFilter {
                asset_type: None,
                owner: None,
            },
        },
        Route::Holidays,
        Route::Recurring,
        Route::Loans,
        Route::Transactions { filter: None },
        Route::Categorization { prefill: None },
        Route::Import,
        Route::AdminOwners,
        Route::AdminBanks,
        Route::AdminAccounts,
        Route::AdminAssets,
        Route::AdminLoans,
        Route::AdminCategories,
        Route::AdminBudgets,
        Route::AdminAlerts,
        Route::Settings,
    ];

    /// The Accounts page with these filters.
    pub fn accounts(filter: AccountsFilter) -> Route {
        Route::Accounts { filter }
    }

    /// The Recap page with these filters.
    pub fn recap(filter: RecapFilter) -> Route {
        Route::Recap { filter }
    }

    /// The Assets page with these filters.
    pub fn assets(filter: AssetsFilter) -> Route {
        Route::Assets { filter }
    }

    /// The route opened from the sidebar: its owner filter on the default choice (Admin ›
    /// Owners), for the pages whose route carries it. The other pages read it when they open.
    pub fn with_default_holder(self, holder: Option<Holder>) -> Route {
        let Some(holder) = holder else {
            return self;
        };
        match self {
            Route::Recap { filter } => Route::Recap {
                filter: RecapFilter {
                    owner: Some(holder),
                    ..filter
                },
            },
            Route::Accounts { filter } => Route::Accounts {
                filter: AccountsFilter {
                    owner: Some(holder),
                    ..filter
                },
            },
            Route::Assets { filter } => Route::Assets {
                filter: AssetsFilter {
                    owner: Some(holder),
                    ..filter
                },
            },
            Route::Transactions { filter: None } => Route::Transactions {
                filter: Some(TxFilter {
                    owner: Some(holder),
                    ..TxFilter::default()
                }),
            },
            route => route,
        }
    }

    /// Same page, whatever its filters.
    pub fn same_page(&self, other: &Route) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Stable code of the page, stored in the settings (pages hidden from the sidebar).
    pub fn code(&self) -> &'static str {
        match self {
            Route::Home => "home",
            Route::Cashflow => "cashflow",
            Route::Recap { .. } => "recap",
            Route::RecapHoldings { .. } => "recap_holdings",
            Route::Projection => "projection",
            Route::Accounts { .. } => "accounts",
            Route::Assets { .. } => "assets",
            Route::Holidays => "holidays",
            Route::HolidayDetail { .. } => "holiday_detail",
            Route::Recurring => "recurring",
            Route::Loans => "loans",
            Route::LoanDetail { .. } => "loan_detail",
            Route::Transactions { .. } => "transactions",
            Route::Categorization { .. } => "categorization",
            Route::Import => "import",
            Route::ImportPreview { .. } => "import_preview",
            Route::AdminOwners => "admin_owners",
            Route::AdminBanks => "admin_banks",
            Route::AdminBankDetail { .. } => "admin_bank_detail",
            Route::CsvFormatEditor { .. } => "csv_format_editor",
            Route::CsvFormatWizard { .. } => "csv_format_wizard",
            Route::AdminAccounts => "admin_accounts",
            Route::AdminAccountDetail { .. } => "admin_account_detail",
            Route::AdminAssets => "admin_assets",
            Route::AdminAssetDetail { .. } => "admin_asset_detail",
            Route::AdminLoans => "admin_loans",
            Route::AdminLoanDetail { .. } => "admin_loan_detail",
            Route::AdminCategories => "admin_categories",
            Route::AdminBudgets => "admin_budgets",
            Route::AdminAlerts => "admin_alerts",
            Route::Settings => "settings",
            Route::Gallery => "gallery",
        }
    }

    /// The Settings page always stays in the sidebar (otherwise there would be no way back).
    pub fn can_hide(&self) -> bool {
        *self != Route::Settings
    }

    /// i18n key of the page title (also used as the sidebar label).
    pub fn title_key(&self) -> &'static str {
        match self {
            Route::Home => "nav.home",
            Route::Cashflow => "nav.cashflow",
            Route::Recap { .. } => "nav.recap",
            Route::RecapHoldings { .. } => "nav.recap_holdings",
            Route::Projection => "nav.projection",
            Route::Accounts { .. } => "nav.accounts",
            Route::Assets { .. } => "nav.assets",
            Route::Holidays => "nav.holidays",
            Route::HolidayDetail { .. } => "nav.holiday_detail",
            Route::Recurring => "nav.recurring",
            Route::Loans => "nav.loans",
            Route::LoanDetail { .. } => "nav.loan_detail",
            Route::Transactions { .. } => "nav.transactions",
            Route::Categorization { .. } => "nav.categorization",
            Route::Import => "nav.import",
            Route::ImportPreview { .. } => "nav.import_preview",
            Route::AdminOwners => "nav.admin_owners",
            Route::AdminBanks => "nav.admin_banks",
            Route::AdminBankDetail { .. } => "nav.admin_bank_detail",
            Route::CsvFormatEditor { .. } => "nav.csv_format_editor",
            Route::CsvFormatWizard { .. } => "nav.csv_format_wizard",
            Route::AdminAccounts => "nav.admin_accounts",
            Route::AdminAccountDetail { .. } => "nav.admin_account_detail",
            Route::AdminAssets => "nav.admin_assets",
            Route::AdminAssetDetail { .. } => "nav.admin_asset_detail",
            Route::AdminLoans => "nav.admin_loans",
            Route::AdminLoanDetail { .. } => "nav.admin_loan_detail",
            Route::AdminCategories => "nav.admin_categories",
            Route::AdminBudgets => "nav.admin_budgets",
            Route::AdminAlerts => "nav.admin_alerts",
            Route::Settings => "nav.settings",
            Route::Gallery => "nav.gallery",
        }
    }

    pub fn section(&self) -> NavSection {
        match self {
            Route::Home
            | Route::Cashflow
            | Route::Recap { .. }
            | Route::RecapHoldings { .. }
            | Route::Projection
            | Route::Accounts { .. }
            | Route::Assets { .. }
            | Route::Holidays
            | Route::HolidayDetail { .. }
            | Route::Recurring
            | Route::Loans
            | Route::LoanDetail { .. } => NavSection::Pages,
            Route::Transactions { .. }
            | Route::Categorization { .. }
            | Route::Import
            | Route::ImportPreview { .. } => NavSection::Transactions,
            Route::AdminOwners
            | Route::AdminBanks
            | Route::AdminBankDetail { .. }
            | Route::CsvFormatEditor { .. }
            | Route::CsvFormatWizard { .. }
            | Route::AdminAccounts
            | Route::AdminAccountDetail { .. }
            | Route::AdminAssets
            | Route::AdminAssetDetail { .. }
            | Route::AdminLoans
            | Route::AdminLoanDetail { .. }
            | Route::AdminCategories
            | Route::AdminBudgets
            | Route::AdminAlerts
            | Route::Settings
            | Route::Gallery => NavSection::Admin,
        }
    }

    pub fn icon(&self) -> IconName {
        match self {
            Route::Home => IconName::House,
            Route::Cashflow => IconName::ArrowLeftRight,
            Route::Recap { .. } | Route::RecapHoldings { .. } => IconName::CalendarRange,
            Route::Projection => IconName::TrendingUp,
            Route::Accounts { .. } => IconName::Landmark,
            Route::Assets { .. } => IconName::Gem,
            Route::Holidays | Route::HolidayDetail { .. } => IconName::Plane,
            Route::Recurring => IconName::Repeat,
            Route::Loans | Route::LoanDetail { .. } => IconName::HandCoins,
            Route::Transactions { .. } => IconName::List,
            Route::Categorization { .. } => IconName::Tags,
            Route::Import | Route::ImportPreview { .. } => IconName::Upload,
            Route::AdminOwners => IconName::Users,
            Route::AdminBanks
            | Route::AdminBankDetail { .. }
            | Route::CsvFormatEditor { .. }
            | Route::CsvFormatWizard { .. } => IconName::Building2,
            Route::AdminAccounts | Route::AdminAccountDetail { .. } => IconName::Wallet,
            Route::AdminAssets | Route::AdminAssetDetail { .. } => IconName::Package,
            Route::AdminLoans | Route::AdminLoanDetail { .. } => IconName::ScrollText,
            Route::AdminCategories => IconName::Tag,
            Route::AdminBudgets => IconName::Target,
            Route::AdminAlerts => IconName::Bell,
            Route::Settings => IconName::Settings,
            Route::Gallery => IconName::Palette,
        }
    }
}
