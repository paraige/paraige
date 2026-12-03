//! Tables `bank_account` and `bank_account_owner` (owners and their shares).

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::AccountId;
use paraige_core::model::{Account, AccountType, NewAccount};
use paraige_core::ownership;
use rusqlite::{Connection, params};

use crate::convert::{
    date_to_sql, decimal_to_sql, get_code, get_decimal, get_opt_date, get_ts, ts_to_sql,
};
use crate::db::expect_one_row;
use crate::shares::{self, ACCOUNT_OWNERS};

/// All accounts with their owners, sorted by id.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Account>> {
    let mut owners = shares::load_all(conn, &ACCOUNT_OWNERS)?;
    let mut statement = conn.prepare(
        "SELECT id, bank_id, name, type_code, iban, currency_code, opened_on, closed_on,
                interest_rate, blocked_until, created_at
         FROM bank_account ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Account {
            id: row.get(0)?,
            owners: Vec::new(), // filled below
            bank_id: row.get(1)?,
            name: row.get(2)?,
            account_type: get_code(row, 3, AccountType::from_code)?,
            iban: row.get(4)?,
            currency: row.get(5)?,
            opened_on: get_opt_date(row, 6)?,
            closed_on: get_opt_date(row, 7)?,
            interest_rate: get_decimal(row, 8)?,
            blocked_until: get_opt_date(row, 9)?,
            created_at: get_ts(row, 10)?,
        })
    })?;

    let mut accounts = Vec::new();
    for row in rows {
        let mut account = row.context("reading bank accounts")?;
        account.owners = shares::take(&mut owners, "bank account", account.id)?;
        accounts.push(account);
    }
    Ok(accounts)
}

/// Inserts the account and its owners. Refused if the owners are invalid.
pub fn insert(conn: &Connection, account: &NewAccount) -> anyhow::Result<AccountId> {
    ownership::validate(&account.owners)?;
    conn.execute(
        "INSERT INTO bank_account (bank_id, name, type_code, iban, currency_code, opened_on,
                                   closed_on, interest_rate, blocked_until, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            account.bank_id,
            account.name,
            account.account_type.code(),
            account.iban,
            account.currency,
            account.opened_on.map(date_to_sql),
            account.closed_on.map(date_to_sql),
            decimal_to_sql(account.interest_rate),
            account.blocked_until.map(date_to_sql),
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    let id = conn.last_insert_rowid();
    shares::replace(conn, &ACCOUNT_OWNERS, id, &account.owners)?;
    Ok(id)
}

/// Updates the account and replaces its owners. Refused if the owners are invalid.
pub fn update(conn: &Connection, account: &Account) -> anyhow::Result<()> {
    ownership::validate(&account.owners)?;
    let changed = conn.execute(
        "UPDATE bank_account
         SET bank_id = ?2, name = ?3, type_code = ?4, iban = ?5, currency_code = ?6,
             opened_on = ?7, closed_on = ?8, interest_rate = ?9, blocked_until = ?10
         WHERE id = ?1",
        params![
            account.id,
            account.bank_id,
            account.name,
            account.account_type.code(),
            account.iban,
            account.currency,
            account.opened_on.map(date_to_sql),
            account.closed_on.map(date_to_sql),
            decimal_to_sql(account.interest_rate),
            account.blocked_until.map(date_to_sql),
        ],
    )?;
    expect_one_row(changed, "bank account", account.id)?;
    shares::replace(conn, &ACCOUNT_OWNERS, account.id, &account.owners)
}

/// Deletes the account and its owner shares. Refused (foreign key) while it has
/// transactions or balances.
pub fn delete(conn: &Connection, id: AccountId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM bank_account WHERE id = ?1", [id])?;
    expect_one_row(changed, "bank account", id)
}
