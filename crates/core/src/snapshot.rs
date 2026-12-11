//! All user data in memory: loaded once from the database, then shared read-only
//! (`Arc<Snapshot>`). Every list is sorted and indexed, so that pages compute their views
//! without touching the database. Replaces the SQL views of the Kotlin app.

use std::collections::HashMap;

use crate::enable_banking::{EbBank, EbLink};
use crate::ids::{AccountId, AssetId, BankId, CategoryId, LoanId, OwnerGroupId, OwnerId, TxId};
use crate::model::{
    Account, Asset, AssetType, BalancePoint, Bank, Budget, Category, CategoryRule, CsvFormatRecord,
    FetchStatus, FxRate, Holiday, HolidayLink, ImportBatch, Loan, LoanPayment, Owner, OwnerGroup,
    PricePoint, Trade, Tx,
};
use crate::ownership::{self, Holder, OwnerShare, Share};
use crate::settings::Settings;
use crate::text::search_key;
use crate::{Date, Decimal};

/// Raw, unsorted data handed to `Snapshot::new` (by the loader and by tests).
#[derive(Debug, Default)]
pub struct SnapshotParts {
    pub owners: Vec<Owner>,
    pub owner_groups: Vec<OwnerGroup>,
    pub banks: Vec<Bank>,
    pub accounts: Vec<Account>,
    pub balances: Vec<BalancePoint>,
    pub categories: Vec<Category>,
    pub rules: Vec<CategoryRule>,
    pub budgets: Vec<Budget>,
    pub txs: Vec<Tx>,
    pub assets: Vec<Asset>,
    pub prices: Vec<PricePoint>,
    pub trades: Vec<Trade>,
    pub loans: Vec<Loan>,
    pub loan_payments: Vec<LoanPayment>,
    pub holidays: Vec<Holiday>,
    pub holiday_links: Vec<HolidayLink>,
    pub csv_formats: Vec<CsvFormatRecord>,
    pub import_batches: Vec<ImportBatch>,
    pub fetch_statuses: Vec<FetchStatus>,
    pub fx_rates: Vec<FxRate>,
    pub eb_banks: Vec<EbBank>,
    pub eb_links: Vec<EbLink>,
    pub settings: Settings,
}

/// All user data, sorted and indexed. Built only through `Snapshot::new`.
pub struct Snapshot {
    /// Sorted by name (case and accents ignored).
    pub owners: Vec<Owner>,
    /// Groups of owners (filter choices), sorted by name; members sorted by id.
    pub owner_groups: Vec<OwnerGroup>,
    /// Sorted by name.
    pub banks: Vec<Bank>,
    /// Sorted by id.
    pub accounts: Vec<Account>,
    /// Sorted by name.
    pub categories: Vec<Category>,
    /// Sorted by id: the order matters for CONTAINS rules (RUST/18).
    pub rules: Vec<CategoryRule>,
    /// Sorted by category id.
    pub budgets: Vec<Budget>,
    pub txs: TxTable,
    /// Sorted by type, then label.
    pub assets: Vec<Asset>,
    /// Sorted by (asset, date, id). Each trade carries its owners' shares.
    pub trades: Vec<Trade>,
    /// Most recent first.
    pub loans: Vec<Loan>,
    /// Sorted by (loan, date, id).
    pub loan_payments: Vec<LoanPayment>,
    /// Most recent first.
    pub holidays: Vec<Holiday>,
    /// Sorted by (holiday, transaction).
    pub holiday_links: Vec<HolidayLink>,
    /// Sorted by (bank, format id).
    pub csv_formats: Vec<CsvFormatRecord>,
    /// Most recent first.
    pub import_batches: Vec<ImportBatch>,
    /// Enable Banking (RUST/27): banks linked, sorted by bank id.
    pub eb_banks: Vec<EbBank>,
    /// Enable Banking: accounts linked, sorted by account id.
    pub eb_links: Vec<EbLink>,
    pub settings: Settings,
    /// Last automatic price update, per asset.
    fetch_statuses: HashMap<AssetId, FetchStatus>,
    /// Per account, sorted by date.
    balances: HashMap<AccountId, Vec<BalancePoint>>,
    /// Per asset, EUR only, sorted by date.
    prices: HashMap<AssetId, Vec<PricePoint>>,
    /// Per asset, prices in another currency than EUR (left out of `prices`), sorted by date.
    other_prices: HashMap<AssetId, Vec<PricePoint>>,
    /// Per asset, the price of each day whatever its currency (the one in the reference
    /// currency first, then EUR, then the others by code), sorted by date: what values it.
    quotes: HashMap<AssetId, Vec<PricePoint>>,
    /// Per currency (never EUR), euros per unit, sorted by date.
    fx_rates: HashMap<String, Vec<(Date, Decimal)>>,
    owner_index: HashMap<OwnerId, usize>,
    bank_index: HashMap<BankId, usize>,
    account_index: HashMap<AccountId, usize>,
    category_index: HashMap<CategoryId, usize>,
    asset_index: HashMap<AssetId, usize>,
}

