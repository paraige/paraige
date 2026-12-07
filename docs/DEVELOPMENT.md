# Paraige — developer notes

Desktop app for tracking personal wealth: accounts, assets, loans, transactions, cash flow, recap.
A rewrite in Rust + [GPUI](https://www.gpui.rs) (through [GPUI Kit](https://gpui-kit.com)) of the earlier Kotlin /
Spring application. Data is stored locally in a SQLite file.

## Installation

Release packages are built by `./build.sh` into `dist/` (see "Publishing a release").

**macOS** (Apple Silicon, macOS 13 and later): `Paraige-X.Y.Z-macos-arm64.dmg`.
- Open the `.dmg` and drag **Paraige** to Applications.
- The app is not signed by an Apple developer: the **first time**, right-click Paraige › **Open**, then **Open** in
  the warning dialog (afterwards, a normal double-click works). On macOS 15 and later, if the button does not
  appear: System Settings › Privacy & Security › "Open Anyway".
- Data: `~/Library/Application Support/Paraige/` (`paraige.db`, `backups/`, `logs/`, `local.json`).

**Linux** (x86_64, glibc 2.31 and later: Ubuntu 20.04, Debian 11, Fedora 32…): `Paraige-X.Y.Z-linux-x86_64.tar.gz`.
- Extract, then run `./paraige`. To add it to the application menu: copy `paraige` and `paraige-mcp` to
  `~/.local/bin/`, `paraige.desktop` to `~/.local/share/applications/` and `paraige.png` to
  `~/.local/share/icons/hicolor/256x256/apps/`.
- Requires the X11 libraries present on any Linux desktop (`libxcb1`, `libxkbcommon0`, `libxkbcommon-x11-0`),
  fontconfig, and a Vulkan driver (Mesa). The keychain (encryption) is the desktop's: GNOME Keyring or KWallet.
- Data: `~/.local/share/Paraige/`.

**Windows** (10 and 11, x86_64): `Paraige-X.Y.Z-windows-x86_64.zip`.
- Extract anywhere, then run `paraige.exe`. Windows SmartScreen warns that the publisher is unknown (no code-signing
  certificate): "More info" › "Run anyway".
- Data: `%APPDATA%\Paraige\`.

On every system, at first launch, the home page guides the user through three steps: who to track, bank and first
account, first statement import (or "Restore a backup…"). The data location is shown in Settings › About.

## Development requirements

- **Rust 1.100.1** through **rustup**: `rust-toolchain.toml` pins the version, which GPUI needs.
  With Homebrew, rustup installs its commands in `/opt/homebrew/opt/rustup/bin`, which must come **before**
  `/opt/homebrew/bin` in `PATH`. Otherwise Homebrew's Rust is used and the build fails. In `~/.zshrc`:
  ```sh
  export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
  ```
  Check: `cargo --version` in this folder must print `1.100.1`.
- Xcode **Command Line Tools** (`xcode-select --install`). Full Xcode is not needed: the Metal shaders are compiled
  at launch.

## Commands

```sh
cargo run -p paraige                                   # run the application
cargo test --workspace                                 # all tests
cargo test -p paraige-core                             # domain tests (fast, no GPUI)
cargo test -p paraige-fetch -- --ignored               # real requests to the price sources
cargo test -p paraige-core csv                         # CSV engine (formats and synthetic statements)
# CSV engine on real statements and a COPY of the database (prints counts only):
PARAIGE_CHECK_DB=copy.db PARAIGE_CHECK_CSV_DIR=folder cargo test -p paraige-store csv_engine -- --ignored --nocapture
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

The first build takes a few minutes (GPUI); later ones are fast.

## Layout

| Crate | Role |
|---|---|
| `crates/core` (`paraige-core`) | Domain types and calculations, no UI or database (including `csv_import`: reading CSV statements) |
| `crates/store` (`paraige-store`) | SQLite persistence: schema, migrations, one repository per table |
| `crates/fetch` (`paraige-fetch`) | HTTP clients: asset prices, Lua scripts |
| `crates/app` (`paraige`) | GPUI application |
| `crates/mcp` (`paraige-mcp`) | Read-only MCP server for assistants |

## Features

- Main window with a sidebar: Pages, Transactions, Administration. The current page is highlighted there (a
  detail page highlights its parent page: a loan → "Loans"). Each page has a breadcrumb above its title
  ("Administration › Banks & CSV formats › Crédit Mutuel › CREDIT_MUTUEL_V1"), whose parent pages are clickable.
- Charts: amounts on the vertical axis of line, area and bar charts; each slice's share ("23 %") on donuts (slices
  under 4 % have none, for lack of space).
