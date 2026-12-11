//! The tools offered to the assistant (RUST/29 §3). Each one reads the snapshot through the same
//! functions as the screens and answers compact JSON: amounts are decimal strings in the
//! reference currency (given as `reference_currency` in every answer), unless an item gives its
//! own `currency`; dates ISO, months `YYYY-MM`. With "aggregates only", no transaction nor label leaves Paraige.

use std::collections::BTreeSet;

use paraige_core::alerts::{self, AlertContext, AlertKind};
use paraige_core::analytics::cashflow::{CategoryKey, cashflow_month};
use paraige_core::analytics::holidays::{HolidaySort, holiday_rows};
use paraige_core::analytics::recap::{GroupEvolution, RecapPeriod, recap};
use paraige_core::analytics::recurring::{
    RecurringFilter, default_recurring_categories, recurring_month,
};
use paraige_core::analytics::spending::{GroupBy, spending};
use paraige_core::analytics::tx_query::{self, CategoryFilter, TxFilter, TxSort, TxSortKey};
use paraige_core::analytics::valuation::{self, BreakdownKey, NetWorth};
use paraige_core::analytics::{accounts, assets, budgets, loans, performance};
use paraige_core::dates::{YearMonth, add_months};
use paraige_core::ids::{AccountId, CategoryId};
use paraige_core::model::AssetType;
use paraige_core::ownership::Holder;
use paraige_core::settings::Settings;
use paraige_core::snapshot::Snapshot;
use paraige_core::text::search_key;
use paraige_core::{Date, Money};
use serde_json::{Map, Value, json};

/// Largest number of transactions returned by one call.
const MAX_TRANSACTIONS: usize = 50;

pub struct Context<'a> {
    pub s: &'a Snapshot,
    pub settings: &'a Settings,
    pub today: Date,
    /// No transaction nor label in the answers.
    pub aggregates_only: bool,
}

type Answer = Result<Value, String>;

// ---------------------------------------------------------------------------------------------
// Definitions

fn tool(name: &str, title: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false },
    })
}

fn owner_property() -> Value {
    json!({ "type": "string", "description": "Owner or group of owners, by name or id (see list_owners). Omit for the whole household; with an owner, only their share of joint accounts, assets and loans counts; with a group, its members' shares added up." })
}

