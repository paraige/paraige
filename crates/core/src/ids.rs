//! Identifiers of the stored entities (SQLite `INTEGER PRIMARY KEY`).
//!
//! Plain aliases, not wrapper types: name parameters explicitly (`account_id: AccountId`).

pub type OwnerId = i64;
pub type OwnerGroupId = i64;
pub type BankId = i64;
pub type AccountId = i64;
pub type CategoryId = i64;
pub type RuleId = i64;
pub type TxId = i64;
pub type AssetId = i64;
pub type TradeId = i64;
pub type LoanId = i64;
pub type LoanPaymentId = i64;
pub type HolidayId = i64;
pub type CsvFormatRowId = i64;
pub type ImportBatchId = i64;