impl Snapshot {
    pub fn empty() -> Snapshot {
        Snapshot::new(SnapshotParts::default())
    }

    /// Sorts and indexes everything.
    pub fn new(parts: SnapshotParts) -> Snapshot {
        let SnapshotParts {
            mut owners,
            mut owner_groups,
            mut banks,
            mut accounts,
            balances,
            mut categories,
            mut rules,
            mut budgets,
            txs,
            mut assets,
            prices,
            mut trades,
            mut loans,
            mut loan_payments,
            mut holidays,
            mut holiday_links,
            mut csv_formats,
            mut import_batches,
            fetch_statuses,
            fx_rates,
            mut eb_banks,
            mut eb_links,
            settings,
        } = parts;

        owners.sort_by_cached_key(|owner| (search_key(&owner.display_name), owner.id));
        owner_groups.sort_by_cached_key(|group| (search_key(&group.name), group.id));
        for group in &mut owner_groups {
            group.members.sort_unstable();
        }
        banks.sort_by_cached_key(|bank| (search_key(&bank.name), bank.id));
        accounts.sort_by_key(|account| account.id);
        categories.sort_by_cached_key(|category| (search_key(&category.name), category.id));
        rules.sort_by_key(|rule| rule.id);
        budgets.sort_by_key(|budget| budget.category_id);
        assets.sort_by_cached_key(|asset| {
            (
                type_position(asset.asset_type),
                search_key(&asset.label),
                asset.id,
            )
        });
        trades.sort_by_key(|trade| (trade.asset_id, trade.date, trade.id));
        loans.sort_by(|a, b| b.start_date.cmp(&a.start_date).then(b.id.cmp(&a.id)));
        loan_payments.sort_by_key(|payment| (payment.loan_id, payment.date, payment.id));
        holidays.sort_by(|a, b| b.date_from.cmp(&a.date_from).then(b.id.cmp(&a.id)));
        holiday_links.sort_by_key(|link| (link.holiday_id, link.tx_id));
        csv_formats.sort_by(|a, b| (a.bank_id, &a.format_id).cmp(&(b.bank_id, &b.format_id)));
        import_batches.sort_by(|a, b| b.imported_at.cmp(&a.imported_at).then(b.id.cmp(&a.id)));
        eb_banks.sort_by_key(|bank| bank.bank_id);
        eb_links.sort_by_key(|link| link.account_id);

        let quotes = group_quotes(&prices, &settings.reference_currency);
        let (prices, other_prices) = group_eur_prices(prices);
        Snapshot {
            owner_index: index_by(&owners, |owner| owner.id),
            bank_index: index_by(&banks, |bank| bank.id),
            account_index: index_by(&accounts, |account| account.id),
            category_index: index_by(&categories, |category| category.id),
            asset_index: index_by(&assets, |asset| asset.id),
            balances: group_balances(balances),
            prices,
            other_prices,
            quotes,
            fx_rates: group_fx_rates(fx_rates),
            owners,
            owner_groups,
            banks,
            accounts,
            categories,
            rules,
            budgets,
            txs: TxTable::new(txs),
            assets,
            trades,
            loans,
            loan_payments,
            holidays,
            holiday_links,
            csv_formats,
            import_batches,
            eb_banks,
            eb_links,
            settings,
            fetch_statuses: fetch_statuses
                .into_iter()
                .map(|status| (status.asset_id, status))
                .collect(),
        }
    }