pub fn definitions() -> Vec<Value> {
    let owner = owner_property;
    vec![
        tool(
            "overview",
            "Net worth",
            "Net worth on a date (today by default): what is owned (gross), debts (loans, cards and overdrafts) and net, with the breakdown by account and asset type, and the assets without a price. Also how fast it can be spent (liquidity): money available now, money on blocked accounts (term deposits, retirement savings) and until when, investments that can be sold, goods that are not money. For any question about what can be afforded or bought, use liquidity.available_now, never the net worth.",
            json!({ "date": { "type": "string", "description": "YYYY-MM-DD" }, "owner": owner() }),
            &[],
        ),
        tool(
            "list_owners",
            "Owners",
            "The people of the household, and the groups of them (\"Couple\"…) usable as the owner of the other tools.",
            json!({}),
            &[],
        ),
        tool(
            "list_accounts",
            "Accounts",
            "Bank accounts: type (checking, savings, brokerage, card, cash), bank, owners and shares, latest balance and its date, open or closed, and whether the money is blocked (term deposit, retirement savings) and until when. An account holding assets (a brokerage account, a PEA) is worth their value (assets_value, at today's prices; the assets tool lists them, and net worth counts them once): its balance is then only the bank's figure, for comparison.",
            json!({ "owner": owner() }),
            &[],
        ),
        tool(
            "list_categories",
            "Categories",
            "Transaction categories and their flags: fixed charge, income, internal transfer, savings (money put aside, not spending), monthly budget.",
            json!({}),
            &[],
        ),
        tool(
            "cash_flow",
            "Cash flow of a month",
            "Money in and out over one month: income and spending by category, fixed charges and other spending, budgets of the month.",
            json!({ "month": { "type": "string", "description": "YYYY-MM (current month by default)" }, "owner": owner() }),
            &[],
        ),
        tool(
            "recap",
            "Recap of a year",
            "A year (or all the history): net worth at the start and at the end, income, current spending, savings and savings rate (savings categories and loan principal are not spending), change by kind (accounts, assets, loans) and by type.",
            json!({ "year": { "type": "string", "description": "A year such as 2025, or \"all\" (current year by default)" }, "owner": owner() }),
            &[],
        ),
        tool(
            "spending",
            "Spending over a period",
            "Spending and income between two dates, grouped by category, by month, or both. Spent amounts are net of refunds; each category group says its kind (spending, savings, internal_transfer, income): savings and internal transfers are not spending. Use it for comparisons (this year vs last year, month by month).",
            json!({
                "from": { "type": "string", "description": "YYYY-MM-DD" },
                "to": { "type": "string", "description": "YYYY-MM-DD" },
                "group_by": { "type": "string", "enum": ["category", "month", "category_month"] },
                "categories": { "type": "array", "items": { "type": "string" }, "description": "Only these categories (names or ids; \"uncategorized\" for transactions without category)" },
                "owner": owner(),
            }),
            &["from", "to"],
        ),
        tool(
            "search_transactions",
            "Search transactions",
            "Transactions matching a text in the label (case and accents ignored) and filters, with a summary (count, money in, money out). At most 50 transactions are returned; the summary covers all of them.",
            json!({
                "text": { "type": "string" },
                "from": { "type": "string", "description": "YYYY-MM-DD" },
                "to": { "type": "string", "description": "YYYY-MM-DD" },
                "account": { "type": "string", "description": "Account name or id" },
                "category": { "type": "string", "description": "Category name or id, or \"uncategorized\"" },
                "min": { "type": "string", "description": "Signed amount, spending is negative" },
                "max": { "type": "string", "description": "Signed amount, spending is negative" },
                "sort": { "type": "string", "enum": ["date_desc", "date_asc", "amount_asc", "amount_desc"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50 },
                "owner": owner(),
            }),
            &[],
        ),
        tool(
            "recurring_charges",
            "Fixed charges",
            "Fixed charges of a month (rent, energy, insurance, subscriptions, loan installments…) by category, with the previous month and the total since January 1st, and each recurring debit.",
            json!({ "month": { "type": "string", "description": "YYYY-MM (current month by default)" }, "owner": owner() }),
            &[],
        ),
        tool(
            "account_history",
            "Balance history",
            "Balance of one account over time, sampled each month (or week).",
            json!({
                "account": { "type": "string", "description": "Account name or id" },
                "from": { "type": "string", "description": "YYYY-MM-DD (one year ago by default)" },
                "to": { "type": "string", "description": "YYYY-MM-DD (today by default)" },
                "step": { "type": "string", "enum": ["month", "week"] },
            }),
            &["account"],
        ),
        tool(
            "assets",
            "Assets",
            "Assets held today (ETFs, stocks, crypto, gold, silver, watches, cars, property): quantity, latest price and its date, value, amount invested (average cost), unrealized gain, annual return (money-weighted, like XIRR: purchase dates, sales and dividends included; null under a year of history), net dividends received, and the account holding it if any; plus the same annual return and dividends for the whole portfolio shown (sold assets included).",
            json!({ "type": { "type": "string", "description": "etf, stock, crypto, gold, silver, watch, car or house" }, "owner": owner() }),
            &[],
        ),
        tool(
            "loans",
            "Loans",
            "Loans: principal still owed, monthly installment, end date, progress, interest.",
            json!({ "owner": owner() }),
            &[],
        ),
        tool(
            "budgets",
            "Budgets",
            "Monthly budgets by category: budget, spent and progress for a month, and how many months of its year stayed under budget.",
            json!({ "month": { "type": "string", "description": "YYYY-MM (current month by default)" }, "owner": owner() }),
            &[],
        ),
        tool(
            "holidays",
            "Holidays",
            "Trips: dates, amount spent (every account, fixed charges and transfers excluded), budget and difference.",
            json!({ "year": { "type": "integer" } }),
            &[],
        ),
        tool(
            "alerts",
            "Alerts",
            "What needs attention in Paraige: assets without a price or with an old one, old balances, uncategorized transactions, budgets exceeded.",
            json!({}),
            &[],
        ),
    ]
}

pub fn call(name: &str, args: &Value, cx: &Context) -> Answer {
    let mut answer = dispatch(name, args, cx)?;
    if let Some(object) = answer.as_object_mut() {
        object.insert(
            "reference_currency".into(),
            json!(cx.s.reference_currency()),
        );
    }
    Ok(answer)
}

fn dispatch(name: &str, args: &Value, cx: &Context) -> Answer {
    match name {
        "overview" => overview(args, cx),
        "list_owners" => Ok(list_owners(cx)),
        "list_accounts" => list_accounts(args, cx),
        "list_categories" => Ok(list_categories(cx)),
        "cash_flow" => cash_flow(args, cx),
        "recap" => recap_tool(args, cx),
        "spending" => spending_tool(args, cx),
        "search_transactions" => search_transactions(args, cx),
        "recurring_charges" => recurring_charges(args, cx),
        "account_history" => account_history(args, cx),
        "assets" => assets_tool(args, cx),
        "loans" => loans_tool(args, cx),
        "budgets" => budgets_tool(args, cx),
        "holidays" => holidays_tool(args, cx),
        "alerts" => Ok(alerts_tool(cx)),
        _ => Err(format!("Unknown tool {name}.")),
    }
}

// ---------------------------------------------------------------------------------------------
// Arguments

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn date_arg(args: &Value, key: &str) -> Result<Option<Date>, String> {
    text(args, key)
        .map(|value| {
            value
                .parse::<Date>()
                .map_err(|_| format!("{key}: expected a date YYYY-MM-DD, got {value}"))
        })
        .transpose()
}

fn month_arg(args: &Value, key: &str, cx: &Context) -> Result<YearMonth, String> {
    match text(args, key) {
        Some(value) => YearMonth::parse(value)
            .map_err(|_| format!("{key}: expected a month YYYY-MM, got {value}")),
        None => Ok(YearMonth::of(cx.today)),
    }
}

/// An owner or a group of owners, by name or id (case and accents ignored). A group is also
/// found by "group:ID"; a name shared by an owner and a group means the owner.
fn owner_arg(args: &Value, cx: &Context) -> Result<Option<Holder>, String> {
    let Some(value) = args.get("owner").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let wanted = value
        .as_i64()
        .map(|id| id.to_string())
        .or_else(|| value.as_str().map(str::to_string))
        .unwrap_or_default();
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return Ok(None);
    }
    if let Some(holder @ Holder::Group(id)) = Holder::from_code(wanted)
        && cx.s.owner_group(id).is_some()
    {
        return Ok(Some(holder));
    }
    let owner = cx.s.owners.iter().find(|owner| {
        owner.id.to_string() == wanted || search_key(&owner.display_name) == search_key(wanted)
    });
    if let Some(owner) = owner {
        return Ok(Some(Holder::Owner(owner.id)));
    }
    cx.s.owner_groups
        .iter()
        .find(|group| search_key(&group.name) == search_key(wanted))
        .map(|group| Some(Holder::Group(group.id)))
        .ok_or_else(|| format!("Unknown owner {wanted}: see list_owners."))
}

