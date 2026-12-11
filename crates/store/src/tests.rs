//! Repository tests, on an in-memory database (synthetic data only).

use std::str::FromStr;

use paraige_core::ids::{AccountId, OwnerId};
use paraige_core::model::*;
use paraige_core::ownership::{OwnerShare, Share, sole_owner};
use paraige_core::settings::{Locale, Settings, ThemePreference};
use paraige_core::{Date, Decimal, Money};
use rusqlite::Connection;

use crate::*;

fn date(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).unwrap()
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn shares(parts: &[(OwnerId, u16)]) -> Vec<OwnerShare> {
    parts
        .iter()
        .map(|&(owner_id, basis_points)| OwnerShare {
            owner_id,
            share: Share::from_basis_points(basis_points).unwrap(),
        })
        .collect()
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn new_account(owners: Vec<OwnerShare>, name: &str) -> NewAccount {
    NewAccount {
        owners,
        bank_id: None,
        name: name.to_string(),
        account_type: AccountType::Checking,
        iban: None,
        currency: "EUR".to_string(),
        opened_on: Some(date(2020, 1, 15)),
        closed_on: None,
        interest_rate: dec("0.03"),
        blocked_until: None,
    }
}

fn new_tx(account_id: AccountId, booking_date: Date, cents: i64, description: &str) -> NewTx {
    NewTx {
        account_id,
        booking_date,
        value_date: None,
        amount: Money::from_cents(cents),
        currency: "EUR".to_string(),
        category_id: None,
        description: description.to_string(),
        raw_description: None,
        external_id: None,
        fingerprint: format!("fp-{description}"),
        import_batch_id: None,
    }
}

/// Two owners (Alex, Eva) and one joint account 50/50.
fn seed(conn: &Connection) -> (OwnerId, OwnerId, AccountId) {
    let alex = owners::insert(conn, "Alex").unwrap();
    let eva = owners::insert(conn, "Eva").unwrap();
    let joint = accounts::insert(
        conn,
        &new_account(shares(&[(alex, 5000), (eva, 5000)]), "Joint"),
    )
    .unwrap();
    (alex, eva, joint)
}

#[test]
fn fresh_database_has_the_whole_schema() {
    let db = Db::open_in_memory().unwrap();
    db.read(|conn| {
        let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version, crate::migrations::latest_version());
        let tables: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(tables, 29);
        let foreign_keys: i64 = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
        assert_eq!(foreign_keys, 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn reopening_a_file_keeps_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paraige.db");
    let db = Db::open(&path).unwrap();
    db.write(|tx| owners::insert(tx, "Alex")).unwrap();
    drop(db);

    let db = Db::open(&path).unwrap();
    let owners = db.read(owners::list).unwrap();
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].display_name, "Alex");
    // No migration ran, so no backup was made.
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn owner_groups_round_trip_and_lose_deleted_owners() {
    let db = Db::open_in_memory().unwrap();
    let (alex, eva, leo, couple) = db
        .write(|conn| {
            let alex = owners::insert(conn, "Alex")?;
            let eva = owners::insert(conn, "Eva")?;
            let leo = owners::insert(conn, "Léo")?;
            let couple = owners::insert_group(conn, "Couple", &[eva, alex, alex])?;
            owners::insert_group(conn, "Enfants", &[leo])?;
            assert!(
                owners::insert_group(conn, "couple", &[alex]).is_err(),
                "group names are unique, case-insensitive"
            );
            Ok((alex, eva, leo, couple))
        })
        .unwrap();
    let groups = db.read(owners::list_groups).unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].name, "Couple");
    assert_eq!(groups[0].members, [alex, eva]);
    db.write(|conn| owners::update_group(conn, couple, "Parents", &[alex, leo]))
        .unwrap();
    // Deleting an owner takes them out of the groups (the group stays).
    db.write(|conn| owners::delete(conn, leo)).unwrap();
    let groups = db.read(owners::list_groups).unwrap();
    let parents = groups.iter().find(|group| group.id == couple).unwrap();
    assert_eq!(parents.name, "Parents");
    assert_eq!(parents.members, [alex]);
    assert!(
        groups
            .iter()
            .any(|group| group.name == "Enfants" && group.members.is_empty())
    );
    db.write(|conn| owners::delete_group(conn, couple)).unwrap();
    assert_eq!(db.read(owners::list_groups).unwrap().len(), 1);
}

#[test]
fn owners_and_banks_round_trip() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let zoe = owners::insert(conn, "Zoé")?;
        owners::insert(conn, "alex")?;
        owners::rename(conn, zoe, "Zoe")?;
        let names: Vec<_> = owners::list(conn)?
            .into_iter()
            .map(|o| o.display_name)
            .collect();
        assert_eq!(names, ["alex", "Zoe"]);
        assert!(
            owners::insert(conn, "ALEX").is_err(),
            "names are unique, case-insensitive"
        );

        let bank = banks::insert(conn, "Boursobank", Some("FR"))?;
        banks::update(
            conn,
            &Bank {
                id: bank,
                name: "BoursoBank".into(),
                country_code: None,
            },
        )?;
        assert_eq!(
            banks::list(conn)?,
            vec![Bank {
                id: bank,
                name: "BoursoBank".into(),
                country_code: None
            }]
        );
        banks::delete(conn, bank)?;
        assert!(banks::delete(conn, bank).is_err(), "unknown id");
        Ok(())
    })
    .unwrap();
}

#[test]
fn joint_account_round_trips_with_its_shares() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (alex, eva, joint) = seed(conn);
        let solo = accounts::insert(conn, &new_account(sole_owner(alex), "Solo"))?;

        let list = accounts::list(conn)?;
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, joint);
        assert_eq!(list[0].owners, shares(&[(alex, 5000), (eva, 5000)]));
        assert_eq!(list[0].interest_rate, dec("0.03"));
        assert_eq!(list[0].opened_on, Some(date(2020, 1, 15)));
        assert_eq!(list[1].id, solo);
        assert_eq!(list[1].owners, sole_owner(alex));

        // Update replaces the shares: 70/30, largest first.
        let mut account = list[0].clone();
        account.owners = shares(&[(eva, 3000), (alex, 7000)]);
        account.closed_on = Some(date(2025, 6, 30));
        accounts::update(conn, &account)?;
        let reread = &accounts::list(conn)?[0];
        assert_eq!(reread.owners, shares(&[(alex, 7000), (eva, 3000)]));
        assert_eq!(reread.closed_on, Some(date(2025, 6, 30)));
        Ok(())
    })
    .unwrap();
}

