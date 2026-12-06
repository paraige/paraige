-- An asset held in an account (a brokerage account, a PEA…), RUST/33-actifs-dans-un-compte.md:
-- the account is then worth the value of its assets. Deleting the account leaves the asset
-- outside any account.
ALTER TABLE asset ADD COLUMN account_id INTEGER REFERENCES bank_account(id) ON DELETE SET NULL;
