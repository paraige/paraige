//! Import › one file (RUST/21-import.md): bank, format, account; the new rows with their
//! proposed category; quick rule; import in one write. OFX and QIF statements
//! (RUST/28-import-ofx-qif.md) need no format: the statement and the account are chosen.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Div, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use paraige_core::Money;
use paraige_core::categorize::{Proposal, Reason, normalize};
use paraige_core::csv_import::{
    BalanceMode, CompiledFormat, ParseOutput, decode, detect_format, parse_text,
};
use paraige_core::dates;
use paraige_core::ids::{AccountId, BankId, CategoryId, CsvFormatRowId};
use paraige_core::import::{
    ImportPlan, already_imported, balance_gap, file_sha1, plan_import, plan_statement,
};
use paraige_core::model::{
    AccountType, BalancePoint, BalanceSource, ImportBatch, MatchType, NewImportBatch, NewTx,
};
use paraige_core::settings::Locale;
use paraige_core::snapshot::Snapshot;
use paraige_core::statement::{self, DateOrder, Statement, StatementFile, StatementKind};

use super::csv_format::skipped_list;
use super::import::enabled_formats;
use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::text_input;
use crate::ui::forms::{self, Choice, ChoiceSelect};
use crate::ui::values::{self, BadgeKind};
use crate::ui::{feedback, filters, layout};

/// The file, read once.
struct LoadedFile {
    name: String,
    text: Arc<String>,
    encoding: &'static str,
    sha1: String,
    bytes: Vec<u8>,
    /// An OFX or QIF statement rather than a CSV file.
    statement: Option<StatementKind>,
}

impl LoadedFile {
    fn read(path: &Path) -> anyhow::Result<LoadedFile> {
        let bytes = std::fs::read(path)?;
        let (text, encoding) = decode(&bytes);
        Ok(LoadedFile {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            text: Arc::new(text),
            encoding,
            sha1: file_sha1(&bytes),
            statement: statement::detect(&bytes),
            bytes,
        })
    }
}

/// What the user chose for a new row.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RowChoice {
    include: bool,
    category: Option<CategoryId>,
    /// Chosen by hand: kept when the proposals are computed again (after a quick rule).
    manual: bool,
}

type Formats = Vec<(CsvFormatRowId, BankId, Arc<CompiledFormat>)>;

pub struct ImportPreviewPage {
    path: PathBuf,
    file: Result<LoadedFile, String>,
    formats: Formats,
    bank_id: Option<BankId>,
    format_row: Option<CsvFormatRowId>,
    account_id: Option<AccountId>,
    bank_select: ChoiceSelect,
    format_select: ChoiceSelect,
    account_select: ChoiceSelect,
    output: Option<Arc<ParseOutput>>,
    /// OFX / QIF: the statements of the file, the one imported, the order of day and month
    /// chosen for a QIF whose dates allow both.
    statements: Option<Arc<StatementFile>>,
    statement_error: Option<String>,
    statement_index: usize,
    date_order: Option<DateOrder>,
    statement_select: ChoiceSelect,
    plan: Option<ImportPlan>,
    planning: bool,
    plan_requests: u64,
    /// One per candidate of the plan.
    choices: Vec<RowChoice>,
    /// One per candidate (`None` for duplicates); rebuilt in `render` when `selects_dirty`.
    category_selects: Vec<Option<ChoiceSelect>>,
    selects_dirty: bool,
    rule_pattern: Entity<InputState>,
    rule_type: MatchType,
    rule_category: ChoiceSelect,
    rule_error: Option<SharedString>,
    show_duplicates: bool,
    show_skipped: bool,
    key: ViewKey,
    _subscriptions: Vec<Subscription>,
    /// Statement, bank, format and account selects: replaced by `rebuild_selects`.
    _select_subscriptions: Vec<Subscription>,
    /// Category select of each row: replaced by `rebuild_category_selects`. Kept apart, so that
    /// rebuilding the rows never drops the account subscription (0.3.0: the account chosen by
    /// hand was not taken, "Choose the account" stayed).
    _row_subscriptions: Vec<Subscription>,
    /// Current balance typed by hand, when neither the file nor the account has one: saved
    /// with the import (manual balance, today), so the account and the net worth are not empty.
    current_balance: Entity<InputState>,
    current_balance_error: Option<SharedString>,
}

fn bank_choices(s: &Snapshot) -> Vec<Choice> {
    let mut banks: Vec<&paraige_core::model::Bank> = s.banks.iter().collect();
    banks.sort_by_key(|bank| paraige_core::text::search_key(&bank.name));
    banks
        .into_iter()
        .map(|bank| Choice::new(bank.name.clone(), Some(bank.id)))
        .collect()
}

fn format_choices(formats: &Formats, bank: Option<BankId>) -> Vec<Choice> {
    formats
        .iter()
        .filter(|(_, b, _)| Some(*b) == bank)
        .map(|(id, _, format)| Choice::new(format.format.id.clone(), Some(*id)))
        .collect()
}

/// The open accounts of the bank ("name (owners)"); every open account for `None`.
fn account_choices(s: &Snapshot, bank: Option<BankId>, cx: &App) -> Vec<Choice> {
    let today = paraige_core::dates::today();
    let locale = crate::ui::locale(cx);
    let choice = |account: &paraige_core::model::Account, with_bank: bool| {
        let name = if with_bank {
            s.account_label(account.id)
        } else {
            account.name.clone()
        };
        Choice::new(
            format!(
                "{name} ({})",
                forms::owners_label(s, &account.owners, locale)
            ),
            Some(account.id),
        )
    };
    let open = || {
        s.accounts
            .iter()
            .filter(|account| account.is_open_at(today))
    };
    let Some(bank) = bank else {
        return open().map(|account| choice(account, false)).collect();
    };
    // The bank's accounts first, then every other open account (named with its bank): an
    // account without bank, or recorded under another bank, can still receive the file.
    open()
        .filter(|account| account.bank_id == Some(bank))
        .map(|account| choice(account, false))
        .chain(
            open()
                .filter(|account| account.bank_id != Some(bank))
                .map(|account| choice(account, true)),
        )
        .collect()
}

/// Open accounts of `bank`: the one preselected when it is alone.
fn bank_account_ids(s: &Snapshot, bank: Option<BankId>) -> Vec<AccountId> {
    let today = paraige_core::dates::today();
    s.accounts
        .iter()
        .filter(|account| account.is_open_at(today))
        .filter(|account| bank.is_some() && account.bank_id == bank)
        .map(|account| account.id)
        .collect()
}