#[test]
fn invalid_shares_are_refused_without_writing_anything() {
    let db = Db::open_in_memory().unwrap();
    let (alex, eva, joint) = db.write(|conn| Ok(seed(conn))).unwrap();

    for owners in [
        Vec::new(),
        shares(&[(alex, 5000), (eva, 4000)]),
        shares(&[(alex, 5000), (alex, 5000)]),
    ] {
        let result = db.write(|conn| accounts::insert(conn, &new_account(owners.clone(), "Bad")));
        assert!(result.is_err(), "{owners:?}");
    }

    let mut account = db.read(accounts::list).unwrap()[0].clone();
    account.owners = shares(&[(alex, 9000)]);
    assert!(db.write(|conn| accounts::update(conn, &account)).is_err());

    db.read(|conn| {
        assert_eq!(count(conn, "bank_account"), 1);
        assert_eq!(count(conn, "bank_account_owner"), 2);
        assert_eq!(accounts::list(conn)?[0].id, joint);
        Ok(())
    })
    .unwrap();
}

#[test]
fn foreign_keys_protect_owners_and_cascade_shares() {
    let db = Db::open_in_memory().unwrap();
    let (alex, eva, joint) = db.write(|conn| Ok(seed(conn))).unwrap();

    // An owner holding a share cannot be deleted.
    assert!(db.write(|conn| owners::delete(conn, eva)).is_err());

    // Deleting the account deletes its shares; then the owner can go.
    db.write(|conn| accounts::delete(conn, joint)).unwrap();
    db.read(|conn| {
        assert_eq!(count(conn, "bank_account_owner"), 0);
        Ok(())
    })
    .unwrap();
    db.write(|conn| owners::delete(conn, eva)).unwrap();
    db.write(|conn| owners::delete(conn, alex)).unwrap();
}

