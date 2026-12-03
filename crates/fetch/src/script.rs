//! Lua price scripts (RUST/17b-scripts-cours.md), run by Luau in a sandbox: no file, no
//! process, only the functions below. A script returns a table:
//!
//! ```lua
//! return {
//!   name = "gold.fr",                  -- shown in the UI
//!   types = { "GOLD", "SILVER" },      -- asset types it can price
//!   help = { fr = "…", en = "…" },     -- or a plain string
//!   price = function(asset) return 512.4 end,                       -- today's price
//!   history = function(asset, from, to) return { { date = "2026-12-01", price = 510 } } end,
//! }
//! ```
//!
//! `asset`: `{ id, code, name, type, fine_weight }`. Functions given to scripts:
//! `http.get(url, headers?)`, `http.post(url, body, headers?)`, `json.decode(text)`,
//! `json.encode(value)`, `html.select(page, css)`, `html.select_all(page, css)`,
//! `html.attr(page, css, attribute)`, `num.parse(text)`, `url.encode(text)`, `log.info(text)`,
//! `log.warn(text)`.
//!
//! Bundled scripts are compiled into Paraige (`crates/fetch/scripts/`); a script of the user
//! directory with the same name replaces the bundled one.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow};
use mlua::{Function, Lua, LuaSerdeExt as _, Table, Value, VmState};
use paraige_core::model::AssetType;
use paraige_core::price_fetch::FetchJob;
use paraige_core::{Date, Decimal};

use crate::{Fetched, http, one_per_day};

/// Scripts compiled into Paraige: (name, source).
const BUNDLED: &[(&str, &str)] = &[
    ("goldfr", include_str!("../scripts/goldfr.lua")),
    ("boursorama", include_str!("../scripts/boursorama.lua")),
];

/// A script stops after this long.
const TIME_LIMIT: Duration = Duration::from_secs(60);
/// Web requests per run, at most.
const MAX_REQUESTS: u32 = 20;
/// Pause between two requests of the same run (these are web sites, not APIs).
const REQUEST_PAUSE: Duration = Duration::from_secs(1);
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

/// A script, as listed in the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptInfo {
    /// File name without `.lua`: what `PriceSource::Script` stores.
    pub name: String,
    /// `name` of the script table, e.g. "gold.fr".
    pub label: String,
    pub types: Vec<AssetType>,
    /// (language, text): one entry per language, or ("", text).
    pub help: Vec<(String, String)>,
    pub bundled: bool,
    /// The script could not be loaded.
    pub error: Option<String>,
}

impl ScriptInfo {
    /// Help in `locale` ("fr", "en"), else the first one.
    pub fn help_in(&self, locale: &str) -> &str {
        self.help
            .iter()
            .find(|(language, _)| language == locale)
            .or(self.help.first())
            .map_or("", |(_, text)| text.as_str())
    }
}

/// Source of a bundled script (to copy it into the user's folder and change it).
pub fn bundled_source(name: &str) -> Option<&'static str> {
    BUNDLED
        .iter()
        .find(|(bundled, _)| *bundled == name)
        .map(|(_, code)| *code)
}

/// Every script: bundled ones, replaced or completed by those of `dir` (`*.lua`). Sorted by name.
pub fn list(dir: Option<&Path>) -> Vec<ScriptInfo> {
    let mut names: Vec<String> = BUNDLED.iter().map(|(name, _)| name.to_string()).collect();
    if let Some(dir) = dir
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "lua")
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
                && !names.iter().any(|name| name == stem)
            {
                names.push(stem.to_string());
            }
        }
    }
    names.sort();
    let agent = http::agent();
    names
        .into_iter()
        .map(|name| info(&agent, &name, dir))
        .collect()
}

fn info(agent: &ureq::Agent, name: &str, dir: Option<&Path>) -> ScriptInfo {
    let mut info = ScriptInfo {
        name: name.to_string(),
        label: name.to_string(),
        types: Vec::new(),
        help: Vec::new(),
        bundled: true,
        error: None,
    };
    let loaded = source(name, dir).and_then(|(code, bundled)| {
        info.bundled = bundled;
        let lua = engine(agent, name, TIME_LIMIT)?;
        let module = load(&lua, name, &code)?;
        info.label = module
            .get::<Option<String>>("name")?
            .unwrap_or_else(|| name.to_string());
        let types: Vec<String> = module
            .get::<Option<Vec<String>>>("types")?
            .unwrap_or_default();
        info.types = types
            .iter()
            .filter_map(|code| AssetType::from_code(code))
            .collect();
        info.help = match module.get::<Value>("help")? {
            Value::String(text) => vec![(String::new(), text.to_str()?.to_string())],
            Value::Table(texts) => texts
                .pairs::<String, String>()
                .collect::<mlua::Result<Vec<_>>>()?,
            _ => Vec::new(),
        };
        if module.get::<Option<Function>>("price")?.is_none() {
            anyhow::bail!("no `price` function");
        }
        Ok(())
    });
    if let Err(error) = loaded {
        info.error = Some(short(&error));
    }
    info
}

