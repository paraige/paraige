//! External price programs (RUST/17b-scripts-cours.md): any program of the user (Ruby, Python,
//! a shell script going through a VPN…). Paraige writes the asset on its standard input and reads
//! the prices on its standard output, both in JSON:
//!
//! ```text
//! stdin:  {"version":1,"asset":{"id":12,"code":"NAP20F","name":"Napoléon 20 F","type":"GOLD",
//!          "currency":"EUR","fine_weight_g":"5.806"},"from":"2026-11-18","to":"2026-12-02"}
//! stdout: {"prices":[{"date":"2026-12-01","price":"512.40"}]}   or   {"price":"515.10"}
//! ```
//!
//! Prices are texts or numbers. A non-zero exit code is an error, whose message is the standard
//! error output. The program runs directly (no shell) and is killed after its timeout.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow};
use paraige_core::price_fetch::{CommandSpec, FetchJob};
use paraige_core::{Date, Decimal};
use serde::Deserialize;
use serde_json::json;

use crate::{Fetched, http, one_per_day};

/// Output read, at most (a price list is small).
const MAX_OUTPUT: u64 = 1024 * 1024;

pub fn fetch(job: &FetchJob, name: &str, spec: &CommandSpec) -> anyhow::Result<Fetched> {
    let input = json!({
        "version": 1,
        "asset": {
            "id": job.asset_id,
            "code": job.code,
            "name": job.label,
            "type": job.asset_type.code(),
            "currency": "EUR",
            "fine_weight_g": job.fine_weight_g.map(|grams| grams.to_string()),
        },
        "from": job.from.to_string(),
        "to": job.to.to_string(),
    });
    let output =
        run(spec, &input.to_string()).map_err(|error| anyhow!("program {name}: {error:#}"))?;
    let quotes =
        parse_output(&output, job.to).map_err(|error| anyhow!("program {name}: {error:#}"))?;
    Ok(Fetched {
        quotes,
        resolved_code: None,
    })
}

/// Runs the program with `input` on its standard input; returns its standard output.
fn run(spec: &CommandSpec, input: &str) -> anyhow::Result<String> {
    let mut child = Command::new(&spec.program)
        .args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot start {:?}", spec.program))?;

    // Written and read by threads: a program that writes a lot before reading its input
    // must not block Paraige.
    let mut stdin = child.stdin.take().context("no stdin")?;
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes()); // a program may ignore its input
    });
    let mut stdout = child.stdout.take().context("no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = (&mut stdout).take(MAX_OUTPUT).read_to_string(&mut text);
        text
    });
    let mut stderr = child.stderr.take().context("no stderr")?;
    let error_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = (&mut stderr).take(64 * 1024).read_to_string(&mut text);
        text
    });

    let deadline = Instant::now() + Duration::from_secs(spec.timeout_s.max(1));
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("stopped after {} s", spec.timeout_s);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = writer.join();
    let output = reader.join().unwrap_or_default();
    let errors = error_reader.join().unwrap_or_default();
    if !status.success() {
        let message: String = errors.trim().chars().take(300).collect();
        anyhow::bail!(
            "{}",
            if message.is_empty() {
                format!("exit code {}", status.code().unwrap_or(-1))
            } else {
                message
            }
        );
    }
    Ok(output)
}

#[derive(Deserialize)]
struct Output {
    prices: Option<Vec<Point>>,
    price: Option<serde_json::Value>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Point {
    date: String,
    price: serde_json::Value,
}

/// `{"prices":[…]}`, `{"price":…}` (today) or `{"error":"…"}`.
fn parse_output(text: &str, today: Date) -> anyhow::Result<Vec<(Date, Decimal)>> {
    let output: Output = serde_json::from_str(text.trim()).with_context(|| {
        let start: String = text.trim().chars().take(80).collect();
        format!("invalid JSON output: {start:?}")
    })?;
    if let Some(error) = output.error {
        anyhow::bail!("{error}");
    }
    let mut quotes = Vec::new();
    if let Some(price) = output.price {
        quotes.push((today, price_of(&price)?));
    }
    for point in output.prices.unwrap_or_default() {
        let date: Date = point
            .date
            .parse()
            .with_context(|| format!("unreadable date {:?}", point.date))?;
        quotes.push((date, price_of(&point.price)?));
    }
    Ok(one_per_day(quotes))
}

fn price_of(value: &serde_json::Value) -> anyhow::Result<Decimal> {
    let price = match value {
        serde_json::Value::Number(number) => http::decimal(number).ok(),
        serde_json::Value::String(text) => Decimal::from_str(text.trim())
            .ok()
            .or_else(|| http::parse_number(text)),
        _ => None,
    };
    price.ok_or_else(|| anyhow!("unreadable price: {value}"))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use paraige_core::model::{AssetType, PriceSource};

    use super::*;

    fn job() -> FetchJob {
        FetchJob {
            asset_id: 12,
            source: PriceSource::Command("test".to_string()),
            code: "NAP20F".to_string(),
            label: "Napoléon".to_string(),
            asset_type: AssetType::Gold,
            fine_weight_g: None,
            from: date(2026, 11, 30),
            to: date(2026, 12, 2),
        }
    }

    fn shell(script: &str, timeout_s: u64) -> CommandSpec {
        CommandSpec {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            timeout_s,
        }
    }

    #[test]
    fn the_program_gets_the_asset_and_returns_prices() {
        // Echoes the code it received as the price of today, plus a history point.
        let spec = shell(
            r#"read input; case "$input" in *'"code":"NAP20F"'*'"from":"2026-11-30"'*) ;; *) exit 3;; esac
               echo '{"prices":[{"date":"2026-12-01","price":"512.40"}],"price":515.1}'"#,
            10,
        );
        let fetched = fetch(&job(), "test", &spec).unwrap();
        assert_eq!(
            fetched.quotes,
            vec![
                (date(2026, 12, 1), Decimal::from_str("512.40").unwrap()),
                (date(2026, 12, 2), Decimal::from_str("515.1").unwrap()),
            ]
        );
    }

    #[test]
    fn errors_of_the_program() {
        let failing = shell("echo 'site unreachable' >&2; exit 2", 10);
        let error = fetch(&job(), "argus", &failing).unwrap_err().to_string();
        assert_eq!(error, "program argus: site unreachable");

        let reported = shell(r#"echo '{"error":"no quote today"}'"#, 10);
        assert!(
            fetch(&job(), "t", &reported)
                .unwrap_err()
                .to_string()
                .contains("no quote today")
        );

        let garbage = shell("echo hello", 10);
        assert!(
            fetch(&job(), "t", &garbage)
                .unwrap_err()
                .to_string()
                .contains("invalid JSON")
        );

        let missing = CommandSpec {
            program: "/nonexistent/program".to_string(),
            args: Vec::new(),
            timeout_s: 10,
        };
        assert!(
            fetch(&job(), "t", &missing)
                .unwrap_err()
                .to_string()
                .contains("cannot start")
        );
    }

    #[test]
    fn a_slow_program_is_killed() {
        let started = Instant::now();
        let error = fetch(&job(), "t", &shell("sleep 30", 1))
            .unwrap_err()
            .to_string();
        assert!(error.contains("stopped after 1 s"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
