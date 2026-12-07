//! The fields of a CSV format, shared by the editor and the wizard: one function per section.
//!
//! The format (`CsvFormatPage::format`) is the only truth. Text fields write into it on each
//! keystroke; buttons and checkboxes too. When the structure changes (a filter added, the
//! delimiter changed…), every field is rebuilt from the format (`rebuild_fields`).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Div, ElementId, Entity, IntoElement, ParentElement as _, SharedString,
    Styled as _, Subscription, WeakEntity, Window, div, px,
};
use paraige_core::csv_import::{
    AmountSignPolicy, BalanceMode, ColumnRole, Columns, CreditDebitPolicy, CsvFormat, DateOverride,
    DescriptionCleanup, RowFilter, RowTransform, is_supported_date_pattern, parse_date,
};

use super::editor::CsvFormatPage;
use crate::i18n::tr;
use crate::pages::admin_forms::{note, text_input};
use crate::ui::forms::{self, Choice, ChoiceSelect, form_row};
use crate::ui::{filters, layout, values};

/// The columns a format can point to, in display order.
pub const COLUMN_FIELDS: [ColumnRole; 9] = [
    ColumnRole::BookingDate,
    ColumnRole::ValueDate,
    ColumnRole::Description,
    ColumnRole::Amount,
    ColumnRole::Debit,
    ColumnRole::Credit,
    ColumnRole::Balance,
    ColumnRole::Currency,
    ColumnRole::OperationType,
];

pub fn column_of(columns: &Columns, role: ColumnRole) -> Option<usize> {
    match role {
        ColumnRole::BookingDate => Some(columns.booking_date_idx),
        ColumnRole::ValueDate => columns.value_date_idx,
        ColumnRole::Description => Some(columns.description_idx),
        ColumnRole::Amount => columns.amount_idx,
        ColumnRole::Debit => columns.debit_idx,
        ColumnRole::Credit => columns.credit_idx,
        ColumnRole::Balance => columns.balance_idx,
        ColumnRole::Currency => columns.currency_idx,
        ColumnRole::OperationType => columns.operation_type_idx,
        ColumnRole::Ignore => None,
    }
}

/// The booking date and the label are required: `None` leaves them unchanged.
pub fn set_column(columns: &mut Columns, role: ColumnRole, index: Option<usize>) {
    match role {
        ColumnRole::BookingDate => {
            if let Some(index) = index {
                columns.booking_date_idx = index;
            }
        }
        ColumnRole::Description => {
            if let Some(index) = index {
                columns.description_idx = index;
            }
        }
        ColumnRole::ValueDate => columns.value_date_idx = index,
        ColumnRole::Amount => columns.amount_idx = index,
        ColumnRole::Debit => columns.debit_idx = index,
        ColumnRole::Credit => columns.credit_idx = index,
        ColumnRole::Balance => columns.balance_idx = index,
        ColumnRole::Currency => columns.currency_idx = index,
        ColumnRole::OperationType => columns.operation_type_idx = index,
        ColumnRole::Ignore => {}
    }
}

/// "DOM, ARR" -> ["DOM", "ARR"].
fn split_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

fn join_list(values: &[String]) -> String {
    values.join(", ")
}

fn optional_number(value: Option<usize>) -> String {
    value.map(|n| n.to_string()).unwrap_or_default()
}

/// The input entities of the form (rebuilt when the structure of the format changes).
pub struct Fields {
    pub id: Entity<InputState>,
    fixed_currency: Entity<InputState>,
    skip_lines: Entity<InputState>,
    cleanup_pattern: Entity<InputState>,
    cleanup_replacement: Entity<InputState>,
    override_regex: Entity<InputState>,
    override_token: Entity<InputState>,
    min_columns: Entity<InputState>,
    max_columns: Entity<InputState>,
    signature: Entity<InputState>,
    date_patterns: Vec<Entity<InputState>>,
    /// Values (op_include / op_exclude) or pattern (desc_regex_exclude); `None` otherwise.
    filter_inputs: Vec<Option<Entity<InputState>>>,
    /// Pattern and replacement of the regex transforms.
    transform_inputs: Vec<Option<(Entity<InputState>, Entity<InputState>)>>,
    columns: Vec<(ColumnRole, ChoiceSelect)>,
    /// Wizard: one role select per column of the sample.
    pub roles: Vec<ChoiceSelect>,
    _subscriptions: Vec<Subscription>,
}

