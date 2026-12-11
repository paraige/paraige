//! Owners (the people whose wealth is tracked) and banks.

use crate::Timestamp;
use crate::ids::{BankId, OwnerGroupId, OwnerId};

/// A person whose accounts, assets and loans are tracked ("détenteur").
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub id: OwnerId,
    pub display_name: String,
    pub created_at: Timestamp,
}

/// A group of owners ("Couple", "Parents"…), defined in Admin › Owners: a choice of the owner
/// filter that shows the members' parts added up. It holds nothing itself.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerGroup {
    pub id: OwnerGroupId,
    pub name: String,
    /// Sorted by id.
    pub members: Vec<OwnerId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bank {
    pub id: BankId,
    pub name: String,
    /// ISO 3166 code, e.g. "FR", "LU".
    pub country_code: Option<String>,
}
