<p align="center">
  <img src="crates/app/assets/icon/icon.png" alt="Paraige icon" width="112">
</p>

<h1 align="center">Paraige</h1>

<p align="center">
  <b>Your wealth, on your computer.</b><br>
  A free desktop app to follow a household's bank accounts, savings, investments and loans.
</p>

<p align="center">
  <a href="https://github.com/paraige/paraige/releases/latest">Download</a> ·
  <a href="https://paraige.github.io">Website</a> ·
  <a href="docs/DEVELOPMENT.md">Developer notes</a>
</p>

<p align="center">
  <img src="https://paraige.github.io/assets/img/home-en.webp" alt="Paraige home page: net worth, gross wealth and debts, breakdown table and chart" width="900">
</p>

Paraige turns your bank statements into a clear view of your money: net worth, monthly cash flow, yearly
recap, budgets, loans and investments. Drop in your statements once a week or once a month; transactions are
categorized from your habits and asset prices catch up on their own.

Everything stays in a local SQLite database on your computer, optionally encrypted. No account, no cloud, no
telemetry. Paraige only goes online to fetch asset prices from the sources you configure and, once a day, to ask
GitHub for the latest version number (Settings › About, can be turned off).

Accounts, loans and assets can be in any currency: each amount keeps its own and is converted at the European
Central Bank rate of its day (fetched with the prices). Totals are in the reference currency you choose (euro by
default).

