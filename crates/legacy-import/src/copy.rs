//! Table-by-table copy from PostgreSQL (read only) to SQLite, keeping the original ids.
//!
//! Inserts use this tool's own SQL (not the repositories) because ids must be forced.
//! Everything runs in one SQLite transaction: on error, nothing is written.

use std::collections::HashMap;

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::model::{AssetType, PriceSource};
use postgres::Transaction as PgTransaction;
use rusqlite::{Transaction as SqliteTransaction, params};

use crate::legacy::{self, cents, decimal_text};
use crate::pg::{id, opt_id, opt_text, select, text, ts};

/// Rows read and written for one table.
pub struct TableCount {
    pub table: &'static str,
    pub postgres: usize,
    pub sqlite: usize,
    /// Why the two counts differ, if they do.
    pub note: Option<String>,
}

/// Result of the copy, shown in the report.
pub struct Copied {
    pub tables: Vec<TableCount>,
    /// Remarks about the data (rounded amounts, forced flags…). Never labels nor amounts.
    pub notes: Vec<String>,
}

/// 100 % in basis points: each Kotlin item had a single owner.
const FULL_SHARE: i64 = 10_000;

pub fn copy_all(pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<Copied> {
    let mut state = State {
        copied: Copied {
            tables: Vec::new(),
            notes: Vec::new(),
        },
        uncategorized_id: None,
        merged_banks: HashMap::new(),
        now: Timestamp::now().to_string(),
    };
    state.owners(pg, sqlite)?;
    state.banks(pg, sqlite)?;
    state.accounts(pg, sqlite)?;
    state.import_batches(pg, sqlite)?;
    state.categories(pg, sqlite)?;
    state.rules(pg, sqlite)?;
    state.budgets(pg, sqlite)?;
    state.txs(pg, sqlite)?;
    state.balances(pg, sqlite)?;
    state.holidays(pg, sqlite)?;
    state.holiday_links(pg, sqlite)?;
    state.assets(pg, sqlite)?;
    state.prices(pg, sqlite)?;
    state.trades(pg, sqlite)?;
    state.loans(pg, sqlite)?;
    state.loan_payments(pg, sqlite)?;
    state.csv_formats(pg, sqlite)?;
    Ok(state.copied)
}

/// What the copy accumulates while going through the tables.
struct State {
    copied: Copied,
    /// Id of "Non catégorisé" in PostgreSQL: not copied, its transactions become NULL.
    uncategorized_id: Option<i64>,
    /// Duplicate bank id -> id of the bank it was merged into (same name, different case).
    merged_banks: HashMap<i64, i64>,
    /// Creation time for rows that had none in PostgreSQL.
    now: String,
}

impl State {
    fn count(&mut self, table: &'static str, postgres: usize, sqlite: usize, note: Option<String>) {
        self.copied.tables.push(TableCount {
            table,
            postgres,
            sqlite,
            note,
        });
    }

    /// Amount in cents; notes the rows that had to be rounded.
    fn cents(&mut self, table: &str, row_id: i64, amount: &str) -> anyhow::Result<i64> {
        let (money, rounded) = cents(amount)?;
        if rounded {
            self.copied
                .notes
                .push(format!("{table} {row_id}: amount rounded to the cent"));
        }
        Ok(money.cents())
    }

    /// Category id once copied: `None` for the uncategorized category.
    fn category(&self, category_id: Option<i64>) -> Option<i64> {
        category_id.filter(|&id| Some(id) != self.uncategorized_id)
    }

    fn owners(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, display_name, {} FROM owner ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            sqlite.execute(
                "INSERT INTO owner (id, display_name, created_at) VALUES (?1, ?2, ?3)",
                params![id(row, 0)?, text(row, 1)?, text(row, 2)?],
            )?;
        }
        self.count("owner", rows.len(), rows.len(), None);
        Ok(())
    }

    /// Bank id once copied (a merged duplicate points to the bank it was merged into).
    fn bank(&self, bank_id: Option<i64>) -> Option<i64> {
        bank_id.map(|id| self.merged_banks.get(&id).copied().unwrap_or(id))
    }

    /// Banks. Names are unique regardless of case in SQLite: a bank whose name only differs by
    /// case from an earlier one ("BoursoBank" / "Boursobank") is merged into it.
    fn banks(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            "SELECT id, name, country_code::text FROM bank ORDER BY id",
        )?;
        let mut kept_by_name: HashMap<String, (i64, String)> = HashMap::new();
        for row in &rows {
            let (bank_id, name) = (id(row, 0)?, text(row, 1)?);
            if let Some((kept_id, kept_name)) = kept_by_name.get(&name.to_ascii_lowercase()) {
                self.merged_banks.insert(bank_id, *kept_id);
                self.copied.notes.push(format!(
                    "bank #{bank_id} \"{name}\" merged into #{kept_id} \"{kept_name}\" (same name)"
                ));
                continue;
            }
            kept_by_name.insert(name.to_ascii_lowercase(), (bank_id, name.clone()));
            sqlite.execute(
                "INSERT INTO bank (id, name, country_code) VALUES (?1, ?2, ?3)",
                params![bank_id, name, opt_text(row, 2)?],
            )?;
        }
        let merged = self.merged_banks.len();
        let note = (merged > 0).then(|| format!("{merged} duplicate name(s) merged"));
        self.count("bank", rows.len(), rows.len() - merged, note);
        Ok(())
    }

    /// Accounts, plus one 100 % share for their owner. Enable Banking columns are ignored.
    fn accounts(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, owner_id, bank_id, name, type_code, iban, currency_code, opened_on::text,
                        closed_on::text, interest_rate_pct::text, blocked_until::text, {}
                 FROM bank_account ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            let account_id = id(row, 0)?;
            sqlite.execute(
                "INSERT INTO bank_account (id, bank_id, name, type_code, iban, currency_code,
                                           opened_on, closed_on, interest_rate, blocked_until,
                                           created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    account_id,
                    self.bank(opt_id(row, 2)?),
                    text(row, 3)?,
                    text(row, 4)?,
                    opt_text(row, 5)?,
                    text(row, 6)?,
                    opt_text(row, 7)?,
                    opt_text(row, 8)?,
                    decimal_text(&text(row, 9)?)?,
                    opt_text(row, 10)?,
                    text(row, 11)?,
                ],
            )?;
            sqlite.execute(
                "INSERT INTO bank_account_owner (bank_account_id, owner_id, share_bp)
                 VALUES (?1, ?2, ?3)",
                params![account_id, id(row, 1)?, FULL_SHARE],
            )?;
        }
        self.count(
            "bank_account",
            rows.len(),
            rows.len(),
            Some("+ one 100 % owner share each".into()),
        );
        Ok(())
    }

    /// Kotlin batches: kept for history, marked 'legacy', not undoable (no linked transactions).
    fn import_batches(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, source_name, file_name, {} FROM tx_import_batch ORDER BY id",
                ts("imported_at")
            ),
        )?;
        for row in &rows {
            let source_name = text(row, 1)?;
            sqlite.execute(
                "INSERT INTO tx_import_batch (id, source, format_id, file_name, file_sha1,
                                              bank_account_id, tx_count, imported_at)
                 VALUES (?1, 'legacy', ?2, ?3, NULL, NULL, 0, ?4)",
                params![
                    id(row, 0)?,
                    legacy::format_id_from_source(&source_name),
                    opt_text(row, 2)?,
                    text(row, 3)?,
                ],
            )?;
        }
        self.count("tx_import_batch", rows.len(), rows.len(), None);
        Ok(())
    }

    /// Categories except "Non catégorisé"; flags set from the names the Kotlin app hard-coded.
    fn categories(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(pg, "SELECT id, name FROM tx_category ORDER BY id")?;
        let mut flagged = Vec::new();
        for row in &rows {
            let (category_id, name) = (id(row, 0)?, text(row, 1)?);
            if legacy::is_uncategorized(&name) {
                self.uncategorized_id = Some(category_id);
                continue;
            }
            let (fixed_charge, income, transfer) = legacy::category_flags(&name);
            if fixed_charge || income || transfer {
                let flag = if income {
                    "income"
                } else if transfer {
                    "transfer"
                } else {
                    "fixed charge"
                };
                flagged.push(format!("{name} ({flag})"));
            }
            // "Investissement": savings in the recap (RUST/12, flag added later).
            let investment = paraige_core::text::search_key(&name) == "investissement";
            sqlite.execute(
                "INSERT INTO tx_category (id, name, fixed_charge, income, transfer, investment)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    category_id,
                    name,
                    fixed_charge,
                    income,
                    transfer,
                    investment
                ],
            )?;
        }
        let copied = rows.len() - usize::from(self.uncategorized_id.is_some());
        self.count(
            "tx_category",
            rows.len(),
            copied,
            self.uncategorized_id
                .map(|_| format!("\"{}\" becomes \"no category\"", legacy::UNCATEGORIZED)),
        );
        self.copied
            .notes
            .push(format!("category flags: {}", flagged.join(", ")));
        Ok(())
    }

    /// Rules by increasing id (the order matters). Rules without category, or pointing to
    /// "Non catégorisé", and duplicates are skipped.
    fn rules(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            "SELECT id, tx_category_id, pattern, type FROM tx_category_rule ORDER BY id",
        )?;
        let (mut without_category, mut duplicates) = (0, 0);
        for row in &rows {
            let Some(category_id) = self.category(opt_id(row, 1)?) else {
                without_category += 1;
                continue;
            };
            let inserted = sqlite.execute(
                "INSERT OR IGNORE INTO tx_category_rule (id, category_id, pattern, match_type, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id(row, 0)?, category_id, text(row, 2)?, text(row, 3)?, self.now],
            )?;
            if inserted == 0 {
                duplicates += 1;
            }
        }
        let note = (without_category + duplicates > 0).then(|| {
            format!("{without_category} without category, {duplicates} duplicates skipped")
        });
        self.count(
            "tx_category_rule",
            rows.len(),
            rows.len() - without_category - duplicates,
            note,
        );
        Ok(())
    }

    fn budgets(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, tx_category_id, monthly_amount::text, {} FROM tx_category_budget ORDER BY id",
                ts("created_at")
            ),
        )?;
        let mut skipped = 0;
        for row in &rows {
            let monthly = self.cents("tx_category_budget", id(row, 0)?, &text(row, 2)?)?;
            let category_id = self.category(Some(id(row, 1)?));
            let (Some(category_id), true) = (category_id, monthly > 0) else {
                skipped += 1;
                continue;
            };
            sqlite.execute(
                "INSERT INTO tx_category_budget (category_id, monthly_cents, created_at)
                 VALUES (?1, ?2, ?3)",
                params![category_id, monthly, text(row, 3)?],
            )?;
        }
        let note = (skipped > 0).then(|| format!("{skipped} empty or uncategorized skipped"));
        self.count("tx_category_budget", rows.len(), rows.len() - skipped, note);
        Ok(())
    }

    /// Transactions; the fingerprint is copied as is (it decides what is a duplicate).
    fn txs(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, bank_account_id, booking_date::text, value_date::text, amount::text,
                        currency_code, category_id, description, raw_description, external_id,
                        fingerprint, {}
                 FROM tx ORDER BY id",
                ts("created_at")
            ),
        )?;
        let mut statement = sqlite.prepare(
            "INSERT INTO tx (id, bank_account_id, booking_date, value_date, amount_cents,
                             currency_code, category_id, description, raw_description,
                             external_id, fingerprint, import_batch_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12)",
        )?;
        let mut uncategorized = 0;
        for row in &rows {
            let tx_id = id(row, 0)?;
            let category_id = opt_id(row, 6)?;
            if category_id.is_some() && self.category(category_id).is_none() {
                uncategorized += 1;
            }
            let fingerprint = opt_text(row, 10)?
                .with_context(|| format!("transaction {tx_id} has no fingerprint"))?;
            let amount = self.cents("tx", tx_id, &text(row, 4)?)?;
            statement.execute(params![
                tx_id,
                id(row, 1)?,
                text(row, 2)?,
                opt_text(row, 3)?,
                amount,
                text(row, 5)?,
                self.category(category_id),
                text(row, 7)?,
                opt_text(row, 8)?,
                opt_text(row, 9)?,
                fingerprint,
                text(row, 11)?,
            ])?;
        }
        self.count(
            "tx",
            rows.len(),
            rows.len(),
            Some(format!(
                "{uncategorized} \"{}\" become uncategorized",
                legacy::UNCATEGORIZED
            )),
        );
        Ok(())
    }

    fn balances(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT bank_account_id, as_of_date::text, amount::text, {}
                 FROM bank_account_balance ORDER BY bank_account_id, as_of_date",
                ts("created_at")
            ),
        )?;
        let mut statement = sqlite.prepare(
            "INSERT INTO bank_account_balance (bank_account_id, as_of_date, amount_cents, source,
                                               import_batch_id, created_at)
             VALUES (?1, ?2, ?3, 'legacy', NULL, ?4)",
        )?;
        for row in &rows {
            let account_id = id(row, 0)?;
            let amount = self.cents("bank_account_balance", account_id, &text(row, 2)?)?;
            statement.execute(params![account_id, text(row, 1)?, amount, text(row, 3)?])?;
        }
        self.count("bank_account_balance", rows.len(), rows.len(), None);
        Ok(())
    }

    fn holidays(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, owner_id, title, date_from::text, date_to::text, description,
                        budget::text, {}
                 FROM holiday ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            let holiday_id = id(row, 0)?;
            let budget = match opt_text(row, 6)? {
                Some(amount) => Some(self.cents("holiday", holiday_id, &amount)?),
                None => None,
            };
            sqlite.execute(
                "INSERT INTO holiday (id, owner_id, title, date_from, date_to, description,
                                      budget_cents, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    holiday_id,
                    opt_id(row, 1)?,
                    text(row, 2)?,
                    text(row, 3)?,
                    text(row, 4)?,
                    opt_text(row, 5)?,
                    budget,
                    text(row, 7)?,
                ],
            )?;
        }
        self.count("holiday", rows.len(), rows.len(), None);
        Ok(())
    }

    fn holiday_links(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT holiday_id, tx_id, upper(mode), note, {}
                 FROM holiday_tx_link ORDER BY holiday_id, tx_id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            sqlite.execute(
                "INSERT INTO holiday_tx_link (holiday_id, tx_id, mode, note, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id(row, 0)?,
                    id(row, 1)?,
                    text(row, 2)?,
                    opt_text(row, 3)?,
                    text(row, 4)?
                ],
            )?;
        }
        self.count("holiday_tx_link", rows.len(), rows.len(), None);
        Ok(())
    }

    /// Assets; prices fetched automatically for the quoted types only. `fetch_url` is dropped.
    fn assets(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, code, label, type_code, image_url, {} FROM asset ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            let type_code = text(row, 3)?;
            let asset_type = AssetType::from_code(&type_code).with_context(|| {
                format!(
                    "asset {}: unknown type {type_code:?}",
                    id(row, 0).unwrap_or(0)
                )
            })?;
            sqlite.execute(
                "INSERT INTO asset (id, code, label, type_code, image_url, price_source, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id(row, 0)?,
                    text(row, 1)?,
                    text(row, 2)?,
                    type_code,
                    opt_text(row, 4)?,
                    legacy_price_source(asset_type).code(),
                    text(row, 5)?,
                ],
            )?;
        }
        self.count("asset", rows.len(), rows.len(), None);
        Ok(())
    }

    /// One price per asset, day and currency. The Kotlin fetcher could store several prices a
    /// day (every 4 hours): the latest one of the day is kept.
    fn prices(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let all: i64 = select(pg, "SELECT count(*) FROM asset_price")?[0].try_get(0)?;
        let rows = select(
            pg,
            &format!(
                "SELECT DISTINCT ON (asset_id, price_date, currency_code)
                        asset_id, price_date::text, currency_code, price::text,
                        coalesce(source, 'legacy'), {}
                 FROM asset_price
                 ORDER BY asset_id, price_date, currency_code, created_at DESC",
                ts("created_at")
            ),
        )?;
        let mut statement = sqlite.prepare(
            "INSERT INTO asset_price (asset_id, price_date, currency_code, price, source, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for row in &rows {
            statement.execute(params![
                id(row, 0)?,
                text(row, 1)?,
                text(row, 2)?,
                decimal_text(&text(row, 3)?)?,
                text(row, 4)?,
                text(row, 5)?,
            ])?;
        }
        let dropped = all as usize - rows.len();
        let note = (dropped > 0)
            .then(|| format!("{dropped} extra prices of the same day dropped (latest kept)"));
        self.count("asset_price", all as usize, rows.len(), note);
        Ok(())
    }

    /// Trades, plus one 100 % share for their owner. `funding_tx_id` is dropped.
    fn trades(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, owner_id, asset_id, trade_date::text, upper(side), quantity::text,
                        price::text, trade_currency, fees::text, {}
                 FROM asset_trade ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            let trade_id = id(row, 0)?;
            let trade_date =
                opt_text(row, 3)?.with_context(|| format!("trade {trade_id} has no date"))?;
            let fees = self.cents("asset_trade", trade_id, &text(row, 8)?)?;
            sqlite.execute(
                "INSERT INTO asset_trade (id, asset_id, trade_date, side, quantity, price,
                                          currency_code, fees_cents, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    trade_id,
                    id(row, 2)?,
                    trade_date,
                    text(row, 4)?,
                    decimal_text(&text(row, 5)?)?,
                    decimal_text(&text(row, 6)?)?,
                    text(row, 7)?,
                    fees,
                    text(row, 9)?,
                ],
            )?;
            sqlite.execute(
                "INSERT INTO asset_trade_owner (asset_trade_id, owner_id, share_bp) VALUES (?1, ?2, ?3)",
                params![trade_id, id(row, 1)?, FULL_SHARE],
            )?;
        }
        self.count(
            "asset_trade",
            rows.len(),
            rows.len(),
            Some("+ one 100 % owner share each".into()),
        );
        Ok(())
    }

    /// Loans, plus one 100 % share for their borrower.
    fn loans(&mut self, pg: &mut PgTransaction, sqlite: &SqliteTransaction) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, owner_id, linked_account_id, lender_bank_id, name, principal::text,
                        currency_code, annual_rate::text, start_date::text, term_months, {}
                 FROM loan ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            let loan_id = id(row, 0)?;
            let principal = self.cents("loan", loan_id, &text(row, 5)?)?;
            let term_months: i32 = row.try_get(9)?;
            sqlite.execute(
                "INSERT INTO loan (id, linked_account_id, lender_bank_id, name, principal_cents,
                                   currency_code, annual_rate, start_date, term_months, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    loan_id,
                    opt_id(row, 2)?,
                    self.bank(opt_id(row, 3)?),
                    text(row, 4)?,
                    principal,
                    text(row, 6)?,
                    decimal_text(&text(row, 7)?)?,
                    text(row, 8)?,
                    term_months,
                    text(row, 10)?,
                ],
            )?;
            sqlite.execute(
                "INSERT INTO loan_owner (loan_id, owner_id, share_bp) VALUES (?1, ?2, ?3)",
                params![loan_id, id(row, 1)?, FULL_SHARE],
            )?;
        }
        self.count(
            "loan",
            rows.len(),
            rows.len(),
            Some("+ one 100 % borrower share each".into()),
        );
        Ok(())
    }

    fn loan_payments(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            &format!(
                "SELECT id, loan_id, payment_date::text, amount::text, tx_id, {}
                 FROM loan_payment ORDER BY id",
                ts("created_at")
            ),
        )?;
        for row in &rows {
            let payment_id = id(row, 0)?;
            let amount = self.cents("loan_payment", payment_id, &text(row, 3)?)?;
            sqlite.execute(
                "INSERT INTO loan_payment (id, loan_id, payment_date, amount_cents, tx_id, note,
                                           created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)",
                params![
                    payment_id,
                    id(row, 1)?,
                    text(row, 2)?,
                    amount,
                    opt_id(row, 4)?,
                    text(row, 5)?
                ],
            )?;
        }
        self.count("loan_payment", rows.len(), rows.len(), None);
        Ok(())
    }

    /// CSV formats: JSON definition copied as is. All enabled: the Kotlin app ignored the flag.
    fn csv_formats(
        &mut self,
        pg: &mut PgTransaction,
        sqlite: &SqliteTransaction,
    ) -> anyhow::Result<()> {
        let rows = select(
            pg,
            "SELECT id, bank_id, name, format, enabled FROM bank_csv_format ORDER BY id",
        )?;
        let mut disabled = 0;
        for row in &rows {
            let enabled: bool = row.try_get(4)?;
            disabled += usize::from(!enabled);
            sqlite.execute(
                "INSERT INTO bank_csv_format (id, bank_id, format_id, definition, enabled, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                params![
                    id(row, 0)?,
                    self.bank(Some(id(row, 1)?)),
                    text(row, 2)?,
                    text(row, 3)?,
                    self.now
                ],
            )?;
        }
        if disabled > 0 {
            self.copied.notes.push(format!(
                "CSV formats: {disabled} were disabled in PostgreSQL; all are enabled (the Kotlin app ignored the flag)"
            ));
        }
        self.count("bank_csv_format", rows.len(), rows.len(), None);
        Ok(())
    }
}

/// Price source of an asset coming from the Kotlin app: the same sites as its fetchers
/// (gold.fr becomes a script, RUST/17b-scripts-cours.md).
fn legacy_price_source(asset_type: AssetType) -> PriceSource {
    match asset_type {
        AssetType::Etf => PriceSource::JustEtf,
        AssetType::Stock => PriceSource::Eodhd,
        AssetType::Crypto => PriceSource::CoinGecko,
        AssetType::Gold | AssetType::Silver => PriceSource::Script("goldfr".to_string()),
        AssetType::Watch | AssetType::Car | AssetType::House => PriceSource::Manual,
    }
}