/// Runs the script `name` for `job`: `history` when days are missing and the script has it,
/// else `price` (today).
pub fn fetch(
    agent: &ureq::Agent,
    job: &FetchJob,
    name: &str,
    dir: Option<&Path>,
) -> anyhow::Result<Fetched> {
    let (code, _) = source(name, dir)?;
    run(agent, job, name, &code).map_err(|error| anyhow!("script {name}: {}", short(&error)))
}

fn run(agent: &ureq::Agent, job: &FetchJob, name: &str, code: &str) -> anyhow::Result<Fetched> {
    let lua = engine(agent, name, TIME_LIMIT)?;
    let module = load(&lua, name, code)?;
    let asset = lua.create_table()?;
    asset.set("id", job.asset_id)?;
    asset.set("code", job.code.as_str())?;
    asset.set("name", job.label.as_str())?;
    asset.set("type", job.asset_type.code())?;
    asset.set(
        "fine_weight",
        job.fine_weight_g.map(paraige_core::decimal::to_f64),
    )?;

    let history: Option<Function> = module.get("history")?;
    let quotes = match history {
        Some(history) if job.from < job.to => {
            let points: Value = history.call((asset, job.from.to_string(), job.to.to_string()))?;
            read_history(points)?
        }
        _ => {
            let price: Function = module
                .get::<Option<Function>>("price")?
                .context("no `price` function")?;
            let value: Value = price.call(asset)?;
            vec![(job.to, read_price(&value)?)]
        }
    };
    Ok(Fetched {
        quotes: one_per_day(quotes),
        resolved_code: None,
    })
}

/// (source, bundled): the user's file first, else the bundled script.
fn source(name: &str, dir: Option<&Path>) -> anyhow::Result<(String, bool)> {
    if let Some(path) = user_file(name, dir) {
        let code = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        return Ok((code, false));
    }
    BUNDLED
        .iter()
        .find(|(bundled, _)| *bundled == name)
        .map(|(_, code)| (code.to_string(), true))
        .ok_or_else(|| anyhow!("unknown script {name:?}"))
}

fn user_file(name: &str, dir: Option<&Path>) -> Option<PathBuf> {
    // A name is a file name, never a path.
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return None;
    }
    let path = dir?.join(format!("{name}.lua"));
    path.is_file().then_some(path)
}

fn load(lua: &Lua, name: &str, code: &str) -> anyhow::Result<Table> {
    lua.load(code)
        .set_name(format!("={name}.lua"))
        .eval::<Table>()
        .map_err(|error| anyhow!("{error}"))
}