    /// No owner and no account: nothing to show yet.
    pub fn is_empty(&self) -> bool {
        self.owners.is_empty() && self.accounts.is_empty()
    }

    pub fn owner(&self, id: OwnerId) -> Option<&Owner> {
        self.owner_index.get(&id).map(|&index| &self.owners[index])
    }

    pub fn bank(&self, id: BankId) -> Option<&Bank> {
        self.bank_index.get(&id).map(|&index| &self.banks[index])
    }

    /// Enable Banking link of a bank.
    pub fn eb_bank(&self, id: BankId) -> Option<&EbBank> {
        self.eb_banks.iter().find(|bank| bank.bank_id == id)
    }

    /// Enable Banking link of an account.
    pub fn eb_link(&self, id: AccountId) -> Option<&EbLink> {
        self.eb_links.iter().find(|link| link.account_id == id)
    }

    pub fn account(&self, id: AccountId) -> Option<&Account> {
        self.account_index
            .get(&id)
            .map(|&index| &self.accounts[index])
    }

    pub fn category(&self, id: CategoryId) -> Option<&Category> {
        self.category_index
            .get(&id)
            .map(|&index| &self.categories[index])
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.asset_index.get(&id).map(|&index| &self.assets[index])
    }

    /// Assets held in the account (RUST/33), by label.
    pub fn assets_in(&self, account_id: AccountId) -> impl Iterator<Item = &Asset> {
        self.assets
            .iter()
            .filter(move |asset| asset.account_id == Some(account_id))
    }

    /// The account holds assets: it is worth their value, and its balance is only shown next to
    /// it (RUST/33).
    pub fn holds_assets(&self, account_id: AccountId) -> bool {
        self.assets_in(account_id).next().is_some()
    }

    /// Result of the last automatic price update of an asset (None: never tried).
    pub fn fetch_status(&self, asset_id: AssetId) -> Option<&FetchStatus> {
        self.fetch_statuses.get(&asset_id)
    }

    /// Every fetch status, in no particular order.
    pub fn fetch_statuses(&self) -> impl Iterator<Item = &FetchStatus> {
        self.fetch_statuses.values()
    }

    /// Balances of an account, sorted by date (empty if none).
    pub fn balances_of(&self, account_id: AccountId) -> &[BalancePoint] {
        self.balances.get(&account_id).map_or(&[], Vec::as_slice)
    }

    /// EUR prices of an asset, sorted by date (empty if none): those the automatic updates
    /// fetch. To value a position, use `quotes_of`.
    pub fn prices_of(&self, asset_id: AssetId) -> &[PricePoint] {
        self.prices.get(&asset_id).map_or(&[], Vec::as_slice)
    }

    /// One price per day of an asset, in any currency, sorted by date: on a day with several,
    /// the one in the reference currency, else in EUR, else the first currency by code. This is
    /// what values a position (converted to the reference currency).
    pub fn quotes_of(&self, asset_id: AssetId) -> &[PricePoint] {
        self.quotes.get(&asset_id).map_or(&[], Vec::as_slice)
    }

    /// Every price of an asset, in every currency, sorted by date then currency (the asset page
    /// lists them all).
    pub fn all_prices_of(&self, asset_id: AssetId) -> Vec<PricePoint> {
        let mut prices: Vec<PricePoint> = self
            .prices_of(asset_id)
            .iter()
            .chain(self.other_prices_of(asset_id))
            .cloned()
            .collect();
        prices.sort_by(|a, b| (a.date, &a.currency).cmp(&(b.date, &b.currency)));
        prices
    }

