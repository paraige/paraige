//! Generates a synthetic Paraige database, to measure performance (RUST/04-snapshot.md §4).
//!
//! ```text
//! cargo run -p paraige-store --release --example synthetic -- --tx 1000000 --years 20 --out /tmp/paraige-1m.db
//! PARAIGE_DB_PATH=/tmp/paraige-1m.db cargo run -p paraige --release
//! ```
//!
//! If `--out` already exists, only measures how long loading it takes
//! (`RUST_LOG=debug` for per-table timings).
//!
//! Deterministic (fixed seed). Only fake data: no real names, amounts or labels.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context as _, bail};
use paraige_core::dates::{add_months, today, weekday_index};
use paraige_core::fingerprint::tx_fingerprint;
use paraige_core::ids::{AccountId, AssetId, CategoryId, OwnerId};
use paraige_core::model::{
    AccountType, AssetType, BalancePoint, BalanceSource, MatchType, NewAccount, NewAsset, NewLoan,
    NewTrade, NewTx, PricePoint, PriceSource, TradeSide,
};
use paraige_core::ownership::{OwnerShare, Share, sole_owner};
use paraige_core::{Date, Decimal, Money};
use paraige_store::{
    Db, accounts, assets, balances, budgets, categories, loans, owners, prices, rules, snapshot,
    trades, txs,
};

const BATCH: usize = 10_000;
const OWNERS: i64 = 5;
const ACCOUNTS: i64 = 30;
const CATEGORIES: i64 = 40;
const MERCHANTS: usize = 3_000;
const ASSETS: i64 = 100;
const TRADES: usize = 3_000;

