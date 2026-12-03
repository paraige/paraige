//! Bank accounts and their balance history.

use crate::ids::{AccountId, BankId, ImportBatchId};
use crate::ownership::OwnerShare;
use crate::{Date, Decimal, Money, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountType {
    Checking,
    Savings,
    Brokerage,
    Card,
    Cash,
}

impl AccountType {
    pub const ALL: [AccountType; 5] = [
        AccountType::Checking,
        AccountType::Savings,
        AccountType::Brokerage,
        AccountType::Card,
        AccountType::Cash,
    ];

    pub fn code(self) -> &'static str {
        match self {
            AccountType::Checking => "CHECKING",
            AccountType::Savings => "SAVINGS",
            AccountType::Brokerage => "BROKERAGE",
            AccountType::Card => "CARD",
            AccountType::Cash => "CASH",
        }
    }

    pub fn from_code(code: &str) -> Option<AccountType> {
        AccountType::ALL
            .into_iter()
            .find(|value| value.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            AccountType::Checking => "account_type.CHECKING",
            AccountType::Savings => "account_type.SAVINGS",
            AccountType::Brokerage => "account_type.BROKERAGE",
            AccountType::Card => "account_type.CARD",
            AccountType::Cash => "account_type.CASH",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: AccountId,
    /// Owners and their shares (joint account: several). Never empty, shares add up to 100 %.
    pub owners: Vec<OwnerShare>,
    pub bank_id: Option<BankId>,
    pub name: String,
    pub account_type: AccountType,
    pub iban: Option<String>,
    /// "EUR".
    pub currency: String,
    pub opened_on: Option<Date>,
    pub closed_on: Option<Date>,
    /// Yearly interest rate as a fraction: 0.03 = 3 % a year.
    pub interest_rate: Decimal,
    /// Funds blocked (term deposit) until this date.
    pub blocked_until: Option<Date>,
    pub created_at: Timestamp,
}

impl Account {
    /// Open on `date`: not closed, or closed after that date.
    pub fn is_open_at(&self, date: Date) -> bool {
        self.closed_on.is_none_or(|closed_on| closed_on > date)
    }

    /// Funds still blocked on `date`.
    pub fn is_blocked_at(&self, date: Date) -> bool {
        self.blocked_until
            .is_some_and(|blocked_until| blocked_until > date)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAccount {
    pub owners: Vec<OwnerShare>,
    pub bank_id: Option<BankId>,
    pub name: String,
    pub account_type: AccountType,
    pub iban: Option<String>,
    pub currency: String,
    pub opened_on: Option<Date>,
    pub closed_on: Option<Date>,
    pub interest_rate: Decimal,
    pub blocked_until: Option<Date>,
}

/// Where a balance point comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BalanceSource {
    Manual,
    Csv,
    Ofx,
    Qif,
    EnableBanking,
    Legacy,
}

impl BalanceSource {
    pub const ALL: [BalanceSource; 6] = [
        BalanceSource::Manual,
        BalanceSource::Csv,
        BalanceSource::Ofx,
        BalanceSource::Qif,
        BalanceSource::EnableBanking,
        BalanceSource::Legacy,
    ];

    pub fn code(self) -> &'static str {
        match self {
            BalanceSource::Manual => "manual",
            BalanceSource::Csv => "csv",
            BalanceSource::Ofx => "ofx",
            BalanceSource::Qif => "qif",
            BalanceSource::EnableBanking => "enablebanking",
            BalanceSource::Legacy => "legacy",
        }
    }

    pub fn from_code(code: &str) -> Option<BalanceSource> {
        BalanceSource::ALL
            .into_iter()
            .find(|value| value.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            BalanceSource::Manual => "balance_source.manual",
            BalanceSource::Csv => "balance_source.csv",
            BalanceSource::Ofx => "balance_source.ofx",
            BalanceSource::Qif => "balance_source.qif",
            BalanceSource::EnableBanking => "balance_source.enablebanking",
            BalanceSource::Legacy => "balance_source.legacy",
        }
    }
}

/// Balance of an account at the end of a day.
#[derive(Debug, Clone, PartialEq)]
pub struct BalancePoint {
    pub account_id: AccountId,
    pub date: Date,
    pub amount: Money,
    pub source: BalanceSource,
    pub import_batch_id: Option<ImportBatchId>,
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn account(closed_on: Option<Date>, blocked_until: Option<Date>) -> Account {
        Account {
            id: 1,
            owners: crate::ownership::sole_owner(1),
            bank_id: None,
            name: "Livret".to_string(),
            account_type: AccountType::Savings,
            iban: None,
            currency: "EUR".to_string(),
            opened_on: None,
            closed_on,
            interest_rate: Decimal::ZERO,
            blocked_until,
            created_at: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn codes_round_trip() {
        for value in AccountType::ALL {
            assert_eq!(AccountType::from_code(value.code()), Some(value));
            assert!(value.i18n_key().ends_with(value.code()));
        }
        for value in BalanceSource::ALL {
            assert_eq!(BalanceSource::from_code(value.code()), Some(value));
            assert!(value.i18n_key().ends_with(value.code()));
        }
        assert_eq!(AccountType::from_code("checking"), None);
    }

    #[test]
    fn open_and_blocked() {
        let day = date(2025, 6, 1);
        assert!(account(None, None).is_open_at(day));
        assert!(account(Some(date(2025, 6, 2)), None).is_open_at(day));
        assert!(!account(Some(day), None).is_open_at(day));

        assert!(!account(None, None).is_blocked_at(day));
        assert!(account(None, Some(date(2025, 6, 2))).is_blocked_at(day));
        assert!(!account(None, Some(day)).is_blocked_at(day));
    }
}