    /// Prices of an asset in other currencies than EUR, sorted by date (empty if none).
    pub fn other_prices_of(&self, asset_id: AssetId) -> &[PricePoint] {
        self.other_prices.get(&asset_id).map_or(&[], Vec::as_slice)
    }

    /// Exchange rates of a currency (euros per unit), sorted by date. Empty for EUR and for a
    /// currency without any rate.
    pub fn fx_rates_of(&self, currency: &str) -> &[(Date, Decimal)] {
        self.fx_rates.get(currency).map_or(&[], Vec::as_slice)
    }

    /// Trades of an asset, sorted by date. Each trade carries its owners' shares.
    pub fn trades_of(&self, asset_id: AssetId) -> &[Trade] {
        let start = self
            .trades
            .partition_point(|trade| trade.asset_id < asset_id);
        let end = self
            .trades
            .partition_point(|trade| trade.asset_id <= asset_id);
        &self.trades[start..end]
    }

    /// Payments of a loan, sorted by date.
    pub fn payments_of(&self, loan_id: LoanId) -> &[LoanPayment] {
        let start = self
            .loan_payments
            .partition_point(|payment| payment.loan_id < loan_id);
        let end = self
            .loan_payments
            .partition_point(|payment| payment.loan_id <= loan_id);
        &self.loan_payments[start..end]
    }

    /// Share of `owner` in the account: 100 % for `None` (all owners), `None` when the owner
    /// does not hold the account (or the account is unknown). RUST/00-architecture.md §4.1.
    pub fn account_share(&self, account_id: AccountId, owner: Option<Holder>) -> Option<Share> {
        let account = self.account(account_id)?;
        self.share_for(&account.owners, owner)
    }

    /// The share to apply for an owner filter:
    /// - `None` (all owners) -> 100 %: full values, never a sum of rounded parts;
    /// - one owner -> their share, or `None` when they do not hold the item (left out);
    /// - a group -> its members' shares added up, or `None` when none of them holds it.
    pub fn share_for(&self, owners: &[OwnerShare], filter: Option<Holder>) -> Option<Share> {
        match filter {
            None => Some(Share::FULL),
            Some(Holder::Owner(owner_id)) => owners
                .iter()
                .find(|owner| owner.owner_id == owner_id)
                .map(|owner| owner.share),
            Some(Holder::Group(group_id)) => {
                ownership::share_of_members(owners, self.group_members(group_id))
            }
        }
    }

    /// Whether `owner_id` is part of the filter: every owner for `None`, that owner, or a member
    /// of the group.
    pub fn includes(&self, filter: Option<Holder>, owner_id: OwnerId) -> bool {
        match filter {
            None => true,
            Some(Holder::Owner(id)) => id == owner_id,
            Some(Holder::Group(group_id)) => self.group_members(group_id).contains(&owner_id),
        }
    }

    pub fn owner_group(&self, id: OwnerGroupId) -> Option<&OwnerGroup> {
        self.owner_groups.iter().find(|group| group.id == id)
    }

    /// Members of a group (none for an unknown group).
    pub fn group_members(&self, id: OwnerGroupId) -> &[OwnerId] {
        self.owner_group(id).map_or(&[], |group| &group.members)
    }

    /// The owner's or the group's name; `None` when it no longer exists.
    pub fn holder_name(&self, holder: Holder) -> Option<&str> {
        match holder {
            Holder::Owner(id) => self.owner(id).map(|owner| owner.display_name.as_str()),
            Holder::Group(id) => self.owner_group(id).map(|group| group.name.as_str()),
        }
    }

    /// "Compte courant - Boursobank", or just the name when the account has no bank.
    pub fn account_label(&self, account_id: AccountId) -> String {
        let Some(account) = self.account(account_id) else {
            return format!("#{account_id}");
        };
        match account.bank_id.and_then(|bank_id| self.bank(bank_id)) {
            Some(bank) => format!("{} - {}", account.name, bank.name),
            None => account.name.clone(),
        }
    }
}