fn account_by(value: &str, cx: &Context) -> Result<AccountId, String> {
    cx.s.accounts
        .iter()
        .find(|account| {
            account.id.to_string() == value || search_key(&account.name) == search_key(value)
        })
        .map(|account| account.id)
        .ok_or_else(|| format!("Unknown account {value}: see list_accounts."))
}

/// `Some(None)`: uncategorized.
fn category_by(value: &str, cx: &Context) -> Result<Option<CategoryId>, String> {
    if ["uncategorized", "non catégorisé", "none"].contains(&value.to_lowercase().as_str()) {
        return Ok(None);
    }
    cx.s.categories
        .iter()
        .find(|c| c.id.to_string() == value || search_key(&c.name) == search_key(value))
        .map(|c| Some(c.id))
        .ok_or_else(|| format!("Unknown category {value}: see list_categories."))
}

fn money_arg(args: &Value, key: &str) -> Result<Option<Money>, String> {
    let Some(value) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let text = value
        .as_f64()
        .map(|n| format!("{n:.2}"))
        .or_else(|| value.as_str().map(str::to_string))
        .unwrap_or_default();
    let decimal: paraige_core::Decimal = text
        .trim()
        .parse()
        .map_err(|_| format!("{key}: expected an amount, got {text}"))?;
    Money::try_from_decimal(decimal.round_dp(2))
        .map(Some)
        .map_err(|_| format!("{key}: amount out of range"))
}

// ---------------------------------------------------------------------------------------------
// Answers

fn euros(amount: Money) -> String {
    amount.plain_string()
}

fn category_name(cx: &Context, category: CategoryKey) -> String {
    category
        .and_then(|id| cx.s.category(id))
        .map_or_else(|| "Uncategorized".to_string(), |c| c.name.clone())
}

fn owner_name(cx: &Context, owner: Option<Holder>) -> Value {
    match owner.and_then(|holder| cx.s.holder_name(holder)) {
        Some(name) => json!(name),
        None => json!("whole household"),
    }
}

fn breakdown_name(key: BreakdownKey) -> String {
    match key {
        BreakdownKey::Account(kind) => format!("{} accounts", kind.code().to_lowercase()),
        BreakdownKey::Asset(kind) => kind.code().to_lowercase(),
        BreakdownKey::Loans => "loans".to_string(),
    }
}

fn net_worth(worth: &NetWorth) -> Value {
    json!({
        "gross": euros(worth.gross),
        "loan_debts": euros(worth.loan_debts),
        "card_debts": euros(worth.card_debts),
        "net": euros(worth.net),
    })
}

fn evolution(group: &GroupEvolution) -> Value {
    json!({
        "first": euros(group.first_value),
        "last": euros(group.last_value),
        "change": euros(group.diff),
        "change_pct": group.pct.map(|pct| (pct * 10.0).round() / 10.0),
    })
}

/// The date of the latest transaction: how fresh the data is.
fn data_as_of(cx: &Context) -> Value {
    cx.s.txs
        .all()
        .iter()
        .map(|tx| tx.booking_date)
        .max()
        .map_or(Value::Null, |date| json!(date.to_string()))
}