/// Letters and digits only, upper-case: "FR76 9999 …" → "FR769999…".
fn alphanumeric(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// "…5678": the end of an account number, enough to recognize it.
fn masked(number: &str) -> String {
    let chars: Vec<char> = number.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    format!("…{tail}")
}

/// "Compte …5678 · 52 mouvements", "Livret A · 3 mouvements".
fn statement_label(statement: &Statement) -> String {
    let account = match (&statement.account_number, &statement.account_name) {
        (Some(number), _) => {
            rust_i18n::t!("import.statement_account", number = masked(number)).into_owned()
        }
        (None, Some(name)) => name.clone(),
        (None, None) => tr("import.statement").to_string(),
    };
    let count = rust_i18n::t!("import.statement_rows", count = statement.output.rows.len());
    format!("{account} · {count}")
}

/// Kotlin-style rule badge: "=exact", "^prefix", "suffix$", "*contains*".
fn rule_badge(pattern: &str, match_type: MatchType) -> String {
    match match_type {
        MatchType::Exact => format!("={pattern}"),
        MatchType::Prefix => format!("^{pattern}"),
        MatchType::Suffix => format!("{pattern}$"),
        MatchType::Contains => format!("*{pattern}*"),
    }
}

fn proposal_badge(s: &Snapshot, proposal: &Proposal) -> (String, BadgeKind) {
    let text = match &proposal.reason {
        Reason::Rule { rule_id } => s
            .rules
            .iter()
            .find(|rule| rule.id == *rule_id)
            .map(|rule| rule_badge(&rule.pattern, rule.match_type))
            .unwrap_or_else(|| tr("categorization.reason_rule").to_string()),
        Reason::FromFile => tr("categorization.reason_file").to_string(),
        Reason::SameLabel { count, total } => {
            rust_i18n::t!("categorization.reason_same", count = count, total = total).into_owned()
        }
        Reason::Similar {
            words,
            count,
            total,
        } => rust_i18n::t!(
            "categorization.reason_similar",
            count = count,
            total = total,
            words = words
        )
        .into_owned(),
    };
    let kind = if proposal.sure {
        BadgeKind::Success
    } else {
        BadgeKind::Info
    };
    (text, kind)
}

impl ImportPreviewPage {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let snapshot = app_state::data(cx).snapshot.clone();
        let formats = enabled_formats(&snapshot);
        let file = LoadedFile::read(&path).map_err(|error| format!("{error:#}"));
        let rule_pattern = text_input("", "", window, cx);
        let current_balance = text_input(
            "",
            paraige_core::format::amount_example(crate::ui::locale(cx)),
            window,
            cx,
        );
        let balance_subscription = cx.subscribe(
            &current_balance,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.current_balance_error = None;
                    cx.notify();
                }
            },
        );
        let rule_category =
            forms::choice_select(forms::category_choices(&snapshot), None, window, cx);
        let mut empty = || forms::choice_select(Vec::new(), None, window, cx);
        let (bank_select, format_select, account_select, statement_select) =
            (empty(), empty(), empty(), empty());
        let mut page = ImportPreviewPage {
            path,
            file,
            formats,
            bank_id: None,
            format_row: None,
            account_id: None,
            bank_select,
            format_select,
            account_select,
            output: None,
            statements: None,
            statement_error: None,
            statement_index: 0,
            date_order: None,
            statement_select,
            plan: None,
            planning: false,
            plan_requests: 0,
            choices: Vec::new(),
            category_selects: Vec::new(),
            selects_dirty: false,
            rule_pattern,
            rule_type: MatchType::Contains,
            rule_category,
            rule_error: None,
            show_duplicates: false,
            show_skipped: false,
            key: app_state::view_key(cx),
            _subscriptions: vec![cx.observe_global_in::<AppData>(
                window,
                |this: &mut Self, window, cx| {
                    // New snapshot (quick rule, new format…): proposals computed again.
                    if app_state::view_key(cx) != this.key {
                        this.key = app_state::view_key(cx);
                        this.formats = enabled_formats(&app_state::data(cx).snapshot);
                        // Nothing chosen yet (the data was still loading): detect again.
                        if this.format_row.is_none() && !this.is_statement() {
                            this.detect(cx);
                        }
                        this.rebuild_selects(window, cx);
                        this.parse(cx);
                    }
                    cx.notify();
                },
            )],
            _select_subscriptions: Vec::new(),
            _row_subscriptions: vec![balance_subscription],
            current_balance,
            current_balance_error: None,
        };
        page.detect(cx);
        page.rebuild_selects(window, cx);
        page.parse(cx);
        page
    }

    fn is_statement(&self) -> bool {
        self.file
            .as_ref()
            .is_ok_and(|file| file.statement.is_some())
    }

    /// The statement being imported (OFX / QIF).
    fn current_statement(&self) -> Option<&Statement> {
        self.statements
            .as_ref()
            .and_then(|file| file.statements.get(self.statement_index))
    }

    /// Reads the OFX / QIF statements (again, after a change of the order of day and month).
    fn read_statements(&mut self, cx: &App) {
        let Ok(file) = &self.file else {
            return;
        };
        // QIF dates that allow both orders: the usual one of the interface language.
        let fallback = match crate::ui::locale(cx) {
            Locale::Fr => DateOrder::DayMonth,
            Locale::En => DateOrder::MonthDay,
        };
        match statement::parse(&file.bytes, self.date_order, fallback) {
            Ok(statements) => {
                self.statement_index = self
                    .statement_index
                    .min(statements.statements.len().saturating_sub(1));
                self.statements = Some(Arc::new(statements));
                self.statement_error = None;
            }
            Err(error) => {
                self.statements = None;
                self.statement_error = Some(error);
            }
        }
    }

    /// Key of the account remembered for this statement: "OFX:<number>", "QIF:<name>", or the
    /// kind alone.
    fn statement_key(&self) -> Option<String> {
        let kind = self.file.as_ref().ok()?.statement?;
        let statement = self.current_statement();
        let id = statement.and_then(|s| s.account_number.as_ref().or(s.account_name.as_ref()));
        Some(match id {
            Some(id) => format!("{}:{id}", kind.label()),
            None => kind.label().to_string(),
        })
    }

    /// OFX: the open account whose IBAN contains the statement's account number.
    fn recognized_account(&self, cx: &App) -> Option<AccountId> {
        let number = alphanumeric(self.current_statement()?.account_number.as_deref()?);
        if number.len() < 5 {
            return None;
        }
        let today = paraige_core::dates::today();
        app_state::data(cx)
            .snapshot
            .accounts
            .iter()
            .filter(|account| account.is_open_at(today))
            .find(|account| {
                account
                    .iban
                    .as_deref()
                    .is_some_and(|iban| alphanumeric(iban).contains(&number))
            })
            .map(|account| account.id)
    }

    /// Format detected among every enabled format, its bank, the account to preselect.
    fn detect(&mut self, cx: &App) {
        if self.is_statement() {
            self.read_statements(cx);
            self.account_id = self.preselected_account(cx);
            return;
        }
        let Ok(file) = &self.file else {
            return;
        };
        let candidates: Vec<(CsvFormatRowId, &CompiledFormat)> = self
            .formats
            .iter()
            .map(|(id, _, format)| (*id, format.as_ref()))
            .collect();
        self.format_row = detect_format(&file.bytes, &candidates).best;
        self.bank_id = self
            .format_row
            .and_then(|row| {
                self.formats
                    .iter()
                    .find(|(id, _, _)| *id == row)
                    .map(|(_, bank, _)| *bank)
            })
            // Unknown file, a single bank: it is the one (its format is still to create).
            .or_else(|| match app_state::data(cx).snapshot.banks.as_slice() {
                [only] => Some(only.id),
                _ => None,
            });
        self.account_id = self.preselected_account(cx);
    }

    /// The account used last time with the format, or the only account of the bank. For a
    /// statement: the account recognized by its number, or the one used last time.
    fn preselected_account(&self, cx: &App) -> Option<AccountId> {
        let snapshot = &app_state::data(cx).snapshot;
        if self.is_statement() {
            let accounts = account_choices(snapshot, None, cx);
            return self.recognized_account(cx).or_else(|| {
                let key = self.statement_key()?;
                app_state::settings(cx)
                    .import_last_account
                    .get(&key)
                    .copied()
                    .filter(|id| accounts.iter().any(|choice| choice.value == Some(*id)))
            });
        }
        let accounts = account_choices(snapshot, self.bank_id, cx);
        let format_id = self.compiled().map(|format| format.format.id.clone());
        let remembered = format_id
            .and_then(|id| {
                app_state::settings(cx)
                    .import_last_account
                    .get(&id)
                    .copied()
            })
            .filter(|id| accounts.iter().any(|choice| choice.value == Some(*id)));
        remembered.or(match bank_account_ids(snapshot, self.bank_id).as_slice() {
            [only] => Some(*only),
            _ => None,
        })
    }

    fn compiled(&self) -> Option<&Arc<CompiledFormat>> {
        let row = self.format_row?;
        self.formats
            .iter()
            .find(|(id, _, _)| *id == row)
            .map(|(_, _, format)| format)
    }

    /// Bank, format and account selects, from the current choices.
    fn rebuild_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        // The quick rule's categories follow the data too (loaded after the page was opened,
        // a category created meanwhile); the chosen one is kept.
        let rule_category = forms::selected_value(&self.rule_category, cx);
        self.rule_category = forms::choice_select(
            forms::category_choices(&snapshot),
            rule_category,
            window,
            cx,
        );
        self.bank_select =
            forms::choice_select(bank_choices(&snapshot), Some(self.bank_id), window, cx);
        self.format_select = forms::choice_select(
            format_choices(&self.formats, self.bank_id),
            Some(self.format_row),
            window,
            cx,
        );
        let bank = if self.is_statement() {
            None
        } else {
            self.bank_id
        };
        self.account_select = forms::choice_select(
            account_choices(&snapshot, bank, cx),
            Some(self.account_id),
            window,
            cx,
        );
        let statement_choices: Vec<Choice> = self
            .statements
            .iter()
            .flat_map(|file| file.statements.iter())
            .enumerate()
            .map(|(index, statement)| Choice::new(statement_label(statement), Some(index as i64)))
            .collect();
        self.statement_select = forms::choice_select(
            statement_choices,
            Some(Some(self.statement_index as i64)),
            window,
            cx,
        );
        self._select_subscriptions = vec![
            cx.subscribe_in(
                &self.statement_select,
                window,
                |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(Some(index))) = event {
                        this.statement_index = *index as usize;
                        this.account_id = this.preselected_account(cx);
                        this.rebuild_selects(window, cx);
                        this.parse(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.bank_select,
                window,
                |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(bank)) = event {
                        this.set_bank(*bank, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.format_select,
                window,
                |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(format)) = event {
                        this.format_row = *format;
                        this.account_id = this.preselected_account(cx).or(this.account_id);
                        this.rebuild_selects(window, cx);
                        this.parse(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.account_select,
                window,
                |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                    if let SelectEvent::Confirm(Some(account)) = event {
                        this.account_id = *account;
                        this.plan_again(cx);
                    }
                },
            ),
        ];
    }

    fn set_bank(&mut self, bank: Option<BankId>, window: &mut Window, cx: &mut Context<Self>) {
        self.bank_id = bank;
        // The bank's format that reads the file, otherwise its first format.
        let bank_formats: Vec<(CsvFormatRowId, &CompiledFormat)> = self
            .formats
            .iter()
            .filter(|(_, b, _)| Some(*b) == bank)
            .map(|(id, _, format)| (*id, format.as_ref()))
            .collect();
        self.format_row = self
            .file
            .as_ref()
            .ok()
            .and_then(|file| detect_format(&file.bytes, &bank_formats).best)
            .or(bank_formats.first().map(|(id, _)| *id));
        self.account_id = self.preselected_account(cx);
        self.rebuild_selects(window, cx);
        self.parse(cx);
    }

    /// Reads the file with the chosen format, then plans.
    fn parse(&mut self, cx: &mut Context<Self>) {
        if self.is_statement() {
            self.output = self
                .current_statement()
                .map(|statement| Arc::new(statement.output.clone()));
            self.plan_again(cx);
            return;
        }
        self.output = match (&self.file, self.compiled()) {
            (Ok(file), Some(format)) => {
                Some(Arc::new(parse_text(&file.text, file.encoding, format)))
            }
            _ => None,
        };
        self.plan_again(cx);
    }

    /// Plans in the background (history of labels, duplicates): keeps the hand-made choices.
    fn plan_again(&mut self, cx: &mut Context<Self>) {
        let Some(output) = self.output.clone() else {
            self.plan = None;
            self.choices.clear();
            self.selects_dirty = true;
            cx.notify();
            return;
        };
        let mode = self
            .compiled()
            .map(|format| format.format.balance_mode)
            .unwrap_or(BalanceMode::Auto);
        // Without account, no duplicate can be found (account 0 does not exist).
        let account = self.account_id.unwrap_or(0);
        let snapshot = app_state::data(cx).snapshot.clone();
        self.planning = true;
        self.plan_requests += 1;
        let request = self.plan_requests;
        let statement = self.current_statement().cloned();
        let task = cx.background_executor().spawn(async move {
            match statement {
                Some(statement) => plan_statement(&snapshot, account, &statement),
                None => plan_import(&snapshot, account, &output, mode),
            }
        });
        cx.spawn(async move |this, cx| {
            let plan = task.await;
            let _ = this.update(cx, |this, cx| {
                if request == this.plan_requests {
                    this.set_plan(plan);
                    this.planning = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn set_plan(&mut self, plan: ImportPlan) {
        // Same rows as before (same file and format): hand-made choices are kept.
        let same_rows = self.plan.as_ref().is_some_and(|old| {
            old.candidates.len() == plan.candidates.len()
                && old
                    .candidates
                    .iter()
                    .zip(&plan.candidates)
                    .all(|(a, b)| a.row == b.row)
        });
        let previous = std::mem::take(&mut self.choices);
        self.choices = plan
            .candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| {
                let kept = previous.get(index).filter(|_| same_rows);
                match kept {
                    Some(choice) if choice.manual => *choice,
                    _ => RowChoice {
                        // Probable duplicates are left out until the user ticks them.
                        include: kept
                            .map_or(candidate.probable_duplicate_of.is_none(), |c| c.include)
                            && !candidate.duplicate,
                        // Only sure proposals are filled in; the others are offered
                        // ("Utiliser") but must be accepted.
                        category: candidate
                            .proposal
                            .as_ref()
                            .filter(|p| p.sure)
                            .map(|p| p.category_id),
                        manual: false,
                    },
                }
            })
            .collect();
        self.plan = Some(plan);
        self.selects_dirty = true;
    }

    /// One category select per new row.
    fn rebuild_category_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selects_dirty = false;
        let Some(plan) = &self.plan else {
            self.category_selects.clear();
            return;
        };
        let choices = forms::category_choices(&app_state::data(cx).snapshot);
        let mut selects = Vec::with_capacity(plan.candidates.len());
        let mut subscriptions = Vec::new();
        for (index, candidate) in plan.candidates.iter().enumerate() {
            if candidate.duplicate {
                selects.push(None);
                continue;
            }
            let current = self.choices.get(index).and_then(|choice| choice.category);
            let select = forms::choice_select(choices.clone(), Some(current), window, cx);
            subscriptions.push(cx.subscribe_in(
                &select,
                window,
                move |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                    if let SelectEvent::Confirm(Some(category)) = event
                        && let Some(choice) = this.choices.get_mut(index)
                    {
                        choice.category = *category;
                        choice.manual = true;
                        cx.notify();
                    }
                },
            ));
            selects.push(Some(select));
        }
        self.category_selects = selects;
        self._row_subscriptions = subscriptions;
    }

    fn create_rule(&mut self, cx: &mut Context<Self>) {
        let pattern = normalize(&self.rule_pattern.read(cx).value());
        if pattern.len() < 2 {
            self.rule_error = Some(tr("categorization.error.pattern"));
            cx.notify();
            return;
        }
        let Some(Some(category_id)) = forms::selected_value(&self.rule_category, cx) else {
            self.rule_error = Some(tr("categorization.error.category"));
            cx.notify();
            return;
        };
        self.rule_error = None;
        let match_type = self.rule_type;
        let shown = pattern.clone();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| paraige_store::rules::save(conn, category_id, &pattern, match_type))
            },
            move |saved, cx| match saved {
                paraige_store::rules::RuleSaved::Created(_) => {
                    feedback::notify_success(cx, tr("import.rule_created"))
                }
                other => crate::pages::categorization::notify_existing_rule(
                    cx,
                    other,
                    &shown,
                    category_id,
                ),
            },
        );
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(account_id), Ok(file)) = (&self.plan, self.account_id, &self.file)
        else {
            return;
        };
        // Source and format of the batch; key of the account remembered for next time.
        let (source, format_id, remember_key) = match file.statement {
            Some(kind) => {
                let version = self.statements.as_ref().and_then(|f| f.version.clone());
                let format = match version {
                    Some(version) => format!("{} {version}", kind.label()),
                    None => kind.label().to_string(),
                };
                let key = self
                    .statement_key()
                    .unwrap_or_else(|| kind.label().to_string());
                (kind.code(), format, key)
            }
            None => {
                let Some(format) = self.compiled() else {
                    return;
                };
                ("csv", format.format.id.clone(), format.format.id.clone())
            }
        };
        let txs: Vec<NewTx> = plan
            .candidates
            .iter()
            .zip(&self.choices)
            .filter(|(candidate, choice)| !candidate.duplicate && choice.include)
            .map(|(candidate, choice)| NewTx {
                account_id,
                booking_date: candidate.row.booking_date,
                value_date: candidate.row.value_date,
                amount: candidate.row.amount,
                currency: candidate.row.currency.clone(),
                category_id: choice.category,
                description: candidate.row.description.clone(),
                raw_description: candidate.row.raw_description.clone(),
                external_id: candidate.row.external_id.clone(),
                fingerprint: candidate.fingerprint.clone(),
                import_batch_id: None,
            })
            .collect();
        let batch = NewImportBatch {
            source: source.to_string(),
            format_id: Some(format_id),
            file_name: Some(file.name.clone()),
            file_sha1: Some(file.sha1.clone()),
            account_id: Some(account_id),
            tx_count: 0,
        };
        let balances = plan.balance_points.clone();
        // The current balance typed by hand (only offered when the file has none).
        let typed = self.current_balance.read(cx).value().trim().to_string();
        let current_balance = if balances.is_empty() && !typed.is_empty() {
            match Money::parse_user_input(&typed) {
                Ok(amount) => Some(BalancePoint {
                    account_id,
                    date: dates::today(),
                    amount,
                    source: BalanceSource::Manual,
                    import_batch_id: None,
                }),
                Err(error) => {
                    self.current_balance_error = Some(tr(error.i18n_key()));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let path = self.path.clone();
        app_state::run_write_then(
            cx,
            tr("import.failed"),
            move |db| {
                db.write(|conn| {
                    let done =
                        paraige_store::imports::commit_import(conn, &batch, &txs, &balances)?;
                    if let Some(point) = &current_balance {
                        paraige_store::balances::upsert(conn, point)?;
                    }
                    Ok(done)
                })
            },
            move |(_, count), cx| {
                let label = app_state::data(cx).snapshot.account_label(account_id);
                let mut settings = app_state::settings(cx).clone();
                settings
                    .import_last_account
                    .insert(remember_key, account_id);
                let move_after = settings.import_move_after;
                app_state::save_settings(settings, cx);
                if move_after && let Err(error) = move_to_imported(&path) {
                    feedback::notify_error(cx, format!("{} : {error:#}", path.display()));
                }
                feedback::notify_success(
                    cx,
                    rust_i18n::t!("import.imported", count = count, account = label).into_owned(),
                );
                app_state::navigate_to(Route::Import, cx);
            },
        );
    }
}

/// Moves an imported file into "importés/" next to it (a number is added if the name is taken).
fn move_to_imported(path: &Path) -> anyhow::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no folder"))?
        .join("importés");
    std::fs::create_dir_all(&folder)?;
    let name = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("no file name"))?;
    let mut target = folder.join(name);
    let mut n = 2;
    while target.exists() {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        target = folder.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    std::fs::rename(path, target)?;
    Ok(())
}

impl ImportPreviewPage {
    /// OFX / QIF: the kind of file, the statement (when there are several), the account, what
    /// the statement says (number, period), the order of day and month for an ambiguous QIF.
    fn render_statement_header(&self, kind: StatementKind, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let field = |label: SharedString, select: &ChoiceSelect, width: f32| {
            v_flex()
                .gap_1()
                .w(px(width))
                .child(div().text_xs().text_color(muted).child(label))
                .child(Select::new(select).small().placeholder(tr("import.choose")))
        };
        let file = self.statements.clone();
        let version = file.as_ref().and_then(|f| f.version.clone());
        let title = match version {
            Some(version) => format!("{} {version}", kind.label()),
            None => kind.label().to_string(),
        };
        // Labels aligned at the top; the format's name as tall as a small select.
        let mut row = h_flex().gap_3().items_start().flex_wrap().child(
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(muted).child(tr("import.format")))
                .child(
                    div()
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                ),
        );
        if file.as_ref().is_some_and(|f| f.statements.len() > 1) {
            row = row.child(field(tr("import.statement"), &self.statement_select, 300.));
        }
        row = row.child(field(tr("accounts.account"), &self.account_select, 300.));

        let mut facts: Vec<String> = Vec::new();
        if let Some(statement) = self.current_statement() {
            if let Some(number) = &statement.account_number {
                facts.push(
                    rust_i18n::t!("import.statement_account", number = masked(number)).into_owned(),
                );
            }
            if let Some((from, to)) = statement.period {
                facts.push(
                    rust_i18n::t!(
                        "import.statement_period",
                        from = values::date_text(cx, from),
                        to = values::date_text(cx, to)
                    )
                    .into_owned(),
                );
            }
        }
        if self.account_id.is_some() && self.account_id == self.recognized_account(cx) {
            facts.push(tr("import.account_recognized").to_string());
        }
        let encoding = self.file.as_ref().map(|file| file.encoding).unwrap_or("");
        facts.push(format!("{} {encoding}", tr("csv_format.encoding")));
        let mut header = v_flex()
            .gap_3()
            .child(row)
            .child(div().text_xs().text_color(muted).child(facts.join(" · ")));

        // QIF dates that allow both orders: the user decides.
        if let Some(file) = file.as_ref().filter(|f| f.ambiguous_dates) {
            let page = cx.entity().downgrade();
            let choices: Vec<(DateOrder, SharedString)> = vec![
                (DateOrder::DayMonth, tr("import.day_month")),
                (DateOrder::MonthDay, tr("import.month_day")),
            ];
            header = header.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .child(
                        div()
                            .text_color(cx.theme().warning)
                            .child(tr("import.dates_ambiguous")),
                    )
                    .child(filters::segmented(
                        "import-date-order",
                        choices,
                        file.date_order.unwrap_or(DateOrder::DayMonth),
                        move |order, window, cx| {
                            let order = *order;
                            let _ = page.update(cx, |this, cx| {
                                this.date_order = Some(order);
                                this.read_statements(cx);
                                this.rebuild_selects(window, cx);
                                this.parse(cx);
                            });
                        },
                    )),
            );
        }
        let mut notes: Vec<String> = Vec::new();
        if let Some(file) = file.as_ref().filter(|f| f.unsupported > 0) {
            notes.push(
                rust_i18n::t!("import.investments_ignored", count = file.unsupported).into_owned(),
            );
        }
        if let Some(statement) = self.current_statement()
            && statement.split_count > 0
        {
            notes.push(rust_i18n::t!("import.splits", count = statement.split_count).into_owned());
        }
        if let Some(error) = &self.statement_error {
            notes.push(format!("{} : {error}", tr("import.unreadable")));
        }
        for note in notes {
            header = header.child(div().text_sm().text_color(cx.theme().warning).child(note));
        }
        header
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        if let Some(kind) = self.file.as_ref().ok().and_then(|file| file.statement) {
            return self.render_statement_header(kind, cx);
        }
        let encoding = self.file.as_ref().map(|file| file.encoding).unwrap_or("");
        let field = |label: SharedString, select: &ChoiceSelect, width: f32| {
            v_flex()
                .gap_1()
                .w(px(width))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(Select::new(select).small().placeholder(tr("import.choose")))
        };
        h_flex()
            .gap_3()
            .items_end()
            .flex_wrap()
            .child(field(tr("import.bank"), &self.bank_select, 200.))
            .child(field(tr("import.format"), &self.format_select, 260.))
            .child(field(tr("accounts.account"), &self.account_select, 300.))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .pb_1()
                    .child(format!("{} {encoding}", tr("csv_format.encoding"))),
            )
    }

    fn render_summary(&self, plan: &ImportPlan, cx: &mut Context<Self>) -> Div {
        let locale = crate::ui::locale(cx);
        let included = plan
            .candidates
            .iter()
            .zip(&self.choices)
            .filter(|(c, ch)| !c.duplicate && ch.include);
        let included: Vec<_> = included.collect();
        let (mut credits, mut debits) = (Money::ZERO, Money::ZERO);
        for (candidate, _) in &included {
            if candidate.row.amount.is_negative() {
                debits += candidate.row.amount;
            } else {
                credits += candidate.row.amount;
            }
        }
        let mut counts = rust_i18n::t!(
            "import.counts",
            read = plan.candidates.len(),
            new = plan.new_count(),
            duplicates = plan.duplicate_count(),
            skipped = plan.skipped.len()
        )
        .into_owned();
        let probable = plan.probable_duplicate_count();
        if probable > 0 {
            counts.push_str(&rust_i18n::t!("import.probable_count", count = probable));
        }
        let money = |amount: Money| paraige_core::format::money(amount, locale);
        let mode = match plan.balance_mode {
            BalanceMode::LatestOnly => tr("csv_format.balance.latest_only"),
            BalanceMode::PerRow => tr("csv_format.balance.per_row"),
            BalanceMode::Auto => tr("csv_format.balance.auto"),
        };
        let balance = match plan.balance_points.last() {
            Some((date, amount)) => rust_i18n::t!(
                "import.balance",
                amount = money(*amount),
                date = values::date_text(cx, *date),
                mode = mode,
                count = plan.balance_points.len()
            )
            .into_owned(),
            None if self.is_statement() => tr("import.no_balance_in_file").to_string(),
            None => tr("import.no_balance").to_string(),
        };
        // A statement gives its own balance, at its own date.
        let balance = match (self.is_statement(), plan.balance_points.last()) {
            (true, Some((date, amount))) => rust_i18n::t!(
                "import.statement_balance",
                amount = money(*amount),
                date = values::date_text(cx, *date)
            )
            .into_owned(),
            _ => balance,
        };
        // The file's balance compared with the transactions: informative, the file's balance is
        // stored as it is (some transactions may just not have been imported).
        let snapshot = app_state::data(cx).snapshot.clone();
        let gap = self
            .account_id
            .zip(plan.balance_points.last().copied())
            .and_then(|(account_id, balance)| {
                balance_gap(
                    &snapshot,
                    account_id,
                    balance,
                    included.iter().map(|(candidate, _)| &candidate.row),
                )
            })
            .filter(|gap| !gap.gap.is_zero())
            .map(|gap| {
                let sign = if gap.gap.is_negative() { "" } else { "+" };
                rust_i18n::t!(
                    "import.balance_gap",
                    gap = format!("{sign}{}", money(gap.gap)),
                    since = values::date_text(cx, gap.since)
                )
                .into_owned()
            });
        v_flex()
            .gap_1()
            .text_sm()
            .child(div().font_weight(FontWeight::MEDIUM).child(counts))
            .child(
                h_flex()
                    .gap_4()
                    .child(div().text_color(cx.theme().success).child(format!(
                        "{} {}",
                        tr("import.credits"),
                        money(credits)
                    )))
                    .child(div().text_color(cx.theme().danger).child(format!(
                        "{} {}",
                        tr("import.debits"),
                        money(debits)
                    )))
                    .child(div().child(format!(
                        "{} {}",
                        tr("import.delta"),
                        money(credits + debits)
                    )))
                    .child(div().text_color(cx.theme().muted_foreground).child(balance)),
            )
            .children(gap.map(|gap| div().text_xs().text_color(cx.theme().warning).child(gap)))
            .children(self.render_current_balance(plan, &snapshot, cx))
    }

    /// Neither the file nor the account has a balance: without one, the account stays at "—"
    /// and counts for nothing in the net worth. Offers to type the balance shown by the bank.
    fn render_current_balance(
        &self,
        plan: &ImportPlan,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let account_id = self.account_id?;
        if !plan.balance_points.is_empty() || !snapshot.balances_of(account_id).is_empty() {
            return None;
        }
        Some(
            v_flex()
                .mt_2()
                .p_2()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("import.current_balance_help")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(tr("import.current_balance"))
                        .child(
                            div()
                                .w(px(160.))
                                .child(Input::new(&self.current_balance).small()),
                        ),
                )
                .children(
                    self.current_balance_error
                        .clone()
                        .map(|error| div().text_color(cx.theme().danger).child(error)),
                ),
        )
    }

    fn render_rule(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let types = [
            MatchType::Contains,
            MatchType::Prefix,
            MatchType::Suffix,
            MatchType::Exact,
        ]
        .into_iter()
        .map(|t| (t, tr(t.i18n_key())))
        .collect();
        let mut body = h_flex()
            .gap_3()
            .items_center()
            .flex_wrap()
            .child(
                div()
                    .w(px(260.))
                    .child(Input::new(&self.rule_pattern).small()),
            )
            .child(filters::segmented(
                "import-rule-type",
                types,
                self.rule_type,
                move |t, _, cx| {
                    let t = *t;
                    let _ = page.update(cx, |this, cx| {
                        this.rule_type = t;
                        cx.notify();
                    });
                },
            ))
            .child(
                div().w(px(220.)).child(
                    Select::new(&self.rule_category)
                        .small()
                        .placeholder(tr("transactions.choose_category")),
                ),
            )
            .child(
                Button::new("import-create-rule")
                    .label(tr("import.create_rule"))
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.create_rule(cx))),
            )
            .child(
                Button::new("import-advanced")
                    .label(tr("import.advanced_categorization"))
                    .ghost()
                    .small()
                    .on_click(|_, _, cx| {
                        app_state::navigate_to(Route::Categorization { prefill: None }, cx)
                    }),
            );
        if let Some(error) = &self.rule_error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        layout::card(
            cx,
            Some(tr("import.quick_rule")),
            v_flex().gap_2().child(body).child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("import.quick_rule_help")),
            ),
        )
    }

    /// Rows of a section (indexes into the plan).
    fn render_rows(&self, indexes: &[usize], cx: &mut Context<Self>) -> Div {
        let Some(plan) = &self.plan else {
            return div();
        };
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut list = v_flex();
        for &index in indexes {
            let candidate = &plan.candidates[index];
            let choice = self.choices[index];
            let row = &candidate.row;
            let label = row.description.clone();
            let pattern = normalize(&label);
            let input = self.rule_pattern.clone();
            let mut date = v_flex()
                .w(px(86.))
                .child(values::date_text(cx, row.booking_date));
            if let Some(value_date) = row.value_date.filter(|d| *d != row.booking_date) {
                date = date.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(values::date_text(cx, value_date)),
                );
            }
            let badge = candidate
                .proposal
                .as_ref()
                .map(|proposal| proposal_badge(&snapshot, proposal));
            // Probable duplicate: the transaction already in the database.
            let existing = candidate
                .probable_duplicate_of
                .and_then(|id| snapshot.txs.get(id))
                .map(|tx| {
                    rust_i18n::t!("import.probable_existing", label = tx.description.clone())
                        .into_owned()
                });
            // An unsure proposal not used yet: its category name and "Utiliser".
            let offer = candidate
                .proposal
                .as_ref()
                .filter(|p| !p.sure && choice.category != Some(p.category_id))
                .map(|p| {
                    let category = p.category_id;
                    let name = snapshot
                        .category(category)
                        .map(|c| c.name.clone())
                        .unwrap_or_default();
                    let page = cx.entity().downgrade();
                    Button::new(ElementId::NamedInteger("import-use".into(), index as u64))
                        .label(rust_i18n::t!("import.use_proposal", category = name).into_owned())
                        .ghost()
                        .xsmall()
                        .on_click(move |_, _, cx| {
                            let _ = page.update(cx, |this, cx| {
                                if let Some(choice) = this.choices.get_mut(index) {
                                    choice.category = Some(category);
                                    choice.manual = true;
                                }
                                this.selects_dirty = true;
                                cx.notify();
                            });
                        })
                });
            let page = cx.entity().downgrade();
            list =
                list.child(
                    h_flex()
                        .gap_3()
                        .px_2()
                        .py_1()
                        .items_center()
                        .text_sm()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            Checkbox::new(ElementId::NamedInteger(
                                "import-include".into(),
                                index as u64,
                            ))
                            .checked(choice.include)
                            .on_click(move |checked: &bool, _, cx| {
                                let checked = *checked;
                                let _ = page.update(cx, |this, cx| {
                                    if let Some(choice) = this.choices.get_mut(index) {
                                        choice.include = checked;
                                    }
                                    cx.notify();
                                });
                            }),
                        )
                        .child(date)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .id(ElementId::NamedInteger(
                                            "import-label".into(),
                                            index as u64,
                                        ))
                                        .truncate()
                                        .cursor_pointer()
                                        .child(label)
                                        .on_click(move |_, window, cx| {
                                            input.update(cx, |input, cx| {
                                                input.set_value(pattern.clone(), window, cx)
                                            });
                                        }),
                                )
                                .children(existing.map(|text| {
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(text)
                                })),
                        )
                        .children(badge.map(|(text, kind)| {
                            div()
                                .max_w(px(220.))
                                .truncate()
                                .child(values::badge(text, kind))
                        }))
                        .children(offer)
                        .child(div().w(px(110.)).flex().justify_end().child(
                            values::number_colored(
                                cx,
                                paraige_core::format::money_signed_in(
                                    row.amount,
                                    &row.currency,
                                    crate::ui::locale(cx),
                                ),
                                row.amount,
                            ),
                        ))
                        .child(
                            div()
                                .w(px(100.))
                                .flex()
                                .justify_end()
                                .text_color(cx.theme().muted_foreground)
                                .children(row.balance.map(|b| values::money(cx, b))),
                        )
                        .child(
                            div().w(px(210.)).children(
                                self.category_selects
                                    .get(index)
                                    .and_then(Option::as_ref)
                                    .map(|select| {
                                        Select::new(select)
                                            .small()
                                            .placeholder(tr("transactions.choose_category"))
                                    }),
                            ),
                        ),
                );
        }
        list
    }

    fn render_plan(&self, plan: &ImportPlan, cx: &mut Context<Self>) -> Div {
        let (mut to_check, mut automatic, mut duplicates) = (Vec::new(), Vec::new(), Vec::new());
        let mut probable = Vec::new();
        for (index, candidate) in plan.candidates.iter().enumerate() {
            if candidate.duplicate {
                duplicates.push(index);
            } else if candidate.probable_duplicate_of.is_some() {
                probable.push(index);
            } else if candidate.proposal.as_ref().is_some_and(|p| p.sure) {
                automatic.push(index);
            } else {
                to_check.push(index);
            }
        }
        let to_check_title =
            rust_i18n::t!("import.to_categorize", count = to_check.len()).into_owned();
        let automatic_title =
            rust_i18n::t!("import.auto_categorized", count = automatic.len()).into_owned();
        let page = cx.entity().downgrade();
        let page2 = page.clone();
        let duplicates_list = {
            let mut list = v_flex().gap_0p5();
            for &index in &duplicates {
                let row = &plan.candidates[index].row;
                list = list.child(
                    h_flex()
                        .gap_3()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .w(px(86.))
                                .child(values::date_text(cx, row.booking_date)),
                        )
                        .child(div().flex_1().truncate().child(row.description.clone()))
                        .child(values::money_in(cx, row.amount, &row.currency)),
                );
            }
            list
        };
        let to_check_rows = self.render_rows(&to_check, cx);
        let automatic_rows = self.render_rows(&automatic, cx);
        let probable_rows = self.render_rows(&probable, cx);
        let probable_card = (!probable.is_empty()).then(|| {
            layout::card(
                cx,
                Some(
                    rust_i18n::t!("import.probable_title", count = probable.len())
                        .into_owned()
                        .into(),
                ),
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("import.probable_help")),
                    )
                    .child(probable_rows),
            )
        });
        v_flex()
            .gap_4()
            .children(probable_card)
            // Empty groups are not shown ("Categorized automatically (0)" on a new database).
            .children(
                (!to_check.is_empty())
                    .then(|| layout::card(cx, Some(to_check_title.into()), to_check_rows)),
            )
            .children(
                (!automatic.is_empty())
                    .then(|| layout::card(cx, Some(automatic_title.into()), automatic_rows)),
            )
            .children((!duplicates.is_empty()).then(|| {
                layout::collapsible_card(
                    cx,
                    "import-duplicates",
                    rust_i18n::t!("import.duplicates", count = duplicates.len()).into_owned(),
                    self.show_duplicates,
                    move |_, cx| {
                        let _ = page.update(cx, |this, cx| {
                            this.show_duplicates = !this.show_duplicates;
                            cx.notify();
                        });
                    },
                    None,
                    duplicates_list,
                )
            }))
            .children((!plan.skipped.is_empty()).then(|| {
                layout::collapsible_card(
                    cx,
                    "import-skipped",
                    rust_i18n::t!("import.skipped", count = plan.skipped.len()).into_owned(),
                    self.show_skipped,
                    move |_, cx| {
                        let _ = page2.update(cx, |this, cx| {
                            this.show_skipped = !this.show_skipped;
                            cx.notify();
                        });
                    },
                    None,
                    skipped_list(cx, &plan.skipped),
                )
            }))
    }
}