Built in Rust with [GPUI](https://www.gpui.rs) (through [GPUI Kit](https://gpui-kit.com)). Interface in English
and French.

Paraige is developed with the help of [Claude](https://claude.com/claude-code), Anthropic's AI assistant.

## Features

- **Home**: net worth, gross wealth and debts for the whole household or one owner, with each owner's share of
  joint accounts and assets applied.
- **Cash flow**: a Sankey diagram of the month, from income through the budget to each spending category and
  what is left as savings. Click any flow, slice or day to see its transactions.
- **Recap**: a year (or all time) on one screen: net worth at the start and end, income, spending, savings rate,
  budgets kept month by month.
- **Projection**: net worth over 30 years in today's money, with prudent / central / favorable scenarios, loan
  end dates and a target date for your goal. Amounts are before taxes: taxation differs too much from one
  country and one account type to another to be modelled.
- **Accounts, assets and loans**: balances and history, positions with unrealized gains, amortization tables
  compared with the payments actually made.
- **Holidays and fixed charges**: spending per trip against its budget; a monthly calendar of recurring bills
  with their year-to-date total.
- **Import**: CSV, OFX/QFX and QIF statements, with bank and format detected automatically, duplicate detection
  and a one-click undo. A visual editor and a 5-step wizard describe new CSV formats without writing JSON
  (shared formats: [paraige/csv-formats](https://github.com/paraige/csv-formats)).
- **Categorization**: rules (exact, prefix, suffix, contains) and suggestions learned from your history, whatever
  your bank's language: the words that identify nothing ("CARD PAYMENT", "PRLV SEPA") are learned too. Nothing is
  saved without your confirmation, and a category set by hand is never overwritten.
- **Automatic prices**: JustETF, EODHD, CoinGecko, gold and silver spot prices, sandboxed Lua scripts
  (gold.fr, Boursorama, or your own) and external programs in any language. Missing days are filled in.
- **Alerts**: stale prices, accounts without a recent balance, uncategorized transactions, budgets exceeded,
  statements waiting to be imported, a missing exchange rate, a new version available.
- **Assistant (MCP)**: an optional, read-only [MCP](https://modelcontextprotocol.io) server (`paraige-mcp`) lets a
  local model (LM Studio, Ollama) or an online assistant answer questions about your finances. Disabled by
  default, with a "totals only" mode that never shares labels or transactions.
- **Your data**: daily backups with retention, one-click restore, optional encryption (SQLCipher, AES-256) with
  the system keychain or a password, plus a recovery key.
- **Themes**: light, dark, system, and three more (Premium, Ocean, Sand).

<table>
  <tr>
    <td><img src="https://paraige.github.io/assets/img/cashflow-en.webp" alt="Cash flow page with a Sankey diagram"></td>
    <td><img src="https://paraige.github.io/assets/img/recap-en.webp" alt="Recap page for one year"></td>
  </tr>
  <tr>
    <td align="center">Cash flow</td>
    <td align="center">Recap</td>
  </tr>
  <tr>
    <td><img src="https://paraige.github.io/assets/img/projection-en.webp" alt="Projection page over 30 years"></td>
    <td><img src="https://paraige.github.io/assets/img/categorization-en.webp" alt="Categorization page with suggestions"></td>
  </tr>
  <tr>
    <td align="center">Projection</td>
    <td align="center">Categorization</td>
  </tr>
</table>

## Install

Download the package for your system from the [latest release](https://github.com/paraige/paraige/releases/latest).

| System | File | |
|---|---|---|
| **macOS** 13+ (Apple Silicon) | `Paraige-X.Y.Z-macos-arm64.dmg` | Open the `.dmg` and drag Paraige to Applications. |
| **Linux** x86_64 (glibc 2.31+: Ubuntu 20.04, Debian 11, Fedora 32 and later) | `Paraige-X.Y.Z-linux-x86_64.tar.gz` | Extract and run `./paraige`. |
| **Windows** 10 / 11 (x86_64) | `Paraige-X.Y.Z-windows-x86_64.zip` | Extract and run `paraige.exe`. |

Checksums are in `SHA256SUMS` (`shasum -a 256 -c SHA256SUMS`).

> [!NOTE]
> The app is not signed with a paid developer certificate, so the system warns you the first time:
> - **macOS**: right-click Paraige › **Open**, then **Open** again. On macOS 15+, if the button is missing:
>   System Settings › Privacy & Security › **Open Anyway**.
> - **Windows**: SmartScreen › **More info** › **Run anyway**.

<details>
<summary>Linux: desktop integration and requirements</summary>

- To add Paraige to the application menu, copy `paraige` and `paraige-mcp` to `~/.local/bin/`,
  `paraige.desktop` to `~/.local/share/applications/` and `paraige.png` to
  `~/.local/share/icons/hicolor/256x256/apps/`.
- Requires the X11 libraries found on any Linux desktop (`libxcb1`, `libxkbcommon0`, `libxkbcommon-x11-0`),
  fontconfig and a Vulkan driver (Mesa). Encryption with the keychain uses GNOME Keyring or KWallet.

</details>

On first launch, a three-step guide sets up the first owner, bank and account, then imports a first statement
(or restores a backup).

### Where your data lives

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/Paraige/` |
| Linux | `~/.local/share/Paraige/` |
| Windows | `%APPDATA%\Paraige\` |

The folder holds `paraige.db` (the database), `backups/`, `logs/` and `local.json` (API keys and local
settings, never stored in the database). Settings › About shows the exact location.

## Build from source

Requirements:

- **Rust through [rustup](https://rustup.rs)**. The version is pinned by `rust-toolchain.toml` (GPUI needs a
  recent compiler); rustup installs it automatically.
  > With Homebrew, put `/opt/homebrew/opt/rustup/bin` **before** `/opt/homebrew/bin` in your `PATH`, otherwise
  > Homebrew's older Rust is used and the build fails.
- **macOS**: the Xcode Command Line Tools (`xcode-select --install`). Full Xcode is not needed.

```sh
git clone https://github.com/paraige/paraige.git
cd paraige
cargo run -p paraige --release
```

The first build takes a few minutes (GPUI); later ones are fast.

### Try it with demo data

A fictional household over three years (accounts, savings, ETFs, crypto, gold, a mortgage, budgets, holidays):

```sh
cargo run -p paraige-store --example demo -- --out /tmp/paraige-demo.db
PARAIGE_DB_PATH=/tmp/paraige-demo.db cargo run -p paraige --release
```

### Development

```sh
cargo test --workspace                               # all tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

| Crate | Role |
|---|---|
| `crates/core` (`paraige-core`) | Domain types and calculations, CSV/OFX/QIF parsing; no UI, no database |
| `crates/store` (`paraige-store`) | SQLite persistence: schema, migrations, one repository per table |
| `crates/fetch` (`paraige-fetch`) | HTTP clients for asset prices, Lua sandbox |
| `crates/app` (`paraige`) | The GPUI desktop application |
| `crates/mcp` (`paraige-mcp`) | Read-only MCP server for assistants |

`vendor/` holds two patched third-party crates wired in through `[patch.crates-io]`; each has a
`PARAIGE_PATCH.md` explaining the change.

The full developer notes cover the synthetic benchmark database, screenshot tooling, cross-compiling
Linux and Windows packages from a Mac, and the release process: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Name

<p align="center">
In medieval <b><a href="https://en.wikipedia.org/wiki/Metz">Metz</a></b>, the Paraiges were powerful groups of patrician families who governed the city and shaped its economic prosperity.
</p>

## License

Paraige is released under the [MIT License](LICENSE). The patched copies in `vendor/` keep their original
license (Apache-2.0).

The packages also ship `THIRD-PARTY-LICENSES.txt`: the licenses of the components built into the app
(Rust crates, Lucide icons, SQLCipher), generated by `packaging/third-party-licenses.sh` with
[cargo-about](https://github.com/EmbarkStudios/cargo-about) (`cargo install cargo-about --locked --features cli`).
