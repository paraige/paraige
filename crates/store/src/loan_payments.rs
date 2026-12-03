//! Table `loan_payment`: payments made on a loan.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::LoanPaymentId;
use paraige_core::model::{LoanPayment, NewLoanPayment};
use rusqlite::{Connection, params};

use crate::convert::{date_to_sql, get_date, get_money, get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// Every payment, sorted by loan, date and id.
pub fn list_all(conn: &Connection) -> anyhow::Result<Vec<LoanPayment>> {
    let mut statement = conn.prepare(
        "SELECT id, loan_id, payment_date, amount_cents, tx_id, note, created_at
         FROM loan_payment ORDER BY loan_id, payment_date, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(LoanPayment {
            id: row.get(0)?,
            loan_id: row.get(1)?,
            date: get_date(row, 2)?,
            amount: get_money(row, 3)?,
            tx_id: row.get(4)?,
            note: row.get(5)?,
            created_at: get_ts(row, 6)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading loan payments")
}

pub fn insert(conn: &Connection, payment: &NewLoanPayment) -> anyhow::Result<LoanPaymentId> {
    conn.prepare_cached(
        "INSERT INTO loan_payment (loan_id, payment_date, amount_cents, tx_id, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        payment.loan_id,
        date_to_sql(payment.date),
        payment.amount.cents(),
        payment.tx_id,
        payment.note,
        ts_to_sql(Timestamp::now()),
    ])?;
    Ok(conn.last_insert_rowid())
}

/// Inserts payments; returns how many were inserted.
pub fn insert_many(conn: &Connection, payments: &[NewLoanPayment]) -> anyhow::Result<usize> {
    for payment in payments {
        insert(conn, payment)?;
    }
    Ok(payments.len())
}

pub fn update(conn: &Connection, payment: &LoanPayment) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE loan_payment SET loan_id = ?2, payment_date = ?3, amount_cents = ?4, tx_id = ?5,
                                 note = ?6
         WHERE id = ?1",
        params![
            payment.id,
            payment.loan_id,
            date_to_sql(payment.date),
            payment.amount.cents(),
            payment.tx_id,
            payment.note,
        ],
    )?;
    expect_one_row(changed, "loan payment", payment.id)
}

pub fn delete(conn: &Connection, id: LoanPaymentId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM loan_payment WHERE id = ?1", [id])?;
    expect_one_row(changed, "loan payment", id)
}