fn overview(args: &Value, cx: &Context) -> Answer {
    let date = date_arg(args, "date")?.unwrap_or(cx.today);
    let owner = owner_arg(args, cx)?;
    let worth = valuation::net_worth_at(cx.s, date, owner);
    let breakdown: Vec<Value> = valuation::gross_breakdown(cx.s, date, owner)
        .iter()
        .map(|row| json!({ "type": breakdown_name(row.key), "amount": euros(row.value) }))
        .collect();
    let without_price: Vec<String> = valuation::positions_at(cx.s, date, owner)
        .iter()
        .filter(|position| position.price.is_none())
        .filter_map(|position| cx.s.asset(position.asset_id).map(|a| a.label.clone()))
        .collect();
    let liquidity = valuation::liquidity_at(cx.s, date, owner);
    let blocked: Vec<Value> = liquidity
        .blocked
        .iter()
        .map(|(account, value, until)| {
            json!({
                "account": cx.s.account(*account).map(|a| a.name.clone()),
                "amount": euros(*value),
                "blocked_until": until.to_string(),
            })
        })
        .collect();
    Ok(json!({
        "date": date.to_string(),
        "owner": owner_name(cx, owner),
        "net_worth": net_worth(&worth),
        "liquidity": {
            "available_now": euros(liquidity.available),
            "blocked_accounts": blocked,
            "blocked_total": euros(liquidity.blocked_total()),
            "investments_to_sell": euros(liquidity.investments),
            "goods_not_money": euros(liquidity.goods),
            "card_debts_due": euros(worth.card_debts),
            "explanation": "available_now: positive balances of accounts usable today. Blocked accounts cannot be used before their date. Investments can be sold, but their price moves and selling takes time. Goods (property, car, watch) are not money. Loans are owed over time, card debts soon.",
        },
        "breakdown": breakdown,
        "assets_without_price": without_price,
        "latest_transaction": data_as_of(cx),
    }))
}

fn list_owners(cx: &Context) -> Value {
    let owners: Vec<Value> =
        cx.s.owners
            .iter()
            .map(|owner| json!({ "id": owner.id, "name": owner.display_name }))
            .collect();
    // Groups ("Couple"…): their members' shares added up.
    let groups: Vec<Value> = cx
        .s
        .owner_groups
        .iter()
        .map(|group| {
            let members: Vec<&str> = group
                .members
                .iter()
                .filter_map(|id| cx.s.owner(*id).map(|owner| owner.display_name.as_str()))
                .collect();
            json!({ "id": Holder::Group(group.id).code(), "name": group.name, "members": members })
        })
        .collect();
    json!({ "owners": owners, "groups": groups })
}

fn list_accounts(args: &Value, cx: &Context) -> Answer {
    let owner = owner_arg(args, cx)?;
    let rows: Vec<Value> = cx
        .s
        .accounts
        .iter()
        .filter_map(|account| {
            let share = cx.s.share_for(&account.owners, owner)?;
            let balance = valuation::latest_balance_at(cx.s, account.id, cx.today);
            let owners: Vec<Value> = account
                .owners
                .iter()
                .map(|part| {
                    json!({
                        "owner": cx.s.owner(part.owner_id).map(|o| o.display_name.clone()),
                        "share_pct": part.share.percent().to_string(),
                    })
                })
                .collect();
            Some(json!({
                "id": account.id,
                "name": account.name,
                "bank": account.bank_id.and_then(|id| cx.s.bank(id)).map(|b| b.name.clone()),
                "type": account.account_type.code().to_lowercase(),
                "currency": account.currency,
                "owners": owners,
                // In the account's currency, then converted.
                "balance": balance.map(|b| euros(share.apply(b.amount))),
                "balance_converted": balance
                    .filter(|_| account.currency != cx.s.reference_currency())
                    .and_then(|b| cx.s.convert(share.apply(b.amount), &account.currency, cx.today))
                    .map(euros),
                "balance_date": balance.map(|b| b.date.to_string()),
                "assets_value": cx
                    .s
                    .holds_assets(account.id)
                    .then(|| euros(valuation::holdings_at(cx.s, account.id, cx.today, owner))),
                "open": account.is_open_at(cx.today),
            "blocked_until": account
                .blocked_until
                .filter(|until| *until > cx.today)
                .map(|until| until.to_string()),
            }))
        })
        .collect();
    Ok(json!({ "owner": owner_name(cx, owner), "accounts": rows }))
}

fn list_categories(cx: &Context) -> Value {
    let categories: Vec<Value> =
        cx.s.categories
            .iter()
            .map(|c| {
                let budget = cx.s.budgets.iter().find(|b| b.category_id == c.id);
                json!({
                    "id": c.id,
                    "name": c.name,
                    "fixed_charge": c.fixed_charge,
                    "income": c.income,
                    "internal_transfer": c.transfer,
                    "savings": c.investment,
                    "monthly_budget": budget.map(|b| euros(b.monthly)),
                })
            })
            .collect();
    json!({ "categories": categories })
}

