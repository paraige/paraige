-- OFX and QIF statements (RUST/28-import-ofx-qif.md): two more sources for an import batch and
-- for a balance. SQLite cannot change a CHECK constraint: both tables are rebuilt (SQLite's
-- documented procedure; the migration runner turns foreign keys off meanwhile and checks them
-- before committing).

CREATE TABLE tx_import_batch_new (
    id              INTEGER PRIMARY KEY,
    source          TEXT NOT NULL CHECK (source IN ('csv','ofx','qif','enablebanking','legacy')),
    format_id       TEXT,
    file_name       TEXT,
    file_sha1       TEXT,
    bank_account_id INTEGER REFERENCES bank_account(id),
    tx_count        INTEGER NOT NULL DEFAULT 0,
    imported_at     TEXT NOT NULL
);
INSERT INTO tx_import_batch_new
    SELECT id, source, format_id, file_name, file_sha1, bank_account_id, tx_count, imported_at
    FROM tx_import_batch;
DROP TABLE tx_import_batch;
ALTER TABLE tx_import_batch_new RENAME TO tx_import_batch;
CREATE INDEX idx_import_batch_sha1 ON tx_import_batch(file_sha1);

CREATE TABLE bank_account_balance_new (
    bank_account_id INTEGER NOT NULL REFERENCES bank_account(id),
    as_of_date      TEXT NOT NULL,
    amount_cents    INTEGER NOT NULL,
    source          TEXT NOT NULL DEFAULT 'manual'
                    CHECK (source IN ('manual','csv','ofx','qif','enablebanking','legacy')),
    import_batch_id INTEGER REFERENCES tx_import_batch(id) ON DELETE SET NULL,
    created_at      TEXT NOT NULL,
    PRIMARY KEY (bank_account_id, as_of_date)
) WITHOUT ROWID;
INSERT INTO bank_account_balance_new
    SELECT bank_account_id, as_of_date, amount_cents, source, import_batch_id, created_at
    FROM bank_account_balance;
DROP TABLE bank_account_balance;
ALTER TABLE bank_account_balance_new RENAME TO bank_account_balance;
