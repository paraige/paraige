//! Tables `eb_bank`, `eb_link`, `eb_ignored`, `eb_sync_log` (RUST/27-enable-banking.md).

use anyhow::Context as _;
use paraige_core::enable_banking::{EbBank, EbLink};
use paraige_core::ids::{AccountId, BankId, ImportBatchId};
use paraige_core::{Date, Timestamp};
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::convert::{date_to_sql, get_opt_date, get_opt_ts, ts_to_sql};

pub fn list_banks(conn: &Connection) -> anyhow::Result<Vec<EbBank>> {
    let mut statement = conn.prepare(
        "SELECT bank_id, aspsp_name, aspsp_country, session_id, valid_until
         FROM eb_bank ORDER BY bank_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(EbBank {
            bank_id: row.get(0)?,
            aspsp_name: row.get(1)?,
            aspsp_country: row.get(2)?,
            session_id: row.get(3)?,
            valid_until: get_opt_ts(row, 4)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading Enable Banking banks")
}

pub fn list_links(conn: &Connection) -> anyhow::Result<Vec<EbLink>> {
    let mut statement = conn.prepare(
        "SELECT bank_account_id, identification_hash, account_uid, trust_ids, last_sync,
                synced_until
         FROM eb_link ORDER BY bank_account_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(EbLink {
            account_id: row.get(0)?,
            identification_hash: row.get(1)?,
            account_uid: row.get(2)?,
            trust_ids: row.get(3)?,
            last_sync: get_opt_ts(row, 4)?,
            synced_until: get_opt_date(row, 5)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading Enable Banking links")
}

/// Hashes of the accounts the user chose to ignore at a bank.
pub fn list_ignored(conn: &Connection, bank_id: BankId) -> anyhow::Result<Vec<String>> {
    let mut statement =
        conn.prepare("SELECT identification_hash FROM eb_ignored WHERE bank_id = ?1 ORDER BY 1")?;
    let rows = statement.query_map([bank_id], |row| row.get(0))?;
    rows.collect::<Result<_, _>>()
        .context("reading ignored Enable Banking accounts")
}

/// Inserts or replaces the bank's link (name, country, authorisation).
pub fn save_bank(conn: &Connection, bank: &EbBank) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO eb_bank (bank_id, aspsp_name, aspsp_country, session_id, valid_until)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (bank_id) DO UPDATE SET aspsp_name = excluded.aspsp_name,
             aspsp_country = excluded.aspsp_country, session_id = excluded.session_id,
             valid_until = excluded.valid_until",
        params![
            bank.bank_id,
            bank.aspsp_name,
            bank.aspsp_country,
            bank.session_id,
            bank.valid_until.map(ts_to_sql),
        ],
    )?;
    Ok(())
}

/// After an authorisation: the session, the accounts linked (new uid for those already linked,
/// their markers kept), the accounts ignored. The bank's links and ignored accounts become
/// exactly these: an account no longer chosen is unlinked, an account ignored then linked is no
/// longer ignored. One transaction (`Db::write`).
pub fn save_authorisation(
    conn: &Connection,
    bank: &EbBank,
    links: &[EbLink],
    ignored: &[String],
) -> anyhow::Result<()> {
    save_bank(conn, bank)?;
    let kept: Vec<AccountId> = links.iter().map(|link| link.account_id).collect();
    let kept = serde_json::to_string(&kept)?;
    conn.execute(
        "DELETE FROM eb_link
         WHERE bank_account_id IN (SELECT id FROM bank_account WHERE bank_id = ?1)
           AND bank_account_id NOT IN (SELECT value FROM json_each(?2))",
        params![bank.bank_id, kept],
    )?;
    conn.execute("DELETE FROM eb_ignored WHERE bank_id = ?1", [bank.bank_id])?;
    let mut statement = conn.prepare_cached(
        "INSERT INTO eb_link (bank_account_id, identification_hash, account_uid, trust_ids,
                              last_sync, synced_until)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (bank_account_id) DO UPDATE SET
             identification_hash = excluded.identification_hash,
             account_uid = excluded.account_uid",
    )?;
    for link in links {
        statement.execute(params![
            link.account_id,
            link.identification_hash,
            link.account_uid,
            link.trust_ids,
            link.last_sync.map(ts_to_sql),
            link.synced_until.map(date_to_sql),
        ])?;
    }
    let mut statement = conn.prepare_cached(
        "INSERT INTO eb_ignored (bank_id, identification_hash) VALUES (?1, ?2)
         ON CONFLICT DO NOTHING",
    )?;
    for hash in ignored {
        statement.execute(params![bank.bank_id, hash])?;
    }
    Ok(())
}

/// Unlinks a bank: its authorisation, its accounts' links and the ignored accounts. The
/// transactions imported stay.
pub fn unlink_bank(conn: &Connection, bank_id: BankId) -> anyhow::Result<()> {
    conn.execute(
        "DELETE FROM eb_link WHERE bank_account_id IN
             (SELECT id FROM bank_account WHERE bank_id = ?1)",
        [bank_id],
    )?;
    conn.execute("DELETE FROM eb_ignored WHERE bank_id = ?1", [bank_id])?;
    conn.execute("DELETE FROM eb_bank WHERE bank_id = ?1", [bank_id])?;
    Ok(())
}

/// Unlinks one account (the transactions imported stay).
pub fn unlink_account(conn: &Connection, account_id: AccountId) -> anyhow::Result<()> {
    conn.execute(
        "DELETE FROM eb_link WHERE bank_account_id = ?1",
        [account_id],
    )?;
    Ok(())
}

pub fn set_trust_ids(conn: &Connection, account_id: AccountId, trust: bool) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE eb_link SET trust_ids = ?2 WHERE bank_account_id = ?1",
        params![account_id, trust],
    )?;
    Ok(())
}

/// What a synchronisation did, for the log.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SyncRecord {
    pub account_id: AccountId,
    pub success: bool,
    pub import_batch_id: Option<ImportBatchId>,
    pub tx_count: usize,
    pub probable_count: usize,
    pub rejected_count: usize,
    pub balance_gap_cents: Option<i64>,
    /// Enable Banking code ("EXPIRED_SESSION"…) or a short message, never an amount.
    pub error_code: Option<String>,
    /// On success: the latest booking date received.
    pub synced_until: Option<Date>,
}