/// A text field writing into the format on each change.
fn bind(
    subscriptions: &mut Vec<Subscription>,
    value: &str,
    apply: impl Fn(&mut CsvFormat, &str) + 'static,
    window: &mut Window,
    cx: &mut Context<CsvFormatPage>,
) -> Entity<InputState> {
    let input = text_input(value, "", window, cx);
    subscriptions.push(cx.subscribe_in(
        &input,
        window,
        move |page, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value();
                apply(&mut page.format, &text);
                page.changed(cx);
            }
        },
    ));
    input
}

impl Fields {
    /// `labels`: name of each column of the sample ("3 · Libellé").
    pub fn build(
        format: &CsvFormat,
        labels: &[String],
        roles: &[ColumnRole],
        window: &mut Window,
        cx: &mut Context<CsvFormatPage>,
    ) -> Fields {
        let mut subs = Vec::new();
        let rules = &format.rules;
        let id = bind(
            &mut subs,
            &format.id,
            |f, t| f.id = t.trim().to_string(),
            window,
            cx,
        );
        let fixed_currency = bind(
            &mut subs,
            format.fixed_currency.as_deref().unwrap_or(""),
            |f, t| {
                let t = t.trim().to_uppercase();
                f.fixed_currency = (!t.is_empty()).then_some(t);
            },
            window,
            cx,
        );
        let skip_lines = bind(
            &mut subs,
            &format.csv.skip_first_lines.to_string(),
            |f, t| f.csv.skip_first_lines = t.trim().parse().unwrap_or(0),
            window,
            cx,
        );
        let (pattern, replacement) = match &rules.description_cleanup {
            DescriptionCleanup::RegexReplace {
                pattern,
                replacement,
            } => (pattern.as_str(), replacement.as_str()),
            _ => ("", ""),
        };
        let cleanup_pattern = bind(
            &mut subs,
            pattern,
            |f, t| {
                if let DescriptionCleanup::RegexReplace { pattern, .. } =
                    &mut f.rules.description_cleanup
                {
                    *pattern = t.to_string();
                }
            },
            window,
            cx,
        );
        let cleanup_replacement = bind(
            &mut subs,
            replacement,
            |f, t| {
                if let DescriptionCleanup::RegexReplace { replacement, .. } =
                    &mut f.rules.description_cleanup
                {
                    *replacement = t.to_string();
                }
            },
            window,
            cx,
        );
        let date_override = rules
            .booking_date_override_from_description
            .clone()
            .unwrap_or_default();
        let override_regex = bind(
            &mut subs,
            &date_override.regex,
            |f, t| override_mut(f).regex = t.to_string(),
            window,
            cx,
        );
        let override_token = bind(
            &mut subs,
            &date_override.token_date_pattern,
            |f, t| override_mut(f).token_date_pattern = t.trim().to_string(),
            window,
            cx,
        );
        let min_columns = bind(
            &mut subs,
            &optional_number(format.hints.min_columns),
            |f, t| f.hints.min_columns = t.trim().parse().ok(),
            window,
            cx,
        );
        let max_columns = bind(
            &mut subs,
            &optional_number(format.hints.max_columns),
            |f, t| f.hints.max_columns = t.trim().parse().ok(),
            window,
            cx,
        );
        let signature = bind(
            &mut subs,
            &join_list(&format.hints.header_signature_any_of),
            |f, t| f.hints.header_signature_any_of = split_list(t),
            window,
            cx,
        );
        let date_patterns = (0..rules.date_patterns.len())
            .map(|index| {
                bind(
                    &mut subs,
                    &rules.date_patterns[index],
                    move |f, t| {
                        if let Some(pattern) = f.rules.date_patterns.get_mut(index) {
                            *pattern = t.trim().to_string();
                        }
                    },
                    window,
                    cx,
                )
            })
            .collect();
        let filter_inputs = format
            .filters
            .iter()
            .enumerate()
            .map(|(index, filter)| {
                let value = match filter {
                    RowFilter::OpInclude { allowed: v, .. }
                    | RowFilter::OpExclude { blocked: v, .. } => join_list(v),
                    RowFilter::DescRegexExclude { pattern, .. } => pattern.clone(),
                    RowFilter::AmountNonZero => return None,
                };
                Some(bind(
                    &mut subs,
                    &value,
                    move |f, t| match f.filters.get_mut(index) {
                        Some(
                            RowFilter::OpInclude { allowed: v, .. }
                            | RowFilter::OpExclude { blocked: v, .. },
                        ) => *v = split_list(t),
                        Some(RowFilter::DescRegexExclude { pattern, .. }) => {
                            *pattern = t.to_string()
                        }
                        _ => {}
                    },
                    window,
                    cx,
                ))
            })
            .collect();
        let transform_inputs = format
            .transforms
            .iter()
            .enumerate()
            .map(|(index, transform)| {
                let RowTransform::RegexReplace {
                    pattern,
                    replacement,
                } = transform
                else {
                    return None;
                };
                let pattern = bind(
                    &mut subs,
                    pattern,
                    move |f, t| {
                        if let Some(RowTransform::RegexReplace { pattern, .. }) =
                            f.transforms.get_mut(index)
                        {
                            *pattern = t.to_string();
                        }
                    },
                    window,
                    cx,
                );
                let replacement = bind(
                    &mut subs,
                    replacement,
                    move |f, t| {
                        if let Some(RowTransform::RegexReplace { replacement, .. }) =
                            f.transforms.get_mut(index)
                        {
                            *replacement = t.to_string();
                        }
                    },
                    window,
                    cx,
                );
                Some((pattern, replacement))
            })
            .collect();

        let columns = COLUMN_FIELDS
            .into_iter()
            .map(|role| {
                let mut choices = Vec::new();
                if !matches!(role, ColumnRole::BookingDate | ColumnRole::Description) {
                    choices.push(Choice::new(tr("csv_format.no_column"), None));
                }
                choices.extend(
                    labels
                        .iter()
                        .enumerate()
                        .map(|(index, label)| Choice::new(label.clone(), Some(index as i64))),
                );
                let current = column_of(&format.columns, role).map(|index| index as i64);
                let select = forms::choice_select(choices, Some(current), window, cx);
                subs.push(cx.subscribe_in(
                    &select,
                    window,
                    move |page, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                        if let SelectEvent::Confirm(Some(value)) = event {
                            let index = value.map(|index| index as usize);
                            set_column(&mut page.format.columns, role, index);
                            page.changed(cx);
                        }
                    },
                ));
                (role, select)
            })
            .collect();

