-- Exchange rates: what one unit of a currency is worth in euros, per day (ECB working days).
-- Amounts stay stored in their own currency; they are converted when computed.
CREATE TABLE fx_rate (
    currency_code TEXT NOT NULL CHECK (length(currency_code) = 3 AND currency_code <> 'EUR'),
    rate_date     TEXT NOT NULL,
    eur_per_unit  TEXT NOT NULL,
    source        TEXT NOT NULL DEFAULT 'ecb',
    created_at    TEXT NOT NULL,
    PRIMARY KEY (currency_code, rate_date)
) WITHOUT ROWID;
