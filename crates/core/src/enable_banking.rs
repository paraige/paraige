//! Enable Banking (RUST/27-enable-banking.md): the JSON of its API read into Paraige's types,
//! and the links between Paraige and Enable Banking. Pure functions: the network calls are in
//! `paraige-fetch`, the tables in `paraige-store`.

use std::collections::HashMap;

use serde::Deserialize;

use crate::csv_import::{ParseOutput, ParsedRow, SkipReason, SkippedRow};
use crate::ids::{AccountId, BankId};
use crate::snapshot::Snapshot;
use crate::statement::{Statement, parse_amount};
use crate::text::search_key;
use crate::{Date, Money, Timestamp};

/// Days read again before the last import: a pending transaction is booked a few days late,
/// and a statement already imported by CSV overlaps a little (absorbed by the duplicates).
pub const OVERLAP_DAYS: i64 = 7;

/// A probable duplicate may be this many days away from the transaction already stored: the CSV
/// formats sometimes take the date from the label or the value date, the API the booking date.
pub const DATE_TOLERANCE_DAYS: i64 = 3;

/// The Paraige bank ↔ its Enable Banking bank (ASPSP), and its current authorisation.
#[derive(Debug, Clone, PartialEq)]
pub struct EbBank {
    pub bank_id: BankId,
    pub aspsp_name: String,
    pub aspsp_country: String,
    /// None: not authorised yet, or unlinked.
    pub session_id: Option<String>,
    pub valid_until: Option<Timestamp>,
}

impl EbBank {
    /// An authorisation that can still be used.
    pub fn is_authorised(&self, now: Timestamp) -> bool {
        self.session_id.is_some() && self.valid_until.is_some_and(|until| until > now)
    }
}

/// A Paraige account read through Enable Banking.
#[derive(Debug, Clone, PartialEq)]
pub struct EbLink {
    pub account_id: AccountId,
    /// Stable from one session to the next (the account `uid` is not).
    pub identification_hash: String,
    /// The account in the current session.
    pub account_uid: Option<String>,
    /// false: the bank's transaction ids are not trusted (banks that recreate transactions with
    /// a new id, such as N26).
    pub trust_ids: bool,
    pub last_sync: Option<Timestamp>,
    /// Latest booking date imported.
    pub synced_until: Option<Date>,
}

/// A bank offered by Enable Banking (`GET /aspsps`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Aspsp {
    pub name: String,
    pub country: String,
    /// Seconds.
    #[serde(default)]
    pub maximum_consent_validity: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct OtherIdentification {
    pub identification: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct AccountIdentification {
    #[serde(default)]
    pub iban: Option<String>,
    #[serde(default)]
    pub other: Option<OtherIdentification>,
}

/// An account of an authorisation (`POST /sessions`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct SessionAccount {
    #[serde(default)]
    pub uid: Option<String>,
    #[serde(default)]
    pub identification_hash: Option<String>,
    /// Every hash of the account (one per number: IBAN, BBAN…).
    #[serde(default)]
    pub identification_hashes: Vec<String>,
    #[serde(default)]
    pub account_id: Option<AccountIdentification>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub details: Option<String>,
    #[serde(default)]
    pub product: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
}

impl SessionAccount {
    pub fn iban(&self) -> Option<&str> {
        let id = self.account_id.as_ref()?;
        id.iban
            .as_deref()
            .or(id.other.as_ref().map(|other| other.identification.as_str()))
            .filter(|number| !number.trim().is_empty())
    }

    /// Every key that identifies the account across sessions: its hashes, then its number
    /// (when the bank gives no hash).
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for hash in self
            .identification_hash
            .iter()
            .chain(&self.identification_hashes)
        {
            if !hash.is_empty() && !keys.contains(hash) {
                keys.push(hash.clone());
            }
        }
        if let Some(iban) = self.iban() {
            keys.push(format!("number:{}", alphanumeric(iban)));
        }
        keys
    }

    /// The key stored in `eb_link`: the main hash, otherwise the number.
    pub fn key(&self) -> Option<String> {
        self.keys().into_iter().next()
    }

    /// "Compte courant · …1234 · EUR".
    pub fn label(&self) -> String {
        let name = self
            .name
            .as_deref()
            .or(self.details.as_deref())
            .or(self.product.as_deref())
            .unwrap_or("?");
        let mut parts = vec![name.to_string()];
        if let Some(iban) = self.iban() {
            parts.push(masked(iban));
        }
        if let Some(currency) = &self.currency {
            parts.push(currency.clone());
        }
        parts.join(" · ")
    }
}

