-- "Épargne" flag of a category (savings, investments): its transactions are not spending in
-- the recap, they are money put aside.
ALTER TABLE tx_category ADD COLUMN investment INTEGER NOT NULL DEFAULT 0
    CHECK (investment IN (0, 1));

-- The Kotlin app had an "Investissement" category (by name only).
UPDATE tx_category SET investment = 1
WHERE name IN ('Investissement', 'Investissements', 'Épargne', 'Epargne');
