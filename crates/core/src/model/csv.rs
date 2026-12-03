//! Stored CSV format of a bank. The JSON definition is detailed in RUST/19-csv-moteur.md.

use crate::Timestamp;
use crate::ids::{BankId, CsvFormatRowId};

#[derive(Debug, Clone, PartialEq)]
pub struct CsvFormatRecord {
    pub id: CsvFormatRowId,
    pub bank_id: BankId,
    /// Stable identifier, e.g. "BOURSOBANK_ACCOUNT_V1".
    pub format_id: String,
    pub definition_json: String,
    pub enabled: bool,
    pub updated_at: Timestamp,
}
