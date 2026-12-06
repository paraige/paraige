//! Generates a demo database: a fictitious household (Camille and Thomas) over three years, with
//! readable labels, for screenshots (website, README) and demos.
//!
//! ```text
//! cargo run -p paraige-store --example demo -- --out /tmp/paraige-demo.db
//! PARAIGE_DB_PATH=/tmp/paraige-demo.db PARAIGE_NO_FETCH=1 cargo run -p paraige
//! ```
//!
//! `--password SECRET`: the database is then encrypted, its key sealed with that password
//! (RUST/30), to try the unlock screen. The system keyring is never used.
//!
//! Thomas also has an account in dollars (fed in euros each month, a few purchases in dollars),
//! and the S&P 500 ETF is priced and bought in dollars: the dollar's rate is generated for every
//! business day, so that nothing is fetched.
//!
//! Deterministic (fixed seed). Everything is invented: people, merchants, employers, amounts.
//! Bank names are only those the app suggests when creating a bank.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use paraige_core::dates::{add_days, add_months, today, weekday_index};
use paraige_core::fingerprint::tx_fingerprint;
use paraige_core::ids::{AccountId, AssetId, CategoryId, OwnerId};
use paraige_core::model::{
    AccountType, AssetType, BalancePoint, BalanceSource, FxRate, MatchType, NewAccount, NewAsset,
    NewHoliday, NewLoan, NewLoanPayment, NewTrade, NewTx, PricePoint, PriceSource, TradeSide,
};
use paraige_core::ownership::{OwnerShare, Share, sole_owner};
use paraige_core::{Date, Decimal, Money};
use paraige_store::{
    Db, accounts, assets, balances, banks, budgets, categories, fx_rates, holidays, loan_payments,
    loans, owners, prices, rules, trades, txs,
};

const YEARS: i32 = 3;

/// Categories: name, fixed charge, income, internal transfer, savings.
const CATEGORIES: &[(&str, bool, bool, bool, bool)] = &[
    ("Salaire", false, true, false, false),
    ("Virement interne", false, false, true, false),
    ("Épargne", false, false, false, true),
    ("Prêt immobilier", true, false, false, false),
    ("Énergie", true, false, false, false),
    ("Internet & mobile", true, false, false, false),
    ("Assurances", true, false, false, false),
    ("Abonnements", true, false, false, false),
    ("Courses", false, false, false, false),
    ("Restaurants", false, false, false, false),
    ("Transports", false, false, false, false),
    ("Santé", false, false, false, false),
    ("Loisirs", false, false, false, false),
    ("Shopping", false, false, false, false),
    ("Maison", false, false, false, false),
    ("Voyages", false, false, false, false),
    ("Cadeaux", false, false, false, false),
];

/// Everyday merchants: label, category, amount range in euros, visits per month.
const SHOPS: &[(&str, &str, (i64, i64), f64)] = &[
    ("CB EPICERIE CENTRALE", "Courses", (35, 140), 4.0),
    ("CB MARCHE BIO DU PORT", "Courses", (18, 65), 2.5),
    ("CB BOULANGERIE DU PORT", "Courses", (3, 12), 6.0),
    ("CB LE BISTROT DU QUAI", "Restaurants", (28, 85), 1.5),
    ("CB PIZZERIA BELLA SERA", "Restaurants", (22, 48), 1.0),
    ("CB CAFE DES ARTS", "Restaurants", (4, 16), 3.0),
    ("CB STATION SERVICE DU LAC", "Transports", (45, 82), 2.0),
    ("CB PARKING CENTRE GARE", "Transports", (3, 14), 1.5),
    ("CB PHARMACIE DU MARCHE", "Santé", (6, 42), 1.2),
    ("CB CINEMA LE REX", "Loisirs", (11, 24), 1.0),
    ("CB LIBRAIRIE DES ARCADES", "Loisirs", (9, 38), 0.8),
    ("CB BOUTIQUE ATELIER MODE", "Shopping", (25, 160), 0.8),
    (
        "PAIEMENT EN LIGNE GRAND MAGASIN",
        "Shopping",
        (15, 120),
        1.0,
    ),
    ("CB BRICOLAGE DU PORT", "Maison", (12, 180), 0.6),
];