#[test]
fn balances_upsert_replaces_the_same_day() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (_, _, joint) = seed(conn);
        let mut balance = BalancePoint {
            account_id: joint,
            date: date(2025, 3, 31),
            amount: Money::from_cents(-1250),
            source: BalanceSource::Manual,
            import_batch_id: None,
        };
        balances::upsert(conn, &balance)?;
        balance.amount = Money::from_cents(250_000);
        balances::upsert(conn, &balance)?;
        balances::upsert(
            conn,
            &BalancePoint {
                date: date(2025, 2, 28),
                ..balance.clone()
            },
        )?;

        let all = balances::list_all(conn)?;
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].date, date(2025, 2, 28));
        assert_eq!(all[1], balance);

        assert_eq!(
            balances::delete_many(conn, joint, &[date(2025, 2, 28), date(2000, 1, 1)])?,
            1
        );
        balances::delete(conn, joint, date(2025, 3, 31))?;
        assert!(balances::list_all(conn)?.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn categories_rules_and_budgets() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (_, _, joint) = seed(conn);
        let food = categories::insert(conn, "Courses")?;
        let home = categories::insert(conn, "Maison")?;
        categories::update(
            conn,
            &Category {
                id: home,
                name: "Maison".into(),
                fixed_charge: true,
                income: false,
                transfer: false,
                investment: true,
            },
        )?;
        assert!(
            categories::list(conn)?
                .iter()
                .any(|c| c.id == home && c.fixed_charge && c.investment)
        );

        let rule_b = rules::insert(conn, food, "CARREFOUR", MatchType::Prefix)?;
        let rule_a = rules::insert(conn, food, "LIDL", MatchType::Contains)?;
        let ids: Vec<_> = rules::list(conn)?.iter().map(|r| r.id).collect();
        assert_eq!(ids, [rule_b, rule_a], "rules come back by id");
        assert!(
            rules::insert(conn, home, "LIDL", MatchType::Contains).is_err(),
            "duplicate rule"
        );
        // Saving it again: moved to the new category, or left as it is.
        assert_eq!(
            rules::save(conn, home, "LIDL", MatchType::Contains)?,
            rules::RuleSaved::Moved {
                id: rule_a,
                from: food
            }
        );
        assert_eq!(
            rules::save(conn, home, "LIDL", MatchType::Contains)?,
            rules::RuleSaved::Unchanged(rule_a)
        );
        assert_eq!(rules::list(conn)?.len(), 2);
        rules::save(conn, food, "LIDL", MatchType::Contains)?;
        assert!(matches!(
            rules::save(conn, food, "LIDL", MatchType::Prefix)?,
            rules::RuleSaved::Created(_)
        ));
        rules::delete(conn, rules::list(conn)?.last().unwrap().id)?;

        budgets::upsert(conn, food, Money::from_cents(40_000))?;
        budgets::upsert(conn, food, Money::from_cents(45_000))?;
        assert_eq!(
            budgets::list(conn)?,
            vec![Budget {
                category_id: food,
                monthly: Money::from_cents(45_000)
            }]
        );

        txs::insert_many(
            conn,
            &[new_tx(joint, date(2025, 3, 1), -3_000, "CARREFOUR")],
        )?;
        let tx_ids: Vec<_> = txs::list_all(conn)?.iter().map(|t| t.id).collect();
        assert_eq!(txs::set_category(conn, &tx_ids, Some(food))?, 1);

        // Deleting "Courses" moves its transactions and rules to "Maison", drops its budget.
        categories::delete_with_reassign(conn, food, Some(home))?;
        assert_eq!(txs::list_all(conn)?[0].category_id, Some(home));
        assert!(rules::list(conn)?.iter().all(|r| r.category_id == home));
        assert!(budgets::list(conn)?.is_empty());

        // Without a target: transactions become uncategorized, rules are deleted.
        categories::delete_with_reassign(conn, home, None)?;
        assert_eq!(txs::list_all(conn)?[0].category_id, None);
        assert!(rules::list(conn)?.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn transactions_round_trip_and_undo_an_import() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (_, _, joint) = seed(conn);
        let batch = imports::insert(
            conn,
            &NewImportBatch {
                source: "csv".into(),
                format_id: Some("TEST_V1".into()),
                file_name: Some("releve.csv".into()),
                file_sha1: Some("abc".into()),
                account_id: Some(joint),
                tx_count: 2,
            },
        )?;
        let mut imported = new_tx(joint, date(2025, 3, 2), -1250, "PRÉLÈVEMENT  EDF");
        imported.import_batch_id = Some(batch);
        imported.value_date = Some(date(2025, 3, 3));
        let mut second = new_tx(joint, date(2025, 3, 1), 250_000, "Salaire");
        second.import_batch_id = Some(batch);
        let manual = new_tx(joint, date(2025, 3, 1), -5, "Frais");
        assert_eq!(txs::insert_many(conn, &[imported, second, manual])?, 3);

        let mut all = txs::list_all(conn)?;
        all.sort_by_key(|tx| (tx.booking_date, tx.id));
        let descriptions: Vec<_> = all.iter().map(|t| t.description.as_str()).collect();
        assert_eq!(
            descriptions,
            ["Salaire", "Frais", "PRÉLÈVEMENT  EDF"],
            "by date then id"
        );
        assert_eq!(all[2].amount, Money::from_cents(-1250));
        assert_eq!(all[2].value_date, Some(date(2025, 3, 3)));
        assert_eq!(all[2].search_key, "prelevement edf");

        assert_eq!(imports::list(conn)?[0].tx_count, 2);
        assert!(
            imports::delete(conn, batch).is_err(),
            "transactions still reference it"
        );
        assert_eq!(txs::delete_by_batch(conn, batch)?, 2);
        imports::delete(conn, batch)?;
        assert_eq!(txs::list_all(conn)?.len(), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn assets_prices_and_shared_trades() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (alex, eva, _) = seed(conn);
        let gold = assets::insert(
            conn,
            &NewAsset {
                code: "NAPOLEON".into(),
                label: "Napoléon 20F".into(),
                asset_type: AssetType::Gold,
                image_url: None,
                price_source: PriceSource::MetalSpot,
                source_code: None,
                fine_weight_g: None,
                account_id: None,
            },
        )?;
        let price = PricePoint {
            asset_id: gold,
            date: date(2025, 3, 14),
            currency: "EUR".into(),
            price: dec("512.40"),
            source: "manual".into(),
        };
        prices::upsert_many(
            conn,
            &[
                price.clone(),
                PricePoint {
                    price: dec("515"),
                    ..price.clone()
                },
            ],
        )?;
        let stored = prices::list_all(conn)?;
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].price, dec("515"));

        // 10 coins bought together (60/40), then 2 bought by Alex alone.
        let together = trades::insert(
            conn,
            &NewTrade {
                owners: shares(&[(eva, 4000), (alex, 6000)]),
                asset_id: gold,
                date: date(2024, 5, 2),
                side: TradeSide::Buy,
                quantity: dec("10"),
                price: dec("430.5"),
                currency: "EUR".into(),
                fees: Money::from_cents(1_990),
            },
        )?;
        trades::insert(
            conn,
            &NewTrade {
                owners: sole_owner(alex),
                asset_id: gold,
                date: date(2024, 1, 10),
                side: TradeSide::Buy,
                quantity: dec("2"),
                price: dec("410"),
                currency: "EUR".into(),
                fees: Money::ZERO,
            },
        )?;

        let all = trades::list_all(conn)?;
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].date, date(2024, 1, 10), "by asset then date");
        assert_eq!(all[1].id, together);
        assert_eq!(all[1].owners, shares(&[(alex, 6000), (eva, 4000)]));
        assert_eq!(all[1].quantity, dec("10"));
        assert_eq!(all[1].fees, Money::from_cents(1_990));

        assert!(assets::delete(conn, gold).is_err(), "asset has trades");
        trades::delete(conn, together)?;
        assert_eq!(count(conn, "asset_trade_owner"), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn co_borrowed_loan_and_its_payments() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (alex, eva, joint) = seed(conn);
        let loan = loans::insert(
            conn,
            &NewLoan {
                owners: shares(&[(alex, 5000), (eva, 5000)]),
                linked_account_id: Some(joint),
                lender_bank_id: None,
                name: "Prêt immobilier".into(),
                principal: Money::from_cents(25_000_000),
                currency: "EUR".into(),
                annual_rate: dec("0.0145"),
                start_date: date(2021, 6, 1),
                term_months: 300,
            },
        )?;
        let stored = &loans::list(conn)?[0];
        assert_eq!(stored.owners, shares(&[(alex, 5000), (eva, 5000)]));
        assert_eq!(stored.annual_rate, dec("0.0145"));
        assert_eq!(stored.term_months, 300);

        txs::insert_many(
            conn,
            &[new_tx(joint, date(2025, 3, 5), -98_765, "PRET IMMO")],
        )?;
        let tx_id = txs::list_all(conn)?[0].id;
        let payment = NewLoanPayment {
            loan_id: loan,
            date: date(2025, 3, 5),
            amount: Money::from_cents(98_765),
            tx_id: Some(tx_id),
            note: None,
        };
        loan_payments::insert(conn, &payment)?;
        assert!(
            loan_payments::insert(conn, &payment).is_err(),
            "same loan, date and amount"
        );

        // Deleting the transaction detaches the payment without deleting it.
        conn.execute("DELETE FROM tx WHERE id = ?1", [tx_id])?;
        assert_eq!(loan_payments::list_all(conn)?[0].tx_id, None);

        // Deleting the loan deletes its payments and borrower shares.
        loans::delete(conn, loan)?;
        assert!(loan_payments::list_all(conn)?.is_empty());
        assert_eq!(count(conn, "loan_owner"), 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn holidays_and_links() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (alex, _, joint) = seed(conn);
        let holiday = holidays::insert(
            conn,
            &NewHoliday {
                owner_id: Some(alex),
                title: "Bretagne".into(),
                date_from: date(2025, 7, 1),
                date_to: date(2025, 7, 14),
                description: None,
                budget: Some(Money::from_cents(150_000)),
            },
        )?;
        txs::insert_many(
            conn,
            &[new_tx(joint, date(2025, 6, 20), -40_000, "Location")],
        )?;
        let tx_id = txs::list_all(conn)?[0].id;
        let mut link = HolidayLink {
            holiday_id: holiday,
            tx_id,
            mode: LinkMode::Include,
            note: None,
        };
        holidays::upsert_link(conn, &link)?;
        link.mode = LinkMode::Exclude;
        holidays::upsert_link(conn, &link)?;
        assert_eq!(holidays::list_links(conn)?, vec![link]);
        assert_eq!(
            holidays::list(conn)?[0].budget,
            Some(Money::from_cents(150_000))
        );

        holidays::delete(conn, holiday)?;
        assert!(holidays::list_links(conn)?.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn csv_formats_round_trip() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let bank = banks::insert(conn, "Test bank", None)?;
        let id = csv_formats::insert(conn, bank, "TEST_V1", "{}")?;
        csv_formats::set_enabled(conn, id, false)?;
        let format = &csv_formats::list(conn)?[0];
        assert_eq!(format.format_id, "TEST_V1");
        assert!(!format.enabled);
        assert!(banks::delete(conn, bank).is_err(), "bank has a format");
        csv_formats::delete(conn, id)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn settings_save_then_load() {
    let db = Db::open_in_memory().unwrap();
    let settings = Settings {
        theme: ThemePreference::Dark,
        locale: Locale::En,
        sidebar_hidden: vec!["holidays".into(), "recap".into()],
        sections_collapsed: true,
        help_dismissed: vec!["deferred_card".into()],
        not_available: vec!["asset:GOLD".into()],
        owner_filter_shows: paraige_core::settings::OwnerFilterShows::Owners,
        default_holder: Some(paraige_core::ownership::Holder::Owner(1)),
        fetch_enabled: false,
        fetch_interval_hours: 24,
        import_dir: Some("/tmp/releves".into()),
        import_move_after: true,
        import_last_account: [("BOURSOBANK_ACCOUNT_V1".to_string(), 3)].into(),
        recurring_categories: Some(Vec::new()),
        alerts_disabled: vec!["files_to_import".into()],
        alerts_stale_price_days: 3,
        alerts_stale_balance_days: 30,
        alerts_eb_expiry_days: 20,
        alerts_dismissed: vec!["uncategorized".into()],
        backup_auto: true,
        backup_keep: 7,
        backup_last: None,
        projection: paraige_core::settings::ProjectionPrefs {
            horizon_years: 30,
            ..Default::default()
        },
        mcp_enabled: true,
        mcp_aggregates_only: false,
        update_check: false,
        reference_currency: "USD".to_string(),
        eb_enabled: true,
        eb_redirect_url: "http://127.0.0.1:9000/cb".to_string(),
    };
    db.write(|conn| settings::save(conn, &settings)).unwrap();
    db.write(|conn| settings::save(conn, &settings)).unwrap();
    let pairs = db.read(settings::load_all).unwrap();
    assert_eq!(Settings::from_pairs(&pairs), settings);
}

#[test]
fn backup_contains_the_same_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| Ok(seed(conn))).unwrap();

    let dest = dir.path().join("copy.db");
    db.read(|conn| backup::backup_to(conn, &dest)).unwrap();
    assert!(
        db.read(|conn| backup::backup_to(conn, &dest)).is_err(),
        "never overwrites"
    );

    let copy = Db::open(&dest).unwrap();
    let accounts = copy.read(accounts::list).unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].owners.len(), 2);
}

