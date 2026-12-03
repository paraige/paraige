//! Holidays and the transactions explicitly included in or excluded from them.

use crate::ids::{HolidayId, OwnerId, TxId};
use crate::{Date, Money, Timestamp};

#[derive(Debug, Clone, PartialEq)]
pub struct Holiday {
    pub id: HolidayId,
    /// `None` = shared by all owners.
    pub owner_id: Option<OwnerId>,
    pub title: String,
    pub date_from: Date,
    pub date_to: Date,
    pub description: Option<String>,
    pub budget: Option<Money>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewHoliday {
    pub owner_id: Option<OwnerId>,
    pub title: String,
    pub date_from: Date,
    pub date_to: Date,
    pub description: Option<String>,
    pub budget: Option<Money>,
}

/// Whether a linked transaction is added to a holiday or removed from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkMode {
    Include,
    Exclude,
}

impl LinkMode {
    pub const ALL: [LinkMode; 2] = [LinkMode::Include, LinkMode::Exclude];

    pub fn code(self) -> &'static str {
        match self {
            LinkMode::Include => "INCLUDE",
            LinkMode::Exclude => "EXCLUDE",
        }
    }

    pub fn from_code(code: &str) -> Option<LinkMode> {
        LinkMode::ALL.into_iter().find(|value| value.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            LinkMode::Include => "link_mode.INCLUDE",
            LinkMode::Exclude => "link_mode.EXCLUDE",
        }
    }
}

/// A transaction forced into (or out of) a holiday, whatever its date.
#[derive(Debug, Clone, PartialEq)]
pub struct HolidayLink {
    pub holiday_id: HolidayId,
    pub tx_id: TxId,
    pub mode: LinkMode,
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for value in LinkMode::ALL {
            assert_eq!(LinkMode::from_code(value.code()), Some(value));
            assert!(value.i18n_key().ends_with(value.code()));
        }
        assert_eq!(LinkMode::from_code("include"), None);
    }
}