/// Logs a synchronisation and, on success, moves the account's markers forward.
pub fn record_sync(conn: &Connection, record: &SyncRecord) -> anyhow::Result<()> {
    let now = ts_to_sql(Timestamp::now());
    conn.execute(
        "INSERT INTO eb_sync_log (bank_account_id, synced_at, status, import_batch_id, tx_count,
                                  probable_count, rejected_count, balance_gap_cents, error_code)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            record.account_id,
            now,
            if record.success { "SUCCESS" } else { "FAILED" },
            record.import_batch_id,
            record.tx_count as i64,
            record.probable_count as i64,
            record.rejected_count as i64,
            record.balance_gap_cents,
            record.error_code,
        ],
    )?;
    if record.success {
        conn.execute(
            "UPDATE eb_link SET last_sync = ?2,
                 synced_until = CASE
                     WHEN ?3 IS NULL THEN synced_until
                     WHEN synced_until IS NULL OR ?3 > synced_until THEN ?3
                     ELSE synced_until
                 END
             WHERE bank_account_id = ?1",
            params![record.account_id, now, record.synced_until.map(date_to_sql)],
        )?;
    }
    Ok(())
}

/// The last synchronisation of an account: (when, success, error code).
pub fn last_sync_log(
    conn: &Connection,
    account_id: AccountId,
) -> anyhow::Result<Option<(String, bool, Option<String>)>> {
    conn.query_row(
        "SELECT synced_at, status, error_code FROM eb_sync_log
         WHERE bank_account_id = ?1 ORDER BY synced_at DESC, id DESC LIMIT 1",
        [account_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)? == "SUCCESS",
                row.get(2)?,
            ))
        },
    )
    .optional()
    .context("reading the last synchronisation")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    #[test]
    fn authorisation_links_and_sync_log() {
        let db = Db::open_in_memory().unwrap();
        db.write(|conn| {
            conn.execute("INSERT INTO bank (id, name) VALUES (1, 'Banque')", [])?;
            conn.execute(
                "INSERT INTO bank_account (id, bank_id, name, type_code, created_at)
                 VALUES (10, 1, 'Compte', 'CHECKING', '2026-01-01')",
                [],
            )?;
            let bank = EbBank {
                bank_id: 1,
                aspsp_name: "Mock ASPSP".into(),
                aspsp_country: "FR".into(),
                session_id: Some("s1".into()),
                valid_until: Some("2027-06-01T00:00:00Z".parse().unwrap()),
            };
            let link = EbLink {
                account_id: 10,
                identification_hash: "h1".into(),
                account_uid: Some("u1".into()),
                trust_ids: true,
                last_sync: None,
                synced_until: None,
            };
            save_authorisation(
                conn,
                &bank,
                std::slice::from_ref(&link),
                &["h2".to_string()],
            )?;
            // A first synchronisation without any transaction: no date, still readable.
            record_sync(
                conn,
                &SyncRecord {
                    account_id: 10,
                    success: true,
                    ..SyncRecord::default()
                },
            )?;
            assert_eq!(list_links(conn)?[0].synced_until, None);
            // Reconnection: new uid, the markers stay.
            record_sync(
                conn,
                &SyncRecord {
                    account_id: 10,
                    success: true,
                    tx_count: 3,
                    synced_until: Some("2026-12-04".parse::<Date>().unwrap()),
                    ..SyncRecord::default()
                },
            )?;
            let relinked = EbLink {
                account_uid: Some("u2".into()),
                ..link
            };
            // The ignored account is linked now: no longer ignored.
            conn.execute(
                "INSERT INTO bank_account (id, bank_id, name, type_code, created_at)
                 VALUES (11, 1, 'Livret', 'SAVINGS', '2026-01-01')",
                [],
            )?;
            let other = EbLink {
                account_id: 11,
                identification_hash: "h2".into(),
                ..relinked.clone()
            };
            save_authorisation(conn, &bank, &[relinked.clone(), other], &[])?;
            assert!(list_ignored(conn, 1)?.is_empty());
            assert_eq!(list_links(conn)?.len(), 2);
            // A new authorisation without the savings account: unlinked, ignored.
            save_authorisation(conn, &bank, &[relinked], &["h2".to_string()])?;
            Ok(())
        })
        .unwrap();
        let (banks, links, ignored, last) = db
            .read(|conn| {
                Ok((
                    list_banks(conn)?,
                    list_links(conn)?,
                    list_ignored(conn, 1)?,
                    last_sync_log(conn, 10)?,
                ))
            })
            .unwrap();
        assert_eq!(banks[0].session_id.as_deref(), Some("s1"));
        assert_eq!(links[0].account_uid.as_deref(), Some("u2"));
        assert_eq!(
            links[0].synced_until,
            Some("2026-12-04".parse::<Date>().unwrap())
        );
        assert!(links[0].last_sync.is_some());
        assert_eq!(ignored, ["h2"]);
        assert!(last.unwrap().1);
        db.write(|conn| unlink_bank(conn, 1)).unwrap();
        let links = db.read(list_links).unwrap();
        assert!(links.is_empty());
    }
}
