-- Enable Banking (RUST/27-enable-banking.md): banks and accounts read through the user's own
-- Enable Banking application. The secrets (application id, private key) are in local.json.

-- The Paraige bank <-> its Enable Banking bank (ASPSP), and its current authorisation: one
-- authorisation covers every account of the bank.
CREATE TABLE eb_bank (
    bank_id        INTEGER PRIMARY KEY REFERENCES bank(id) ON DELETE CASCADE,
    aspsp_name     TEXT NOT NULL,
    aspsp_country  TEXT NOT NULL,
    session_id     TEXT,
    valid_until    TEXT
);

-- A Paraige account read through Enable Banking.
CREATE TABLE eb_link (
    bank_account_id     INTEGER PRIMARY KEY REFERENCES bank_account(id) ON DELETE CASCADE,
    -- Stable from one authorisation to the next (the account uid is not).
    identification_hash TEXT NOT NULL,
    account_uid         TEXT,
    -- 0: the bank's transaction ids are not trusted (banks that recreate transactions).
    trust_ids           INTEGER NOT NULL DEFAULT 1,
    last_sync           TEXT,
    synced_until        TEXT
);

-- Accounts of an authorisation the user chose not to import: not asked again.
CREATE TABLE eb_ignored (
    bank_id             INTEGER NOT NULL REFERENCES bank(id) ON DELETE CASCADE,
    identification_hash TEXT NOT NULL,
    PRIMARY KEY (bank_id, identification_hash)
);

-- One line per synchronisation of an account. Never an amount nor a label.
CREATE TABLE eb_sync_log (
    id                INTEGER PRIMARY KEY,
    bank_account_id   INTEGER NOT NULL REFERENCES bank_account(id) ON DELETE CASCADE,
    synced_at         TEXT NOT NULL,
    status            TEXT NOT NULL CHECK (status IN ('SUCCESS', 'FAILED')),
    import_batch_id   INTEGER REFERENCES tx_import_batch(id) ON DELETE SET NULL,
    tx_count          INTEGER NOT NULL DEFAULT 0,
    probable_count    INTEGER NOT NULL DEFAULT 0,
    rejected_count    INTEGER NOT NULL DEFAULT 0,
    balance_gap_cents INTEGER,
    error_code        TEXT
);
CREATE INDEX ix_eb_sync_log_account ON eb_sync_log(bank_account_id, synced_at);
