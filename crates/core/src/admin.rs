//! Rules of the administration screens: what blocks a deletion, IBAN clean-up, form checks,
//! clean-up of duplicated balances (RUST/13-admin-detenteurs-banques-comptes.md).
//!
//! Validation errors are i18n keys, shown under the field.

use crate::Date;
use crate::ids::{AccountId, BankId, CategoryId, OwnerGroupId, OwnerId};
use crate::model::BalancePoint;
use crate::ownership::OwnerShare;
use crate::snapshot::Snapshot;
use crate::text::search_key;

/// What an owner holds a share of. Holidays only lose their owner on deletion (not blocking).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OwnerUsage {
    pub accounts: usize,
    pub trades: usize,
    pub loans: usize,
    pub holidays: usize,
}

impl OwnerUsage {
    pub fn can_delete(&self) -> bool {
        self.accounts == 0 && self.trades == 0 && self.loans == 0
    }
}

pub fn owner_usage(s: &Snapshot, id: OwnerId) -> OwnerUsage {
    let holds = |owners: &[OwnerShare]| owners.iter().any(|share| share.owner_id == id);
    OwnerUsage {
        accounts: s
            .accounts
            .iter()
            .filter(|account| holds(&account.owners))
            .count(),
        trades: s.trades.iter().filter(|trade| holds(&trade.owners)).count(),
        loans: s.loans.iter().filter(|loan| holds(&loan.owners)).count(),
        holidays: s
            .holidays
            .iter()
            .filter(|holiday| holiday.owner_id == Some(id))
            .count(),
    }
}

/// What refers to a bank. Loans only lose their lender on deletion (not blocking).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BankUsage {
    pub accounts: usize,
    pub csv_formats: usize,
    pub loans: usize,
}

impl BankUsage {
    pub fn can_delete(&self) -> bool {
        self.accounts == 0 && self.csv_formats == 0
    }
}

pub fn bank_usage(s: &Snapshot, id: BankId) -> BankUsage {
    BankUsage {
        accounts: s
            .accounts
            .iter()
            .filter(|account| account.bank_id == Some(id))
            .count(),
        csv_formats: s
            .csv_formats
            .iter()
            .filter(|format| format.bank_id == id)
            .count(),
        loans: s
            .loans
            .iter()
            .filter(|loan| loan.lender_bank_id == Some(id))
            .count(),
    }
}

/// What refers to an account. Loans only lose their linked account on deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AccountUsage {
    pub txs: usize,
    pub balances: usize,
    pub loans: usize,
    pub import_batches: usize,
}

impl AccountUsage {
    /// Import batches block too: the database refers to the account from them.
    pub fn can_delete(&self) -> bool {
        self.txs == 0 && self.balances == 0 && self.import_batches == 0
    }
}

pub fn account_usage(s: &Snapshot, id: AccountId) -> AccountUsage {
    AccountUsage {
        txs: s.txs.all().iter().filter(|tx| tx.account_id == id).count(),
        balances: s.balances_of(id).len(),
        loans: s
            .loans
            .iter()
            .filter(|loan| loan.linked_account_id == Some(id))
            .count(),
        import_batches: s
            .import_batches
            .iter()
            .filter(|batch| batch.account_id == Some(id))
            .count(),
    }
}

/// What refers to a category. Deleting it reassigns its transactions (and rules) first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CategoryUsage {
    pub rules: usize,
    pub txs: usize,
    pub has_budget: bool,
}

impl CategoryUsage {
    /// Nothing to reassign: a simple confirmation is enough.
    pub fn is_unused(&self) -> bool {
        self.rules == 0 && self.txs == 0
    }
}

pub fn category_usage(s: &Snapshot, id: CategoryId) -> CategoryUsage {
    CategoryUsage {
        rules: s.rules.iter().filter(|rule| rule.category_id == id).count(),
        txs: s
            .txs
            .all()
            .iter()
            .filter(|tx| tx.category_id == Some(id))
            .count(),
        has_budget: s.budgets.iter().any(|budget| budget.category_id == id),
    }
}

/// Number of transactions of each category in one pass (the categories page shows them all).
pub fn tx_count_by_category(s: &Snapshot) -> std::collections::HashMap<Option<CategoryId>, usize> {
    let mut counts = std::collections::HashMap::new();
    for tx in s.txs.all() {
        *counts.entry(tx.category_id).or_insert(0) += 1;
    }
    counts
}

pub fn uncategorized_count(s: &Snapshot) -> usize {
    s.txs
        .all()
        .iter()
        .filter(|tx| tx.category_id.is_none())
        .count()
}

/// Trimmed category name: required, unique (case and accents ignored: "Énergie" = "energie").
pub fn validate_category_name(
    s: &Snapshot,
    name: &str,
    except: Option<CategoryId>,
) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("admin.error.required");
    }
    let key = search_key(name);
    if s.categories
        .iter()
        .any(|category| Some(category.id) != except && search_key(&category.name) == key)
    {
        return Err("admin.error.duplicate");
    }
    Ok(name.to_string())
}