/// Transactions sorted by (booking date, id), with an id index.
pub struct TxTable {
    rows: Vec<Tx>,
    by_id: HashMap<TxId, usize>,
    /// Every `search_key`, in row order, in one contiguous text separated by `SEPARATOR`: a text
    /// search is one fast scan of this buffer instead of a jump to each row's own string.
    search_text: String,
    /// Start of each row's key in `search_text`.
    search_starts: Vec<usize>,
}

/// Between two keys of `search_text`; never in a key nor in a searched text.
const SEPARATOR: char = '\u{1}';

impl TxTable {
    /// Sorts and indexes.
    pub fn new(mut rows: Vec<Tx>) -> TxTable {
        rows.sort_by_key(|tx| (tx.booking_date, tx.id));
        let by_id = index_by(&rows, |tx| tx.id);
        let mut search_text =
            String::with_capacity(rows.iter().map(|tx| tx.search_key.len() + 1).sum());
        let mut search_starts = Vec::with_capacity(rows.len());
        for tx in &rows {
            search_starts.push(search_text.len());
            search_text.push_str(&tx.search_key);
            search_text.push(SEPARATOR);
        }
        TxTable {
            rows,
            by_id,
            search_text,
            search_starts,
        }
    }

    /// Positions (in `all()`) of the rows within `rows` whose search key contains `needle`
    /// (already passed through `text::search_key`), in row order.
    pub fn matching_rows(&self, needle: &str, rows: std::ops::Range<usize>) -> Vec<usize> {
        if rows.is_empty() {
            return Vec::new();
        }
        let start = self.search_starts[rows.start];
        let end = self
            .search_starts
            .get(rows.end)
            .copied()
            .unwrap_or(self.search_text.len());
        let haystack = &self.search_text.as_bytes()[start..end];
        let mut found = Vec::new();
        for position in memchr::memmem::find_iter(haystack, needle.as_bytes()) {
            let row = self
                .search_starts
                .partition_point(|&row_start| row_start <= start + position)
                - 1;
            if found.last() != Some(&row) {
                found.push(row);
            }
        }
        found
    }

    /// Positions (in `all()`) of the transactions with `from <= booking_date < to_exclusive`.
    pub fn range_positions(&self, from: Date, to_exclusive: Date) -> std::ops::Range<usize> {
        let start = self.rows.partition_point(|tx| tx.booking_date < from);
        let end = self
            .rows
            .partition_point(|tx| tx.booking_date < to_exclusive);
        start..end.max(start)
    }

    pub fn all(&self) -> &[Tx] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, id: TxId) -> Option<&Tx> {
        self.by_id.get(&id).map(|&index| &self.rows[index])
    }

    /// Transactions with `from <= booking_date < to_exclusive`, found by binary search
    /// (no full scan): the base of every per-period analysis.
    pub fn range(&self, from: Date, to_exclusive: Date) -> &[Tx] {
        let start = self.rows.partition_point(|tx| tx.booking_date < from);
        let end = self
            .rows
            .partition_point(|tx| tx.booking_date < to_exclusive);
        if end <= start {
            return &[];
        }
        &self.rows[start..end]
    }

    pub fn first_date(&self) -> Option<Date> {
        self.rows.first().map(|tx| tx.booking_date)
    }

    pub fn last_date(&self) -> Option<Date> {
        self.rows.last().map(|tx| tx.booking_date)
    }
}

/// id -> position in `items`.
fn index_by<T, K: std::hash::Hash + Eq>(items: &[T], key: impl Fn(&T) -> K) -> HashMap<K, usize> {
    items
        .iter()
        .enumerate()
        .map(|(position, item)| (key(item), position))
        .collect()
}