        let role_selects = roles
            .iter()
            .enumerate()
            .map(|(column, role)| {
                let choices: Vec<Choice> = ColumnRole::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, role)| Choice::new(tr(role.i18n_key()), Some(index as i64)))
                    .collect();
                let current = ColumnRole::ALL.iter().position(|r| r == role);
                let select =
                    forms::choice_select(choices, Some(current.map(|i| i as i64)), window, cx);
                subs.push(cx.subscribe_in(
                    &select,
                    window,
                    move |page, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                        if let SelectEvent::Confirm(Some(Some(index))) = event {
                            page.set_role(column, ColumnRole::ALL[*index as usize], window, cx);
                        }
                    },
                ));
                select
            })
            .collect();

        Fields {
            id,
            fixed_currency,
            skip_lines,
            cleanup_pattern,
            cleanup_replacement,
            override_regex,
            override_token,
            min_columns,
            max_columns,
            signature,
            date_patterns,
            filter_inputs,
            transform_inputs,
            columns,
            roles: role_selects,
            _subscriptions: subs,
        }
    }
}

fn override_mut(format: &mut CsvFormat) -> &mut DateOverride {
    format
        .rules
        .booking_date_override_from_description
        .get_or_insert_with(DateOverride::default)
}

/// Changes the page from a button or a checkbox; `rebuild` recreates the fields (when the
/// structure of the format changed).
pub fn update_page(
    page: &WeakEntity<CsvFormatPage>,
    rebuild: bool,
    window: &mut Window,
    cx: &mut App,
    change: impl FnOnce(&mut CsvFormatPage),
) {
    let _ = page.update(cx, |page, cx| {
        change(page);
        if rebuild {
            page.rebuild_fields(window, cx);
        }
        page.changed(cx);
    });
}

/// A segmented control writing into the format.
fn choice<K: Clone + PartialEq + 'static>(
    page: &WeakEntity<CsvFormatPage>,
    id: &'static str,
    choices: Vec<(K, SharedString)>,
    selected: K,
    rebuild: bool,
    apply: impl Fn(&mut CsvFormat, &K) + 'static,
) -> Div {
    let page = page.clone();
    filters::segmented(id, choices, selected, move |key, window, cx| {
        update_page(&page, rebuild, window, cx, |page| {
            apply(&mut page.format, key)
        });
    })
}

/// A checkbox writing into the format.
fn check(
    page: &WeakEntity<CsvFormatPage>,
    id: impl Into<ElementId>,
    label: SharedString,
    checked: bool,
    rebuild: bool,
    apply: impl Fn(&mut CsvFormat, bool) + 'static,
) -> Checkbox {
    let page = page.clone();
    Checkbox::new(id)
        .label(label)
        .checked(checked)
        .on_click(move |checked: &bool, window, cx| {
            let checked = *checked;
            update_page(&page, rebuild, window, cx, |page| {
                apply(&mut page.format, checked)
            });
        })
}

