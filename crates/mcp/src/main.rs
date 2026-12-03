//! `paraige-mcp`: a read-only MCP server (Model Context Protocol, stdio transport) that lets
//! an assistant — a local model or an online service — query Paraige (RUST/29-assistant-mcp.md).
//!
//! The assistant starts this program and talks JSON-RPC to it, one message per line on stdin
//! and stdout. Nothing else is ever written to stdout: logs go to `logs/paraige-mcp.log` next to
//! the database. The database is opened read-only; no tool writes anything.
//!
//! ```text
//! paraige-mcp [--db FILE]      # default: Paraige's database (or PARAIGE_DB_PATH)
//! ```

mod protocol;
mod server;
mod tools;

use std::io::{BufRead as _, Write as _};
use std::path::PathBuf;

fn main() {
    let db_path = match db_path() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("paraige-mcp: {error:#}");
            std::process::exit(2);
        }
    };
    init_logging(&db_path);
    log::info!("paraige-mcp {} started", env!("CARGO_PKG_VERSION"));
    let mut server = server::Server::new(db_path);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = protocol::handle(&mut server, &line) {
            // One message per line; a write error means the assistant is gone.
            if writeln!(stdout, "{response}")
                .and_then(|()| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    }
    log::info!("paraige-mcp stopped");
}

/// `--db FILE`, otherwise Paraige's default database.
fn db_path() -> anyhow::Result<PathBuf> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => paraige_store::default_db_path(),
        [flag, file] if flag == "--db" => Ok(PathBuf::from(file)),
        [flag] if flag == "--version" => {
            println!("paraige-mcp {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        _ => anyhow::bail!("usage: paraige-mcp [--db FILE]"),
    }
}

/// Logs into `logs/paraige-mcp.log` next to the database (stdout carries the protocol).
fn init_logging(db_path: &std::path::Path) {
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    let dir = server::logs_dir(db_path);
    let file = std::fs::create_dir_all(&dir).ok().and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("paraige-mcp.log"))
            .ok()
    });
    match file {
        Some(file) => {
            builder.target(env_logger::Target::Pipe(Box::new(file)));
        }
        None => {
            builder.target(env_logger::Target::Stderr);
        }
    }
    let _ = builder.try_init();
}