fn cash_flow(args: &Value, cx: &Context) -> Answer {
    let month = month_arg(args, "month", cx)?;
    let owner = owner_arg(args, cx)?;
    let flow = cashflow_month(cx.s, month, owner);
    let items = |items: &[paraige_core::analytics::cashflow::FlowItem]| -> Vec<Value> {
        items
            .iter()
            .map(|item| json!({ "category": category_name(cx, item.category), "amount": euros(item.amount) }))
            .collect()
    };
    let budgets: Vec<Value> = flow
        .budget_lines
        .iter()
        .map(|line| {
            json!({
                "category": category_name(cx, Some(line.category_id)),
                "budget": euros(line.budget),
                "spent": euros(line.actual),
                "left": euros(line.diff),
                "pct": line.pct,
            })
        })
        .collect();
    Ok(json!({
        "month": month.to_string(),
        "owner": owner_name(cx, owner),
        "money_in": euros(flow.total_in),
        "money_out": euros(flow.total_out),
        "difference": euros(flow.net),
        "income_by_category": items(&flow.incomes),
        "spending_by_category": items(&flow.expenses),
        "fixed_charges": items(&flow.fixed_expenses),
        "other_spending": items(&flow.other_expenses),
        "budgets": budgets,
        "transaction_count": flow.tx_count,
    }))
}

fn recap_tool(args: &Value, cx: &Context) -> Answer {
    let owner = owner_arg(args, cx)?;
    let period = match args.get("year") {
        Some(Value::String(text)) if text.eq_ignore_ascii_case("all") => RecapPeriod::All,
        Some(value) => {
            let year = value
                .as_i64()
                .or_else(|| value.as_str().and_then(|t| t.trim().parse().ok()))
                .ok_or_else(|| "year: expected a year such as 2025, or \"all\"".to_string())?;
            RecapPeriod::Year(year as i16)
        }
        None => RecapPeriod::Year(cx.today.year()),
    };
    let Some(recap) = recap(cx.s, period, owner, cx.today) else {
        return Err("No data for this period.".into());
    };
    let io = &recap.in_out;
    let by_kind: Vec<Value> = recap
        .by_kind
        .iter()
        .map(|(kind, group)| {
            let mut value = evolution(group);
            value["kind"] = json!(format!("{kind:?}").to_lowercase());
            value
        })
        .collect();
    let by_type: Vec<Value> = recap
        .by_kind_type
        .iter()
        .map(|(key, group)| {
            let mut value = evolution(group);
            value["type"] = json!(breakdown_name(*key));
            value
        })
        .collect();
    Ok(json!({
        "from": recap.start.to_string(),
        "to": recap.end.to_string(),
        "owner": owner_name(cx, owner),
        "net_worth_start": net_worth(&recap.net_worth_start),
        "net_worth_end": net_worth(&recap.net_worth_end),
        "income": euros(io.income),
        "spending": euros(io.spending),
        "savings": euros(io.savings),
        "savings_rate_pct": io.savings_rate.map(|rate| (rate * 10.0).round() / 10.0),
        "put_into_savings_categories": euros(io.savings_transfers),
        "loan_principal_repaid": euros(io.loan_principal),
        "net_asset_purchases": euros(io.assets_bought),
        "months": io.months,
        "monthly_average": {
            "income": euros(io.income_monthly),
            "spending": euros(io.spending_monthly),
            "savings": euros(io.savings_monthly),
        },
        "change_by_kind": by_kind,
        "change_by_type": by_type,
        "total": evolution(&recap.total),
    }))
}