- Themes, chosen in **Settings › Appearance** (one preview tile per theme):
  - Light, Dark, System (follows the macOS appearance live), also at the bottom of the sidebar;
  - **Premium** (dark warm grey, gold and silver; gold, copper… charts, "Others" in silver), **Ocean** (midnight
    blue), **Sand** (warm light, bronze).

  Gains stay green and losses red in every theme; table headers have their own color. Themes are described in
  `crates/app/themes/paraige.json` (gpui-component theme format: only the changed colors are listed). Interface in
  French or English. These choices are saved and restored at the next launch.
- **Home**: net worth, gross wealth and debts as of today, with an owner filter (shares applied). Table by account
  and asset type (amount and share of gross wealth), debts by loan and "Cards and overdrafts", breakdown pie chart.
  Clicking a line opens Accounts or Assets. Points out assets without a price. Welcome screen on an empty database.
- **Recap**: summary of one year or of the whole period ("All ‹ 2025 ›"), owner filter. Net worth at the start and
  at the end (gross and debts) and its change; income, current spending and **savings** with its rate (total and
  monthly average): transactions in "Savings" categories and the principal of linked loan payments are not
  spending; net asset purchases shown for information (not added to savings); change by nature (accounts, assets,
  loans, net total) and by type; budgets kept month by month (bar of months under / over budget, expandable monthly
  detail).
- **Projection** ("and in X years?"): net worth over 30 years, in today's euros, with an owner filter.
  - At the top, for the year chosen with the **slider** (1 to 30 years): the central scenario's value (rounded to
    the hundred), the difference and multiple compared with today, the range depending on markets.
  - **Fan chart**: band from the prudent to the favorable scenario, central line, goal as a dotted line; tooltip
    per year.
  - **Your wealth in YYYY**: bars today / chosen year (investments, cash, property) and amounts, debts included.
  - **Goal**: "Reached around December 2036 (between 2035 and 2038 depending on markets)".
  - **Your assumptions**, as sentences: monthly savings **measured** over 12 months (as in the Recap) or entered,
    invested share, inflation, end of each loan (its payment becomes savings); returns used, collapsible.
  - Month-by-month calculation: investments and property at their class's real return, cash at its accounts' rate
    minus inflation, savings added, loans following their schedule.
- **Holdings** (from the Recap, "See details ›"): first and last value of each account, position (owner, asset) and
  loan over the period, difference and %, with a total.
- **Accounts**: today's balance per account (owners or share, date of the last balance in orange when old, "Blocked
  until" badge), total, zero accounts hidden, breakdown, daily history as stacked areas (1 year, 3 years, 5 years,
  all). Tabs per account type and owner filter.
- **Assets**: today's value per type ("All") or per asset (quantity, last price and its date, owners), invested
  amount (average cost) and unrealized gain, total, breakdown, daily history (quantity of the day × last price). Tabs
  per type and owner filter.
- **Loans** (tracking): outstanding principal, monthly payments and end of the last loan, with an owner filter
  (shares). List with progress (months paid / term). Loan page: characteristics, progress (already repaid,
  remaining, total interest and cost), outstanding principal chart, recorded payments compared with the schedule,
  amortization table with a "Paid" column.
- **All transactions**: instant search on the label (case and accents ignored), filters for owner, account, dates,
  amounts (signed) and category; summary (count, in, out, balance); sort by column; multiple selection (click,
  cmd-click, shift-click) to change the category of a batch; double-click: transaction detail (raw label, import,
  holiday, loan payment, fingerprint) with category change and "Similar transactions".
- **Holidays**: list of trips (year filter, accent-insensitive title search, sort by date or title; past trips
  dimmed) with duration, spent, budget, progress bar and difference, total. Spending from **all accounts** dated
  within the trip is picked up automatically, except fixed charges, income and transfers. **Trip page**: spent,
  budget and remaining, bar (red above 100 %); included transactions with "Exclude" (automatic) or "Remove"
  (added); breakdown by category; collapsible excluded list with "Restore"; search for a transaction outside the
  period to "Add" it. Form in a side panel (optional owner, title, dates, description, budget); deletion with
  confirmation (the transactions stay).
