//! Reserved for tests: builds a `Snapshot` in a few readable lines.
//!
//! ```ignore
//! let s = SnapshotBuilder::new()
//!     .owner(1, "Alex")
//!     .account(1, 1, AccountType::Checking)
//!     .balance(1, date(2025, 3, 31), 120_000)
//!     .build();
//! ```
//!
//! Always compiled (it is tiny) so that every crate's tests can use it. Timestamps are fixed
//! (`Timestamp::UNIX_EPOCH`); amounts are in cents; decimals are given as text ("12.5").

use std::str::FromStr;

use crate::fingerprint::tx_fingerprint;
use crate::ids::{
    AccountId, AssetId, BankId, CategoryId, HolidayId, LoanId, OwnerGroupId, OwnerId, TxId,
};
use crate::model::{
    Account, AccountType, Asset, AssetType, BalancePoint, BalanceSource, Bank, Budget, Category,
    Holiday, Loan, LoanPayment, Owner, OwnerGroup, PricePoint, Trade, TradeSide, Tx,
};
use crate::ownership::{OwnerShare, Share, sole_owner};
use crate::snapshot::{Snapshot, SnapshotParts};
use crate::text::search_key;
use crate::{Date, Decimal, Money, Timestamp};

pub struct SnapshotBuilder {
    parts: SnapshotParts,
    next_id: i64,
}

impl Default for SnapshotBuilder {
    fn default() -> Self {
        SnapshotBuilder::new()
    }
}

impl SnapshotBuilder {
    pub fn new() -> Self {
        SnapshotBuilder {
            parts: SnapshotParts::default(),
            next_id: 1,
        }
    }