impl Render for ImportPreviewPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.selects_dirty {
            self.rebuild_category_selects(window, cx);
        }
        let name = match &self.file {
            Ok(file) => file.name.clone(),
            Err(_) => self.path.display().to_string(),
        };
        let back = Button::new("import-back")
            .label(tr("nav.import"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::Import, cx));
        let file = match &self.file {
            Ok(file) => file,
            Err(error) => {
                let content = feedback::empty_state(
                    cx,
                    IconName::TriangleAlert,
                    tr("import.unreadable"),
                    error.clone(),
                    None,
                );
                return layout::page(cx, name, back, content);
            }
        };
        let snapshot = app_state::data(cx).snapshot.clone();
        let header = self.render_header(cx);
        let mut content = v_flex().gap_4().child(layout::card(cx, None, header));

        // Importing into a deferred debit card: its monthly debit, on the current account,
        // belongs in a "Transfer" category.
        if self
            .account_id
            .and_then(|id| snapshot.account(id))
            .is_some_and(|account| account.account_type == AccountType::Card)
        {
            content = content.children(crate::ui::help::deferred_card_note(cx, "import-card-help"));
        }
        if let Some(batch) = already_imported(&snapshot, &file.sha1, &file.name) {
            content = content.child(already_banner(batch, cx));
        }
        if let (Some(plan), Some(account)) = (
            self.plan.as_ref(),
            self.account_id.and_then(|id| snapshot.account(id)),
        ) {
            let others = plan.other_currencies(&account.currency);
            if !others.is_empty() {
                content = content.child(currency_banner(&account.currency, &others, cx));
            }
        }
        if self.format_row.is_none() && !self.is_statement() {
            let bank = self.bank_id;
            let path = self.path.clone();
            let mut unknown = v_flex().gap_2().child(
                div()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(tr("import.no_format")),
            );
            if let Some(bank_id) = bank {
                unknown = unknown.child(
                    h_flex().child(
                        Button::new("import-new-format")
                            .label(tr("import.create_format"))
                            .icon(IconName::Plus)
                            .small()
                            .on_click(move |_, _, cx| {
                                app_state::navigate_to(
                                    Route::CsvFormatWizard {
                                        bank_id,
                                        sample: Some(path.clone()),
                                    },
                                    cx,
                                )
                            }),
                    ),
                );
            } else {
                unknown = unknown.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("import.choose_bank_first")),
                );
            }
            content = content.child(layout::card(cx, None, unknown));
        }

        let can_import = self.account_id.is_some() && self.plan.is_some() && !self.planning;
        let count = match &self.plan {
            Some(plan) => plan
                .candidates
                .iter()
                .zip(&self.choices)
                .filter(|(c, ch)| !c.duplicate && ch.include)
                .count(),
            None => 0,
        };
        if let Some(plan) = self.plan.clone() {
            let summary = self.render_summary(&plan, cx);
            let rule = self.render_rule(cx);
            let rows = self.render_plan(&plan, cx);
            content = content
                .child(layout::card(cx, None, summary))
                .child(rule)
                .child(rows);
        } else if self.planning {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("import.planning")),
            );
        }

        let mut footer = h_flex().gap_2().justify_end().items_center();
        // What is missing first: the format of a CSV file, then the account.
        let missing = if self.format_row.is_none() && !self.is_statement() {
            Some(tr("import.choose_format"))
        } else if self.account_id.is_none() {
            Some(tr("import.choose_account"))
        } else {
            None
        };
        if let Some(missing) = missing {
            footer = footer.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(missing),
            );
        }
        let import_label = if self.plan.is_some() {
            rust_i18n::t!("import.import_n", count = count).into_owned()
        } else {
            tr("import.import_button").to_string()
        };
        footer = footer
            .child(
                Button::new("import-cancel")
                    .label(tr("common.cancel"))
                    .ghost()
                    .on_click(|_, _, cx| app_state::navigate_to(Route::Import, cx)),
            )
            .child(
                Button::new("import-go")
                    .label(import_label)
                    .primary()
                    .disabled(!can_import || count == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
            );
        content = content.child(footer);
        layout::page(cx, name, back, content)
    }
}

/// "12 mouvements sont en USD alors que le compte est en EUR…": only one currency is handled
/// for now, so these amounts would be counted as the account's currency.
fn currency_banner(account_currency: &str, others: &[(String, usize)], cx: &App) -> Div {
    let list = others
        .iter()
        .map(|(currency, count)| format!("{count} {currency}"))
        .collect::<Vec<_>>()
        .join(", ");
    div()
        .p_3()
        .rounded_md()
        .bg(cx.theme().warning.opacity(0.12))
        .text_sm()
        .child(
            rust_i18n::t!(
                "import.other_currency",
                list = list,
                account = account_currency
            )
            .into_owned(),
        )
}

/// "Ce fichier a déjà été importé le 12/11/2026 (42 mouvements)."
fn already_banner(batch: &ImportBatch, cx: &App) -> Div {
    let date = batch
        .imported_at
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .date();
    div()
        .p_3()
        .rounded_md()
        .bg(cx.theme().warning.opacity(0.12))
        .text_sm()
        .child(
            rust_i18n::t!(
                "import.already",
                date = values::date_text(cx, date),
                count = batch.tx_count
            )
            .into_owned(),
        )
}
