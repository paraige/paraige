-- Paraige schema v1 (SQLite).
-- Dates: TEXT 'YYYY-MM-DD'. Timestamps: TEXT RFC 3339 UTC. Money: INTEGER cents.
-- Decimals (quantities, prices, rates as fractions): TEXT.

CREATE TABLE setting (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE owner (
    id           INTEGER PRIMARY KEY,
    display_name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at   TEXT NOT NULL
);

CREATE TABLE bank (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL UNIQUE COLLATE NOCASE,
    country_code TEXT
);

CREATE TABLE bank_account (
    id            INTEGER PRIMARY KEY,
    bank_id       INTEGER REFERENCES bank(id),
    name          TEXT NOT NULL,
    type_code     TEXT NOT NULL CHECK (type_code IN ('CHECKING','SAVINGS','BROKERAGE','CARD','CASH')),
    iban          TEXT,
    currency_code TEXT NOT NULL DEFAULT 'EUR',
    opened_on     TEXT,
    closed_on     TEXT,
    interest_rate TEXT NOT NULL DEFAULT '0',
    blocked_until TEXT,
    created_at    TEXT NOT NULL
);
CREATE INDEX idx_bank_account_bank ON bank_account(bank_id);

-- Owners of each account with their shares (joint account: several rows).
-- share_bp in basis points: 10000 = 100 %. The repository checks that every account has at
-- least one owner and that its shares add up to 10000 (ownership::validate).
CREATE TABLE bank_account_owner (
    bank_account_id INTEGER NOT NULL REFERENCES bank_account(id) ON DELETE CASCADE,
    owner_id        INTEGER NOT NULL REFERENCES owner(id),
    share_bp        INTEGER NOT NULL CHECK (share_bp BETWEEN 1 AND 10000),
    PRIMARY KEY (bank_account_id, owner_id)
) WITHOUT ROWID;
CREATE INDEX idx_bank_account_owner_owner ON bank_account_owner(owner_id);

CREATE TABLE tx_import_batch (
    id              INTEGER PRIMARY KEY,
    source          TEXT NOT NULL CHECK (source IN ('csv','enablebanking','legacy')),
    format_id       TEXT,
    file_name       TEXT,
    file_sha1       TEXT,
    bank_account_id INTEGER REFERENCES bank_account(id),
    tx_count        INTEGER NOT NULL DEFAULT 0,
    imported_at     TEXT NOT NULL
);
CREATE INDEX idx_import_batch_sha1 ON tx_import_batch(file_sha1);

CREATE TABLE bank_account_balance (
    bank_account_id INTEGER NOT NULL REFERENCES bank_account(id),
    as_of_date      TEXT NOT NULL,
    amount_cents    INTEGER NOT NULL,
    source          TEXT NOT NULL DEFAULT 'manual'
                    CHECK (source IN ('manual','csv','enablebanking','legacy')),
    import_batch_id INTEGER REFERENCES tx_import_batch(id) ON DELETE SET NULL,
    created_at      TEXT NOT NULL,
    PRIMARY KEY (bank_account_id, as_of_date)
) WITHOUT ROWID;

CREATE TABLE tx_category (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL UNIQUE COLLATE NOCASE,
    fixed_charge INTEGER NOT NULL DEFAULT 0 CHECK (fixed_charge IN (0,1)),
    income       INTEGER NOT NULL DEFAULT 0 CHECK (income IN (0,1)),
    transfer     INTEGER NOT NULL DEFAULT 0 CHECK (transfer IN (0,1))
);

CREATE TABLE tx_category_rule (
    id          INTEGER PRIMARY KEY,
    category_id INTEGER NOT NULL REFERENCES tx_category(id) ON DELETE CASCADE,
    pattern     TEXT NOT NULL,
    match_type  TEXT NOT NULL CHECK (match_type IN ('EXACT','PREFIX','SUFFIX','CONTAINS')),
    created_at  TEXT NOT NULL,
    UNIQUE (match_type, pattern)
);

CREATE TABLE tx_category_budget (
    category_id   INTEGER PRIMARY KEY REFERENCES tx_category(id) ON DELETE CASCADE,
    monthly_cents INTEGER NOT NULL CHECK (monthly_cents > 0),
    created_at    TEXT NOT NULL
);

CREATE TABLE tx (
    id              INTEGER PRIMARY KEY,
    bank_account_id INTEGER NOT NULL REFERENCES bank_account(id),
    booking_date    TEXT NOT NULL,
    value_date      TEXT,
    amount_cents    INTEGER NOT NULL,
    currency_code   TEXT NOT NULL DEFAULT 'EUR',
    category_id     INTEGER REFERENCES tx_category(id) ON DELETE SET NULL,
    description     TEXT NOT NULL,
    raw_description TEXT,
    external_id     TEXT,
    fingerprint     TEXT NOT NULL,
    import_batch_id INTEGER REFERENCES tx_import_batch(id),
    created_at      TEXT NOT NULL
);
CREATE INDEX idx_tx_account_date ON tx(bank_account_id, booking_date);
CREATE INDEX idx_tx_date         ON tx(booking_date);
CREATE INDEX idx_tx_category     ON tx(category_id);
CREATE INDEX idx_tx_batch        ON tx(import_batch_id) WHERE import_batch_id IS NOT NULL;
CREATE INDEX idx_tx_fingerprint  ON tx(bank_account_id, fingerprint);
CREATE UNIQUE INDEX ux_tx_account_external ON tx(bank_account_id, external_id) WHERE external_id IS NOT NULL;
-- No uniqueness on the fingerprint: two identical transactions on the same day are legitimate.

CREATE TABLE holiday (
    id           INTEGER PRIMARY KEY,
    owner_id     INTEGER REFERENCES owner(id) ON DELETE SET NULL,
    title        TEXT NOT NULL,
    date_from    TEXT NOT NULL,
    date_to      TEXT NOT NULL,
    description  TEXT,
    budget_cents INTEGER,
    created_at   TEXT NOT NULL,
    CHECK (date_from <= date_to)
);

CREATE TABLE holiday_tx_link (
    holiday_id INTEGER NOT NULL REFERENCES holiday(id) ON DELETE CASCADE,
    tx_id      INTEGER NOT NULL REFERENCES tx(id) ON DELETE CASCADE,
    mode       TEXT NOT NULL CHECK (mode IN ('INCLUDE','EXCLUDE')),
    note       TEXT,
    created_at TEXT NOT NULL,
    PRIMARY KEY (holiday_id, tx_id)
) WITHOUT ROWID;
CREATE INDEX idx_holiday_link_tx ON holiday_tx_link(tx_id);

CREATE TABLE asset (
    id         INTEGER PRIMARY KEY,
    code       TEXT NOT NULL,
    label      TEXT NOT NULL,
    type_code  TEXT NOT NULL CHECK (type_code IN ('CRYPTO','ETF','STOCK','GOLD','SILVER','WATCH','CAR','HOUSE')),
    image_url  TEXT,
    auto_fetch INTEGER NOT NULL DEFAULT 1 CHECK (auto_fetch IN (0,1)),
    created_at TEXT NOT NULL,
    UNIQUE (code, type_code)
);

CREATE TABLE asset_price (
    asset_id      INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
    price_date    TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'EUR',
    price         TEXT NOT NULL,
    source        TEXT NOT NULL DEFAULT 'manual',
    created_at    TEXT NOT NULL,
    PRIMARY KEY (asset_id, price_date, currency_code)
) WITHOUT ROWID;

CREATE TABLE asset_trade (
    id            INTEGER PRIMARY KEY,
    asset_id      INTEGER NOT NULL REFERENCES asset(id),
    trade_date    TEXT NOT NULL,
    side          TEXT NOT NULL CHECK (side IN ('BUY','SELL')),
    quantity      TEXT NOT NULL,
    price         TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'EUR',
    fees_cents    INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL
);
CREATE INDEX idx_trade_asset_date ON asset_trade(asset_id, trade_date);

-- Owners of what a trade buys or sells, with their shares (gold coins bought together,
-- house owned 60/40…). Same invariant as bank_account_owner.
CREATE TABLE asset_trade_owner (
    asset_trade_id INTEGER NOT NULL REFERENCES asset_trade(id) ON DELETE CASCADE,
    owner_id       INTEGER NOT NULL REFERENCES owner(id),
    share_bp       INTEGER NOT NULL CHECK (share_bp BETWEEN 1 AND 10000),
    PRIMARY KEY (asset_trade_id, owner_id)
) WITHOUT ROWID;
CREATE INDEX idx_asset_trade_owner_owner ON asset_trade_owner(owner_id);

CREATE TABLE loan (
    id                INTEGER PRIMARY KEY,
    linked_account_id INTEGER REFERENCES bank_account(id) ON DELETE SET NULL,
    lender_bank_id    INTEGER REFERENCES bank(id) ON DELETE SET NULL,
    name              TEXT NOT NULL,
    principal_cents   INTEGER NOT NULL CHECK (principal_cents >= 0),
    currency_code     TEXT NOT NULL DEFAULT 'EUR',
    annual_rate       TEXT NOT NULL,
    start_date        TEXT NOT NULL,
    term_months       INTEGER NOT NULL CHECK (term_months > 0),
    created_at        TEXT NOT NULL
);

-- Borrowers of each loan with their shares of the debt (joint mortgage). Same invariant.
CREATE TABLE loan_owner (
    loan_id  INTEGER NOT NULL REFERENCES loan(id) ON DELETE CASCADE,
    owner_id INTEGER NOT NULL REFERENCES owner(id),
    share_bp INTEGER NOT NULL CHECK (share_bp BETWEEN 1 AND 10000),
    PRIMARY KEY (loan_id, owner_id)
) WITHOUT ROWID;
CREATE INDEX idx_loan_owner_owner ON loan_owner(owner_id);

CREATE TABLE loan_payment (
    id           INTEGER PRIMARY KEY,
    loan_id      INTEGER NOT NULL REFERENCES loan(id) ON DELETE CASCADE,
    payment_date TEXT NOT NULL,
    amount_cents INTEGER NOT NULL CHECK (amount_cents > 0),
    tx_id        INTEGER REFERENCES tx(id) ON DELETE SET NULL,   -- matching bank debit
    note         TEXT,
    created_at   TEXT NOT NULL,
    UNIQUE (loan_id, payment_date, amount_cents)
);
CREATE INDEX idx_loan_payment_loan_date ON loan_payment(loan_id, payment_date);
CREATE UNIQUE INDEX ux_loan_payment_tx ON loan_payment(tx_id) WHERE tx_id IS NOT NULL;

CREATE TABLE bank_csv_format (
    id         INTEGER PRIMARY KEY,
    bank_id    INTEGER NOT NULL REFERENCES bank(id),
    format_id  TEXT NOT NULL UNIQUE,
    definition TEXT NOT NULL,   -- JSON, same schema as the Kotlin app (RUST/19)
    enabled    INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    updated_at TEXT NOT NULL
);
