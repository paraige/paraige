-- Dividends (and coupons, distributions) received on an asset: a third kind of trade, used by the
-- annualized return. SQLite cannot change a CHECK constraint: the table
-- is rebuilt (SQLite's documented procedure; the migration runner turns foreign keys off
-- meanwhile and checks them before committing). Its owners (asset_trade_owner) keep their rows.

CREATE TABLE asset_trade_new (
    id            INTEGER PRIMARY KEY,
    asset_id      INTEGER NOT NULL REFERENCES asset(id),
    trade_date    TEXT NOT NULL,
    side          TEXT NOT NULL CHECK (side IN ('BUY','SELL','DIVIDEND')),
    quantity      TEXT NOT NULL,
    price         TEXT NOT NULL,
    currency_code TEXT NOT NULL DEFAULT 'EUR',
    fees_cents    INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL
);
INSERT INTO asset_trade_new
    SELECT id, asset_id, trade_date, side, quantity, price, currency_code, fees_cents, created_at
    FROM asset_trade;
DROP TABLE asset_trade;
ALTER TABLE asset_trade_new RENAME TO asset_trade;
CREATE INDEX idx_trade_asset_date ON asset_trade(asset_id, trade_date);