#[test]
fn snapshot_load_reads_every_table() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (alex, eva, joint) = seed(conn);
        let bank = banks::insert(conn, "Boursobank", None)?;
        let mut account = accounts::list(conn)?[0].clone();
        account.bank_id = Some(bank);
        accounts::update(conn, &account)?;
        balances::upsert(
            conn,
            &BalancePoint {
                account_id: joint,
                date: date(2025, 1, 31),
                amount: Money::from_cents(100_000),
                source: BalanceSource::Manual,
                import_batch_id: None,
            },
        )?;
        let food = categories::insert(conn, "Courses")?;
        rules::insert(conn, food, "LIDL", MatchType::Contains)?;
        budgets::upsert(conn, food, Money::from_cents(40_000))?;
        txs::insert_many(
            conn,
            &[
                new_tx(joint, date(2025, 2, 1), -3_000, "LIDL PARIS"),
                new_tx(joint, date(2025, 1, 5), -1_000, "Café"),
            ],
        )?;
        let gold = assets::insert(
            conn,
            &NewAsset {
                code: "GOLD".into(),
                label: "Or".into(),
                asset_type: AssetType::Gold,
                image_url: None,
                price_source: PriceSource::MetalSpot,
                source_code: None,
                fine_weight_g: None,
                account_id: None,
            },
        )?;
        prices::upsert(
            conn,
            &PricePoint {
                asset_id: gold,
                date: date(2025, 1, 2),
                currency: "EUR".into(),
                price: dec("2500"),
                source: "manual".into(),
            },
        )?;
        trades::insert(
            conn,
            &NewTrade {
                owners: shares(&[(alex, 5000), (eva, 5000)]),
                asset_id: gold,
                date: date(2024, 1, 2),
                side: TradeSide::Buy,
                quantity: dec("1"),
                price: dec("2000"),
                currency: "EUR".into(),
                fees: Money::ZERO,
            },
        )?;
        settings::save(
            conn,
            &Settings {
                theme: ThemePreference::Light,
                locale: Locale::Fr,
                sidebar_hidden: Vec::new(),
                ..Settings::default()
            },
        )?;
        Ok(())
    })
    .unwrap();

    let s = snapshot::load(&db).unwrap();
    assert_eq!(s.owners.len(), 2);
    assert_eq!(s.account_label(s.accounts[0].id), "Joint - Boursobank");
    assert_eq!(s.balances_of(s.accounts[0].id).len(), 1);
    assert_eq!(s.txs.len(), 2);
    assert_eq!(s.txs.all()[0].description, "Café", "sorted by date");
    assert_eq!(s.txs.all()[0].search_key, "cafe");
    assert_eq!(s.rules.len(), 1);
    assert_eq!(s.budgets.len(), 1);
    assert_eq!(s.prices_of(s.assets[0].id).len(), 1);
    assert_eq!(s.trades_of(s.assets[0].id)[0].owners.len(), 2);
    assert_eq!(s.settings.theme, ThemePreference::Light);
}

#[test]
fn bank_and_account_created_in_one_write() {
    let db = Db::open_in_memory().unwrap();
    let owner = db.write(|conn| owners::insert(conn, "Alex")).unwrap();
    let account_id = db
        .write(|conn| {
            let bank_id = banks::insert(conn, "Fortuneo", Some("FR"))?;
            let mut account = new_account(sole_owner(owner), "Compte courant");
            account.bank_id = Some(bank_id);
            accounts::insert(conn, &account)
        })
        .unwrap();
    let s = snapshot::load(&db).unwrap();
    assert_eq!(s.account_label(account_id), "Compte courant - Fortuneo");

    // A failure after the bank insert rolls the bank back too.
    let failed: anyhow::Result<()> = db.write(|conn| {
        banks::insert(conn, "CIC", None)?;
        anyhow::bail!("account form invalid")
    });
    assert!(failed.is_err());
    assert_eq!(db.read(banks::list).unwrap().len(), 1);
}

#[test]
fn account_closed_then_reopened() {
    let db = Db::open_in_memory().unwrap();
    let owner = db.write(|conn| owners::insert(conn, "Alex")).unwrap();
    let id = db
        .write(|conn| accounts::insert(conn, &new_account(sole_owner(owner), "Livret")))
        .unwrap();
    let mut account = db.read(accounts::list).unwrap().remove(0);
    account.closed_on = Some(date(2024, 6, 30));
    db.write(|conn| accounts::update(conn, &account)).unwrap();
    let closed = snapshot::load(&db).unwrap().account(id).cloned().unwrap();
    assert_eq!(closed.closed_on, Some(date(2024, 6, 30)));
    assert!(!closed.is_open_at(date(2024, 7, 1)));

    account.closed_on = None;
    db.write(|conn| accounts::update(conn, &account)).unwrap();
    let reopened = snapshot::load(&db).unwrap().account(id).cloned().unwrap();
    assert!(reopened.is_open_at(date(2030, 1, 1)));
}