fn group_balances(balances: Vec<BalancePoint>) -> HashMap<AccountId, Vec<BalancePoint>> {
    let mut by_account: HashMap<AccountId, Vec<BalancePoint>> = HashMap::new();
    for balance in balances {
        by_account
            .entry(balance.account_id)
            .or_default()
            .push(balance);
    }
    for points in by_account.values_mut() {
        points.sort_by_key(|point| point.date);
    }
    by_account
}

/// EUR prices (those the automatic updates fetch) and the prices in other currencies, kept apart.
/// Positions are valued from `quotes`, which merges them. Both sorted by date.
type PricesByAsset = HashMap<AssetId, Vec<PricePoint>>;
fn group_eur_prices(prices: Vec<PricePoint>) -> (PricesByAsset, PricesByAsset) {
    let mut eur: PricesByAsset = HashMap::new();
    let mut other: PricesByAsset = HashMap::new();
    for price in prices {
        let map = if price.currency == "EUR" {
            &mut eur
        } else {
            &mut other
        };
        map.entry(price.asset_id).or_default().push(price);
    }
    for points in eur.values_mut().chain(other.values_mut()) {
        points.sort_by(|a, b| (a.date, &a.currency).cmp(&(b.date, &b.currency)));
    }
    (eur, other)
}

/// One price per (asset, day), whatever its currency: see `Snapshot::quotes_of`.
fn group_quotes(prices: &[PricePoint], reference: &str) -> PricesByAsset {
    let rank = |price: &PricePoint| match price.currency.as_str() {
        currency if currency == reference => 0,
        "EUR" => 1,
        _ => 2,
    };
    let mut by_asset: PricesByAsset = HashMap::new();
    for price in prices {
        by_asset
            .entry(price.asset_id)
            .or_default()
            .push(price.clone());
    }
    for points in by_asset.values_mut() {
        points.sort_by(|a, b| (a.date, rank(a), &a.currency).cmp(&(b.date, rank(b), &b.currency)));
        points.dedup_by_key(|point| point.date); // keeps the first: the preferred currency
    }
    by_asset
}

/// Rates per currency, sorted by date (one per day: the last one given wins).
fn group_fx_rates(rates: Vec<FxRate>) -> HashMap<String, Vec<(Date, Decimal)>> {
    let mut by_currency: HashMap<String, Vec<(Date, Decimal)>> = HashMap::new();
    for rate in rates.into_iter().filter(|rate| rate.currency != "EUR") {
        by_currency
            .entry(rate.currency)
            .or_default()
            .push((rate.date, rate.eur_per_unit));
    }
    for points in by_currency.values_mut() {
        points.sort_by_key(|(date, _)| *date);
        points.reverse();
        points.dedup_by_key(|(date, _)| *date);
        points.reverse();
    }
    by_currency
}