/// `POST /sessions`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Session {
    pub session_id: String,
    #[serde(default)]
    pub accounts: Vec<SessionAccount>,
    pub access: Access,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Access {
    pub valid_until: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Amount {
    pub amount: String,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Party {
    #[serde(default)]
    pub name: Option<String>,
}

/// A transaction (`GET /accounts/{uid}/transactions`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Transaction {
    #[serde(default)]
    pub entry_reference: Option<String>,
    pub transaction_amount: Amount,
    #[serde(default)]
    pub creditor: Option<Party>,
    #[serde(default)]
    pub debtor: Option<Party>,
    #[serde(default)]
    pub credit_debit_indicator: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub booking_date: Option<String>,
    #[serde(default)]
    pub value_date: Option<String>,
    #[serde(default)]
    pub transaction_date: Option<String>,
    #[serde(default)]
    pub remittance_information: Option<Vec<String>>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub balance_after_transaction: Option<Amount>,
}

/// A balance (`GET /accounts/{uid}/balances`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Balance {
    pub balance_amount: Amount,
    #[serde(default)]
    pub balance_type: Option<String>,
    #[serde(default)]
    pub reference_date: Option<String>,
}

/// Balance types, best first. The booked balance matches the booked transactions that are
/// imported: closing booked, then interim (intraday) booked. Then the expected balance (pending
/// included), the opening and previously closed booked ones. The available balances come last:
/// they may include an authorised overdraft, which is not money of the account. The `name` the
/// bank gives ("Closing accounting balance"…) is not read: some banks put the same on all.
const BALANCE_TYPES: [&str; 7] = ["CLBD", "ITBD", "XPCD", "OPBD", "PRCD", "ITAV", "CLAV"];

/// The balance to store: the preferred type, at its reference date (today without one).
pub fn preferred_balance(balances: &[Balance], today: Date) -> Option<(Date, Money)> {
    let rank = |balance: &Balance| {
        let kind = balance.balance_type.as_deref().unwrap_or("");
        BALANCE_TYPES
            .iter()
            .position(|t| *t == kind)
            .unwrap_or(BALANCE_TYPES.len())
    };
    let best = balances
        .iter()
        .filter(|b| parse_amount(&b.balance_amount.amount).is_some())
        .min_by_key(|b| rank(b))?;
    let date = best
        .reference_date
        .as_deref()
        .and_then(parse_date)
        .unwrap_or(today);
    Some((date, parse_amount(&best.balance_amount.amount)?))
}

fn parse_date(text: &str) -> Option<Date> {
    text.get(..10)?.parse().ok()
}

/// The label: the other party (creditor of a debit, debtor of a credit), then the remittance
/// information, without repeating a part already there. Banks fill one or the other.
fn label(tx: &Transaction, debit: bool) -> String {
    let party = if debit { &tx.creditor } else { &tx.debtor };
    let mut texts: Vec<&str> = Vec::new();
    texts.extend(party.as_ref().and_then(|p| p.name.as_deref()));
    texts.extend(
        tx.remittance_information
            .iter()
            .flatten()
            .map(String::as_str),
    );
    if texts.iter().all(|text| text.trim().is_empty()) {
        texts.extend(tx.note.as_deref());
    }
    let mut parts: Vec<String> = Vec::new();
    for text in texts {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let key = search_key(&text);
        if key.is_empty() || parts.iter().any(|part| search_key(part).contains(&key)) {
            continue;
        }
        // A longer text that contains a part already there replaces it.
        parts.retain(|part| !key.contains(&search_key(part)));
        parts.push(text);
    }
    parts.join(" ")
}