#[test]
fn loan_payments_insert_many_update_delete() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let alex = owners::insert(conn, "Alex")?;
        let account = accounts::insert(conn, &new_account(sole_owner(alex), "Courant"))?;
        let loan = loans::insert(
            conn,
            &NewLoan {
                owners: sole_owner(alex),
                linked_account_id: Some(account),
                lender_bank_id: None,
                name: "Auto".into(),
                principal: Money::from_cents(1_200_000),
                currency: "EUR".into(),
                annual_rate: dec("0"),
                start_date: date(2024, 1, 5),
                term_months: 12,
            },
        )?;
        let payment = |day: i8, tx_id| NewLoanPayment {
            loan_id: loan,
            date: date(2024, 1, day),
            amount: Money::from_cents(100_000),
            tx_id,
            note: Some("Échéance théorique".into()),
        };
        assert_eq!(
            loan_payments::insert_many(conn, &[payment(5, None), payment(6, None)])?,
            2
        );
        let mut stored = loan_payments::list_all(conn)?;
        assert_eq!(stored.len(), 2);

        stored[0].amount = Money::from_cents(99_000);
        stored[0].note = None;
        loan_payments::update(conn, &stored[0])?;
        let updated = loan_payments::list_all(conn)?;
        assert_eq!(updated[0].amount.cents(), 99_000);
        assert_eq!(updated[0].note, None);

        // A transaction can only be linked to one payment.
        txs::insert_many(conn, &[new_tx(account, date(2024, 1, 7), -100_000, "PRET")])?;
        let tx_id = txs::list_all(conn)?[0].id;
        loan_payments::insert(conn, &payment(7, Some(tx_id)))?;
        let mut other = payment(8, Some(tx_id));
        other.amount = Money::from_cents(1);
        assert!(loan_payments::insert(conn, &other).is_err());

        loan_payments::delete(conn, updated[0].id)?;
        assert_eq!(loan_payments::list_all(conn)?.len(), 2);
        Ok(())
    })
    .unwrap();
}

#[test]
fn loan_payments_insert_many_is_all_or_nothing() {
    let db = Db::open_in_memory().unwrap();
    let loan = db
        .write(|conn| {
            let alex = owners::insert(conn, "Alex")?;
            loans::insert(
                conn,
                &NewLoan {
                    owners: sole_owner(alex),
                    linked_account_id: None,
                    lender_bank_id: None,
                    name: "Auto".into(),
                    principal: Money::from_cents(1_200_000),
                    currency: "EUR".into(),
                    annual_rate: dec("0"),
                    start_date: date(2024, 1, 5),
                    term_months: 12,
                },
            )
        })
        .unwrap();
    let payment = NewLoanPayment {
        loan_id: loan,
        date: date(2024, 1, 5),
        amount: Money::from_cents(100_000),
        tx_id: None,
        note: None,
    };
    // The second one is a duplicate: nothing is kept.
    let result =
        db.write(|conn| loan_payments::insert_many(conn, &[payment.clone(), payment.clone()]));
    assert!(result.is_err());
    assert!(db.read(loan_payments::list_all).unwrap().is_empty());
}

#[test]
fn exchange_rates_round_trip_into_the_snapshot() {
    let db = Db::open_in_memory().unwrap();
    let day = |d| Date::constant(2025, 6, d);
    let rate = |currency: &str, d, value: &str| FxRate {
        currency: currency.to_string(),
        date: day(d),
        eur_per_unit: Decimal::from_str(value).unwrap(),
        source: "ecb".to_string(),
    };
    db.write(|conn| {
        fx_rates::upsert_many(
            conn,
            &[
                rate("USD", 6, "0.9"),
                rate("USD", 5, "0.91"),
                rate("CHF", 6, "1.07"),
            ],
        )?;
        // Fetched again: replaced, not duplicated.
        fx_rates::upsert_many(conn, &[rate("USD", 6, "0.89")])
    })
    .unwrap();
    let rates = db.read(fx_rates::list_all).unwrap();
    assert_eq!(
        rates,
        [
            rate("CHF", 6, "1.07"),
            rate("USD", 5, "0.91"),
            rate("USD", 6, "0.89")
        ]
    );
    // EUR is never stored (always 1).
    assert!(
        db.write(|conn| fx_rates::upsert_many(conn, &[rate("EUR", 6, "1")]))
            .is_err()
    );

    let snapshot = snapshot::load(&db).unwrap();
    assert_eq!(
        snapshot.eur_per_unit("USD", day(8)),
        Some(Decimal::from_str("0.89").unwrap())
    );
    assert_eq!(snapshot.fx_rates_of("CHF").len(), 1);
}

#[test]
fn price_source_and_fetch_status() {
    let db = Db::open_in_memory().unwrap();
    let id = db
        .write(|conn| {
            assets::insert(
                conn,
                &NewAsset {
                    code: "BTC".into(),
                    label: "Bitcoin".into(),
                    asset_type: AssetType::Crypto,
                    image_url: None,
                    price_source: PriceSource::CoinGecko,
                    source_code: None,
                    fine_weight_g: Some(dec("5.806")),
                    account_id: None,
                },
            )
        })
        .unwrap();
    let now = paraige_core::Timestamp::now();
    db.write(|conn| {
        assets::set_source_code(conn, id, "bitcoin")?;
        let failed = FetchStatus {
            asset_id: id,
            last_attempt_at: now,
            last_ok_at: None,
            last_error: Some("HTTP 429".into()),
        };
        fetch_status::upsert_many(conn, &[failed])?;
        let ok = FetchStatus {
            asset_id: id,
            last_attempt_at: now,
            last_ok_at: Some(now),
            last_error: None,
        };
        fetch_status::upsert_many(conn, &[ok])
    })
    .unwrap();

    let snapshot = snapshot::load(&db).unwrap();
    let asset = snapshot.asset(id).unwrap();
    assert_eq!(asset.price_source, PriceSource::CoinGecko);
    assert_eq!(asset.code_for_source(), "bitcoin");
    assert_eq!(asset.fine_weight_g, Some(dec("5.806")));
    let status = snapshot.fetch_status(id).unwrap();
    assert_eq!(status.last_ok_at, Some(now));
    assert_eq!(status.last_error, None);

    // Deleting the asset deletes its status.
    db.write(|conn| assets::delete(conn, id)).unwrap();
    assert!(db.read(fetch_status::list).unwrap().is_empty());
}

#[test]
fn an_asset_held_in_an_account_leaves_it_when_the_account_is_deleted() {
    let db = Db::open_in_memory().unwrap();
    let (asset_id, account_id) = db
        .write(|conn| {
            let (_, _, account_id) = seed(conn);
            let asset_id = assets::insert(
                conn,
                &NewAsset {
                    code: "IE00B4L5Y983".into(),
                    label: "ETF World".into(),
                    asset_type: AssetType::Etf,
                    image_url: None,
                    price_source: PriceSource::JustEtf,
                    source_code: None,
                    fine_weight_g: None,
                    account_id: Some(account_id),
                },
            )?;
            Ok((asset_id, account_id))
        })
        .unwrap();
    let snapshot = snapshot::load(&db).unwrap();
    assert_eq!(
        snapshot.asset(asset_id).unwrap().account_id,
        Some(account_id)
    );
    assert!(snapshot.holds_assets(account_id));

    // Taken out of the account by an edit…
    let mut asset = snapshot.asset(asset_id).unwrap().clone();
    asset.account_id = None;
    db.write(|conn| assets::update(conn, &asset)).unwrap();
    assert!(!snapshot::load(&db).unwrap().holds_assets(account_id));

    // …or by deleting the account: the asset stays, outside any account.
    asset.account_id = Some(account_id);
    db.write(|conn| assets::update(conn, &asset)).unwrap();
    db.write(|conn| accounts::delete(conn, account_id)).unwrap();
    let snapshot = snapshot::load(&db).unwrap();
    assert_eq!(snapshot.asset(asset_id).unwrap().account_id, None);
}