- **Fixed charges**: monthly calendar (Monday first, ← / → to change month) of the transactions in the chosen
  categories (by default those marked "fixed charges"): bank, amount, label and **total since January 1st** of the
  debits with the same normalized label ("PRLV EDF 13/03" and "PRLV EDF 13/04" form one series). Owner (shares) and
  account filters; categories as removable tags, shortcuts Fixed charges / All / None, selection remembered.
  Clicking a transaction opens its detail panel. Summary by category: month, previous month, year to date, totals.
- **Cash flow**: one month of cash (← / → to change month), owner filter. In, out and difference; Sankey income →
  Budget → spending (+ Savings or Deficit), a category present on both sides being netted. Next to it, a toggle
  panel: list of categories, or fixed and other spending as donuts. Spending per day (cells colored by level),
  budget targets with a progress bar. Clicking a category, a donut slice or a day lists its transactions in a table,
  where the category can be changed. Clicking a Sankey flow does the same; the "expand" button opens it full size.
  "Spending per day" and "Budget targets" collapse with a click on their title. Coming back to Cash flow shows the
  last month displayed (at launch: the last month with transactions).
- **Import** (Transactions): CSV, **OFX** (and QFX) and **QIF** statements in the chosen folder (Settings › Statement
  import), read in the background with their bank and format detected (OFX and QIF are recognized from their
  content, no format to describe); a file already imported (same content, even renamed) is no longer offered.
  "Import a file…" or drop a file on the page for a file outside the folder. Unknown CSV format: create the format
  with the wizard, file preloaded.
  - **OFX / QIF**: choice of statement when the file holds several (one per account); account preselected from the
    OFX statement's account number (contained in the IBAN), otherwise the last one used for this statement; period
    and balance of the OFX statement (recorded at its date); the bank identifier of each OFX transaction is kept: a
    transaction already imported is recognized even if its label changed; label rebuilt when the bank splits it
    over two fields; QIF: day/month order guessed from the dates, user's choice when both are possible; the file's
    category is suggested if a category has that name; split transactions imported with their total. Investment
    statements are reported and skipped.
  - **Preview**: bank, format and account (the last account used with this format is preselected); lines read, new,
    already present (duplicates counted one by one: two identical transactions in the file and one in the database
    → only one is imported), skipped with their reason; **probable duplicates** (the account already has a
    transaction on the same date with the same amount, but another label, for example after a format change): shown
    separately with the existing label, unchecked; in, out, delta; balances ("Latest only" when the balance is the
    same on every line, as with Boursobank, otherwise one per day, the end-of-day one).
  - Category suggested by rules or history: only **sure** suggestions are prefilled, the others show with
    `Use "category"`; editable line by line; checkbox to leave a line out; quick rule creation (click a label), which
    recomputes the suggestions of the untouched lines.
  - Import in a single write (batch, transactions, balances; a balance already present on the same date is kept),
    optional move into the `importés/` sub-folder.
  - **Already imported**: list of imports; "Undo the import" (imports made by Paraige) deletes its transactions and
    balances: the database returns exactly to its previous state.
- **Categorization** (Transactions):
  - **To categorize**: uncategorized transactions, grouped by label (or one by one). Paraige **suggests** a category
    when a rule applies, or when identical or similar labels were already categorized (97–99 % accurate on the
    history). Nothing is saved without confirmation: "Validate the sure proposals", validate the selection, or pick a
    category for the whole selection. Rule builder with live preview (transactions matched, already categorized,
    pattern too broad); "Create the rule and categorize". Rules suggested from frequent labels.
  - **Rules**: search, number of transactions per rule, edit, delete, "Test". The engine (exact, longest prefix,
    longest suffix, contains) behaves like the Kotlin one. A rule never changes a category chosen by hand.
  - "Create a rule…" from a transaction's detail.
- **Alerts** (Administration): what needs action, grouped by severity (errors, warnings, information; icon and
  color): held asset without a euro price this year, automatic price too old, price fetch failure, current account /
  savings account / card without a recent balance, uncategorized transactions (last 90 days), budget exceeded this
  month, statements waiting in the import folder. "Open" goes to the relevant page, "Ignore" moves the alert to
  "Ignored" ("Restore"). Badge with the number of warnings and errors in the sidebar, banner on Home. Settings ›
  Alerts: each type can be turned on or off, thresholds (old price after 3 / 7 / 14 / 30 days, balance after 30 /
  45 / 60 / 90 days). Recomputed on every data or settings change, and every hour (import folder re-read).