/// The transactions and balances of an account, read like a statement file: the import
/// preview, duplicates and proposals are shared with CSV, OFX and QIF.
///
/// - only booked transactions (`BOOK`): a pending one can still change or disappear;
/// - date: booking date, otherwise value date, otherwise transaction date (none: skipped);
/// - amount: its absolute value, signed by `credit_debit_indicator` (some banks already send
///   debits as negative amounts);
/// - `entry_reference` is the bank id, unless `trust_ids` is false, or the response gives the
///   same id to different transactions (then it identifies nothing).
pub fn to_statement(
    account: &SessionAccount,
    transactions: &[Transaction],
    balances: &[Balance],
    trust_ids: bool,
    today: Date,
) -> Statement {
    let mut rows: Vec<ParsedRow> = Vec::new();
    let mut skipped: Vec<SkippedRow> = Vec::new();
    for (index, tx) in transactions.iter().enumerate() {
        let line = index + 1;
        if tx.status.as_deref().is_some_and(|status| status != "BOOK") {
            continue;
        }
        let date = [&tx.booking_date, &tx.value_date, &tx.transaction_date]
            .into_iter()
            .find_map(|date| date.as_deref().and_then(parse_date));
        let Some(booking_date) = date else {
            skipped.push(SkippedRow {
                line,
                reason: SkipReason::InvalidDate,
            });
            continue;
        };
        let Some(amount) = parse_amount(&tx.transaction_amount.amount) else {
            skipped.push(SkippedRow {
                line,
                reason: SkipReason::InvalidAmount,
            });
            continue;
        };
        let debit = tx.credit_debit_indicator.as_deref() == Some("DBIT");
        let cents = amount.cents().abs();
        let amount = Money::from_cents(if debit { -cents } else { cents });
        let description = label(tx, debit);
        if description.is_empty() {
            skipped.push(SkippedRow {
                line,
                reason: SkipReason::EmptyDescription,
            });
            continue;
        }
        rows.push(ParsedRow {
            line,
            booking_date,
            value_date: tx.value_date.as_deref().and_then(parse_date),
            description,
            currency: tx.transaction_amount.currency.trim().to_ascii_uppercase(),
            amount,
            balance: tx
                .balance_after_transaction
                .as_ref()
                .and_then(|b| parse_amount(&b.amount)),
            operation_type: None,
            external_id: tx
                .entry_reference
                .as_deref()
                .map(str::trim)
                .filter(|id| trust_ids && !id.is_empty())
                .map(str::to_string),
            raw_description: None,
            category_hint: None,
        });
    }
    let rows = clean_ids(rows);
    Statement {
        account_number: account.iban().map(str::to_string),
        account_name: account.name.clone(),
        currency: account.currency.clone(),
        period: None,
        ledger_balance: preferred_balance(balances, today),
        output: ParseOutput {
            encoding: "UTF-8",
            header: None,
            rows,
            skipped,
        },
        split_count: 0,
    }
}

/// An id given to several transactions: the same one repeated (kept once), or different ones
/// (the id is dropped from all: it identifies nothing).
fn clean_ids(rows: Vec<ParsedRow>) -> Vec<ParsedRow> {
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(id) = &row.external_id {
            by_id.entry(id.clone()).or_default().push(index);
        }
    }
    let mut drop: Vec<bool> = vec![false; rows.len()];
    let mut no_id: Vec<bool> = vec![false; rows.len()];
    for indexes in by_id.values().filter(|indexes| indexes.len() > 1) {
        let first = &rows[indexes[0]];
        let same = indexes.iter().all(|&i| {
            let row = &rows[i];
            row.booking_date == first.booking_date
                && row.amount == first.amount
                && row.description == first.description
        });
        for &i in indexes {
            if same {
                drop[i] = i != indexes[0];
            } else {
                no_id[i] = true;
            }
        }
    }
    rows.into_iter()
        .enumerate()
        .filter(|(i, _)| !drop[*i])
        .map(|(i, mut row)| {
            if no_id[i] {
                row.external_id = None;
            }
            row
        })
        .collect()
}

/// First day to fetch: the last import minus the overlap; for a new link, the last
/// transaction of the account minus the overlap (a CSV history is not fetched again); `None`
/// for an account without transactions (the longest history the bank gives).
pub fn sync_from(s: &Snapshot, link: &EbLink) -> Option<Date> {
    let last = link.synced_until.or_else(|| {
        s.txs
            .all()
            .iter()
            .filter(|tx| tx.account_id == link.account_id)
            .map(|tx| tx.booking_date)
            .max()
    })?;
    last.checked_sub(jiff::Span::new().days(OVERLAP_DAYS)).ok()
}

