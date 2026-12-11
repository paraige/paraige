//! Domain entities: plain data structs, one file per group.
//!
//! Each insertable entity has a `NewXxx` twin without `id` nor technical timestamps: it is
//! what the repositories' `insert` functions take (see `RUST/03-database.md`).
//!
//! Each enum has `ALL`, `code()` (stable text stored in the database), `from_code()` and
//! `i18n_key()` (key of its label in `locales/app.yml`).

mod accounts;
mod assets;
mod csv;
mod fx;
mod holidays;
mod loans;
mod people;
mod txs;

pub use accounts::{Account, AccountType, BalancePoint, BalanceSource, NewAccount};
pub use assets::{
    Asset, AssetType, FetchStatus, NewAsset, NewTrade, PricePoint, PriceSource, Trade, TradeSide,
};
pub use csv::CsvFormatRecord;
pub use fx::FxRate;
pub use holidays::{Holiday, HolidayLink, LinkMode, NewHoliday};
pub use loans::{Loan, LoanPayment, NewLoan, NewLoanPayment};
pub use people::{Bank, Owner, OwnerGroup};
pub use txs::{Budget, Category, CategoryRule, ImportBatch, MatchType, NewImportBatch, NewTx, Tx};