    pub fn owner(mut self, id: OwnerId, name: &str) -> Self {
        self.parts.owners.push(Owner {
            id,
            display_name: name.to_string(),
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// Group of owners (a choice of the owner filter).
    pub fn owner_group(mut self, id: OwnerGroupId, name: &str, members: &[OwnerId]) -> Self {
        self.parts.owner_groups.push(OwnerGroup {
            id,
            name: name.to_string(),
            members: members.to_vec(),
        });
        self
    }

    pub fn bank(mut self, id: BankId, name: &str) -> Self {
        self.parts.banks.push(Bank {
            id,
            name: name.to_string(),
            country_code: None,
        });
        self
    }

    /// Account named "Account {id}", in EUR, held 100 % by `owner_id`.
    pub fn account(self, id: AccountId, owner_id: OwnerId, account_type: AccountType) -> Self {
        self.account_shared(id, &[(owner_id, 10_000)], account_type)
    }

    /// Account held by several owners; shares in basis points (5000 = 50 %).
    pub fn account_shared(
        mut self,
        id: AccountId,
        owners: &[(OwnerId, u16)],
        account_type: AccountType,
    ) -> Self {
        self.parts.accounts.push(Account {
            id,
            owners: shares(owners),
            bank_id: None,
            name: format!("Account {id}"),
            account_type,
            iban: None,
            currency: "EUR".to_string(),
            opened_on: None,
            closed_on: None,
            interest_rate: Decimal::ZERO,
            blocked_until: None,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// An Enable Banking authorisation of a bank, valid until `valid_until` (RUST/27).
    pub fn eb_bank(mut self, bank_id: BankId, valid_until: Timestamp) -> Self {
        self.parts.eb_banks.push(crate::enable_banking::EbBank {
            bank_id,
            aspsp_name: "Mock ASPSP".to_string(),
            aspsp_country: "FR".to_string(),
            session_id: Some(format!("session-{bank_id}")),
            valid_until: Some(valid_until),
        });
        self
    }

    /// An account linked to Enable Banking.
    pub fn eb_link(mut self, account_id: AccountId) -> Self {
        self.parts.eb_links.push(crate::enable_banking::EbLink {
            account_id,
            identification_hash: format!("hash-{account_id}"),
            account_uid: Some(format!("uid-{account_id}")),
            trust_ids: true,
            last_sync: None,
            synced_until: None,
        });
        self
    }

    /// Attaches an already added account to a bank.
    pub fn account_bank(mut self, account_id: AccountId, bank_id: BankId) -> Self {
        self.account_mut(account_id).bank_id = Some(bank_id);
        self
    }

    /// Closes an already added account.
    /// The account cannot be used before `until` (term deposit, retirement savings).
    pub fn account_blocked(mut self, account_id: AccountId, until: Date) -> Self {
        if let Some(account) = self.parts.accounts.iter_mut().find(|a| a.id == account_id) {
            account.blocked_until = Some(until);
        }
        self
    }

    pub fn account_closed(mut self, account_id: AccountId, closed_on: Date) -> Self {
        self.account_mut(account_id).closed_on = Some(closed_on);
        self
    }

    /// Currency of an already added account ("USD").
    pub fn account_currency(mut self, account_id: AccountId, currency: &str) -> Self {
        self.account_mut(account_id).currency = currency.to_string();
        self
    }

    pub fn category(mut self, id: CategoryId, name: &str) -> Self {
        self.parts.categories.push(Category {
            id,
            name: name.to_string(),
            fixed_charge: false,
            income: false,
            transfer: false,
            investment: false,
        });
        self
    }

    /// Flags an already added category as savings / investment.
    pub fn category_investment(mut self, id: CategoryId) -> Self {
        self.parts
            .categories
            .iter_mut()
            .find(|category| category.id == id)
            .expect("category_investment: add the category first")
            .investment = true;
        self
    }

    pub fn category_flags(
        mut self,
        id: CategoryId,
        fixed: bool,
        income: bool,
        transfer: bool,
    ) -> Self {
        let category = self
            .parts
            .categories
            .iter_mut()
            .find(|category| category.id == id)
            .expect("category_flags: add the category first");
        category.fixed_charge = fixed;
        category.income = income;
        category.transfer = transfer;
        self
    }

    /// Transaction labelled "TX {id}".
    pub fn tx(
        self,
        account_id: AccountId,
        date: Date,
        cents: i64,
        category: Option<CategoryId>,
    ) -> Self {
        let description = format!("TX {}", self.next_id);
        self.tx_desc(account_id, date, cents, category, &description)
    }

    pub fn tx_desc(
        mut self,
        account_id: AccountId,
        date: Date,
        cents: i64,
        category: Option<CategoryId>,
        description: &str,
    ) -> Self {
        let id: TxId = self.take_id();
        let amount = Money::from_cents(cents);
        self.parts.txs.push(Tx {
            id,
            account_id,
            booking_date: date,
            value_date: None,
            amount,
            currency: "EUR".to_string(),
            category_id: category,
            description: description.to_string(),
            raw_description: None,
            external_id: None,
            fingerprint: tx_fingerprint(account_id, date, amount, "EUR", description),
            import_batch_id: None,
            created_at: Timestamp::UNIX_EPOCH,
            search_key: search_key(description),
        });
        self
    }

    /// Sets the bank id (OFX FITID) of the last transaction added.
    pub fn with_external_id(mut self, id: &str) -> Self {
        if let Some(tx) = self.parts.txs.last_mut() {
            tx.external_id = Some(id.to_string());
        }
        self
    }

    pub fn balance(mut self, account_id: AccountId, date: Date, cents: i64) -> Self {
        self.parts.balances.push(BalancePoint {
            account_id,
            date,
            amount: Money::from_cents(cents),
            source: BalanceSource::Manual,
            import_batch_id: None,
        });
        self
    }

    pub fn asset(mut self, id: AssetId, asset_type: AssetType, label: &str) -> Self {
        self.parts.assets.push(Asset {
            id,
            code: format!("ASSET{id}"),
            label: label.to_string(),
            asset_type,
            image_url: None,
            price_source: crate::model::PriceSource::for_type(asset_type)[0].clone(),
            source_code: None,
            fine_weight_g: None,
            account_id: None,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// An already added asset, held in `account_id`.
    pub fn asset_in_account(mut self, asset_id: AssetId, account_id: AccountId) -> Self {
        let asset = self
            .parts
            .assets
            .iter_mut()
            .find(|asset| asset.id == asset_id)
            .expect("add the asset first");
        asset.account_id = Some(account_id);
        self
    }

    /// Price source of an already added asset.
    pub fn asset_source(mut self, asset_id: AssetId, source: crate::model::PriceSource) -> Self {
        let asset = self
            .parts
            .assets
            .iter_mut()
            .find(|asset| asset.id == asset_id)
            .expect("add the asset first");
        asset.price_source = source;
        self
    }

    /// Exchange rate: euros per unit of `currency`, e.g. `fx_rate("USD", date, "0.92")`.
    pub fn fx_rate(mut self, currency: &str, date: Date, eur_per_unit: &str) -> Self {
        self.parts.fx_rates.push(crate::model::FxRate {
            currency: currency.to_string(),
            date,
            eur_per_unit: dec(eur_per_unit),
            source: "ecb".to_string(),
        });
        self
    }

    /// Currency of the totals (setting), e.g. "CHF".
    pub fn reference_currency(mut self, currency: &str) -> Self {
        self.parts.settings.reference_currency = currency.to_string();
        self
    }

    /// Currency of the last transaction added ("USD").
    pub fn last_tx_currency(mut self, currency: &str) -> Self {
        let tx = self.parts.txs.last_mut().expect("add a transaction first");
        tx.currency = currency.to_string();
        self
    }

    /// EUR price, e.g. `price(1, date, "12.5")`.
    pub fn price(self, asset_id: AssetId, date: Date, price: &str) -> Self {
        self.price_in(asset_id, date, price, "EUR")
    }

    pub fn price_in(mut self, asset_id: AssetId, date: Date, price: &str, currency: &str) -> Self {
        self.parts.prices.push(PricePoint {
            asset_id,
            date,
            currency: currency.to_string(),
            price: dec(price),
            source: "manual".to_string(),
        });
        self
    }

    /// Trade owned 100 % by `owner_id`, without fees.
    pub fn trade(
        self,
        owner_id: OwnerId,
        asset_id: AssetId,
        date: Date,
        side: TradeSide,
        quantity: &str,
        price: &str,
    ) -> Self {
        self.trade_shared(&[(owner_id, 10_000)], asset_id, date, side, quantity, price)
    }

    /// Trade owned 100 % by `owner_id`, with fees (cents).
    #[allow(clippy::too_many_arguments)]
    pub fn trade_with_fees(
        mut self,
        owner_id: OwnerId,
        asset_id: AssetId,
        date: Date,
        side: TradeSide,
        quantity: &str,
        price: &str,
        fees_cents: i64,
    ) -> Self {
        self = self.trade(owner_id, asset_id, date, side, quantity, price);
        let trade = self.parts.trades.last_mut().expect("trade just added");
        trade.fees = Money::from_cents(fees_cents);
        self
    }

    /// Trade owned by several owners; shares in basis points.
    pub fn trade_shared(
        mut self,
        owners: &[(OwnerId, u16)],
        asset_id: AssetId,
        date: Date,
        side: TradeSide,
        quantity: &str,
        price: &str,
    ) -> Self {
        let id = self.take_id();
        self.parts.trades.push(Trade {
            id,
            owners: shares(owners),
            asset_id,
            date,
            side,
            quantity: dec(quantity),
            price: dec(price),
            currency: "EUR".to_string(),
            fees: Money::ZERO,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    pub fn budget(mut self, category_id: CategoryId, cents: i64) -> Self {
        self.parts.budgets.push(Budget {
            category_id,
            monthly: Money::from_cents(cents),
        });
        self
    }

    /// Loan named "Loan {id}"; borrowers' shares in basis points; rate as a fraction ("0.015").
    pub fn loan(
        mut self,
        id: LoanId,
        owners: &[(OwnerId, u16)],
        principal_cents: i64,
        annual_rate: &str,
        start_date: Date,
        term_months: u32,
    ) -> Self {
        self.parts.loans.push(Loan {
            id,
            owners: shares(owners),
            linked_account_id: None,
            lender_bank_id: None,
            name: format!("Loan {id}"),
            principal: Money::from_cents(principal_cents),
            currency: "EUR".to_string(),
            annual_rate: dec(annual_rate),
            start_date,
            term_months,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    pub fn loan_payment(mut self, loan_id: LoanId, date: Date, cents: i64) -> Self {
        let id = self.take_id();
        self.parts.loan_payments.push(LoanPayment {
            id,
            loan_id,
            date,
            amount: Money::from_cents(cents),
            tx_id: None,
            note: None,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// Currency of an already added loan ("CHF").
    pub fn loan_currency(mut self, loan_id: LoanId, currency: &str) -> Self {
        let loan = self
            .parts
            .loans
            .iter_mut()
            .find(|loan| loan.id == loan_id)
            .expect("loan_currency: add the loan first");
        loan.currency = currency.to_string();
        self
    }

    /// Currency of the last trade added ("USD").
    pub fn last_trade_currency(mut self, currency: &str) -> Self {
        let trade = self.parts.trades.last_mut().expect("add a trade first");
        trade.currency = currency.to_string();
        self
    }

    /// Links the loan to an account (installments debited from it).
    pub fn loan_linked(mut self, loan_id: LoanId, account_id: AccountId) -> Self {
        let loan = self
            .parts
            .loans
            .iter_mut()
            .find(|loan| loan.id == loan_id)
            .expect("loan_linked: add the loan first");
        loan.linked_account_id = Some(account_id);
        self
    }

    /// Payment of `loan_id` linked to the last transaction added (same date, amount as positive).
    /// Payments of loans, as they are.
    pub fn loan_payments(mut self, payments: Vec<LoanPayment>) -> Self {
        self.parts.loan_payments.extend(payments);
        self
    }

    pub fn loan_payment_of_last_tx(mut self, loan_id: LoanId) -> Self {
        let tx = self
            .parts
            .txs
            .last()
            .expect("add a transaction first")
            .clone();
        let id = self.take_id();
        self.parts.loan_payments.push(LoanPayment {
            id,
            loan_id,
            date: tx.booking_date,
            amount: tx.amount.abs(),
            tx_id: Some(tx.id),
            note: None,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// Holiday titled "Holiday {id}", shared by all owners.
    pub fn holiday(mut self, id: HolidayId, date_from: Date, date_to: Date) -> Self {
        self.parts.holidays.push(Holiday {
            id,
            owner_id: None,
            title: format!("Holiday {id}"),
            date_from,
            date_to,
            description: None,
            budget: None,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// A holiday with a title.
    pub fn holiday_titled(
        self,
        id: HolidayId,
        title: &str,
        date_from: Date,
        date_to: Date,
    ) -> Self {
        let mut builder = self.holiday(id, date_from, date_to);
        builder.parts.holidays.last_mut().expect("just added").title = title.to_string();
        builder
    }

    /// Adds (`Include`) or removes (`Exclude`) a transaction from a holiday.
    pub fn holiday_link(
        mut self,
        holiday_id: HolidayId,
        tx_id: TxId,
        mode: crate::model::LinkMode,
    ) -> Self {
        self.parts.holiday_links.push(crate::model::HolidayLink {
            holiday_id,
            tx_id,
            mode,
            note: None,
        });
        self
    }

    /// A categorization rule.
    pub fn rule(
        mut self,
        id: crate::ids::RuleId,
        category_id: CategoryId,
        pattern: &str,
        match_type: crate::model::MatchType,
    ) -> Self {
        self.parts.rules.push(crate::model::CategoryRule {
            id,
            category_id,
            pattern: pattern.to_string(),
            match_type,
            created_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    /// An import batch (CSV) with an optional content hash and file name.
    pub fn import_batch(
        mut self,
        id: crate::ids::ImportBatchId,
        sha1: Option<&str>,
        file_name: Option<&str>,
    ) -> Self {
        self.parts.import_batches.push(crate::model::ImportBatch {
            id,
            source: if sha1.is_some() { "csv" } else { "legacy" }.to_string(),
            format_id: None,
            file_name: file_name.map(str::to_string),
            file_sha1: sha1.map(str::to_string),
            account_id: None,
            tx_count: 0,
            imported_at: Timestamp::UNIX_EPOCH,
        });
        self
    }

    pub fn fetch_status(mut self, status: crate::model::FetchStatus) -> Self {
        self.parts.fetch_statuses.push(status);
        self
    }

    pub fn build(self) -> Snapshot {
        Snapshot::new(self.parts)
    }

    fn take_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn account_mut(&mut self, account_id: AccountId) -> &mut Account {
        self.parts
            .accounts
            .iter_mut()
            .find(|account| account.id == account_id)
            .expect("add the account first")
    }
}

fn shares(owners: &[(OwnerId, u16)]) -> Vec<OwnerShare> {
    if let [(owner_id, 10_000)] = owners {
        return sole_owner(*owner_id);
    }
    owners
        .iter()
        .map(|&(owner_id, basis_points)| OwnerShare {
            owner_id,
            share: Share::from_basis_points(basis_points).expect("share between 1 and 10000"),
        })
        .collect()
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).expect("valid decimal")
}