/// The link of a session account, found by any of its keys.
pub fn find_link<'a>(links: &'a [EbLink], account: &SessionAccount) -> Option<&'a EbLink> {
    let keys = account.keys();
    links
        .iter()
        .find(|link| keys.contains(&link.identification_hash))
}

/// Enable Banking name of the usual banks, to preselect it ("BoursoBank" → "Boursorama").
/// `aspsps`: the list of the country; the name is only offered when it is in it.
pub fn known_aspsp<'a>(bank_name: &str, aspsps: &'a [Aspsp]) -> Option<&'a Aspsp> {
    let bank = search_key(bank_name);
    let aliases: &[(&[&str], &str)] = &[
        (&["boursobank", "boursorama"], "boursorama"),
        (
            &["ccf", "credit commercial de france"],
            "credit commercial de france",
        ),
        (&["credit mutuel"], "credit mutuel"),
        (
            &["spuerkeess", "bcee"],
            "banque et caisse d epargne de l etat",
        ),
    ];
    let wanted = aliases
        .iter()
        .find(|(names, _)| names.iter().any(|name| bank.contains(name)))
        .map(|(_, aspsp)| aspsp.to_string())
        .unwrap_or(bank);
    aspsps
        .iter()
        .find(|aspsp| search_key(&aspsp.name) == wanted)
}

