-- Price source per asset and result of the automatic updates (RUST/17-prix-automatiques.md).

ALTER TABLE asset ADD COLUMN price_source TEXT NOT NULL DEFAULT 'manual';
-- Code of the asset for its source (e.g. 'MC.PA', 'bitcoin'). NULL: asset.code.
ALTER TABLE asset ADD COLUMN source_code TEXT;
-- Gold, silver: grams of fine metal per unit (decimal text). NULL: from the catalog.
ALTER TABLE asset ADD COLUMN fine_weight_g TEXT;

-- Same sources as the Kotlin fetchers; gold.fr becomes a script (RUST/17b-scripts-cours.md).
UPDATE asset SET price_source = CASE
    WHEN auto_fetch = 0 THEN 'manual'
    WHEN type_code = 'ETF' THEN 'justetf'
    WHEN type_code = 'STOCK' THEN 'eodhd'
    WHEN type_code = 'CRYPTO' THEN 'coingecko'
    WHEN type_code IN ('GOLD', 'SILVER') THEN 'script:goldfr'
    ELSE 'manual'
END;

ALTER TABLE asset DROP COLUMN auto_fetch;

CREATE TABLE asset_fetch_status (
    asset_id        INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
    last_attempt_at TEXT NOT NULL,
    last_ok_at      TEXT,
    -- NULL: the last attempt succeeded.
    last_error      TEXT
);