- **Administration**:
  - **Owners**: list (accounts, asset operations, loans), creation, renaming; deletion only if nothing depends on
    the owner (otherwise the reason is shown).
  - **Banks**: list, creation (French bank suggestions), editing; bank page with its accounts and its **CSV
    formats**: active / inactive (only active ones are used for detection), number of imports, edit, test a file
    (preview without saving anything), duplicate (inactive copy), export the JSON (clipboard), delete, import a
    pasted JSON.
    - **Format editor**: every rule without writing JSON (file reading, columns, date patterns, separators and
      signs, label cleanup and date in the label, filters, transformations, detection, balance), with a **live
      preview** on a sample file (chosen or dropped on the page): encoding, raw lines colored by role, lines read and
      lines skipped with their reason, format errors; "View JSON".
    - **5-step wizard** (file, columns, rules, filters, save): separator, header, column roles, date pattern and
      separators guessed from a statement, then corrected if needed.
  - **Accounts**: grouped by owner (a joint account appears under each owner with their share), closed accounts
    optional; full form (owners and shares, existing bank or a new one in the same write, type, IBAN with a warning,
    currency, rate, dates, lock-up). Account page: details, close / reopen, deletion if nothing depends on it, add a
    balance (warns if it replaces one), balance chart, history with multiple selection and cleanup of consecutive
    duplicates, last 100 transactions.
  - **Loans**: list, creation (borrowers and shares, existing or new lender, linked account, principal, rate, term,
    start), editing, deletion. Loan page: recorded payments (recorded, expected, ahead / on time / late), add and
    edit a payment (with linked transaction), "From the transactions…" (finds the linked account's debits matching
    the monthly payment and records them at once), "Record the missing installments", "Link to the debits" (links
    recorded payments without a transaction to the linked account's debit of the same amount, within 20 days, closest
    first: the Recap then counts their principal as savings).
  - **Assets**: grouped by type, owners and quantities, price source (⚠ in red if its last update failed), last
    price (in orange if older than 7 days for an automatic source), "Update prices" button. Creation (gold.fr
    catalogue for gold and silver, with the fine metal weight; ISIN for ETFs), choice of the price source, its code
    and a "Test" button. Asset page: source and result of the last update, "Update price", position (quantity,
    price, value, invested, gain) per owner or for everyone, value or price chart, buy and sell operations with
    shares (selling more than held is refused), manual prices (add, multiple deletion).
  - **Categories**: number of rules and transactions, budget, and four checkboxes saved on click: Fixed (fixed
    charges), Income, Internal transfer, Savings (savings and investments: not spending in the Recap). They replace
    the lists hard-coded in the Kotlin version (Cash flow, Recap, Holidays…). Creation, renaming, deletion or merge
    (transactions are reassigned). "Uncategorized" line with a link to categorize them.
  - **Budget targets**: monthly budget per category, spent this month and progress; creation (with the average
    spending of the last 12 months as a hint), editing, deletion.
- **Automatic prices**: at start-up then every 1 to 24 h (and on demand), the prices of held assets are fetched in
  the background, **missing days included** (if Paraige has not been opened for two weeks). One request per asset
  per day; a price entered by hand is never overwritten; an error does not block the other assets. Sources, chosen
  per asset:
  - **JustETF**: ETFs by ISIN, in euros, full history, no key;
  - **EODHD**: stocks, ETFs, funds and indices worldwide (`MC.PA`, `AAPL.US`…), converted to euros (ECB rates), free
    API key (20 requests per day);
  - **CoinGecko**: crypto, 365 days of history, optional key; the symbol (`BTC`) is enough;
  - **Spot × fine weight**: gold and silver, spot price (gold-api.com) × fine metal weight, no key;
  - **Lua scripts**: bundled **gold.fr** (gold and silver, purchase price including premium) and **Boursorama**
    (stocks). You can also write your own (the value of a watch, a car…) in `…/Paraige/scripts/`. A bundled script
    is customized in one click: its copy replaces the original. Scripts run in a Luau sandbox: no file access, 60 s
    and 20 requests at most. Functions: `http.get` / `http.post`, `json.decode` / `json.encode`, `html.select` /
    `html.select_all` / `html.attr` (CSS selectors), `num.parse` ("1 234,56 €"), `url.encode`, `log.info` /
    `log.warn`;
  - **External programs**: any program (Ruby, Python, shell, through a VPN…), declared in the settings. It receives
    the asset as JSON on its standard input and returns `{"price": "…"}` or
    `{"prices": [{"date": "…", "price": "…"}]}` on its standard output. Programs are stored in `local.json`, never in
    the database;
  - **Manual**.