/// A holiday: title, first day, nights, budget in euros, spending (label, category, cents).
type Trip = (
    &'static str,
    Date,
    i64,
    i64,
    &'static [(&'static str, &'static str, i64)],
);

/// An asset: label, code, type, first price (cents), yearly drift, daily volatility, fine weight.
type Listed = (
    &'static str,
    &'static str,
    AssetType,
    i64,
    f64,
    f64,
    Option<&'static str>,
);

struct Options {
    out: PathBuf,
    password: Option<String>,
}

/// The ids the generation needs, by readable name.
struct Ids {
    camille: OwnerId,
    thomas: OwnerId,
    joint: AccountId,
    camille_account: AccountId,
    thomas_account: AccountId,
    livret_camille: AccountId,
    livret_thomas: AccountId,
    ldds: AccountId,
    life_insurance: AccountId,
    /// Retirement savings, blocked until retirement.
    retirement: AccountId,
    /// Thomas's account in US dollars.
    dollars: AccountId,
    /// Thomas's PEA: holds the world ETF (RUST/33), with a balance from the bank each month.
    pea: AccountId,
    categories: BTreeMap<&'static str, CategoryId>,
}

impl Ids {
    fn category(&self, name: &str) -> CategoryId {
        self.categories[name]
    }
}

fn main() -> anyhow::Result<()> {
    let options = parse_args()?;
    if options.out.exists() {
        bail!(
            "{} already exists: choose another file",
            options.out.display()
        );
    }
    let db = Db::open(&options.out)?;
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let end = today();
    let start = add_months(end, -12 * YEARS);

    let ids = db.write(|conn| {
        let camille = owners::insert(conn, "Camille")?;
        let thomas = owners::insert(conn, "Thomas")?;
        let credit_mutuel = banks::insert(conn, "Crédit Mutuel", Some("FR"))?;
        let boursobank = banks::insert(conn, "BoursoBank", Some("FR"))?;
        let both = || shares(&[(camille, 5000), (thomas, 5000)]);
        let account = |owners: Vec<OwnerShare>, bank, name: &str, kind, rate: i64| {
            accounts::insert(
                conn,
                &NewAccount {
                    owners,
                    bank_id: Some(bank),
                    name: name.into(),
                    account_type: kind,
                    iban: None,
                    currency: "EUR".into(),
                    opened_on: Some(start),
                    closed_on: None,
                    interest_rate: Decimal::new(rate, 4),
                    blocked_until: None,
                },
            )
        };
        let joint = account(
            both(),
            credit_mutuel,
            "Compte joint",
            AccountType::Checking,
            0,
        )?;
        let camille_account = account(
            sole_owner(camille),
            boursobank,
            "Compte Camille",
            AccountType::Checking,
            0,
        )?;
        let thomas_account = account(
            sole_owner(thomas),
            credit_mutuel,
            "Compte Thomas",
            AccountType::Checking,
            0,
        )?;
        let livret_camille = account(
            sole_owner(camille),
            credit_mutuel,
            "Livret A Camille",
            AccountType::Savings,
            240,
        )?;
        let livret_thomas = account(
            sole_owner(thomas),
            boursobank,
            "Livret A Thomas",
            AccountType::Savings,
            240,
        )?;
        let ldds = account(both(), credit_mutuel, "LDDS", AccountType::Savings, 240)?;
        let life_insurance = account(
            both(),
            credit_mutuel,
            "Assurance vie",
            AccountType::Savings,
            250,
        )?;
        let retirement = accounts::insert(
            conn,
            &NewAccount {
                owners: sole_owner(thomas),
                bank_id: Some(boursobank),
                name: "PER Thomas".into(),
                account_type: AccountType::Savings,
                iban: None,
                currency: "EUR".into(),
                opened_on: Some(start),
                closed_on: None,
                interest_rate: Decimal::new(300, 4),
                // Retirement savings: blocked until retirement.
                blocked_until: Some(Date::new(2054, 6, 30)?),
            },
        )?;
        let dollars = accounts::insert(
            conn,
            &NewAccount {
                owners: sole_owner(thomas),
                bank_id: Some(boursobank),
                name: "Compte dollars".into(),
                account_type: AccountType::Checking,
                iban: None,
                currency: "USD".into(),
                opened_on: Some(start),
                closed_on: None,
                interest_rate: Decimal::ZERO,
                blocked_until: None,
            },
        )?;
        let pea = account(
            sole_owner(thomas),
            boursobank,
            "PEA Thomas",
            AccountType::Brokerage,
            0,
        )?;

        let mut category_ids = BTreeMap::new();
        for &(name, fixed, income, transfer, savings) in CATEGORIES {
            let id = categories::insert(conn, name)?;
            let mut category = categories::list(conn)?
                .into_iter()
                .find(|category| category.id == id)
                .context("category just inserted")?;
            category.fixed_charge = fixed;
            category.income = income;
            category.transfer = transfer;
            category.investment = savings;
            categories::update(conn, &category)?;
            category_ids.insert(name, id);
        }
        // Rules for the everyday merchants (as a user would have created them).
        for &(label, category, _, _) in SHOPS {
            let pattern = label
                .trim_start_matches("CB ")
                .trim_start_matches("PAIEMENT EN LIGNE ");
            rules::insert(conn, category_ids[category], pattern, MatchType::Contains)?;
        }
        for (name, euros) in [
            ("Courses", 750),
            ("Restaurants", 220),
            ("Loisirs", 120),
            ("Shopping", 200),
        ] {
            budgets::upsert(conn, category_ids[name], Money::from_cents(euros * 100))?;
        }
        Ok(Ids {
            camille,
            thomas,
            joint,
            camille_account,
            thomas_account,
            livret_camille,
            livret_thomas,
            ldds,
            life_insurance,
            retirement,
            dollars,
            pea,
            categories: category_ids,
        })
    })?;

    // Mortgage, started before the history: 240 000 € at 1.6 % over 20 years.
    let loan_start = add_months(start, -30);
    let principal: f64 = 240_000.0;
    let rate: f64 = 0.016 / 12.0;
    let installment_cents =
        (principal * rate / (1.0 - (1.0 + rate).powi(-240)) * 100.0).round() as i64;
    let loan_id = db.write(|conn| {
        loans::insert(
            conn,
            &NewLoan {
                owners: shares(&[(ids.camille, 5000), (ids.thomas, 5000)]),
                linked_account_id: Some(ids.joint),
                lender_bank_id: Some(1),
                name: "Prêt immobilier".into(),
                principal: Money::from_cents(24_000_000),
                currency: "EUR".into(),
                annual_rate: Decimal::new(16, 3),
                start_date: loan_start,
                term_months: 240,
            },
        )
    })?;

    // Euros per dollar, every business day from a week before the start (ten-thousandths).
    let mut usd = 0.92_f64;
    let usd_rates: Vec<(Date, i64)> = all_days(add_days(start, -7), end)
        .into_iter()
        .filter(|&date| weekday_index(date) < 5)
        .map(|date| {
            usd = (usd * (1.0 + (rng.unit() * 2.0 - 1.0) * 0.004)).clamp(0.82, 1.02);
            (date, (usd * 10_000.0).round() as i64)
        })
        .collect();
    db.write(|conn| {
        let rates: Vec<FxRate> = usd_rates
            .iter()
            .map(|&(date, rate)| FxRate {
                currency: "USD".into(),
                date,
                eur_per_unit: Decimal::new(rate, 4),
                source: "demo".into(),
            })
            .collect();
        fx_rates::upsert_many(conn, &rates)
    })?;
    let usd_rate = |date: Date| -> f64 {
        usd_rates
            .iter()
            .rev()
            .find(|(day, _)| *day <= date)
            .map_or(0.92, |(_, rate)| *rate as f64 / 10_000.0)
    };

    // Transactions, month by month.
    let mut all: Vec<NewTx> = Vec::new();
    let mut month = Date::new(start.year(), start.month(), 1)?;
    let mut savings_transfers: Vec<(Date, AccountId, i64)> = Vec::new();
    while month <= end {
        let day = |d: i8| Date::new(month.year(), month.month(), d).ok();
        let push = |all: &mut Vec<NewTx>,
                    account,
                    date: Option<Date>,
                    cents: i64,
                    category: Option<&str>,
                    label: &str| {
            if let Some(date) = date.filter(|date| *date <= end && *date >= start) {
                all.push(new_tx(
                    account,
                    date,
                    cents,
                    category.map(|name| ids.category(name)),
                    label,
                ));
            }
        };
        let winter = matches!(month.month(), 11 | 12 | 1 | 2 | 3);
        // Salaries (a raise each January), then each one's share of the joint account.
        let year_index = i64::from(month.year() - start.year());
        push(
            &mut all,
            ids.camille_account,
            day(27),
            315_000 + year_index * 9_000 + rng.between(0, 4_000),
            Some("Salaire"),
            "VIR SEPA SALAIRE ATELIER NORD",
        );
        push(
            &mut all,
            ids.thomas_account,
            day(28),
            278_000 + year_index * 7_000 + rng.between(0, 3_000),
            Some("Salaire"),
            "VIR SEPA SALAIRE STUDIO VINGT ET UN",
        );
        for (from, amount, label_out, label_in) in [
            (
                ids.camille_account,
                160_000,
                "VIR COMPTE JOINT",
                "VIR DE CAMILLE",
            ),
            (
                ids.thomas_account,
                140_000,
                "VIR COMPTE JOINT",
                "VIR DE THOMAS",
            ),
        ] {
            push(
                &mut all,
                from,
                day(1),
                -amount,
                Some("Virement interne"),
                label_out,
            );
            push(
                &mut all,
                ids.joint,
                day(1),
                amount,
                Some("Virement interne"),
                label_in,
            );
        }
        // Savings: to the Livret A and the LDDS (their balances follow, below).
        for (from, to, amount, label) in [
            (
                ids.camille_account,
                ids.livret_camille,
                40_000,
                "VIR LIVRET A",
            ),
            (
                ids.thomas_account,
                ids.livret_thomas,
                25_000,
                "VIR LIVRET A",
            ),
            (ids.joint, ids.ldds, 15_000, "VIR LDDS"),
            (
                ids.joint,
                ids.life_insurance,
                60_000,
                "VERSEMENT ASSURANCE VIE",
            ),
            (ids.thomas_account, ids.retirement, 15_000, "VERSEMENT PER"),
        ] {
            if let Some(date) = day(3).filter(|date| *date <= end && *date >= start) {
                push(&mut all, from, Some(date), -amount, Some("Épargne"), label);
                savings_transfers.push((date, to, amount));
            }
        }
        // Fixed charges.
        push(
            &mut all,
            ids.joint,
            day(5),
            -installment_cents,
            Some("Prêt immobilier"),
            "PRLV SEPA ECHEANCE PRET HABITAT",
        );
        let energy = if winter {
            rng.between(14_000, 19_000)
        } else {
            rng.between(7_000, 10_000)
        };
        push(
            &mut all,
            ids.joint,
            day(8),
            -energy,
            Some("Énergie"),
            "PRLV SEPA ENERGIE PLUS",
        );
        push(
            &mut all,
            ids.joint,
            day(12),
            -5_498,
            Some("Internet & mobile"),
            "PRLV SEPA FIBRE ET MOBILE",
        );
        push(
            &mut all,
            ids.joint,
            day(15),
            -8_640,
            Some("Assurances"),
            "PRLV SEPA ASSURANCE HABITAT AUTO",
        );
        push(
            &mut all,
            ids.camille_account,
            day(10),
            -4_210,
            Some("Assurances"),
            "PRLV SEPA MUTUELLE SANTE",
        );
        push(
            &mut all,
            ids.camille_account,
            day(4),
            -1_349,
            Some("Abonnements"),
            "PRLV SEPA STREAMING PLUS",
        );
        push(
            &mut all,
            ids.thomas_account,
            day(6),
            -1_099,
            Some("Abonnements"),
            "PRLV SEPA MUSIQUE EN LIGNE",
        );
        push(
            &mut all,
            ids.thomas_account,
            day(2),
            -3_900,
            Some("Loisirs"),
            "PRLV SEPA CLUB SPORTIF",
        );
        // 200 € to the dollar account: the bank credits the dollars at its own rate (0.5 %
        // below the reference one), so the transfer leaves a small exchange cost.
        if let Some(date) = day(2).filter(|date| *date <= end && *date >= start) {
            let received = (20_000.0 / usd_rate(date) * 0.995).round() as i64;
            all.push(new_tx(
                ids.thomas_account,
                date,
                -20_000,
                Some(ids.category("Virement interne")),
                "VIR VERS COMPTE DOLLARS",
            ));
            all.push(new_tx_in(
                ids.dollars,
                date,
                received,
                Some(ids.category("Virement interne")),
                "VIR DE COMPTE THOMAS",
                "USD",
            ));
        }
        for (d, cents, category, label) in [
            (9, 999, "Abonnements", "APPLE.COM/BILL"),
            (14, rng.between(2_500, 9_000), "Shopping", "AMAZON.COM"),
        ] {
            if let Some(date) = day(d).filter(|date| *date <= end && *date >= start) {
                all.push(new_tx_in(
                    ids.dollars,
                    date,
                    -cents,
                    Some(ids.category(category)),
                    label,
                    "USD",
                ));
            }
        }
        // Pays for the 3 ETF shares Thomas buys each month (see the purchases below).
        push(
            &mut all,
            ids.thomas_account,
            day(1),
            -30_000,
            Some("Épargne"),
            "VIR PEA",
        );
        push(
            &mut all,
            ids.camille_account,
            day(1),
            -8_640,
            Some("Transports"),
            "PRLV SEPA RESEAU TRANSPORTS",
        );
        // Everyday spending, spread over the month and the three accounts.
        let days_in_month = i64::from(month.days_in_month());
        for &(label, category, (low, high), per_month) in SHOPS {
            let visits = (per_month + rng.unit() * 1.5 - 0.75).round().max(0.0) as usize;
            for _ in 0..visits {
                let date = day(rng.between(1, days_in_month) as i8);
                let account = [
                    ids.joint,
                    ids.joint,
                    ids.camille_account,
                    ids.thomas_account,
                ][rng.below(4)];
                let cents = rng.between(low * 100, high * 100);
                // The last three weeks are not categorized yet (Catégorisation page).
                let uncategorized =
                    date.is_some_and(|date| date > add_days(end, -21)) && rng.below(3) == 0;
                let category = (!uncategorized).then_some(category);
                let label = date.map_or_else(String::new, |date| {
                    format!("{label} {:02}/{:02}", date.day(), date.month())
                });
                push(&mut all, account, date, -cents, category, &label);
            }
        }
        if month.month() == 12 {
            for (label, cents) in [
                ("CB JOUETS ET MERVEILLES", 14_900),
                ("CB LIBRAIRIE DES ARCADES", 6_480),
                ("PAIEMENT EN LIGNE GRAND MAGASIN", 18_990),
            ] {
                push(
                    &mut all,
                    ids.joint,
                    day(rng.between(8, 20) as i8),
                    -cents,
                    Some("Cadeaux"),
                    label,
                );
            }
        }
        month = add_months(month, 1);
    }

    // Holidays: their spending is picked up automatically by the Vacances page.
    let trips: [Trip; 5] = [
        (
            "Bretagne",
            Date::new(start.year() + 1, 7, 13)?,
            12,
            1_800,
            &[
                ("CB HOTEL DES DUNES", "Voyages", 98_000),
                ("CB CREPERIE DE LA CRIQUE", "Restaurants", 6_400),
                ("CB LOCATION VELOS PLAGE", "Loisirs", 4_800),
                ("CB MARCHE DU VIEUX PORT", "Courses", 3_900),
            ],
        ),
        (
            "Ski dans les Alpes",
            Date::new(start.year() + 1, 2, 15)?,
            7,
            2_200,
            &[
                ("CB RESIDENCE LES CIMES", "Voyages", 112_000),
                ("CB FORFAITS REMONTEES", "Loisirs", 46_800),
                ("CB RESTAURANT LE CHALET", "Restaurants", 9_600),
            ],
        ),
        (
            "Lisbonne",
            Date::new(start.year() + 1, 10, 24)?,
            5,
            1_200,
            &[
                ("CB VOLS EUROPE AIR", "Voyages", 38_600),
                ("CB HOTEL ALFAMA", "Voyages", 52_000),
                ("CB TASCA DO BAIRRO", "Restaurants", 7_800),
                ("CB MUSEU AZULEJO", "Loisirs", 2_000),
            ],
        ),
        (
            "Corse",
            Date::new(start.year() + 2, 8, 2)?,
            14,
            3_000,
            &[
                ("CB FERRY MEDITERRANEE", "Voyages", 54_000),
                ("CB LOCATION MAISON CAP", "Voyages", 168_000),
                ("CB PAILLOTE DU GOLFE", "Restaurants", 11_200),
                ("CB EPICERIE DU VILLAGE", "Courses", 8_700),
            ],
        ),
        ("Week-end à Annecy", add_days(end, 17), 3, 600, &[]),
    ];
    let holiday_rows: Vec<NewHoliday> = trips
        .iter()
        .map(|&(title, from, nights, budget, _)| NewHoliday {
            owner_id: None,
            title: title.into(),
            date_from: from,
            date_to: add_days(from, nights),
            description: None,
            budget: Some(Money::from_cents(budget * 100)),
        })
        .collect();
    for &(_, from, nights, _, spending) in &trips {
        for (n, &(label, category, cents)) in spending.iter().enumerate() {
            let date = add_days(from, (n as i64 * 2).min(nights));
            if date <= end {
                all.push(new_tx(
                    ids.joint,
                    date,
                    -cents,
                    Some(ids.category(category)),
                    label,
                ));
            }
        }
    }
    db.write(|conn| {
        for holiday in &holiday_rows {
            holidays::insert(conn, holiday)?;
        }
        txs::insert_many(conn, &all).map(|_| ())
    })?;
    println!("{} transactions", all.len());

    // Balances of the current accounts: end of each day with transactions.
    let mut opening: BTreeMap<AccountId, i64> = BTreeMap::from([
        (ids.joint, 250_000),
        (ids.camille_account, 180_000),
        (ids.thomas_account, 120_000),
        (ids.dollars, 150_000),
    ]);
    let mut by_day: BTreeMap<(AccountId, Date), i64> = BTreeMap::new();
    for tx in &all {
        *by_day.entry((tx.account_id, tx.booking_date)).or_default() += tx.amount.cents();
    }
    let mut points: Vec<BalancePoint> = Vec::new();
    for (&(account, date), &delta) in &by_day {
        let balance = opening.get_mut(&account).context("current account")?;
        *balance += delta;
        points.push(balance_point(account, date, *balance));
    }
    // Savings accounts: monthly transfers, interest at the end of each year.
    let mut savings: BTreeMap<AccountId, i64> = BTreeMap::from([
        (ids.livret_camille, 1_200_000),
        (ids.livret_thomas, 860_000),
        (ids.ldds, 640_000),
        (ids.life_insurance, 1_500_000),
        (ids.retirement, 1_100_000),
    ]);
    for (&account, &cents) in &savings {
        points.push(balance_point(account, start, cents));
    }
    savings_transfers.sort();
    let mut year = start.year();
    for (date, account, cents) in savings_transfers {
        if date.year() != year {
            for (&account, balance) in savings.iter_mut() {
                *balance += *balance * 24 / 1000;
                points.push(balance_point(account, Date::new(year, 12, 31)?, *balance));
            }
            year = date.year();
        }
        let balance = savings.get_mut(&account).context("savings account")?;
        *balance += cents;
        points.push(balance_point(account, date, *balance));
    }
    db.write(|conn| {
        points
            .iter()
            .try_for_each(|point| balances::upsert(conn, point))
    })?;
    println!("{} balances", points.len());

    // Loan payments: every installment since the start, linked to its debit when there is one.
    db.write(|conn| {
        let mut statement = conn.prepare(
            "SELECT id, booking_date FROM tx WHERE description = 'PRLV SEPA ECHEANCE PRET HABITAT'",
        )?;
        let debits: BTreeMap<String, i64> = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(1)?, row.get::<_, i64>(0)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut payments = Vec::new();
        let mut due = add_months(loan_start, 1);
        while due <= end {
            let debit_date = Date::new(due.year(), due.month(), 5)?;
            payments.push(NewLoanPayment {
                loan_id,
                date: due,
                amount: Money::from_cents(installment_cents),
                tx_id: debits.get(&debit_date.to_string()).copied(),
                note: None,
            });
            due = add_months(due, 1);
        }
        loan_payments::insert_many(conn, &payments).map(|_| ())
    })?;

    // Assets: a price every business day, then purchases.
    let business_days: Vec<Date> = all_days(start, end)
        .into_iter()
        .filter(|&date| weekday_index(date) < 5)
        .collect();
    // Label, code, type, first price (cents), yearly drift, daily volatility, fine weight.
    let catalog: [Listed; 7] = [
        (
            "ETF MSCI World",
            "DEMO-WORLD",
            AssetType::Etf,
            8_400,
            0.09,
            0.008,
            None,
        ),
        (
            "ETF S&P 500",
            "DEMO-SP500",
            AssetType::Etf,
            10_500, // dollars
            0.11,
            0.009,
            None,
        ),
        (
            "Bitcoin",
            "BTC",
            AssetType::Crypto,
            3_900_000,
            0.30,
            0.028,
            None,
        ),
        (
            "Ethereum",
            "ETH",
            AssetType::Crypto,
            210_000,
            0.12,
            0.034,
            None,
        ),
        (
            "Napoléon 20 F",
            "DEMO-NAP",
            AssetType::Gold,
            39_000,
            0.22,
            0.009,
            Some("5.805"),
        ),
        (
            "Lingot d'argent 1 kg",
            "DEMO-AG1KG",
            AssetType::Silver,
            78_000,
            0.18,
            0.014,
            Some("999"),
        ),
        (
            "Appartement",
            "DEMO-HOME",
            AssetType::House,
            31_500_000,
            0.015,
            0.0004,
            None,
        ),
    ];
    // Id, (day, price in cents), currency.
    type Priced = (AssetId, Vec<(Date, i64)>, &'static str);
    let mut asset_ids: Vec<Priced> = Vec::new();
    for (label, code, asset_type, first, drift, volatility, fine_weight) in catalog {
        // Priced (and bought) in dollars.
        let currency = if code == "DEMO-SP500" { "USD" } else { "EUR" };
        let asset_id = db.write(|conn| {
            assets::insert(
                conn,
                &NewAsset {
                    code: code.into(),
                    label: label.into(),
                    asset_type,
                    image_url: None,
                    price_source: PriceSource::Manual,
                    source_code: None,
                    fine_weight_g: fine_weight.map(|weight| weight.parse()).transpose()?,
                    // The world ETF is held in Thomas's PEA.
                    account_id: (code == "DEMO-WORLD").then_some(ids.pea),
                },
            )
        })?;
        let mut price = first as f64;
        let daily_drift = drift / 252.0;
        let series: Vec<(Date, i64)> = business_days
            .iter()
            .map(|&date| {
                let shock = (rng.unit() * 2.0 - 1.0) * volatility * 1.7;
                price *= 1.0 + daily_drift + shock;
                (date, price.round() as i64)
            })
            .collect();
        let points: Vec<PricePoint> = series
            .iter()
            .map(|&(date, cents)| PricePoint {
                asset_id,
                date,
                currency: currency.into(),
                price: Decimal::new(cents, 2),
                source: "demo".into(),
            })
            .collect();
        db.write(|conn| prices::upsert_many(conn, &points))?;
        asset_ids.push((asset_id, series, currency));
    }
    let price_on = |asset: usize, date: Date| -> i64 {
        let series = &asset_ids[asset].1;
        series
            .iter()
            .rev()
            .find(|(day, _)| *day <= date)
            .or(series.first())
            .map_or(0, |(_, cents)| *cents)
    };
    let mut purchases: Vec<NewTrade> = Vec::new();
    let mut buy = |owners: Vec<OwnerShare>, asset: usize, date: Date, quantity: Decimal| {
        purchases.push(NewTrade {
            owners,
            asset_id: asset_ids[asset].0,
            date,
            side: TradeSide::Buy,
            quantity,
            price: Decimal::new(price_on(asset, date), 2),
            currency: asset_ids[asset].2.into(),
            fees: Money::from_cents(0),
        });
    };
    // Thomas buys 3 shares of the world ETF each month; one-off purchases for the rest.
    let mut month = add_months(start, 0);
    while month <= end {
        buy(sole_owner(ids.thomas), 0, month, Decimal::new(3, 0));
        month = add_months(month, 1);
    }
    buy(
        sole_owner(ids.camille),
        1,
        add_days(start, 20),
        Decimal::new(60, 0),
    );
    buy(
        sole_owner(ids.camille),
        1,
        add_months(start, 14),
        Decimal::new(25, 0),
    );
    buy(
        sole_owner(ids.thomas),
        2,
        add_days(start, 45),
        Decimal::new(8, 2),
    );
    buy(
        sole_owner(ids.camille),
        3,
        add_months(start, 6),
        Decimal::new(15, 1),
    );
    buy(
        shares(&[(ids.camille, 5000), (ids.thomas, 5000)]),
        4,
        add_days(start, 10),
        Decimal::new(12, 0),
    );
    buy(
        sole_owner(ids.thomas),
        5,
        add_months(start, 20),
        Decimal::new(1, 0),
    );
    buy(
        shares(&[(ids.camille, 5000), (ids.thomas, 5000)]),
        6,
        start,
        Decimal::new(1, 0),
    );
    db.write(|conn| {
        purchases
            .iter()
            .try_for_each(|trade| trades::insert(conn, trade).map(|_| ()))
    })?;
    println!("{} purchases", purchases.len());
    // The PEA's value as the bank gives it at the end of each month: the ETF bought so far (3 a
    // month), plus a little cash waiting in the account.
    let mut pea_points = Vec::new();
    let mut months = 1;
    while add_days(add_months(start, months), -1) <= end {
        let date = add_days(add_months(start, months), -1);
        let cents = 3 * months as i64 * price_on(0, date) + rng.between(0, 9_000);
        pea_points.push(balance_point(ids.pea, date, cents));
        months += 1;
    }
    db.write(|conn| {
        pea_points
            .iter()
            .try_for_each(|point| balances::upsert(conn, point))
    })?;
    if let Some(password) = &options.password {
        encrypt(&db, &options.out, password)?;
    }
    println!("demo database written: {}", options.out.display());
    Ok(())
}

/// Encrypts the demo database in password mode, as Settings › Données does.
fn encrypt(db: &Db, path: &std::path::Path, password: &str) -> anyhow::Result<()> {
    use paraige_store::encryption::{self, DataKey, EncryptionRequest, MemoryKeyStore, Mode};
    let key = DataKey::generate()?;
    let store = MemoryKeyStore::default();
    let request = EncryptionRequest {
        key: &key,
        mode: Mode::Password,
        password: Some(password),
        encrypt_backups: true,
    };
    db.read(|conn| encryption::prepare_encryption(conn, path, &request, &store))?;
    encryption::apply_pending_conversion(path, "demo", &store)?;
    encryption::finish_conversion(path);
    println!("encrypted; recovery key: {}", key.recovery_code().as_str());
    Ok(())
}

fn new_tx(
    account_id: AccountId,
    date: Date,
    cents: i64,
    category_id: Option<CategoryId>,
    label: &str,
) -> NewTx {
    new_tx_in(account_id, date, cents, category_id, label, "EUR")
}

fn new_tx_in(
    account_id: AccountId,
    date: Date,
    cents: i64,
    category_id: Option<CategoryId>,
    label: &str,
    currency: &str,
) -> NewTx {
    let amount = Money::from_cents(cents);
    NewTx {
        account_id,
        booking_date: date,
        value_date: None,
        amount,
        currency: currency.into(),
        category_id,
        fingerprint: tx_fingerprint(account_id, date, amount, currency, label),
        description: label.into(),
        raw_description: None,
        external_id: None,
        import_batch_id: None,
    }
}

fn balance_point(account_id: AccountId, date: Date, cents: i64) -> BalancePoint {
    BalancePoint {
        account_id,
        date,
        amount: Money::from_cents(cents),
        source: BalanceSource::Manual,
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
        out: PathBuf::from("paraige-demo.db"),
        password: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("missing value after {arg}"))?;
        match arg.as_str() {
            "--out" => options.out = PathBuf::from(value),
            "--password" => options.password = Some(value),
            _ => bail!("unknown option {arg} (expected --out or --password)"),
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