/// Rule engine on a real database copy (`PARAIGE_CHECK_DB`): how many categorized transactions
/// the rules agree with. Compared once with the Kotlin semantics (RUST/18). Never run in CI.
#[test]
#[ignore = "needs PARAIGE_CHECK_DB"]
fn categorizer_on_a_database_copy() {
    use paraige_core::categorize::{Categorizer, History, LabelIndex};
    let path = std::env::var("PARAIGE_CHECK_DB").expect("PARAIGE_CHECK_DB");
    let db = Db::open(std::path::Path::new(&path)).unwrap();
    let s = snapshot::load(&db).unwrap();
    let categorizer = Categorizer::new(&s.rules);
    let (mut agree, mut none, mut differ) = (0, 0, 0);
    for tx in s.txs.all() {
        let Some(category) = tx.category_id else {
            continue;
        };
        match categorizer.categorize(&tx.description) {
            Some(found) if found.category_id == category => agree += 1,
            Some(_) => differ += 1,
            None => none += 1,
        }
    }
    let started = std::time::Instant::now();
    let index = LabelIndex::new(&s);
    println!("label index: {} ms", started.elapsed().as_millis());
    let history = History::new(&index);
    let groups = paraige_core::categorize::uncategorized_groups(&s, &index);
    let counts = paraige_core::categorize::rule_hit_counts(&index, &s.rules);
    println!(
        "analysis: {} labels, {} groups, {} rules counted in {} ms",
        index.entries.len(),
        groups.len(),
        counts.len(),
        started.elapsed().as_millis()
    );
    let uncategorized: Vec<_> = s
        .txs
        .all()
        .iter()
        .filter(|tx| tx.category_id.is_none())
        .collect();
    let proposed = uncategorized
        .iter()
        .filter(|tx| history.propose(&categorizer, &tx.description).is_some())
        .count();
    let sure = uncategorized
        .iter()
        .filter(|tx| {
            history
                .propose(&categorizer, &tx.description)
                .is_some_and(|p| p.sure)
        })
        .count();
    println!(
        "rules: agree {agree}, no rule {none}, differ {differ}; uncategorized {}: proposed {proposed}, sure {sure}",
        uncategorized.len()
    );
}

/// Proposals and rule suggestions on a real database copy (`PARAIGE_CHECK_DB`, modified: use a
/// copy). The categories of the most recent 20 % of the categorized transactions are removed,
/// then the proposals for them are compared with the real categories, without the rules (what
/// the history alone learns) and with them. Prints the first rule suggestions. Never run in CI.
#[test]
#[ignore = "needs PARAIGE_CHECK_DB"]
fn proposals_on_a_database_copy() {
    use std::collections::HashMap;

    use paraige_core::categorize::{
        Categorizer, History, LabelIndex, Reason, SuggestConfig, suggest, uncategorized_groups,
    };
    let path = std::env::var("PARAIGE_CHECK_DB").expect("PARAIGE_CHECK_DB");
    let db = Db::open(std::path::Path::new(&path)).unwrap();
    let s = snapshot::load(&db).unwrap();
    let mut categorized: Vec<_> = s
        .txs
        .all()
        .iter()
        .filter_map(|tx| Some((tx.booking_date, tx.id, tx.category_id?)))
        .collect();
    categorized.sort();
    let held_out: HashMap<_, _> = categorized[categorized.len() * 4 / 5..]
        .iter()
        .map(|&(_, id, category)| (id, category))
        .collect();
    db.write(|conn| {
        for id in held_out.keys() {
            conn.execute("UPDATE tx SET category_id = NULL WHERE id = ?1", [id])?;
        }
        Ok(())
    })
    .unwrap();
    let s = snapshot::load(&db).unwrap();
    let index = LabelIndex::new(&s);
    let history = History::new(&index);
    for (name, rules) in [
        ("history only", Vec::new()),
        ("with the rules", s.rules.clone()),
    ] {
        let categorizer = Categorizer::new(&rules);
        let mut by_reason: HashMap<&str, (usize, usize)> = HashMap::new();
        let (mut proposed, mut right, mut sure, mut sure_right) = (0, 0, 0, 0);
        for tx in s.txs.all() {
            let Some(truth) = held_out.get(&tx.id) else {
                continue;
            };
            let Some(proposal) = history.propose(&categorizer, &tx.description) else {
                continue;
            };
            let ok = proposal.category_id == *truth;
            proposed += 1;
            right += usize::from(ok);
            if proposal.sure {
                sure += 1;
                sure_right += usize::from(ok);
            }
            let reason = match proposal.reason {
                Reason::Rule { .. } => "rule",
                Reason::SameLabel { .. } => "same label",
                Reason::Similar { .. } => "similar",
                Reason::FromFile => "file",
            };
            let counts = by_reason.entry(reason).or_default();
            counts.0 += 1;
            counts.1 += usize::from(ok);
        }
        let mut reasons: Vec<_> = by_reason.into_iter().collect();
        reasons.sort();
        println!(
            "{name}: {} held out, proposed {proposed}, right {right}; sure {sure}, right \
             {sure_right}; {reasons:?}",
            held_out.len()
        );
    }
    let labels: Vec<String> = uncategorized_groups(&s, &index)
        .iter()
        .flat_map(|group| std::iter::repeat_n(group.label.clone(), group.tx_ids.len()))
        .collect();
    let config = SuggestConfig {
        noise_words: history.noise_words(),
        ..SuggestConfig::default()
    };
    for suggestion in suggest(&labels, &config).iter().take(15) {
        println!(
            "suggestion {:?} {:?}: {} tx",
            suggestion.match_type, suggestion.pattern, suggestion.support
        );
    }
}

