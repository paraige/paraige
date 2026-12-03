//! Owners (the people whose wealth is tracked) and banks.

use crate::Timestamp;
use crate::ids::{BankId, OwnerId};

/// A person whose accounts, assets and loans are tracked ("détenteur").
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub id: OwnerId,
    pub display_name: String,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bank {
    pub id: BankId,
    pub name: String,
    /// ISO 3166 code, e.g. "FR", "LU".
    pub country_code: Option<String>,
}