struct Options {
    tx: usize,
    years: i32,
    out: PathBuf,
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let options = parse_args()?;
    if options.out.exists() {
        // Existing file: only measure how long loading it takes.
        let db = Db::open(&options.out)?;
        let loading = Instant::now();
        let snapshot = snapshot::load(&db)?;
        println!(
            "snapshot of {} transactions loaded in {} ms",
            snapshot.txs.len(),
            loading.elapsed().as_millis()
        );
        return Ok(());
    }
    let started = Instant::now();
    let db = Db::open(&options.out)?;
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);

    let end = today();
    let start = add_months(end, -12 * options.years);
    let days = all_days(start, end);

    let account_ids = db.write(|conn| {
        let mut owner_ids = Vec::new();
        for n in 1..=OWNERS {
            owner_ids.push(owners::insert(conn, &format!("Owner {n}"))?);
        }
        for n in 1..=CATEGORIES {
            let id = categories::insert(conn, &format!("Category {n:02}"))?;
            let mut category = categories::list(conn)?
                .into_iter()
                .find(|category| category.id == id)
                .context("category just inserted")?;
            category.income = n == 1;
            category.transfer = n == 2;
            category.fixed_charge = (3..=12).contains(&n);
            categories::update(conn, &category)?;
            if n > 2 {
                rules::insert(
                    conn,
                    id,
                    &format!("MERCHANT {:04}", n * 7),
                    MatchType::Contains,
                )?;
            }
            if n <= 3 {
                budgets::upsert(conn, id, Money::from_cents(50_000))?;
            }
        }
        let mut account_ids = Vec::new();
        for n in 1..=ACCOUNTS {
            let account_type = if n % 3 == 0 {
                AccountType::Savings
            } else {
                AccountType::Checking
            };
            account_ids.push(accounts::insert(
                conn,
                &NewAccount {
                    owners: account_owners(n, &owner_ids),
                    bank_id: None,
                    name: format!("Account {n}"),
                    account_type,
                    iban: None,
                    currency: "EUR".into(),
                    opened_on: Some(start),
                    closed_on: None,
                    interest_rate: Decimal::ZERO,
                    blocked_until: None,
                },
            )?);
        }
        loans::insert(
            conn,
            &NewLoan {
                owners: shares(&[(owner_ids[0], 5000), (owner_ids[1], 5000)]),
                linked_account_id: Some(account_ids[0]),
                lender_bank_id: None,
                name: "Mortgage".into(),
                principal: Money::from_cents(30_000_000),
                currency: "EUR".into(),
                annual_rate: Decimal::new(15, 3),
                start_date: start,
                term_months: 300,
            },
        )?;
        Ok(account_ids)
    })?;
    let owner_ids: Vec<OwnerId> = (1..=OWNERS).collect();

    // Transactions, by batches of 10 000.
    let merchants: Vec<String> = (0..MERCHANTS).map(|n| format!("MERCHANT {n:04}")).collect();
    let mut inserted = 0;
    while inserted < options.tx {
        let count = BATCH.min(options.tx - inserted);
        let batch: Vec<NewTx> = (0..count)
            .map(|_| random_tx(&mut rng, &days, &account_ids, &merchants))
            .collect();
        db.write(|conn| txs::insert_many(conn, &batch))?;
        inserted += count;
    }
    println!(
        "{inserted} transactions in {:.1}s",
        started.elapsed().as_secs_f64()
    );

    // Balances: one point every other day per account, random walk.
    let mut balance_count = 0;
    for &account_id in &account_ids {
        let mut cents: i64 = 200_000;
        let points: Vec<BalancePoint> = days
            .iter()
            .step_by(2)
            .map(|&date| {
                cents = (cents + rng.between(-20_000, 20_000)).max(-50_000);
                BalancePoint {
                    account_id,
                    date,
                    amount: Money::from_cents(cents),
                    source: BalanceSource::Manual,
                    import_batch_id: None,
                }
            })
            .collect();
        balance_count += points.len();
        db.write(|conn| {
            points
                .iter()
                .try_for_each(|point| balances::upsert(conn, point))
        })?;
    }
    println!("{balance_count} balances");

    // Assets: one price per business day (random walk ±2 %), then trades.
    let types = [
        AssetType::Etf,
        AssetType::Stock,
        AssetType::Crypto,
        AssetType::Gold,
        AssetType::Silver,
    ];
    let business_days: Vec<Date> = days
        .iter()
        .copied()
        .filter(|&d| weekday_index(d) < 5)
        .collect();
    let mut asset_ids: Vec<AssetId> = Vec::new();
    let mut price_count = 0;
    for n in 0..ASSETS {
        let asset_id = db.write(|conn| {
            assets::insert(
                conn,
                &NewAsset {
                    code: format!("SYN{n:03}"),
                    label: format!("Asset {n:03}"),
                    asset_type: types[n as usize % types.len()],
                    image_url: None,
                    price_source: PriceSource::Manual,
                    source_code: None,
                    fine_weight_g: None,
                    account_id: None,
                },
            )
        })?;
        asset_ids.push(asset_id);
        let mut cents: i64 = rng.between(1_000, 100_000);
        let points: Vec<PricePoint> = business_days
            .iter()
            .map(|&date| {
                let change = rng.between(-200, 200); // basis points
                cents = (cents + cents * change / 10_000).max(100);
                PricePoint {
                    asset_id,
                    date,
                    currency: "EUR".into(),
                    price: Decimal::new(cents, 2),
                    source: "synthetic".into(),
                }
            })
            .collect();
        price_count += points.len();
        db.write(|conn| prices::upsert_many(conn, &points))?;
    }
    println!("{price_count} prices");

    db.write(|conn| {
        for n in 0..TRADES {
            let side = if rng.below(100) < 85 {
                TradeSide::Buy
            } else {
                TradeSide::Sell
            };
            // One trade in ten is bought together by owners 1 and 2.
            let owners = if n % 10 == 0 {
                shares(&[(owner_ids[0], 5000), (owner_ids[1], 5000)])
            } else {
                sole_owner(owner_ids[rng.below(owner_ids.len())])
            };
            trades::insert(
                conn,
                &NewTrade {
                    owners,
                    asset_id: asset_ids[rng.below(asset_ids.len())],
                    date: days[rng.below(days.len())],
                    side,
                    quantity: Decimal::new(rng.between(1, 1_000), 2),
                    price: Decimal::new(rng.between(1_000, 100_000), 2),
                    currency: "EUR".into(),
                    fees: Money::from_cents(rng.between(0, 500)),
                },
            )?;
        }
        Ok(())
    })?;
    println!("{TRADES} trades");
    println!(
        "database written in {:.1}s: {}",
        started.elapsed().as_secs_f64(),
        options.out.display()
    );

    let loading = Instant::now();
    let snapshot = snapshot::load(&db)?;
    println!(
        "snapshot of {} transactions loaded in {} ms",
        snapshot.txs.len(),
        loading.elapsed().as_millis()
    );
    Ok(())
}