/// A red note under a number field holding something else than a whole number.
fn number_note(cx: &App, input: &Entity<InputState>) -> Option<SharedString> {
    let text = input.read(cx).value();
    let text = text.trim();
    (!text.is_empty() && text.parse::<usize>().is_err()).then(|| tr("csv_format.not_a_number"))
}

fn small_input(input: &Entity<InputState>, width: f32) -> Div {
    div().w(px(width)).child(Input::new(input).small())
}

impl CsvFormatPage {
    pub fn section_identification(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let id_error = self.id_error(cx);
        let toggle = page.clone();
        let balance_modes = vec![
            (BalanceMode::Auto, tr("csv_format.balance.auto")),
            (BalanceMode::PerRow, tr("csv_format.balance.per_row")),
            (
                BalanceMode::LatestOnly,
                tr("csv_format.balance.latest_only"),
            ),
        ];
        layout::card(
            cx,
            Some(tr("csv_format.section.identification")),
            v_flex()
                .gap_3()
                .child(form_row(
                    cx,
                    tr("csv_format.id"),
                    Input::new(&self.fields.id),
                    id_error.as_ref(),
                ))
                .child(note(cx, tr("csv_format.id_help"), false))
                .child(
                    Checkbox::new("format-enabled")
                        .label(tr("csv_format.enabled"))
                        .checked(self.enabled)
                        .on_click(move |checked: &bool, window, cx| {
                            let checked = *checked;
                            update_page(&toggle, false, window, cx, |page| page.enabled = checked);
                        }),
                )
                .child(note(cx, tr("csv_format.enabled_help"), false))
                .child(form_row(
                    cx,
                    tr("csv_format.fixed_currency"),
                    small_input(&self.fields.fixed_currency, 120.),
                    None,
                ))
                .child(note(cx, tr("csv_format.fixed_currency_help"), false))
                .child(form_row(
                    cx,
                    tr("csv_format.balance_mode"),
                    choice(
                        &page,
                        "balance-mode",
                        balance_modes,
                        self.format.balance_mode,
                        false,
                        |f, mode| f.balance_mode = *mode,
                    ),
                    None,
                ))
                .child(note(cx, tr("csv_format.balance_help"), false)),
        )
    }

    pub fn section_csv(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let csv = &self.format.csv;
        let mut delimiters = vec![
            (';', SharedString::from(";")),
            (',', SharedString::from(",")),
            ('\t', tr("csv_format.tab")),
            ('|', SharedString::from("|")),
        ];
        if !delimiters.iter().any(|(c, _)| *c == csv.delimiter) {
            delimiters.push((csv.delimiter, csv.delimiter.to_string().into()));
        }
        let quotes = vec![
            ('"', SharedString::from("\"")),
            ('\'', SharedString::from("'")),
        ];
        let skip_error = number_note(cx, &self.fields.skip_lines);
        // In the wizard, the columns are guessed again when the reading changes.
        let wizard = self.step.is_some();
        layout::card(
            cx,
            Some(tr("csv_format.section.csv")),
            v_flex()
                .gap_3()
                .child(form_row(
                    cx,
                    tr("csv_format.delimiter"),
                    filters::segmented("delimiter", delimiters, csv.delimiter, {
                        let page = page.clone();
                        move |delimiter, window, cx| {
                            let delimiter = *delimiter;
                            update_page(&page, true, window, cx, |page| {
                                page.format.csv.delimiter = delimiter;
                                if wizard {
                                    page.guess_columns_again();
                                }
                            });
                        }
                    }),
                    None,
                ))
                .child(form_row(
                    cx,
                    tr("csv_format.quote"),
                    choice(&page, "quote", quotes, csv.quote, false, |f, q| {
                        f.csv.quote = *q
                    }),
                    None,
                ))
                .child({
                    let page = page.clone();
                    Checkbox::new("has-header")
                        .label(tr("csv_format.has_header"))
                        .checked(csv.has_header)
                        .on_click(move |checked: &bool, window, cx| {
                            let checked = *checked;
                            update_page(&page, true, window, cx, |page| {
                                page.format.csv.has_header = checked;
                                if wizard {
                                    page.guess_columns_again();
                                }
                            });
                        })
                })
                .child(check(
                    &page,
                    "trim-cells",
                    tr("csv_format.trim_cells"),
                    csv.trim_cells,
                    false,
                    |f, c| f.csv.trim_cells = c,
                ))
                .child(check(
                    &page,
                    "skip-empty",
                    tr("csv_format.skip_empty_lines"),
                    csv.skip_empty_lines,
                    false,
                    |f, c| f.csv.skip_empty_lines = c,
                ))
                .child(check(
                    &page,
                    "variable-columns",
                    tr("csv_format.allow_variable_columns"),
                    csv.allow_variable_columns,
                    false,
                    |f, c| f.csv.allow_variable_columns = c,
                ))
                .child(form_row(
                    cx,
                    tr("csv_format.skip_first_lines"),
                    small_input(&self.fields.skip_lines, 80.),
                    skip_error.as_ref(),
                )),
        )
    }