/// Display order of asset types (order of `AssetType::ALL`).
fn type_position(asset_type: AssetType) -> usize {
    AssetType::ALL
        .iter()
        .position(|&candidate| candidate == asset_type)
        .unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    #[test]
    fn tx_range_includes_from_and_excludes_to() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .tx(1, date(2025, 3, 31), -100, None)
            .tx(1, date(2025, 3, 1), -200, None)
            .tx(1, date(2025, 4, 1), -300, None)
            .tx(1, date(2025, 3, 1), -400, None)
            .build();

        let march = s.txs.range(date(2025, 3, 1), date(2025, 4, 1));
        let cents: Vec<i64> = march.iter().map(|tx| tx.amount.cents()).collect();
        assert_eq!(cents, [-200, -400, -100], "same day sorted by id");
        assert!(s.txs.range(date(2025, 5, 1), date(2025, 6, 1)).is_empty());
        assert!(s.txs.range(date(2025, 4, 1), date(2025, 3, 1)).is_empty());
        assert_eq!(s.txs.first_date(), Some(date(2025, 3, 1)));
        assert_eq!(s.txs.last_date(), Some(date(2025, 4, 1)));
        assert_eq!(s.txs.len(), 4);
        let first_id = march[0].id;
        assert_eq!(s.txs.get(first_id).map(|tx| tx.amount.cents()), Some(-200));
    }

    #[test]
    fn indexes_and_sorted_lists() {
        let s = SnapshotBuilder::new()
            .owner(2, "Éva")
            .owner(1, "alex")
            .bank(7, "Boursobank")
            .account(10, 1, AccountType::Checking)
            .category(3, "Courses")
            .asset(5, AssetType::Gold, "Napoléon")
            .asset(4, AssetType::Crypto, "Bitcoin")
            .build();
        let names: Vec<_> = s.owners.iter().map(|o| o.display_name.as_str()).collect();
        assert_eq!(names, ["alex", "Éva"]);
        assert_eq!(s.owner(2).unwrap().display_name, "Éva");
        assert_eq!(s.bank(7).unwrap().name, "Boursobank");
        assert_eq!(s.category(3).unwrap().name, "Courses");
        assert_eq!(s.asset(5).unwrap().label, "Napoléon");
        assert_eq!(s.assets[0].id, 4, "crypto comes before gold");
        assert!(s.owner(99).is_none());
        assert!(!s.is_empty());
        assert!(Snapshot::empty().is_empty());
    }

    #[test]
    fn trades_and_payments_by_item() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .asset(1, AssetType::Etf, "World")
            .asset(2, AssetType::Gold, "Or")
            .trade(1, 2, date(2025, 2, 1), TradeSide::Buy, "1", "500")
            .trade_shared(
                &[(1, 6000), (2, 4000)],
                2,
                date(2024, 1, 1),
                TradeSide::Buy,
                "10",
                "400",
            )
            .trade(1, 1, date(2024, 6, 1), TradeSide::Buy, "3", "100")
            .loan(
                1,
                &[(1, 5000), (2, 5000)],
                20_000_000,
                "0.015",
                date(2021, 1, 1),
                240,
            )
            .loan_payment(1, date(2021, 3, 1), 95_000)
            .loan_payment(1, date(2021, 2, 1), 95_000)
            .build();

        assert_eq!(s.trades_of(1).len(), 1);
        let gold = s.trades_of(2);
        assert_eq!(gold.len(), 2);
        assert_eq!(gold[0].date, date(2024, 1, 1), "sorted by date");
        assert_eq!(gold[0].owners.len(), 2);
        assert!(s.trades_of(3).is_empty());

        let payments = s.payments_of(1);
        assert_eq!(payments.len(), 2);
        assert_eq!(payments[0].date, date(2021, 2, 1));
        assert!(s.payments_of(2).is_empty());
    }

    #[test]
    fn account_shares_and_labels() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .bank(1, "Boursobank")
            .account_shared(1, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .account(2, 1, AccountType::Savings)
            .account_bank(1, 1)
            .build();
        let half = Share::from_basis_points(5000);
        assert_eq!(s.account_share(1, None), Some(Share::FULL));
        assert_eq!(s.account_share(1, Some(Holder::Owner(2))), half);
        assert_eq!(s.account_share(2, Some(Holder::Owner(2))), None);
        assert_eq!(s.account_share(99, None), None);
        assert_eq!(s.account_label(1), "Account 1 - Boursobank");
        assert_eq!(s.account_label(2), "Account 2");
    }

    #[test]
    fn balances_and_prices_are_grouped_and_sorted() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2025, 3, 1), 300)
            .balance(1, date(2025, 1, 1), 100)
            .asset(1, AssetType::Etf, "World")
            .price(1, date(2025, 2, 1), "101.5")
            .price(1, date(2025, 1, 1), "100")
            .price_in(1, date(2025, 1, 2), "110", "USD")
            .build();
        let dates: Vec<_> = s.balances_of(1).iter().map(|b| b.date).collect();
        assert_eq!(dates, [date(2025, 1, 1), date(2025, 3, 1)]);
        assert!(s.balances_of(2).is_empty());
        let prices = s.prices_of(1);
        assert_eq!(prices.len(), 2, "USD price ignored");
        assert_eq!(prices[0].date, date(2025, 1, 1));
    }
}