- **Assistant (MCP)**: an assistant (local model through LM Studio or Ollama, or an online service such as Claude)
  can query Paraige in natural language through the `paraige-mcp` program, shipped next to the app (MCP server over
  stdio: no network port, database opened **read-only**, nothing is changed).
  - **Disabled by default**: Settings › Assistant (text explaining what is shared, "Totals only" checkbox that lets
    out neither labels nor transactions, configuration to copy for Claude Desktop or LM Studio, last access).
  - 15 tools built on the same calculations as the screens: `overview`, `list_owners`, `list_accounts`,
    `list_categories`, `cash_flow`, `recap`, `spending` (any period, by category and/or by month),
    `search_transactions` (50 at most, with a summary), `recurring_charges`, `account_history`, `assets`, `loans`,
    `budgets`, `holidays`, `alerts`.
  - `overview` separates money **available right away** from **locked** accounts (the account's "Blocked until"
    date: term deposit, retirement savings…), investments to sell and property: an assistant asked about a purchase
    does not count locked money.
  - Data reloaded as soon as Paraige has written; log in `logs/paraige-mcp.log`, never with amounts or labels.
  - Manual test: `paraige-mcp --db FILE`, then JSON-RPC messages on standard input.
- **First launch**: as long as there is no owner and no account, Home is a guided page in three steps (owner's first
  name; bank — clickable suggestions — name and type of the first account; "Import a CSV statement") that get ticked
  as they are done, with "Restore a backup…" for people who already used Paraige. As long as there are no
  transactions, Home keeps a "Your first transactions" box.
- **Logs**: in the terminal during development; in `logs/paraige.log` next to the database in production (or with
  `PARAIGE_LOG_FILE=1`), rotated to `.1` then `.2` above 5 MB. A crash leaves a trace there.
- **Backups** (Settings › Data): a full copy of the database every day, in `backups/` next to it (the last 7 / 14 /
  30 / 60 kept; backups made before an update, a restore or by hand are never deleted); "Back up now…" to any
  location; "Restore a backup…": file checked, confirmation, safety copy of the current database, then restart;
  list of the latest backups.
- **Encryption** (Settings › Data, optional): the database and its backups encrypted (SQLCipher, AES-256) with a
  random key, protected either by the computer's **keychain** (macOS Keychain, Windows Credential Manager, GNOME
  Keyring or KWallet on Linux: nothing to type, copies of the file are unreadable elsewhere) or by a **password**
  asked at start-up (unlock screen, "Lock" button; also protects the open session, but the MCP assistant can no
  longer read the database). A **recovery key** is shown when encryption is turned on (and on demand): it opens the
  database without the password or the keychain. Without it and without the password, the data is lost. Changing
  the password or the mode is instant; encrypting and decrypting happen at restart, the previous file being kept
  until the new one opens successfully. The `paraige.key` file next to the database describes the protection (never
  the key in clear). An encrypted database can no longer be opened with `sqlite3`.
- **Settings** page (`cmd-,`), with tabs on the left: **General** (language, collapsible sections), **Appearance**
  (themes, sidebar pages), **Asset prices**, **Import**, **Alerts**, **Data** (backups, encryption, location, file
  size), **About** (version, data and log folders). Contents: **prices** (automatic update and frequency, last
  update and assets in error, Lua scripts and external programs, EODHD and CoinGecko API keys with a link to create
  them, explanations and a "Test" button), pages shown in the sidebar, data location ("Show in Finder"), amount of
  data loaded and duration of the last load. Keys are stored in `local.json` next to the database (mode 0600, or
  `PARAIGE_LOCAL_CONFIG`), never in the database or in the logs. The secrets (API keys, Enable Banking private key)
  are sealed there with a random key kept in the system keyring (one entry, `me.grison.paraige` /
  `secrets-…`); without a keyring, or by choice (Settings › Data › Secret keys), they are in clear. Files of an
  earlier version are moved to the keyring at start.
- **Gallery** (debug builds only, `cmd-shift-g`): every UI component with fake data, in tabs, to check the light
  and dark themes.