/// Accounts 1 to 3 are joint (50/50, 60/40, three equal shares); the others have one owner.
fn account_owners(n: i64, owner_ids: &[OwnerId]) -> Vec<OwnerShare> {
    match n {
        1 => shares(&[(owner_ids[0], 5000), (owner_ids[1], 5000)]),
        2 => shares(&[(owner_ids[0], 6000), (owner_ids[1], 4000)]),
        3 => owner_ids[..3]
            .iter()
            .zip(Share::split_equally(3))
            .map(|(&owner_id, share)| OwnerShare { owner_id, share })
            .collect(),
        _ => sole_owner(owner_ids[(n as usize) % owner_ids.len()]),
    }
}

/// 6 % credits (500 to 4 500 €, category 1 or 2), otherwise debits of 1 to 300 € (mostly
/// small), from a pool of merchants of very unequal frequency.
fn random_tx(
    rng: &mut Rng,
    days: &[Date],
    account_ids: &[AccountId],
    merchants: &[String],
) -> NewTx {
    let account_id = account_ids[rng.below(account_ids.len())];
    let date = days[rng.below(days.len())];
    let (amount, category_id, description): (i64, CategoryId, String) = if rng.below(100) < 6 {
        let category = 1 + rng.below(2) as CategoryId;
        (
            rng.between(50_000, 450_000),
            category,
            format!("VIR SEPA SALARY {}", rng.below(50)),
        )
    } else {
        let u = rng.unit();
        let cents = 100 + (u * u * 29_900.0) as i64;
        let merchant_index = (rng.unit().powi(3) * MERCHANTS as f64) as usize;
        let merchant = &merchants[merchant_index.min(MERCHANTS - 1)];
        let category = 3 + (merchant_index as CategoryId % (CATEGORIES - 2));
        let prefix = ["CB ", "PRLV SEPA ", "PAIEMENT "][rng.below(3)];
        let label = format!(
            "{prefix}{merchant} {:02}/{:02} CITY{}",
            date.day(),
            date.month(),
            rng.below(40)
        );
        (-cents, category, label)
    };
    let amount = Money::from_cents(amount);
    NewTx {
        account_id,
        booking_date: date,
        value_date: None,
        amount,
        currency: "EUR".into(),
        category_id: Some(category_id),
        fingerprint: tx_fingerprint(account_id, date, amount, "EUR", &description),
        description,
        raw_description: None,
        external_id: None,
        import_batch_id: None,
    }
}

fn shares(parts: &[(OwnerId, u16)]) -> Vec<OwnerShare> {
    parts
        .iter()
        .map(|&(owner_id, basis_points)| OwnerShare {
            owner_id,
            share: Share::from_basis_points(basis_points).expect("valid share"),
        })
        .collect()
}

/// Every day from `start` to `end`, both included.
fn all_days(start: Date, end: Date) -> Vec<Date> {
    let mut days = Vec::new();
    let mut day = start;
    while day <= end {
        days.push(day);
        day = day.tomorrow().expect("date in range");
    }
    days
}

fn parse_args() -> anyhow::Result<Options> {
    let mut options = Options {
        tx: 100_000,
        years: 20,
        out: PathBuf::from("paraige-synthetic.db"),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("missing value after {arg}"))?;
        match arg.as_str() {
            "--tx" => options.tx = value.parse().context("--tx expects a number")?,
            "--years" => options.years = value.parse().context("--years expects a number")?,
            "--out" => options.out = PathBuf::from(value),
            _ => bail!("unknown option {arg} (expected --tx, --years, --out)"),
        }
    }
    Ok(options)
}

/// Tiny deterministic pseudo-random generator (xorshift64*): no dependency needed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// In [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// In [0, n).
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// In [low, high].
    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }
}