/// "fr76 3000 6000 0112-3456 7890 189" -> "FR7630006000011234567890189".
pub fn normalize_iban(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Loose check of a normalized IBAN: 15 to 34 characters, 2 letters, 2 digits, then letters
/// and digits. No checksum (a warning only, never blocking).
pub fn is_plausible_iban(iban: &str) -> bool {
    let chars: Vec<char> = iban.chars().collect();
    (15..=34).contains(&chars.len())
        && chars[..2].iter().all(|c| c.is_ascii_uppercase())
        && chars[2..4].iter().all(|c| c.is_ascii_digit())
        && chars[4..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Dates of the balance points equal to the previous point (sorted by date): candidates for
/// clean-up (BoursoBank wrote the same balance again day after day).
pub fn consecutive_duplicate_balances(points: &[BalancePoint]) -> Vec<Date> {
    points
        .windows(2)
        .filter(|pair| pair[0].amount == pair[1].amount)
        .map(|pair| pair[1].date)
        .collect()
}

/// Suggested banks for the "new bank" field.
pub const SUGGESTED_BANKS: &[&str] = &[
    "Axa Banque",
    "BforBank",
    "BNP Paribas",
    "Banque Populaire",
    "BoursoBank",
    "Bunq",
    "Caisse d'Épargne",
    "CCF",
    "CIC",
    "Crédit Agricole",
    "Crédit Mutuel",
    "Fortuneo",
    "Hello bank!",
    "La Banque Postale",
    "LCL",
    "Monabanq",
    "N26",
    "Revolut",
    "Société Générale",
];

/// A category created with a new database, so the first import already has categories to
/// choose from. `key`: the i18n key of its name, translated in the app's language.
#[derive(Debug, Clone, Copy)]
pub struct StarterCategory {
    pub key: &'static str,
    pub fixed_charge: bool,
    pub income: bool,
    pub transfer: bool,
    pub investment: bool,
}

const fn starter(key: &'static str) -> StarterCategory {
    StarterCategory {
        key,
        fixed_charge: false,
        income: false,
        transfer: false,
        investment: false,
    }
}

/// Categories created with the first owner of a new database (welcome page).
pub const STARTER_CATEGORIES: &[StarterCategory] = &[
    StarterCategory {
        income: true,
        ..starter("starter_category.salary")
    },
    StarterCategory {
        income: true,
        ..starter("starter_category.other_income")
    },
    StarterCategory {
        fixed_charge: true,
        ..starter("starter_category.housing")
    },
    StarterCategory {
        fixed_charge: true,
        ..starter("starter_category.insurance")
    },
    StarterCategory {
        fixed_charge: true,
        ..starter("starter_category.subscriptions")
    },
    starter("starter_category.groceries"),
    starter("starter_category.restaurants"),
    starter("starter_category.transport"),
    starter("starter_category.health"),
    starter("starter_category.leisure"),
    starter("starter_category.shopping"),
    starter("starter_category.travel"),
    starter("starter_category.taxes"),
    starter("starter_category.bank_fees"),
    StarterCategory {
        investment: true,
        ..starter("starter_category.savings")
    },
    StarterCategory {
        transfer: true,
        ..starter("starter_category.transfers")
    },
];

/// Longest owner name.
pub const OWNER_NAME_MAX: usize = 60;

/// Trimmed owner name: required, at most 60 characters, unique (case and accents ignored).
/// `except`: the owner being renamed.
pub fn validate_owner_name(
    s: &Snapshot,
    name: &str,
    except: Option<OwnerId>,
) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("admin.error.required");
    }
    if name.chars().count() > OWNER_NAME_MAX {
        return Err("admin.error.too_long");
    }
    let key = search_key(name);
    if s.owners
        .iter()
        .any(|owner| Some(owner.id) != except && search_key(&owner.display_name) == key)
    {
        return Err("admin.error.duplicate");
    }
    Ok(name.to_string())
}

/// A group of owners checked before saving: trimmed name, required, at most 60 characters,
/// unique among the groups and the owners (they share the filter); at least 2 members.
/// `except`: the group being edited. Errors are i18n keys.
pub fn validate_owner_group(
    s: &Snapshot,
    name: &str,
    members: &[OwnerId],
    except: Option<OwnerGroupId>,
) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("admin.error.required");
    }
    if name.chars().count() > OWNER_NAME_MAX {
        return Err("admin.error.too_long");
    }
    let key = search_key(name);
    let taken_by_group = s
        .owner_groups
        .iter()
        .any(|group| Some(group.id) != except && search_key(&group.name) == key);
    let taken_by_owner = s
        .owners
        .iter()
        .any(|owner| search_key(&owner.display_name) == key);
    if taken_by_group || taken_by_owner {
        return Err("admin.error.duplicate");
    }
    let count = s
        .owners
        .iter()
        .filter(|owner| members.contains(&owner.id))
        .count();
    if count < 2 {
        return Err("owners.group_members_min");
    }
    Ok(name.to_string())
}