- Shortcuts: `cmd-1` to `cmd-6` (Home, Cash flow, Recap, Accounts, Assets, Transactions), `cmd-[` (back), `cmd-,`
  (settings), `cmd-r` (reload data), `cmd-q` (quit); `ctrl-` instead of `cmd-` on Windows and Linux (`primary!`
  in `main.rs`).
- The application used to be called **Bonum**: at first launch, the folder `~/Library/Application Support/Bonum` is
  moved to `…/Paraige` and `bonum.db` renamed `paraige.db` (once).
- Data in a SQLite file (`~/Library/Application Support/Paraige/paraige.db`, or `PARAIGE_DB_PATH`), loaded into
  memory at start-up without blocking the interface. A backup is made before each schema migration
  (`…/Paraige/backups/`).

## Publishing a release

1. Bump `version` in `[workspace.package]` (`Cargo.toml`), and write what changed in `packaging/notes/X.Y.Z.md`
   (English first, then French in a `<details>` block, as `packaging/notes/0.3.0.md`).
2. Performance: synthetic database of one million transactions (see below) with a release build; note the timings.
3. `./build.sh`: fmt, clippy and tests, then the three packages in `dist/` (emptied each time):
   - `Paraige-X.Y.Z-macos-arm64.dmg`: `Paraige.app` (with `paraige-mcp` in `Contents/MacOS/`), ad hoc signed;
   - `Paraige-X.Y.Z-linux-x86_64.tar.gz`: `paraige`, `paraige-mcp`, `paraige.desktop`, `paraige.png`, `LICENSE`;
   - `Paraige-X.Y.Z-windows-x86_64.zip`: `paraige.exe`, `paraige-mcp.exe`, `LICENSE.txt`;
   - `SHA256SUMS`.

   `./build.sh linux windows` builds only some platforms (`mac`, `linux`, `windows`); `--skip-checks` skips fmt,
   clippy and tests.
4. "New user" test of each package, without `PARAIGE_DB_PATH`: first launch, statement import, backup then
   restore, encryption, light and dark themes.
5. `./release.sh`: publishes `dist/` as a GitHub release (tag `vX.Y.Z`), after confirmation.