/// A sandboxed Luau state with Paraige's functions, a time limit and a memory limit.
fn engine(agent: &ureq::Agent, name: &str, time_limit: Duration) -> anyhow::Result<Lua> {
    let lua = Lua::new();
    lua.set_memory_limit(MEMORY_LIMIT)?;
    let globals = lua.globals();

    // http: limited number of requests, 1 s apart.
    let requests = Arc::new(AtomicU32::new(0));
    let http_table = lua.create_table()?;
    let request = {
        let agent = agent.clone();
        let requests = requests.clone();
        move |url: String, body: Option<String>, headers: Option<Table>| -> mlua::Result<String> {
            let count = requests.fetch_add(1, Ordering::Relaxed);
            if count >= MAX_REQUESTS {
                return Err(mlua::Error::runtime(format!(
                    "more than {MAX_REQUESTS} requests"
                )));
            }
            if count > 0 {
                std::thread::sleep(REQUEST_PAUSE);
            }
            let headers: Vec<(String, String)> = match headers {
                Some(headers) => headers.pairs().collect::<mlua::Result<_>>()?,
                None => Vec::new(),
            };
            http::send(&agent, &url, body.as_deref(), &headers)
                .map_err(|error| mlua::Error::runtime(format!("{error:#}")))
        }
    };
    let get = request.clone();
    http_table.set(
        "get",
        lua.create_function(move |_, (url, headers): (String, Option<Table>)| {
            get(url, None, headers)
        })?,
    )?;
    http_table.set(
        "post",
        lua.create_function(
            move |_, (url, body, headers): (String, String, Option<Table>)| {
                request(url, Some(body), headers)
            },
        )?,
    )?;
    globals.set("http", http_table)?;

    let json = lua.create_table()?;
    json.set(
        "decode",
        lua.create_function(|lua, text: String| {
            let value: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| mlua::Error::runtime(format!("invalid JSON: {error}")))?;
            lua.to_value(&value)
        })?,
    )?;
    json.set(
        "encode",
        lua.create_function(|lua, value: Value| {
            let value: serde_json::Value = lua.from_value(value)?;
            Ok(value.to_string())
        })?,
    )?;
    globals.set("json", json)?;

    let html = lua.create_table()?;
    html.set(
        "select",
        lua.create_function(|_, (page, css): (String, String)| {
            Ok(select(&page, &css)?.into_iter().next())
        })?,
    )?;
    html.set(
        "select_all",
        lua.create_function(|_, (page, css): (String, String)| select(&page, &css))?,
    )?;
    html.set(
        "attr",
        lua.create_function(|_, (page, css, attribute): (String, String, String)| {
            let selector = selector(&css)?;
            let document = scraper::Html::parse_document(&page);
            Ok(document
                .select(&selector)
                .find_map(|element| element.value().attr(&attribute).map(str::to_string)))
        })?,
    )?;
    globals.set("html", html)?;

    let num = lua.create_table()?;
    num.set(
        "parse",
        lua.create_function(|_, text: Option<String>| {
            Ok(text
                .as_deref()
                .and_then(http::parse_number)
                .map(paraige_core::decimal::to_f64))
        })?,
    )?;
    globals.set("num", num)?;

    let url = lua.create_table()?;
    url.set(
        "encode",
        lua.create_function(|_, text: String| Ok(http::encode(&text)))?,
    )?;
    globals.set("url", url)?;

    let log_table = lua.create_table()?;
    let script = name.to_string();
    log_table.set(
        "info",
        lua.create_function(move |_, text: String| {
            log::info!("script {script}: {text}");
            Ok(())
        })?,
    )?;
    let script = name.to_string();
    log_table.set(
        "warn",
        lua.create_function(move |_, text: String| {
            log::warn!("script {script}: {text}");
            Ok(())
        })?,
    )?;
    globals.set("log", log_table)?;

    // Globals and libraries read-only from here on.
    lua.sandbox(true)?;
    let deadline = Instant::now() + time_limit;
    lua.set_interrupt(move |_| {
        if Instant::now() > deadline {
            Err(mlua::Error::runtime("time limit reached"))
        } else {
            Ok(VmState::Continue)
        }
    });
    Ok(lua)
}

fn selector(css: &str) -> mlua::Result<scraper::Selector> {
    scraper::Selector::parse(css)
        .map_err(|error| mlua::Error::runtime(format!("invalid CSS selector {css:?}: {error}")))
}