/// Letters and digits only, upper case.
fn alphanumeric(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// "…1234".
pub fn masked(number: &str) -> String {
    let number = alphanumeric(number);
    let tail: String = number
        .chars()
        .skip(number.chars().count().saturating_sub(4))
        .collect();
    format!("…{tail}")
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn tx(json: &str) -> Transaction {
        serde_json::from_str(json).unwrap()
    }

    fn account() -> SessionAccount {
        serde_json::from_str(
            r#"{"uid": "u1", "identification_hash": "h1", "identification_hashes": ["h1", "h2"],
                "account_id": {"iban": "FR76 1234 5678 9012"}, "name": "Compte", "currency": "EUR"}"#,
        )
        .unwrap()
    }

    #[test]
    fn signs_dates_labels_and_status() {
        let txs = vec![
            tx(
                r#"{"entry_reference": "a", "transaction_amount": {"amount": "12.50", "currency": "EUR"},
                   "credit_debit_indicator": "DBIT", "status": "BOOK", "booking_date": "2026-12-01",
                   "creditor": {"name": "CARREFOUR"}, "remittance_information": ["CARREFOUR PARIS 12"]}"#,
            ),
            // A debit already negative stays a debit.
            tx(
                r#"{"entry_reference": "b", "transaction_amount": {"amount": "-3.20", "currency": "eur"},
                   "credit_debit_indicator": "DBIT", "status": "BOOK", "value_date": "2026-12-02",
                   "remittance_information": ["BOULANGERIE", "  DU  COIN "]}"#,
            ),
            tx(
                r#"{"entry_reference": "c", "transaction_amount": {"amount": "2000", "currency": "EUR"},
                   "credit_debit_indicator": "CRDT", "status": "BOOK", "booking_date": "2026-12-03",
                   "debtor": {"name": "EMPLOYEUR"}, "creditor": {"name": "MOI"}}"#,
            ),
            // Pending: left out.
            tx(
                r#"{"transaction_amount": {"amount": "5", "currency": "EUR"},
                   "credit_debit_indicator": "DBIT", "status": "PDNG", "booking_date": "2026-12-04",
                   "remittance_information": ["EN ATTENTE"]}"#,
            ),
            // No date at all: skipped.
            tx(
                r#"{"transaction_amount": {"amount": "5", "currency": "EUR"},
                   "credit_debit_indicator": "DBIT", "status": "BOOK", "remittance_information": ["X"]}"#,
            ),
        ];
        let statement = to_statement(&account(), &txs, &[], true, date(2026, 12, 5));
        let rows = &statement.output.rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].amount, Money::from_cents(-1250));
        assert_eq!(rows[0].description, "CARREFOUR PARIS 12");
        assert_eq!(rows[1].amount, Money::from_cents(-320));
        assert_eq!(rows[1].booking_date, date(2026, 12, 2));
        assert_eq!(rows[1].description, "BOULANGERIE DU COIN");
        assert_eq!(rows[1].currency, "EUR");
        assert_eq!(rows[2].amount, Money::from_cents(200_000));
        assert_eq!(rows[2].description, "EMPLOYEUR");
        assert_eq!(rows[2].external_id.as_deref(), Some("c"));
        assert_eq!(statement.output.skipped.len(), 1);
        assert_eq!(
            statement.account_number.as_deref(),
            Some("FR76 1234 5678 9012")
        );
    }

    #[test]
    fn ids_given_twice() {
        let row = |id: &str, amount: &str, date: &str| {
            tx(&format!(
                r#"{{"entry_reference": "{id}", "transaction_amount": {{"amount": "{amount}", "currency": "EUR"}},
                    "credit_debit_indicator": "DBIT", "status": "BOOK", "booking_date": "{date}",
                    "remittance_information": ["SHOP"]}}"#
            ))
        };
        let txs = vec![
            row("same", "1", "2026-12-01"),
            row("same", "1", "2026-12-01"), // the same transaction repeated: kept once
            row("clash", "2", "2026-12-01"),
            row("clash", "3", "2026-12-02"), // two transactions, one id: the id is dropped
        ];
        let statement = to_statement(&account(), &txs, &[], true, date(2026, 12, 5));
        let ids: Vec<Option<&str>> = statement
            .output
            .rows
            .iter()
            .map(|row| row.external_id.as_deref())
            .collect();
        assert_eq!(ids, [Some("same"), None, None]);
        // Ids not trusted: none kept.
        let statement = to_statement(&account(), &txs[..1], &[], false, date(2026, 12, 5));
        assert_eq!(statement.output.rows[0].external_id, None);
    }

    #[test]
    fn preferred_balance_type() {
        let balances: Vec<Balance> = serde_json::from_str(
            r#"[{"balance_amount": {"amount": "10.00", "currency": "EUR"}, "balance_type": "XPCD"},
                {"balance_amount": {"amount": "-42.10", "currency": "EUR"}, "balance_type": "CLBD",
                 "reference_date": "2026-12-03"}]"#,
        )
        .unwrap();
        assert_eq!(
            preferred_balance(&balances, date(2026, 12, 5)),
            Some((date(2026, 12, 3), Money::from_cents(-4210)))
        );
        assert_eq!(
            preferred_balance(&balances[..1], date(2026, 12, 5)),
            Some((date(2026, 12, 5), Money::from_cents(1000)))
        );
        // What the sandbox gives: interim booked and interim available, no closing booked.
        let balances: Vec<Balance> = serde_json::from_str(
            r#"[{"balance_amount": {"amount": "54.18", "currency": "EUR"}, "balance_type": "ITAV",
                 "name": "Closing accounting balance"},
                {"balance_amount": {"amount": "17.64", "currency": "EUR"}, "balance_type": "ITBD",
                 "name": "Closing accounting balance"}]"#,
        )
        .unwrap();
        assert_eq!(
            preferred_balance(&balances, date(2026, 12, 5)),
            Some((date(2026, 12, 5), Money::from_cents(1764)))
        );
    }

    #[test]
    fn account_keys_and_links() {
        let account = account();
        assert_eq!(account.keys(), ["h1", "h2", "number:FR76123456789012"]);
        assert_eq!(account.label(), "Compte · …9012 · EUR");
        let link = |hash: &str| EbLink {
            account_id: 1,
            identification_hash: hash.to_string(),
            account_uid: None,
            trust_ids: true,
            last_sync: None,
            synced_until: None,
        };
        assert!(find_link(&[link("h2")], &account).is_some());
        assert!(find_link(&[link("number:FR76123456789012")], &account).is_some());
        assert!(find_link(&[link("other")], &account).is_none());
    }

    #[test]
    fn known_banks() {
        let aspsps: Vec<Aspsp> = serde_json::from_str(
            r#"[{"name": "Boursorama", "country": "FR"}, {"name": "BBVA", "country": "FR"}]"#,
        )
        .unwrap();
        assert_eq!(
            known_aspsp("BoursoBank", &aspsps).unwrap().name,
            "Boursorama"
        );
        assert_eq!(known_aspsp("bbva", &aspsps).unwrap().name, "BBVA");
        assert!(known_aspsp("CCF", &aspsps).is_none());
    }
}