    pub fn section_columns(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let modes = vec![
            (false, tr("csv_format.amount_signed")),
            (true, tr("csv_format.amount_debit_credit")),
        ];
        let debit_credit = self.debit_credit;
        let mode = filters::segmented("amount-mode", modes, debit_credit, {
            let page = page.clone();
            move |chosen, window, cx| {
                let chosen = *chosen;
                update_page(&page, true, window, cx, |page| {
                    page.set_debit_credit(chosen)
                });
            }
        });
        let mut grid = h_flex().flex_wrap().gap_3();
        for (role, select) in &self.fields.columns {
            let shown = match role {
                ColumnRole::Amount => !debit_credit,
                ColumnRole::Debit | ColumnRole::Credit => debit_credit,
                _ => true,
            };
            if shown {
                grid = grid.child(div().w(px(240.)).child(form_row(
                    cx,
                    tr(role.i18n_key()),
                    Select::new(select).small(),
                    None,
                )));
            }
        }
        layout::card(
            cx,
            Some(tr("csv_format.section.columns")),
            v_flex()
                .gap_3()
                .child(form_row(cx, tr("csv_format.amount_mode"), mode, None))
                .child(grid),
        )
    }

    pub fn section_dates(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let rules = &self.format.rules;
        // First booking-date cell of the sample, to show what each pattern reads.
        let example = self.preview.raw.as_ref().and_then(|raw| {
            raw.rows
                .iter()
                .find_map(|row| row.cell(self.format.columns.booking_date_idx))
                .map(str::to_string)
        });
        let mut list = v_flex().gap_2();
        for (index, input) in self.fields.date_patterns.iter().enumerate() {
            let pattern = rules.date_patterns.get(index).cloned().unwrap_or_default();
            let supported = is_supported_date_pattern(&pattern);
            let status = if !supported {
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(tr("csv_format.pattern_unsupported"))
            } else if let Some(cell) = &example {
                let text = match parse_date(cell, std::slice::from_ref(&pattern)) {
                    Some(date) => format!("{cell} → {}", values::date_text(cx, date)),
                    None => format!("{cell} → ✗"),
                };
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
            } else {
                div().text_xs().text_color(cx.theme().success).child("✓")
            };
            let remove = page.clone();
            list = list.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(small_input(input, 220.))
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "remove-pattern".into(),
                            index as u64,
                        ))
                        .icon(IconName::Trash)
                        .ghost()
                        .xsmall()
                        .on_click(move |_, window, cx| {
                            update_page(&remove, true, window, cx, |page| {
                                if index < page.format.rules.date_patterns.len() {
                                    page.format.rules.date_patterns.remove(index);
                                }
                            });
                        }),
                    )
                    .child(status),
            );
        }
        let add = page.clone();
        layout::card(
            cx,
            Some(tr("csv_format.section.dates")),
            v_flex()
                .gap_3()
                .child(list)
                .child(
                    h_flex().child(
                        Button::new("add-pattern")
                            .label(tr("csv_format.add_pattern"))
                            .icon(IconName::Plus)
                            .ghost()
                            .small()
                            .on_click(move |_, window, cx| {
                                update_page(&add, true, window, cx, |page| {
                                    page.format.rules.date_patterns.push("dd/MM/yyyy".into())
                                });
                            }),
                    ),
                )
                .child(note(cx, tr("csv_format.patterns_help"), false))
                .child(check(
                    &page,
                    "value-from-booking",
                    tr("csv_format.default_value_date"),
                    rules.default_value_date_from_booking,
                    false,
                    |f, c| f.rules.default_value_date_from_booking = c,
                )),
        )
    }

    pub fn section_amounts(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let rules = &self.format.rules;
        let decimals = vec![
            (',', SharedString::from(",")),
            ('.', SharedString::from(".")),
        ];
        let thousands = vec![
            (None, tr("csv_format.none")),
            (Some(' '), tr("csv_format.space")),
            (Some('.'), SharedString::from(".")),
            (Some(','), SharedString::from(",")),
            (Some('\''), SharedString::from("'")),
        ];
        let signs = vec![
            (AmountSignPolicy::AsIs, tr("csv_format.sign.as_is")),
            (
                AmountSignPolicy::NegativeIfParenthesis,
                tr("csv_format.sign.parenthesis"),
            ),
            (AmountSignPolicy::Invert, tr("csv_format.sign.invert")),
        ];
        let mut body = v_flex()
            .gap_3()
            .child(form_row(
                cx,
                tr("csv_format.decimal_separator"),
                choice(
                    &page,
                    "decimal",
                    decimals,
                    rules.decimal_separator,
                    false,
                    |f, c| f.rules.decimal_separator = *c,
                ),
                None,
            ))
            .child(form_row(
                cx,
                tr("csv_format.thousands_separator"),
                choice(
                    &page,
                    "thousands",
                    thousands,
                    rules.thousands_separator,
                    false,
                    |f, c| f.rules.thousands_separator = *c,
                ),
                None,
            ))
            .child(form_row(
                cx,
                tr("csv_format.sign_policy"),
                choice(
                    &page,
                    "signs",
                    signs,
                    rules.amount_sign_policy,
                    false,
                    |f, p| f.rules.amount_sign_policy = *p,
                ),
                None,
            ));
        if self.debit_credit {
            let policies = vec![
                (
                    CreditDebitPolicy::CreditPositiveDebitNegative,
                    tr("csv_format.cd.positive_negative"),
                ),
                (
                    CreditDebitPolicy::CreditPositiveDebitPositive,
                    tr("csv_format.cd.as_is"),
                ),
                (
                    CreditDebitPolicy::CreditNegativeDebitPositive,
                    tr("csv_format.cd.negative_positive"),
                ),
            ];
            body = body.child(form_row(
                cx,
                tr("csv_format.credit_debit_policy"),
                choice(
                    &page,
                    "cd-policy",
                    policies,
                    rules.credit_debit_policy,
                    false,
                    |f, p| f.rules.credit_debit_policy = *p,
                ),
                None,
            ));
        }
        layout::card(cx, Some(tr("csv_format.section.amounts")), body)
    }

    pub fn section_label(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let rules = &self.format.rules;
        #[derive(Clone, Copy, PartialEq)]
        enum Cleanup {
            None,
            Trim,
            Normalize,
            Regex,
        }
        let current = match rules.description_cleanup {
            DescriptionCleanup::None => Cleanup::None,
            DescriptionCleanup::Trim => Cleanup::Trim,
            DescriptionCleanup::NormalizeWhitespace => Cleanup::Normalize,
            DescriptionCleanup::RegexReplace { .. } => Cleanup::Regex,
        };
        let cleanups = vec![
            (Cleanup::None, tr("csv_format.cleanup.none")),
            (Cleanup::Trim, tr("csv_format.cleanup.trim")),
            (Cleanup::Normalize, tr("csv_format.cleanup.normalize")),
            (Cleanup::Regex, tr("csv_format.cleanup.regex")),
        ];
        let mut body = v_flex().gap_3().child(form_row(
            cx,
            tr("csv_format.cleanup"),
            choice(&page, "cleanup", cleanups, current, true, |f, c| {
                f.rules.description_cleanup = match c {
                    Cleanup::None => DescriptionCleanup::None,
                    Cleanup::Trim => DescriptionCleanup::Trim,
                    Cleanup::Normalize => DescriptionCleanup::NormalizeWhitespace,
                    Cleanup::Regex => DescriptionCleanup::RegexReplace {
                        pattern: String::new(),
                        replacement: String::new(),
                    },
                }
            }),
            None,
        ));
        if current == Cleanup::Regex {
            body = body.child(
                h_flex()
                    .gap_3()
                    .child(form_row(
                        cx,
                        tr("csv_format.regex"),
                        small_input(&self.fields.cleanup_pattern, 220.),
                        None,
                    ))
                    .child(form_row(
                        cx,
                        tr("csv_format.replacement"),
                        small_input(&self.fields.cleanup_replacement, 160.),
                        None,
                    )),
            );
        }
        let date_override = rules
            .booking_date_override_from_description
            .clone()
            .unwrap_or_default();
        body = body.child(check(
            &page,
            "date-override",
            tr("csv_format.date_override"),
            date_override.enabled,
            false,
            |f, c| override_mut(f).enabled = c,
        ));
        if date_override.enabled {
            body = body
                .child(
                    h_flex()
                        .gap_3()
                        .child(form_row(
                            cx,
                            tr("csv_format.regex"),
                            small_input(&self.fields.override_regex, 220.),
                            None,
                        ))
                        .child(form_row(
                            cx,
                            tr("csv_format.token_pattern"),
                            small_input(&self.fields.override_token, 120.),
                            None,
                        )),
                )
                .child(check(
                    &page,
                    "always-before",
                    tr("csv_format.always_before"),
                    date_override.always_before_booking_date,
                    false,
                    |f, c| override_mut(f).always_before_booking_date = c,
                ));
        }
        body = body.child(note(cx, tr("csv_format.date_override_help"), false));
        layout::card(cx, Some(tr("csv_format.section.label")), body)
    }

    pub fn section_filters(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let mut list = v_flex().gap_2();
        for (index, filter) in self.format.filters.iter().enumerate() {
            let title = tr(filter_key(filter));
            let ignore_case = match filter {
                RowFilter::OpInclude { ignore_case, .. }
                | RowFilter::OpExclude { ignore_case, .. }
                | RowFilter::DescRegexExclude { ignore_case, .. } => Some(*ignore_case),
                RowFilter::AmountNonZero => None,
            };
            let mut row = h_flex()
                .gap_3()
                .items_center()
                .child(div().w(px(200.)).text_sm().child(title));
            if let Some(Some(input)) = self.fields.filter_inputs.get(index) {
                row = row.child(small_input(input, 220.));
            }
            if let Some(ignore_case) = ignore_case {
                row = row.child(check(
                    &page,
                    ElementId::NamedInteger("filter-case".into(), index as u64),
                    tr("csv_format.ignore_case"),
                    ignore_case,
                    false,
                    move |f, c| {
                        if let Some(
                            RowFilter::OpInclude { ignore_case, .. }
                            | RowFilter::OpExclude { ignore_case, .. }
                            | RowFilter::DescRegexExclude { ignore_case, .. },
                        ) = f.filters.get_mut(index)
                        {
                            *ignore_case = c;
                        }
                    },
                ));
            }
            list = list.child(
                row.child(remove_button(&page, "remove-filter", index, |f, i| {
                    if i < f.filters.len() {
                        f.filters.remove(i);
                    }
                })),
            );
        }
        // New filters, as added by the buttons.
        let new_filters = [
            RowFilter::AmountNonZero,
            RowFilter::OpInclude {
                allowed: Vec::new(),
                ignore_case: true,
            },
            RowFilter::OpExclude {
                blocked: Vec::new(),
                ignore_case: true,
            },
            RowFilter::DescRegexExclude {
                pattern: String::new(),
                ignore_case: true,
            },
        ];
        let mut add = h_flex().flex_wrap().gap_1();
        for (index, filter) in new_filters.into_iter().enumerate() {
            let page = page.clone();
            add = add.child(
                Button::new(ElementId::NamedInteger("add-filter".into(), index as u64))
                    .label(tr(filter_key(&filter)))
                    .icon(IconName::Plus)
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        let filter = filter.clone();
                        update_page(&page, true, window, cx, |page| {
                            page.format.filters.push(filter)
                        });
                    }),
            );
        }
        layout::card(
            cx,
            Some(tr("csv_format.section.filters")),
            v_flex().gap_3().child(list).child(add).child(note(
                cx,
                tr("csv_format.filters_help"),
                false,
            )),
        )
    }

    pub fn section_transforms(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let mut list = v_flex().gap_2();
        for (index, transform) in self.format.transforms.iter().enumerate() {
            let title = match transform {
                RowTransform::NormalizeWhitespace => tr("csv_format.transform.normalize"),
                RowTransform::RegexReplace { .. } => tr("csv_format.transform.regex"),
            };
            let mut row = h_flex()
                .gap_3()
                .items_center()
                .child(div().w(px(200.)).text_sm().child(title));
            if let Some(Some((pattern, replacement))) = self.fields.transform_inputs.get(index) {
                row = row
                    .child(small_input(pattern, 200.))
                    .child("→")
                    .child(small_input(replacement, 140.));
            }
            list =
                list.child(
                    row.child(remove_button(&page, "remove-transform", index, |f, i| {
                        if i < f.transforms.len() {
                            f.transforms.remove(i);
                        }
                    })),
                );
        }
        let normalize = page.clone();
        let regex = page.clone();
        layout::card(
            cx,
            Some(tr("csv_format.section.transforms")),
            v_flex()
                .gap_3()
                .child(list)
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("add-normalize")
                                .label(tr("csv_format.transform.normalize"))
                                .icon(IconName::Plus)
                                .ghost()
                                .xsmall()
                                .on_click(move |_, window, cx| {
                                    update_page(&normalize, true, window, cx, |page| {
                                        page.format
                                            .transforms
                                            .push(RowTransform::NormalizeWhitespace)
                                    });
                                }),
                        )
                        .child(
                            Button::new("add-regex")
                                .label(tr("csv_format.transform.regex"))
                                .icon(IconName::Plus)
                                .ghost()
                                .xsmall()
                                .on_click(move |_, window, cx| {
                                    update_page(&regex, true, window, cx, |page| {
                                        page.format.transforms.push(RowTransform::RegexReplace {
                                            pattern: String::new(),
                                            replacement: String::new(),
                                        })
                                    });
                                }),
                        ),
                )
                .child(note(cx, tr("csv_format.transforms_help"), false)),
        )
    }

    pub fn section_detection(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let min_error = number_note(cx, &self.fields.min_columns);
        let max_error = number_note(cx, &self.fields.max_columns);
        let header = self.preview.raw.as_ref().and_then(|raw| raw.header.clone());
        let fill = Button::new("fill-signature")
            .label(tr("csv_format.fill_signature"))
            .ghost()
            .xsmall()
            .disabled(header.is_none())
            .on_click(move |_, window, cx| {
                let header = header.clone().unwrap_or_default();
                update_page(&page, true, window, cx, |page| {
                    page.format.hints.header_signature_any_of = header
                        .iter()
                        .map(|name| name.trim().to_string())
                        .filter(|name| !name.is_empty())
                        .collect();
                });
            });
        layout::card(
            cx,
            Some(tr("csv_format.section.detection")),
            v_flex()
                .gap_3()
                .child(note(cx, tr("csv_format.detection_help"), false))
                .child(
                    h_flex()
                        .gap_3()
                        .child(form_row(
                            cx,
                            tr("csv_format.min_columns"),
                            small_input(&self.fields.min_columns, 80.),
                            min_error.as_ref(),
                        ))
                        .child(form_row(
                            cx,
                            tr("csv_format.max_columns"),
                            small_input(&self.fields.max_columns, 80.),
                            max_error.as_ref(),
                        )),
                )
                .child(form_row(
                    cx,
                    tr("csv_format.signature"),
                    Input::new(&self.fields.signature).small(),
                    None,
                ))
                .child(h_flex().child(fill))
                .child(note(cx, tr("csv_format.signature_help"), false)),
        )
    }

    /// Wizard step 2: the role of each column, with examples.
    pub fn section_roles(&self, cx: &mut Context<Self>) -> Div {
        let raw = self.preview.raw.as_ref();
        let header = raw.and_then(|raw| raw.header.as_deref());
        let mut list = v_flex().gap_1();
        for (column, select) in self.fields.roles.iter().enumerate() {
            let examples: Vec<String> = raw
                .map(|raw| {
                    raw.rows
                        .iter()
                        .filter_map(|row| row.cell(column))
                        .filter(|cell| !cell.trim().is_empty())
                        .take(3)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let role = self
                .roles
                .get(column)
                .copied()
                .unwrap_or(ColumnRole::Ignore);
            let dot = div()
                .size(px(10.))
                .rounded_full()
                .bg(super::role_color(role, cx).unwrap_or(cx.theme().border));
            list = list.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(dot)
                    .child(
                        div()
                            .w(px(200.))
                            .truncate()
                            .text_sm()
                            .child(super::column_label(column, header)),
                    )
                    .child(div().w(px(200.)).child(Select::new(select).small()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(examples.join(" · ")),
                    ),
            );
        }
        let mut body = v_flex().gap_3().child(list);
        if let Some(error) = self.role_error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(tr(error.i18n_key())),
            );
        }
        layout::card(cx, Some(tr("csv_format.section.roles")), body)
    }
}

fn filter_key(filter: &RowFilter) -> &'static str {
    match filter {
        RowFilter::OpInclude { .. } => "csv_format.filter.op_include",
        RowFilter::OpExclude { .. } => "csv_format.filter.op_exclude",
        RowFilter::AmountNonZero => "csv_format.filter.amount_non_zero",
        RowFilter::DescRegexExclude { .. } => "csv_format.filter.desc_regex_exclude",
    }
}

fn remove_button(
    page: &WeakEntity<CsvFormatPage>,
    id: &'static str,
    index: usize,
    remove: impl Fn(&mut CsvFormat, usize) + 'static,
) -> impl IntoElement {
    let page = page.clone();
    Button::new(ElementId::NamedInteger(id.into(), index as u64))
        .icon(IconName::Trash)
        .ghost()
        .xsmall()
        .on_click(move |_, window, cx| {
            update_page(&page, true, window, cx, |page| {
                remove(&mut page.format, index)
            });
        })
}