**Publishing on GitHub** (`release.sh`, with [gh](https://cli.github.com), logged in with `gh auth login`):

```sh
./release.sh --dry-run                    # checks and prints, publishes nothing
./release.sh --notes whats-new.md         # what changed from another file than packaging/notes/X.Y.Z.md
./release.sh --draft                      # draft, to publish later on github.com
```

- Repository `paraige/paraige` by default (`--repo OWNER/NAME` for another one). Tag `vX.Y.Z` from `Cargo.toml`,
  title "Paraige X.Y.Z", the four files of `dist/` attached.
- Release notes: what changed, from `packaging/notes/X.Y.Z.md` for the version of `Cargo.toml` (or the `--notes`
  file; without either, a warning), then `packaging/release-notes.md` (installation, in English and French;
  `{{VERSION}}` is replaced). Release notes are in English first, French below in a `<details>` block.
- Before publishing, the script checks:
  - the version's packages and `SHA256SUMS`;
  - that the repository has at least one commit (the tag must be put somewhere);
  - that no release exists yet for this tag: it never replaces one.
- If `paraige-rs` is the git repository pushed to GitHub, the tree must be clean and the commit already pushed: the
  tag is put on it. Otherwise, it is put on the repository's default branch.
- Private repository: only people with access can download. The script points it out.
- `--prerelease` marks a pre-release; `--yes` skips the confirmation question.

**Requirements** (once, on the Mac that builds):

```sh
brew install rustup zig mingw-w64
cargo install cargo-packager cargo-zigbuild --locked
```

The Rust targets (`x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu`) are added by the script.

**How it works**
- **macOS**: `cargo packager --formats app` (configuration: `[package.metadata.packager]` in
  `crates/app/Cargo.toml`, icon `crates/app/assets/icon/icon.icns`, made from `icon.png` with `sips` +
  `iconutil`), ad hoc signature (`codesign -s -`), then `hdiutil` for the `.dmg` with a link to Applications.
  To distribute without a warning: a "Developer ID Application" certificate (paid Apple Developer account),
  `codesign --force --deep --options runtime -s "Developer ID Application: …" Paraige.app`, then notarization
  `xcrun notarytool submit … --wait` and `xcrun stapler staple …`.
- **Linux and Windows**: built from the Mac with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)
  (zig is the C compiler and linker).
  - Linux: targets glibc 2.31 (`x86_64-unknown-linux-gnu.2.31`). GPUI links to three X11 libraries; the linker
    needs a copy of them: the script takes those from the Ubuntu 20.04 packages, checked against their SHA-256 (from
    Ubuntu's official index), kept in `target/linux-sysroot/`. fontconfig and Wayland are loaded at run time
    (`RUST_FONTCONFIG_DLOPEN=1`). The Linux keychain goes through zbus (pure Rust, no libdbus).
  - Windows: GNU target (`x86_64-pc-windows-gnu`) rather than MSVC, because OpenSSL (used by SQLCipher for
    encryption) does not build for MSVC from a Mac (`nmake.exe` required). `windres` (mingw-w64) embeds GPUI's
    Windows manifest. The DirectX shaders are compiled when the app starts: see
    `vendor/gpui-pre-windows/PARAIGE_PATCH.md`. Only system DLLs are needed.
- The Linux and Windows builds have not been tried on a real machine yet.

## Synthetic test database

```sh
cargo run -p paraige-store --release --example synthetic -- --tx 1000000 --years 20 --out /tmp/paraige-1m.db
PARAIGE_DB_PATH=/tmp/paraige-1m.db cargo run -p paraige --release
```

Entirely fictional data. Running the command again on an existing file only measures the load time.
`PARAIGE_NO_FETCH=1` turns off the automatic price update and the check for a new version (screenshots, tests).
`PARAIGE_NO_KEYRING=1` keeps the secrets of `local.json` out of the system keyring (synthetic data; set by
`tools/screenshot.sh`). On macOS, a debug build reading the keyring after a rebuild asks for access again
("Always Allow"): its signature changed.

## Demo database

```sh
cargo run -p paraige-store --example demo -- --out /tmp/paraige-demo.db
```

With `--password SECRET`, the database is encrypted in password mode (recovery key printed), to try the unlock
screen; the system keychain is not used.

A **fictional** household (Camille and Thomas) over three years, with readable labels: current and joint accounts,
savings accounts, life insurance, ETFs, crypto, gold, silver, a flat, a mortgage with its payments, budgets,
holidays, a few recent transactions to categorize. Used for the website screenshots
([paraige.github.io](https://paraige.github.io)) and demos; everything in it is made up.

## Checking a page with a screenshot (development)

```sh
tools/screenshot.sh gallery:charts dark /tmp/charts.png /tmp/paraige-100k.db 4
```

Pages: `home`, `cashflow[:YYYY-MM]`, `recap[:YYYY|all]`, `holdings[:YYYY|all]`, `owners`, `banks`, `bank:ID`,
`admin-accounts`, `account:ID`, `categories`, `budgets`, `admin-assets`, `asset:ID`, `loans`, `loan:ID`,
`admin-loans`, `admin-loan:ID`, `accounts`, `assets[:TYPE]`, `transactions`, `settings`,
`gallery[:table|charts|forms]`.

`CLICKS="937,294 303,606 t:Lea" tools/screenshot.sh …` first clicks at these points of the window (in points, from
its top-left corner) and types `t:…` into the focused field (macOS "Accessibility" permission for the terminal). To
test a write, use a **copy** of the synthetic database.

The script opens the debug build on a page (`PARAIGE_START_PAGE`), applies the theme in the given database (a
**synthetic** one, never the real one) and captures the window. It needs the macOS "Screen Recording" permission
for the terminal; the window must stay in front.

## Locally patched dependencies

Two modified copies of third-party crates, wired in through `[patch.crates-io]` in `Cargo.toml`:

- `vendor/gpui-pre-windows` (gpui-pre-windows 0.3.15): DirectX shaders compiled at start-up, so that the Windows
  version can be built from a Mac. Details: `vendor/gpui-pre-windows/PARAIGE_PATCH.md`.
- `vendor/gpui-component` (gpui-component 0.12.0), with two changes: a one-line fix (Sankey links drawn at the
  wrong place) and clicks on the Sankey nodes and ribbons (`SankeyChart::on_click`). Details, and what to do when
  updating: `vendor/gpui-component/PARAIGE_PATCH.md`.

## License

Paraige is distributed under the [MIT](../LICENSE) license. The modified copies in `vendor/` keep their original
license (Apache-2.0, `LICENSE-APACHE` files).
