//! Paraige domain types and pure business logic.
//!
//! This crate has no dependency on the UI, the database or the network, so it compiles
//! and tests in seconds (`cargo test -p paraige-core`). See `RUST/02-core-domain.md`.

pub mod admin;
pub mod alerts;
pub mod analytics;
pub mod assets_admin;
pub mod categorize;
pub mod chart_data;
pub mod csv_import;
pub mod dates;
pub mod decimal;
pub mod enable_banking;
pub mod fingerprint;
pub mod format;
pub mod fx;
pub mod ids;
pub mod import;
pub mod model;
pub mod money;
pub mod ownership;
pub mod price_fetch;
pub mod settings;
pub mod snapshot;
pub mod statement;
pub mod test_support;
pub mod text;
pub mod version;

// Types used almost everywhere, re-exported for shorter imports: `use paraige_core::Money;`.
pub use dates::{Date, YearMonth};
pub use decimal::Decimal;
pub use jiff::Timestamp;
pub use money::Money;