/// Text of each element matching `css`, spaces collapsed.
fn select(page: &str, css: &str) -> mlua::Result<Vec<String>> {
    let selector = selector(css)?;
    let document = scraper::Html::parse_document(page);
    Ok(document
        .select(&selector)
        .map(|element| {
            element
                .text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect())
}

/// A price returned by a script: a number or a text ("512,40 €").
fn read_price(value: &Value) -> anyhow::Result<Decimal> {
    let price = match value {
        Value::Integer(integer) => Some(Decimal::from(*integer)),
        Value::Number(number) => {
            let text = number.to_string(); // shortest form: 512.4, not 512.39999…
            Decimal::from_str(&text)
                .or_else(|_| Decimal::from_scientific(&text))
                .ok()
        }
        Value::String(text) => http::parse_number(&text.to_str()?),
        _ => None,
    };
    price.ok_or_else(|| anyhow!("unreadable price: {value:?}"))
}

/// `{ { date = "2026-12-01", price = 510 }, … }`.
fn read_history(value: Value) -> anyhow::Result<Vec<(Date, Decimal)>> {
    let Value::Table(points) = value else {
        anyhow::bail!("`history` must return a list");
    };
    let mut quotes = Vec::new();
    for point in points.sequence_values::<Table>() {
        let point = point?;
        let day: String = point.get("date")?;
        let date: Date = day
            .parse()
            .with_context(|| format!("unreadable date {day:?}"))?;
        quotes.push((date, read_price(&point.get::<Value>("price")?)?));
    }
    Ok(quotes)
}

/// First line of an error (Lua errors carry a traceback).
fn short(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    text.lines().next().unwrap_or("").trim().to_string()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn job(from: Date, to: Date) -> FetchJob {
        FetchJob {
            asset_id: 7,
            source: paraige_core::model::PriceSource::Script("test".to_string()),
            code: "napoleon".to_string(),
            label: "Napoléon".to_string(),
            asset_type: AssetType::Gold,
            fine_weight_g: Some(Decimal::from_str("5.806").unwrap()),
            from,
            to,
        }
    }

    fn run_code(code: &str, from: Date, to: Date) -> anyhow::Result<Fetched> {
        run(&http::agent(), &job(from, to), "test", code)
    }

    #[test]
    fn price_from_a_page_with_the_helpers() {
        let code = r#"
            return {
              name = "Test",
              types = { "GOLD" },
              price = function(asset)
                assert(asset.code == "napoleon" and asset.type == "GOLD" and asset.id == 7)
                assert(math.abs(asset.fine_weight - 5.806) < 1e-9)
                local page = '<div><span class="amount">1 234,56 €</span><span class="amount">9</span></div>'
                assert(#html.select_all(page, "span.amount") == 2)
                assert(html.select(page, "p") == nil)
                local data = json.decode('{"a": [1, 2]}')
                assert(data.a[2] == 2)
                assert(url.encode("a b") == "a%20b")
                return num.parse(html.select(page, "span.amount"))
              end,
            }"#;
        let today = date(2026, 12, 2);
        let fetched = run_code(code, today, today).unwrap();
        assert_eq!(
            fetched.quotes,
            vec![(today, Decimal::from_str("1234.56").unwrap())]
        );
    }

    #[test]
    fn history_when_days_are_missing() {
        let code = r#"
            return {
              price = function(asset) return "12,5" end,
              history = function(asset, from, to)
                return { { date = from, price = 10 }, { date = to, price = "11,25" } }
              end,
            }"#;
        let (from, to) = (date(2026, 11, 30), date(2026, 12, 2));
        let fetched = run_code(code, from, to).unwrap();
        assert_eq!(fetched.quotes.len(), 2);
        assert_eq!(fetched.quotes[1].1.to_string(), "11.25");
        // Same day: `price`.
        let fetched = run_code(code, to, to).unwrap();
        assert_eq!(
            fetched.quotes,
            vec![(to, Decimal::from_str("12.5").unwrap())]
        );
    }

    #[test]
    fn the_sandbox_has_no_file_nor_process_access() {
        let today = date(2026, 12, 2);
        for forbidden in [
            "io.open('/etc/passwd')",
            "os.execute('ls')",
            "require('socket')",
            "string.dump(print)",
            "http.get = nil",
        ] {
            let code = format!("return {{ price = function() {forbidden} return 1 end }}");
            assert!(run_code(&code, today, today).is_err(), "{forbidden}");
        }
    }

    #[test]
    fn errors_are_short_and_explicit() {
        let today = date(2026, 12, 2);
        let error = run_code(
            r#"return { price = function() error("span.amount not found") end }"#,
            today,
            today,
        )
        .unwrap_err();
        assert!(short(&error).contains("span.amount not found"), "{error:#}");
        assert!(run_code("return 42", today, today).is_err());
        assert!(
            run_code(
                "return { price = function() return 'n/a' end }",
                today,
                today
            )
            .is_err()
        );
    }

    #[test]
    fn bundled_scripts_load_and_user_scripts_replace_them() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("goldfr.lua"),
            "return { name = 'Mon gold.fr', types = {'GOLD'}, price = function() return 1 end }",
        )
        .unwrap();
        std::fs::write(dir.path().join("broken.lua"), "return {").unwrap();
        let bundled = list(None);
        assert_eq!(
            bundled.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["boursorama", "goldfr"]
        );
        assert!(bundled.iter().all(|script| script.error.is_none()));
        let gold = &bundled[1];
        assert_eq!(gold.label, "gold.fr");
        assert_eq!(gold.types, [AssetType::Gold, AssetType::Silver]);
        assert!(gold.help_in("fr").contains("prime"));

        let all = list(Some(dir.path()));
        assert_eq!(all.len(), 3);
        let mine = all.iter().find(|script| script.name == "goldfr").unwrap();
        assert_eq!(mine.label, "Mon gold.fr");
        assert!(!mine.bundled);
        assert!(
            all.iter()
                .find(|s| s.name == "broken")
                .unwrap()
                .error
                .is_some()
        );
        // A name is never a path.
        assert!(source("../goldfr", Some(dir.path())).is_err());
    }

    #[test]
    fn endless_or_greedy_scripts_are_stopped() {
        let lua = engine(&http::agent(), "test", Duration::from_millis(200)).unwrap();
        let started = Instant::now();
        assert!(lua.load("while true do end").exec().is_err());
        assert!(started.elapsed() < Duration::from_secs(5));

        let today = date(2026, 12, 2);
        let greedy =
            "return { price = function() local t = {} for i = 1, 1e9 do t[i] = i end end }";
        assert!(run_code(greedy, today, today).is_err());
    }
}