fn spending_tool(args: &Value, cx: &Context) -> Answer {
    let from = date_arg(args, "from")?.ok_or("from: required (YYYY-MM-DD)")?;
    let to = date_arg(args, "to")?.ok_or("to: required (YYYY-MM-DD)")?;
    if to < from {
        return Err("to is before from.".into());
    }
    let owner = owner_arg(args, cx)?;
    let group_by = match text(args, "group_by").unwrap_or("category") {
        "category" => GroupBy::Category,
        "month" => GroupBy::Month,
        "category_month" => GroupBy::CategoryMonth,
        other => {
            return Err(format!(
                "group_by: category, month or category_month, not {other}"
            ));
        }
    };
    let categories = match args.get("categories").and_then(Value::as_array) {
        Some(list) => Some(
            list.iter()
                .filter_map(Value::as_str)
                .map(|name| category_by(name, cx))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => None,
    };
    let result = spending(cx.s, from, to, owner, categories.as_deref(), group_by);
    let rows: Vec<Value> = result
        .rows
        .iter()
        .map(|row| {
            let mut value = Map::new();
            if let Some(category) = row.category {
                value.insert("category".into(), json!(category_name(cx, category)));
                // So that money put aside is not read as spending.
                let kind = match category.and_then(|id| cx.s.category(id)) {
                    Some(c) if c.income => "income",
                    Some(c) if c.investment => "savings",
                    Some(c) if c.transfer => "internal_transfer",
                    _ => "spending",
                };
                value.insert("kind".into(), json!(kind));
            }
            if let Some(month) = row.month {
                value.insert("month".into(), json!(month.to_string()));
            }
            value.insert("spent".into(), json!(euros(row.spent)));
            if !row.income.is_zero() {
                value.insert("income".into(), json!(euros(row.income)));
            }
            value.insert("transaction_count".into(), json!(row.count));
            Value::Object(value)
        })
        .collect();
    Ok(json!({
        "from": from.to_string(),
        "to": to.to_string(),
        "owner": owner_name(cx, owner),
        "income": euros(result.income),
        "spending_without_transfers_and_savings": euros(result.spending),
        "put_into_savings_categories": euros(result.savings_transfers),
        "groups": rows,
    }))
}

fn search_transactions(args: &Value, cx: &Context) -> Answer {
    let owner = owner_arg(args, cx)?;
    let filter = TxFilter {
        owner,
        account: text(args, "account")
            .map(|a| account_by(a, cx))
            .transpose()?,
        from: date_arg(args, "from")?,
        to: date_arg(args, "to")?,
        text: text(args, "text").unwrap_or("").to_string(),
        min: money_arg(args, "min")?,
        max: money_arg(args, "max")?,
        category: match text(args, "category") {
            None => CategoryFilter::Any,
            Some(value) => match category_by(value, cx)? {
                None => CategoryFilter::Uncategorized,
                Some(id) => CategoryFilter::Is(id),
            },
        },
    };
    let sort = match text(args, "sort").unwrap_or("date_desc") {
        "date_asc" => TxSort {
            key: TxSortKey::Date,
            descending: false,
        },
        "amount_asc" => TxSort {
            key: TxSortKey::Amount,
            descending: false,
        },
        "amount_desc" => TxSort {
            key: TxSortKey::Amount,
            descending: true,
        },
        _ => TxSort {
            key: TxSortKey::Date,
            descending: true,
        },
    };
    let ids = tx_query::query(cx.s, &filter, sort);
    let summary = tx_query::summarize(cx.s, &ids, owner);
    let mut answer = json!({
        "owner": owner_name(cx, owner),
        "count": summary.count,
        "money_in": euros(summary.total_in),
        "money_out": euros(summary.total_out),
        "net": euros(summary.net),
    });
    if cx.aggregates_only {
        answer["note"] = json!("Aggregates only: Paraige is set not to share transactions.");
        return Ok(answer);
    }
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(20, |n| n as usize)
        .clamp(1, MAX_TRANSACTIONS);
    let rows: Vec<Value> = ids
        .iter()
        .take(limit)
        .filter_map(|id| cx.s.txs.get(*id))
        .map(|tx| {
            json!({
                "date": tx.booking_date.to_string(),
                "label": tx.description,
                "amount": euros(tx.amount),
                "currency": tx.currency,
                "amount_converted": (tx.currency != cx.s.reference_currency())
                    .then(|| cx.s.tx_amount(tx).map(euros))
                    .flatten(),
                "account": cx.s.account(tx.account_id).map(|a| a.name.clone()),
                "category": category_name(cx, tx.category_id),
            })
        })
        .collect();
    answer["transactions"] = json!(rows);
    answer["has_more"] = json!(ids.len() > limit);
    Ok(answer)
}

fn recurring_charges(args: &Value, cx: &Context) -> Answer {
    let month = month_arg(args, "month", cx)?;
    let owner = owner_arg(args, cx)?;
    let categories: BTreeSet<CategoryId> = match &cx.settings.recurring_categories {
        Some(ids) => ids.iter().copied().collect(),
        None => default_recurring_categories(cx.s),
    };
    let view = recurring_month(
        cx.s,
        month,
        &RecurringFilter {
            owner,
            account: None,
            categories,
        },
    );
    let by_category: Vec<Value> = view
        .recap
        .iter()
        .map(|row| {
            json!({
                "category": category_name(cx, Some(row.category_id)),
                "month": euros(row.month_total),
                "previous_month": euros(row.previous_month_total),
                "since_january": euros(row.ytd_total),
            })
        })
        .collect();
    let mut answer = json!({
        "month": month.to_string(),
        "owner": owner_name(cx, owner),
        "total_month": euros(view.month_total),
        "total_previous_month": euros(view.previous_month_total),
        "total_since_january": euros(view.ytd_total),
        "by_category": by_category,
    });
    if !cx.aggregates_only {
        let debits: Vec<Value> = view
            .weeks
            .iter()
            .flat_map(|week| week.iter())
            .filter_map(|day| day.date.map(|date| (date, &day.items)))
            .flat_map(|(date, items)| items.iter().map(move |item| (date, item)))
            .filter_map(|(date, item)| {
                let tx = cx.s.txs.get(item.tx_id)?;
                Some(json!({
                    "date": date.to_string(),
                    "label": tx.description,
                    "amount": euros(item.amount),
                    "same_label_since_january": euros(item.ytd_total),
                }))
            })
            .collect();
        answer["debits"] = json!(debits);
    }
    Ok(answer)
}

fn account_history(args: &Value, cx: &Context) -> Answer {
    let account = account_by(text(args, "account").ok_or("account: required")?, cx)?;
    let to = date_arg(args, "to")?.unwrap_or(cx.today);
    let from = date_arg(args, "from")?.unwrap_or_else(|| add_months(to, -12));
    if to < from {
        return Err("to is before from.".into());
    }
    let step_days = match text(args, "step").unwrap_or("month") {
        "week" => 7,
        _ => 0,
    };
    let values = accounts::account_daily_values(cx.s, account, from, to);
    let mut points = Vec::new();
    for (index, value) in values.iter().enumerate() {
        let date = paraige_core::dates::add_days(from, index as i64);
        let take = if step_days == 7 {
            index % 7 == 0
        } else {
            date.day() == 1 || index == 0
        };
        if take || date == to {
            points.push(json!({ "date": date.to_string(), "balance": euros(*value) }));
        }
    }
    Ok(json!({
        "account": cx.s.account(account).map(|a| a.name.clone()),
        "currency": cx.s.account(account).map(|a| a.currency.clone()),
        "points": points,
    }))
}

fn assets_tool(args: &Value, cx: &Context) -> Answer {
    let owner = owner_arg(args, cx)?;
    let wanted = text(args, "type").map(str::to_uppercase);
    let rows: Vec<Value> = valuation::positions_at(cx.s, cx.today, owner)
        .iter()
        .filter(|p| wanted.as_deref().is_none_or(|t| p.asset_type.code() == t))
        .filter_map(|position| {
            let asset = cx.s.asset(position.asset_id)?;
            let (_, invested) = assets::cost_basis(cx.s, asset.id, owner, cx.today);
            let performance =
                performance::performance(cx.s, owner, cx.today, |other| other.id == asset.id);
            Some(json!({
                "name": asset.label,
                "type": position.asset_type.code().to_lowercase(),
                "quantity": position.quantity.normalize().to_string(),
                "price": position.price.map(|p| p.round_dp(2).to_string()),
                "native_price": position.native_price.as_ref().map(|(p, currency)| {
                    json!({ "price": p.normalize().to_string(), "currency": currency })
                }),
                "price_date": position.price_date.map(|d| d.to_string()),
                "value": euros(position.value),
                "invested": euros(invested),
                "unrealized_gain": euros(position.value - invested),
                "annual_return_pct": performance.as_ref().and_then(|p| p.annual_pct).map(round_pct),
                "dividends_received": performance.map(|p| euros(p.dividends)),
                "account": asset.account_id.map(|id| cx.s.account_label(id)),
            }))
        })
        .collect();
    // All the assets of the scope, those sold since included.
    let total = performance::performance(cx.s, owner, cx.today, |asset| {
        wanted
            .as_deref()
            .is_none_or(|t| asset.asset_type.code() == t)
    });
    if wanted.is_some()
        && AssetType::ALL
            .iter()
            .all(|t| Some(t.code()) != wanted.as_deref())
    {
        return Err("type: etf, stock, crypto, gold, silver, watch, car or house".into());
    }
    Ok(json!({
        "owner": owner_name(cx, owner),
        "date": cx.today.to_string(),
        "assets": rows,
        "portfolio_annual_return_pct": total.as_ref().and_then(|p| p.annual_pct).map(round_pct),
        "portfolio_dividends_received": total.as_ref().map(|p| euros(p.dividends)),
        "portfolio_since": total.map(|p| p.since.to_string()),
    }))
}

/// 6.8432 -> 6.84.
fn round_pct(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn loans_tool(args: &Value, cx: &Context) -> Answer {
    let owner = owner_arg(args, cx)?;
    let rows: Vec<Value> = cx
        .s
        .loans
        .iter()
        .filter_map(|loan| {
            let share = cx.s.share_for(&loan.owners, owner)?;
            let detail = loans::loan_detail(cx.s, loan, cx.today);
            Some(json!({
                "name": loan.name,
                "currency": loan.currency,
                "principal_still_owed_converted": (loan.currency != cx.s.reference_currency())
                    .then(|| cx.s.convert(share.apply(detail.remaining), &loan.currency, cx.today).map(euros))
                    .flatten(),
                "principal": euros(share.apply(loan.principal)),
                "annual_rate_pct": (loan.annual_rate * paraige_core::Decimal::ONE_HUNDRED).normalize().to_string(),
                "start": loan.start_date.to_string(),
                "end": detail.end_date.to_string(),
                "monthly_installment": euros(share.apply(detail.monthly_payment)),
                "installments_due_so_far": detail.paid_months,
                "installments_total": loan.term_months,
                "principal_still_owed": euros(share.apply(detail.remaining)),
                "principal_repaid": euros(share.apply(detail.paid_to_date)),
                "total_interest": euros(share.apply(detail.total_interest)),
            }))
        })
        .collect();
    Ok(json!({ "owner": owner_name(cx, owner), "date": cx.today.to_string(), "loans": rows }))
}

fn budgets_tool(args: &Value, cx: &Context) -> Answer {
    let month = month_arg(args, "month", cx)?;
    let owner = owner_arg(args, cx)?;
    let lines = cashflow_month(cx.s, month, owner).budget_lines;
    let months: Vec<YearMonth> = (1..=month.month)
        .map(|m| YearMonth::new(month.year, m))
        .collect();
    let year = budgets::budget_summaries(cx.s, &months, owner);
    let rows: Vec<Value> = lines
        .iter()
        .map(|line| {
            let summary = year.iter().find(|s| s.category_id == line.category_id);
            json!({
                "category": category_name(cx, Some(line.category_id)),
                "budget": euros(line.budget),
                "spent": euros(line.actual),
                "left": euros(line.diff),
                "pct": line.pct,
                "months_under_budget_this_year": summary.map(|s| s.months_under),
                "months_over_budget_this_year": summary.map(|s| s.months_over),
            })
        })
        .collect();
    Ok(json!({ "month": month.to_string(), "owner": owner_name(cx, owner), "budgets": rows }))
}

fn holidays_tool(args: &Value, cx: &Context) -> Answer {
    let year = args.get("year").and_then(Value::as_i64).map(|y| y as i16);
    let rows: Vec<Value> = holiday_rows(cx.s, year, "", HolidaySort::DateDesc, cx.today)
        .iter()
        .filter_map(|row| {
            let holiday = cx.s.holidays.iter().find(|h| h.id == row.holiday_id)?;
            Some(json!({
                "title": holiday.title,
                "from": holiday.date_from.to_string(),
                "to": holiday.date_to.to_string(),
                "days": row.duration_days,
                "spent": euros(row.spent),
                "budget": holiday.budget.map(euros),
                "left": row.budget_diff.map(euros),
                "past": row.is_past,
            }))
        })
        .collect();
    Ok(json!({ "holidays": rows }))
}

fn alerts_tool(cx: &Context) -> Value {
    let context = AlertContext {
        today: cx.today,
        settings: cx.settings,
        // The import folder is not scanned here, nor GitHub asked for a newer version.
        files_to_import: 0,
        latest_version: None,
    };
    let asset = |id| cx.s.asset(id).map_or_else(String::new, |a| a.label.clone());
    let account = |id| {
        cx.s.account(id)
            .map_or_else(String::new, |a| a.name.clone())
    };
    let rows: Vec<Value> = alerts::evaluate(cx.s, &context)
        .iter()
        .map(|alert| {
            let message = match &alert.kind {
                AlertKind::MissingPriceThisYear { asset_id, year } => {
                    format!("{} has no price in {year}", asset(*asset_id))
                }
                AlertKind::StalePrice {
                    asset_id,
                    last,
                    days,
                } => {
                    format!(
                        "{}: latest price on {last} ({days} days old)",
                        asset(*asset_id)
                    )
                }
                AlertKind::FetchError { asset_id, .. } => {
                    format!("{}: the last price update failed", asset(*asset_id))
                }
                AlertKind::StaleBalance { account_id, last } => match last {
                    Some(last) => format!("{}: latest balance on {last}", account(*account_id)),
                    None => format!("{}: no balance", account(*account_id)),
                },
                AlertKind::UncategorizedTx { count } => {
                    format!("{count} transactions of the last 90 days are not categorized")
                }
                AlertKind::BudgetExceeded {
                    category_id,
                    month,
                    actual,
                    budget,
                } => format!(
                    "{} over budget in {month}: {} spent for {} budgeted",
                    category_name(cx, Some(*category_id)),
                    euros(*actual),
                    euros(*budget)
                ),
                AlertKind::NewFilesToImport { count } => {
                    format!("{count} statements wait in the import folder")
                }
                AlertKind::UpdateAvailable { version } => {
                    format!("Paraige {version} is available")
                }
                AlertKind::MissingFxRate { currency, since } => format!(
                    "No exchange rate for {currency} since {since}: amounts in {currency} count \
                     for zero"
                ),
                AlertKind::BankAuthExpiring {
                    bank_id,
                    until,
                    days,
                    ..
                } => {
                    let bank = cx.s.bank(*bank_id).map_or("", |b| b.name.as_str());
                    if *days <= 0 {
                        format!("The bank sync authorisation of {bank} ended on {until}")
                    } else {
                        format!("The bank sync authorisation of {bank} ends on {until}")
                    }
                }
            };
            json!({
                "severity": format!("{:?}", alert.severity).to_lowercase(),
                "kind": alert.kind.code(),
                "message": message,
            })
        })
        .collect();
    json!({ "alerts": rows })
}

#[cfg(test)]
mod tests;