/// Trimmed bank name: required and unique (case and accents ignored).
pub fn validate_bank_name(
    s: &Snapshot,
    name: &str,
    except: Option<BankId>,
) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("admin.error.required");
    }
    let key = search_key(name);
    if s.banks
        .iter()
        .any(|bank| Some(bank.id) != except && search_key(&bank.name) == key)
    {
        return Err("admin.error.duplicate");
    }
    Ok(name.to_string())
}

/// Country code: empty, or 2 letters (upper-cased).
pub fn validate_country_code(input: &str) -> Result<Option<String>, &'static str> {
    let code = input.trim();
    if code.is_empty() {
        return Ok(None);
    }
    if code.chars().count() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) {
        Ok(Some(code.to_ascii_uppercase()))
    } else {
        Err("admin.error.country")
    }
}

/// Another account with the same name (case and accents ignored) and the same owners: worth a
/// warning, not an error.
pub fn similar_account_exists(
    s: &Snapshot,
    name: &str,
    owners: &[OwnerShare],
    except: Option<AccountId>,
) -> bool {
    let key = search_key(name.trim());
    let mut wanted: Vec<OwnerId> = owners.iter().map(|share| share.owner_id).collect();
    wanted.sort_unstable();
    s.accounts.iter().any(|account| {
        let mut holders: Vec<OwnerId> = account.owners.iter().map(|share| share.owner_id).collect();
        holders.sort_unstable();
        Some(account.id) != except && search_key(&account.name) == key && holders == wanted
    })
}

