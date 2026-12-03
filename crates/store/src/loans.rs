//! Tables `loan` and `loan_owner` (borrowers and their shares of the debt).

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::LoanId;
use paraige_core::model::{Loan, NewLoan};
use paraige_core::ownership;
use rusqlite::{Connection, params};

use crate::convert::{
    date_to_sql, decimal_to_sql, get_date, get_decimal, get_money, get_ts, ts_to_sql,
};
use crate::db::expect_one_row;
use crate::shares::{self, LOAN_OWNERS};

/// All loans with their borrowers, most recent first.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Loan>> {
    let mut owners = shares::load_all(conn, &LOAN_OWNERS)?;
    let mut statement = conn.prepare(
        "SELECT id, linked_account_id, lender_bank_id, name, principal_cents, currency_code,
                annual_rate, start_date, term_months, created_at
         FROM loan ORDER BY start_date DESC, id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Loan {
            id: row.get(0)?,
            owners: Vec::new(), // filled below
            linked_account_id: row.get(1)?,
            lender_bank_id: row.get(2)?,
            name: row.get(3)?,
            principal: get_money(row, 4)?,
            currency: row.get(5)?,
            annual_rate: get_decimal(row, 6)?,
            start_date: get_date(row, 7)?,
            term_months: row.get(8)?,
            created_at: get_ts(row, 9)?,
        })
    })?;

    let mut loans = Vec::new();
    for row in rows {
        let mut loan = row.context("reading loans")?;
        loan.owners = shares::take(&mut owners, "loan", loan.id)?;
        loans.push(loan);
    }
    Ok(loans)
}

/// Inserts the loan and its borrowers. Refused if the borrowers are invalid.
pub fn insert(conn: &Connection, loan: &NewLoan) -> anyhow::Result<LoanId> {
    ownership::validate(&loan.owners)?;
    conn.execute(
        "INSERT INTO loan (linked_account_id, lender_bank_id, name, principal_cents, currency_code,
                           annual_rate, start_date, term_months, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            loan.linked_account_id,
            loan.lender_bank_id,
            loan.name,
            loan.principal.cents(),
            loan.currency,
            decimal_to_sql(loan.annual_rate),
            date_to_sql(loan.start_date),
            loan.term_months,
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    let id = conn.last_insert_rowid();
    shares::replace(conn, &LOAN_OWNERS, id, &loan.owners)?;
    Ok(id)
}

/// Updates the loan and replaces its borrowers. Refused if the borrowers are invalid.
pub fn update(conn: &Connection, loan: &Loan) -> anyhow::Result<()> {
    ownership::validate(&loan.owners)?;
    let changed = conn.execute(
        "UPDATE loan
         SET linked_account_id = ?2, lender_bank_id = ?3, name = ?4, principal_cents = ?5,
             currency_code = ?6, annual_rate = ?7, start_date = ?8, term_months = ?9
         WHERE id = ?1",
        params![
            loan.id,
            loan.linked_account_id,
            loan.lender_bank_id,
            loan.name,
            loan.principal.cents(),
            loan.currency,
            decimal_to_sql(loan.annual_rate),
            date_to_sql(loan.start_date),
            loan.term_months,
        ],
    )?;
    expect_one_row(changed, "loan", loan.id)?;
    shares::replace(conn, &LOAN_OWNERS, loan.id, &loan.owners)
}

/// Deletes the loan with its payments and borrower shares.
pub fn delete(conn: &Connection, id: LoanId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM loan WHERE id = ?1", [id])?;
    expect_one_row(changed, "loan", id)
}