/// CSV engine on real statements (`PARAIGE_CHECK_CSV_DIR`) and a real database copy
/// (`PARAIGE_CHECK_DB`): each file is detected among the stored formats, parsed, and its
/// fingerprints are looked up in the accounts of the format's bank. Prints counts only.
/// Compared once with the Kotlin imports (RUST/19). Never run in CI.
#[test]
#[ignore = "needs PARAIGE_CHECK_DB and PARAIGE_CHECK_CSV_DIR"]
fn csv_engine_on_real_statements() {
    use std::collections::HashSet;

    use paraige_core::csv_import::{CompiledFormat, CsvFormat, detect_format, parse_bytes};
    use paraige_core::fingerprint::tx_fingerprint;

    let path = std::env::var("PARAIGE_CHECK_DB").expect("PARAIGE_CHECK_DB");
    let dir = std::env::var("PARAIGE_CHECK_CSV_DIR").expect("PARAIGE_CHECK_CSV_DIR");
    let db = Db::open(std::path::Path::new(&path)).unwrap();
    let s = snapshot::load(&db).unwrap();
    let compiled: Vec<(i64, CompiledFormat)> = s
        .csv_formats
        .iter()
        .map(|record| {
            let format = CsvFormat::from_json(&record.definition_json).unwrap();
            (record.id, CompiledFormat::new(format).unwrap())
        })
        .collect();
    let candidates: Vec<(i64, &CompiledFormat)> =
        compiled.iter().map(|(id, format)| (*id, format)).collect();
    let known: HashSet<(i64, &str)> = s
        .txs
        .all()
        .iter()
        .map(|tx| (tx.account_id, tx.fingerprint.as_str()))
        .collect();

    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "csv"))
        .collect();
    files.sort();
    for (number, file) in files.iter().enumerate() {
        let bytes = std::fs::read(file).unwrap();
        let detection = detect_format(&bytes, &candidates);
        let Some(format_row) = detection.best else {
            println!("file {number}: {}, no format", detection.encoding);
            continue;
        };
        let record = s.csv_formats.iter().find(|r| r.id == format_row).unwrap();
        let format = &compiled.iter().find(|(id, _)| *id == format_row).unwrap().1;
        let output = parse_bytes(&bytes, format);
        // The account of the bank that already holds the most of these rows.
        let best = s
            .accounts
            .iter()
            .filter(|account| account.bank_id == Some(record.bank_id))
            .map(|account| {
                let found = output
                    .rows
                    .iter()
                    .filter(|row| {
                        let fingerprint = tx_fingerprint(
                            account.id,
                            row.booking_date,
                            row.amount,
                            &row.currency,
                            &row.description,
                        );
                        known.contains(&(account.id, fingerprint.as_str()))
                    })
                    .count();
                (found, account.id)
            })
            .max();
        // The wizard on the same file: does its guessed format read the same rows?
        let text = paraige_core::csv_import::decode(&bytes).0;
        let guess = paraige_core::csv_import::guess_format(&text, "GUESS_V1", "Guess");
        let same_rows = match CompiledFormat::new(guess.format) {
            Ok(guessed) => {
                let rows = parse_bytes(&bytes, &guessed).rows;
                rows.iter()
                    .zip(&output.rows)
                    .filter(|(a, b)| a == b)
                    .count()
            }
            Err(_) => 0,
        };
        println!("file {number}: wizard reads {same_rows} identical rows");
        println!(
            "file {number}: {} {}, {} rows, {} skipped, already imported {} (account {:?})",
            record.format_id,
            detection.encoding,
            output.rows.len(),
            output.skipped.len(),
            best.map_or(0, |(found, _)| found),
            best.map(|(_, id)| id),
        );
    }
}

#[test]
fn commit_then_undo_import_restores_everything() {
    let db = Db::open_in_memory().unwrap();
    db.write(|conn| {
        let (alex, _, joint) = seed(conn);
        // Before: one transaction and one manual balance.
        txs::insert_many(conn, &[new_tx(joint, date(2025, 3, 1), -100, "Avant")])?;
        balances::upsert(
            conn,
            &BalancePoint {
                account_id: joint,
                date: date(2025, 3, 1),
                amount: Money::from_cents(1000),
                source: BalanceSource::Manual,
                import_batch_id: None,
            },
        )?;
        let before = (txs::list_all(conn)?, balances::list_all(conn)?);

        let batch = NewImportBatch {
            source: "csv".into(),
            format_id: Some("TEST_V1".into()),
            file_name: Some("releve.csv".into()),
            file_sha1: Some("abc".into()),
            account_id: Some(joint),
            tx_count: 0,
        };
        let (batch_id, count) = imports::commit_import(
            conn,
            &batch,
            &[
                new_tx(joint, date(2025, 3, 14), -1250, "A"),
                new_tx(joint, date(2025, 3, 15), 500, "B"),
            ],
            &[
                // Already stored (manual): kept, the import does not overwrite it.
                (date(2025, 3, 1), Money::from_cents(999)),
                (date(2025, 3, 14), Money::from_cents(2000)),
                (date(2025, 3, 15), Money::from_cents(2500)),
            ],
        )?;
        assert_eq!(balances::list_all(conn)?[0], before.1[0]);
        assert_eq!(count, 2);
        let batches = imports::list(conn)?;
        assert_eq!(batches[0].tx_count, 2);
        assert!(
            txs::list_all(conn)?
                .iter()
                .filter(|tx| tx.import_batch_id == Some(batch_id))
                .count()
                == 2
        );
        assert_eq!(balances::list_all(conn)?.len(), 3);

        // A holiday linked to an imported transaction, and a balance replaced by hand.
        let holiday = holidays::insert(
            conn,
            &NewHoliday {
                owner_id: Some(alex),
                title: "Ski".into(),
                date_from: date(2025, 3, 10),
                date_to: date(2025, 3, 20),
                description: None,
                budget: None,
            },
        )?;
        let imported = txs::list_all(conn)?
            .into_iter()
            .find(|tx| tx.description == "A")
            .unwrap();
        holidays::upsert_link(
            conn,
            &HolidayLink {
                holiday_id: holiday,
                tx_id: imported.id,
                mode: LinkMode::Include,
                note: None,
            },
        )?;
        let manual = BalancePoint {
            account_id: joint,
            date: date(2025, 3, 15),
            amount: Money::from_cents(2600),
            source: BalanceSource::Manual,
            import_batch_id: None,
        };
        balances::upsert(conn, &manual)?;

        assert_eq!(imports::undo_import(conn, batch_id)?, 2);
        assert!(holidays::list_links(conn)?.is_empty());
        assert!(imports::list(conn)?.is_empty());
        assert_eq!(txs::list_all(conn)?, before.0);
        // The imported balance of the 14th is gone; the one of the 15th, replaced by hand, stays.
        let mut expected = before.1.clone();
        expected.push(manual);
        assert_eq!(balances::list_all(conn)?, expected);
        Ok(())
    })
    .unwrap();
}