/// A balance is already recorded on that date (a new one replaces it).
pub fn balance_exists(s: &Snapshot, account_id: AccountId, date: Date) -> bool {
    s.balances_of(account_id)
        .binary_search_by_key(&date, |point| point.date)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, AssetType, TradeSide};
    use crate::ownership::sole_owner;
    use crate::test_support::SnapshotBuilder;

    #[test]
    fn owner_groups_need_a_free_name_and_two_members() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .owner(3, "Léo")
            .owner_group(1, "Couple", &[1, 2])
            .build();
        assert_eq!(
            validate_owner_group(&s, " Parents ", &[1, 2], None),
            Ok("Parents".into())
        );
        assert_eq!(
            validate_owner_group(&s, "couple", &[1, 3], None),
            Err("admin.error.duplicate")
        );
        assert_eq!(
            validate_owner_group(&s, "Couple", &[1, 3], Some(1)),
            Ok("Couple".into())
        );
        assert_eq!(
            validate_owner_group(&s, "Léo", &[1, 3], None),
            Err("admin.error.duplicate")
        );
        assert_eq!(
            validate_owner_group(&s, "", &[1, 3], None),
            Err("admin.error.required")
        );
        assert_eq!(
            validate_owner_group(&s, "Seul", &[1], None),
            Err("owners.group_members_min")
        );
        // An owner deleted meanwhile does not count.
        assert_eq!(
            validate_owner_group(&s, "Duo", &[1, 9], None),
            Err("owners.group_members_min")
        );
    }

    #[test]
    fn starter_categories_cover_income_savings_and_transfers() {
        let keys: std::collections::BTreeSet<_> =
            STARTER_CATEGORIES.iter().map(|c| c.key).collect();
        assert_eq!(keys.len(), STARTER_CATEGORIES.len(), "keys are unique");
        assert!(STARTER_CATEGORIES.iter().any(|c| c.income));
        assert!(STARTER_CATEGORIES.iter().any(|c| c.investment));
        assert!(STARTER_CATEGORIES.iter().any(|c| c.transfer));
        assert!(STARTER_CATEGORIES.iter().any(|c| c.fixed_charge));
    }

    fn snapshot() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Éva")
            .owner(3, "Nobody")
            .bank(1, "BoursoBank")
            .bank(2, "CIC")
            .account(1, 1, AccountType::Checking)
            .account_bank(1, 1)
            .account_shared(2, &[(1, 5000), (2, 5000)], AccountType::Savings)
            .account(3, 1, AccountType::Checking)
            .asset(1, AssetType::Gold, "Napoléon")
            .trade(2, 1, date(2024, 1, 1), TradeSide::Buy, "1", "400")
            .loan(1, &[(1, 10_000)], 100_000, "0", date(2024, 1, 1), 12)
            .tx(1, date(2024, 1, 1), -100, None)
            .tx(1, date(2024, 1, 2), -100, None)
            .balance(2, date(2024, 1, 1), 100)
            .build()
    }

    #[test]
    fn usages_count_what_refers_to_each_item() {
        let s = snapshot();
        let alex = owner_usage(&s, 1);
        assert_eq!((alex.accounts, alex.trades, alex.loans), (3, 0, 1));
        assert!(!alex.can_delete());
        assert_eq!(owner_usage(&s, 2).trades, 1);
        assert!(owner_usage(&s, 3).can_delete());

        assert_eq!(bank_usage(&s, 1).accounts, 1);
        assert!(!bank_usage(&s, 1).can_delete());
        assert!(bank_usage(&s, 2).can_delete());

        assert_eq!(account_usage(&s, 1).txs, 2);
        assert_eq!(account_usage(&s, 2).balances, 1);
        assert!(!account_usage(&s, 2).can_delete());
        assert!(account_usage(&s, 3).can_delete());
    }

    #[test]
    fn category_usage_and_uncategorized() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(1, "Énergie")
            .category(2, "Courses")
            .budget(1, 10_000)
            .tx(1, date(2024, 1, 1), -100, Some(1))
            .tx(1, date(2024, 1, 2), -100, Some(1))
            .tx(1, date(2024, 1, 3), -100, None)
            .build();
        let energy = category_usage(&s, 1);
        assert_eq!((energy.txs, energy.rules, energy.has_budget), (2, 0, true));
        assert!(category_usage(&s, 2).is_unused());
        assert_eq!(uncategorized_count(&s), 1);
        assert_eq!(tx_count_by_category(&s).get(&Some(1)), Some(&2));
        assert_eq!(
            validate_category_name(&s, "energie", None),
            Err("admin.error.duplicate")
        );
        assert_eq!(
            validate_category_name(&s, "ENERGIE", Some(1)),
            Ok("ENERGIE".to_string())
        );
        assert_eq!(
            validate_category_name(&s, "", None),
            Err("admin.error.required")
        );
    }

    #[test]
    fn iban_is_normalized_and_loosely_checked() {
        assert_eq!(
            normalize_iban(" fr76 3000 6000 0112-3456 7890 189 "),
            "FR7630006000011234567890189"
        );
        assert!(is_plausible_iban("FR7630006000011234567890189"));
        assert!(is_plausible_iban("LU280019400644750000"));
        assert!(!is_plausible_iban("FR76300"), "too short");
        assert!(
            !is_plausible_iban("FR76300060000112345678901_9"),
            "invalid character"
        );
        assert!(
            !is_plausible_iban("7630006000011234567890189FR"),
            "no country code"
        );
    }

    #[test]
    fn consecutive_duplicates_are_the_repeated_points() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2024, 1, 1), 100)
            .balance(1, date(2024, 1, 2), 100)
            .balance(1, date(2024, 1, 3), 100)
            .balance(1, date(2024, 1, 4), 120)
            .balance(1, date(2024, 1, 5), 120)
            .build();
        assert_eq!(
            consecutive_duplicate_balances(s.balances_of(1)),
            [date(2024, 1, 2), date(2024, 1, 3), date(2024, 1, 5)]
        );
        assert!(balance_exists(&s, 1, date(2024, 1, 4)));
        assert!(!balance_exists(&s, 1, date(2024, 1, 6)));
    }

    #[test]
    fn names_are_required_and_unique() {
        let s = snapshot();
        assert_eq!(
            validate_owner_name(&s, "  Léa ", None),
            Ok("Léa".to_string())
        );
        assert_eq!(
            validate_owner_name(&s, " ", None),
            Err("admin.error.required")
        );
        assert_eq!(
            validate_owner_name(&s, "eva", None),
            Err("admin.error.duplicate")
        );
        assert_eq!(
            validate_owner_name(&s, "EVA", Some(2)),
            Ok("EVA".to_string()),
            "renaming itself"
        );
        assert_eq!(
            validate_owner_name(&s, &"x".repeat(61), None),
            Err("admin.error.too_long")
        );
        assert_eq!(
            validate_bank_name(&s, "boursobank", None),
            Err("admin.error.duplicate")
        );
        assert_eq!(validate_country_code(" fr"), Ok(Some("FR".to_string())));
        assert_eq!(validate_country_code(""), Ok(None));
        assert_eq!(validate_country_code("FRA"), Err("admin.error.country"));
    }

    #[test]
    fn similar_account_needs_the_same_name_and_owners() {
        let s = snapshot();
        let name = s.account(1).unwrap().name.clone();
        assert!(similar_account_exists(
            &s,
            &name.to_uppercase(),
            &sole_owner(1),
            None
        ));
        assert!(!similar_account_exists(&s, &name, &sole_owner(2), None));
        assert!(
            !similar_account_exists(&s, &name, &sole_owner(1), Some(1)),
            "itself"
        );
    }
}