/// An OFX statement from end to end (RUST/28): read, planned, stored with its bank ids and its
/// balance, recognized as already there the second time, then undone.
#[test]
fn an_ofx_statement_is_imported_once_and_undone() {
    use paraige_core::import::plan_statement;
    use paraige_core::statement::{DateOrder, parse};

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../core/tests/fixtures/statements/bank_v1_sgml.ofx"
    );
    let file = parse(&std::fs::read(path).unwrap(), None, DateOrder::DayMonth).unwrap();
    let statement = &file.statements[0];
    let db = Db::open_in_memory().unwrap();
    let joint = db.write(|conn| Ok(seed(conn).2)).unwrap();

    // What the import preview does when "Importer" is clicked.
    let import = |db: &Db| -> (paraige_core::ids::ImportBatchId, usize) {
        let s = snapshot::load(db).unwrap();
        let plan = plan_statement(&s, joint, statement);
        let txs: Vec<NewTx> = plan
            .candidates
            .iter()
            .filter(|c| !c.duplicate && c.probable_duplicate_of.is_none())
            .map(|c| NewTx {
                account_id: joint,
                booking_date: c.row.booking_date,
                value_date: c.row.value_date,
                amount: c.row.amount,
                currency: c.row.currency.clone(),
                category_id: None,
                description: c.row.description.clone(),
                raw_description: c.row.raw_description.clone(),
                external_id: c.row.external_id.clone(),
                fingerprint: c.fingerprint.clone(),
                import_batch_id: None,
            })
            .collect();
        let batch = NewImportBatch {
            source: "ofx".into(),
            format_id: Some("OFX 1.02".into()),
            file_name: Some("releve.ofx".into()),
            file_sha1: Some("sha".into()),
            account_id: Some(joint),
            tx_count: 0,
        };
        db.write(|conn| imports::commit_import(conn, &batch, &txs, &plan.balance_points))
            .unwrap()
    };

    let (batch_id, count) = import(&db);
    assert_eq!(count, 4);
    db.read(|conn| {
        let ids: Vec<Option<String>> = txs::list_all(conn)?
            .into_iter()
            .map(|tx| tx.external_id)
            .collect();
        // The FITID given twice by the bank is kept once.
        assert_eq!(
            ids,
            [
                Some("DEMO0001".to_string()),
                Some("DEMO0002".to_string()),
                Some("DEMO0003".to_string()),
                None
            ]
        );
        let balances = balances::list_all(conn)?;
        assert_eq!(balances.len(), 1);
        assert_eq!(balances[0].source, BalanceSource::Ofx);
        assert_eq!(balances[0].amount, Money::from_cents(123_456));
        Ok(())
    })
    .unwrap();

    // The same statement again: every transaction is already there.
    let s = snapshot::load(&db).unwrap();
    let again = plan_statement(&s, joint, statement);
    assert!(again.candidates.iter().all(|c| c.duplicate));

    db.write(|conn| imports::undo_import(conn, batch_id))
        .unwrap();
    db.read(|conn| {
        assert!(txs::list_all(conn)?.is_empty());
        assert!(balances::list_all(conn)?.is_empty());
        Ok(())
    })
    .unwrap();
}

/// Recap inflows / outflows of a year on a database copy (`PARAIGE_CHECK_DB`, `PARAIGE_CHECK_YEAR`).
/// Prints totals only. Never run in CI.
#[test]
#[ignore = "needs PARAIGE_CHECK_DB"]
fn recap_savings_on_a_database_copy() {
    use paraige_core::analytics::recap::{RecapPeriod, recap};
    let path = std::env::var("PARAIGE_CHECK_DB").expect("PARAIGE_CHECK_DB");
    let year: i16 = std::env::var("PARAIGE_CHECK_YEAR")
        .ok()
        .and_then(|y| y.parse().ok())
        .unwrap_or(2025);
    let db = Db::open(std::path::Path::new(&path)).unwrap();
    let s = snapshot::load(&db).unwrap();
    let r = recap(
        &s,
        RecapPeriod::Year(year),
        None,
        paraige_core::dates::today(),
    )
    .unwrap();
    let io = r.in_out;
    println!(
        "{year}: income {} | spending {} | savings {} ({:?} %) | savings transfers {} | loan principal {} | assets bought {}",
        io.income.plain_string(),
        io.spending.plain_string(),
        io.savings.plain_string(),
        io.savings_rate.map(|r| r.round()),
        io.savings_transfers.plain_string(),
        io.loan_principal.plain_string(),
        io.assets_bought.plain_string(),
    );
    for loan in &s.loans {
        let suggestions = paraige_core::analytics::loans::link_suggestions(&s, loan);
        println!("loan {}: {} payment(s) to link", loan.id, suggestions.len());
        // PARAIGE_CHECK_LINK=1: link them in the copy, then compute again.
        if std::env::var_os("PARAIGE_CHECK_LINK").is_some() && !suggestions.is_empty() {
            db.write(|conn| {
                for payment in loan_payments::list_all(conn)? {
                    if let Some((_, tx)) = suggestions.iter().find(|(id, _)| *id == payment.id) {
                        let mut linked = payment.clone();
                        linked.tx_id = Some(*tx);
                        loan_payments::update(conn, &linked)?;
                    }
                }
                Ok(())
            })
            .unwrap();
            let s = snapshot::load(&db).unwrap();
            let io = recap(
                &s,
                RecapPeriod::Year(year),
                None,
                paraige_core::dates::today(),
            )
            .unwrap()
            .in_out;
            println!(
                "after linking: spending {} | savings {} ({:?} %) | loan principal {}",
                io.spending.plain_string(),
                io.savings.plain_string(),
                io.savings_rate.map(|r| r.round()),
                io.loan_principal.plain_string(),
            );
        }
    }
}

/// Projection (RUST/26a) of a database (`PARAIGE_CHECK_DB`), every owner: the inputs and the net
/// worth of each hypothesis at 1, 5, 10, 20 and 30 years. Prints totals only. Never run in CI.
#[test]
#[ignore = "needs PARAIGE_CHECK_DB"]
fn projection_on_a_database() {
    use paraige_core::analytics::projection::{Hypothesis, ProjectionParams, projection};
    let path = std::env::var("PARAIGE_CHECK_DB").expect("PARAIGE_CHECK_DB");
    let db = Db::open(std::path::Path::new(&path)).unwrap();
    let s = snapshot::load(&db).unwrap();
    let params = ProjectionParams {
        owner: None,
        years: 30,
        monthly_savings: None,
        invested_share: None,
        inflation: 0.02,
    };
    let p = projection(&s, &params, paraige_core::dates::today());
    let i = &p.inputs;
    println!(
        "start: investments {:.0} | cash {:.0} (real rate {:.2} %) | goods {:.0} | debts {:.0}",
        i.investments.values().sum::<f64>(),
        i.cash,
        i.cash_rate * 100.0,
        i.goods.values().sum::<f64>(),
        i.debts
    );
    println!(
        "measured savings {} / month ({} -> {}), invested share {:.0} %, loans ending: {}",
        i.measured_savings.plain_string(),
        i.measured_from,
        i.measured_to,
        i.invested_share * 100.0,
        i.loans.len()
    );
    for years in [0, 1, 5, 10, 20, 30] {
        let row: Vec<String> = Hypothesis::ALL
            .iter()
            .map(|h| format!("{:>12.0}", p.at_years(*h, years).unwrap().net()))
            .collect();
        println!("{years:>2} years: {}", row.join(" "));
    }
}
