//! Mouvements › Catégorisation (RUST/18-categorisation.md). Two tabs:
//! - "À catégoriser": uncategorized transactions grouped by normalized label, with the category
//!   proposed by the rules or learned from the history (validated by the user, never written
//!   alone), bulk categorization, rule builder with live preview, rule suggestions;
//! - "Règles": see `categorization_rules.rs`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, FontWeight, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::categorize::{
    self, Categorizer, History, LabelGroup, LabelIndex, Proposal, Reason, RulePreview,
    RuleSuggestion, SuggestConfig,
};
use paraige_core::ids::{CategoryId, RuleId, TxId};
use paraige_core::model::MatchType;
use paraige_core::snapshot::Snapshot;

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::ui::forms::{self, ChoiceSelect};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::values::BadgeKind;
use crate::ui::{feedback, filters, layout, tx_actions};

/// A rule touching more than this share of all transactions gets a warning.
const BROAD_RULE_SHARE: f64 = 0.3;
/// Shortest normalized pattern.
const MIN_PATTERN_LEN: usize = 2;
/// Suggestions shown.
const SUGGESTIONS_SHOWN: usize = 15;
const SUPPORT_CHOICES: [usize; 4] = [2, 3, 5, 10];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    ToCategorize,
    Rules,
}

/// Everything computed from one snapshot (in the background: on a large database, normalizing
/// every label takes a moment).
#[derive(Default)]
pub(super) struct Analysis {
    pub(super) index: LabelIndex,
    pub(super) groups: Vec<LabelGroup>,
    /// Per group.
    pub(super) proposals: Vec<Option<Proposal>>,
    /// Per rule: transactions whose label matches it.
    pub(super) hit_counts: HashMap<RuleId, usize>,
    /// Words that identify nothing, learned from the history (for the rule suggestions).
    pub(super) noise_words: Vec<String>,
}

impl Analysis {
    fn new(s: &Snapshot) -> Analysis {
        let started = std::time::Instant::now();
        let index = LabelIndex::new(s);
        let categorizer = Categorizer::new(&s.rules);
        let history = History::new(&index);
        let groups = categorize::uncategorized_groups(s, &index);
        let proposals = groups
            .iter()
            .map(|group| history.propose_normalized(&categorizer, &group.label))
            .collect();
        let hit_counts = categorize::rule_hit_counts(&index, &s.rules);
        log::debug!(
            "categorization analysis: {} groups in {} ms",
            groups.len(),
            started.elapsed().as_millis()
        );
        Analysis {
            index,
            groups,
            proposals,
            hit_counts,
            noise_words: history.noise_words(),
        }
    }

    /// (transaction, category) of the sure proposals.
    fn sure_proposals(&self) -> Vec<(TxId, CategoryId)> {
        self.groups
            .iter()
            .zip(&self.proposals)
            .filter_map(|(group, proposal)| Some((group, proposal.as_ref().filter(|p| p.sure)?)))
            .flat_map(|(group, proposal)| group.tx_ids.iter().map(|id| (*id, proposal.category_id)))
            .collect()
    }
}

/// One row of the left list: a group, or one transaction (detailed view).
struct Row {
    /// Normalized label (pattern proposed when the row is chosen).
    label: String,
    tx_ids: Vec<TxId>,
    proposal: Option<Proposal>,
}

pub struct CategorizationPage {
    pub(super) tab: Tab,
    pub(super) analysis: Arc<Analysis>,
    /// The analysis of the current snapshot is being computed.
    analyzing: bool,
    /// +1 per analysis started: only the latest one is kept.
    analysis_requests: u64,
    key: ViewKey,
    /// Groups (true) or one row per transaction.
    grouped: bool,
    rows: Vec<Row>,
    list: Entity<TableState<SimpleTable>>,
    selection: BTreeSet<usize>,
    bulk_category: ChoiceSelect,
    // Rule builder.
    pattern: Entity<InputState>,
    match_type: MatchType,
    rule_category: ChoiceSelect,
    preview: RulePreview,
    rule_error: Option<SharedString>,
    /// Set from a handler without window, applied at the next render.
    pending_pattern: Option<String>,
    pending_category: Option<CategoryId>,
    // Suggestions.
    min_support: usize,
    suggestions: Vec<RuleSuggestion>,
    // Rules tab (categorization_rules.rs).
    pub(super) rules_filter: Entity<InputState>,
    pub(super) rules_table: Entity<TableState<SimpleTable>>,
    pub(super) rules_shown: Vec<RuleId>,
    pub(super) rules_selection: BTreeSet<usize>,
    _subscriptions: Vec<Subscription>,
}

impl CategorizationPage {
    pub fn new(prefill: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let snapshot = app_state::data(cx).snapshot.clone();
        let page = cx.entity().downgrade();
        let list = SimpleTable::new(Vec::new(), Vec::new())
            .empty_message(tr("categorization.nothing_left"))
            .selectable(move |selection, _, cx| {
                let selection = selection.clone();
                let _ = page.update(cx, |this, cx| this.on_selection(selection, cx));
            })
            .into_state(window, cx);
        let pattern = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("categorization.pattern_placeholder"))
                .default_value(prefill.clone().unwrap_or_default())
        });
        let rules_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("categorization.rules_search")));
        let rules_table = Self::new_rules_table(window, cx);
        let bulk_category =
            forms::choice_select(forms::category_choices(&snapshot), None, window, cx);
        let rule_category =
            forms::choice_select(forms::category_choices(&snapshot), None, window, cx);

        let subscriptions = vec![
            cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.on_new_data(window, cx);
                }
                cx.notify();
            }),
            cx.subscribe_in(&pattern, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_preview(cx);
                }
            }),
            cx.subscribe_in(
                &rules_filter,
                window,
                |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.refresh_rules(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &rule_category,
                window,
                |this, _, _: &SelectEvent<Vec<forms::Choice>>, _, cx| {
                    this.rule_error = None;
                    cx.notify();
                },
            ),
        ];
        let mut page = CategorizationPage {
            tab: Tab::ToCategorize,
            analysis: Arc::new(Analysis::default()),
            analyzing: false,
            analysis_requests: 0,
            key: app_state::view_key(cx),
            grouped: true,
            rows: Vec::new(),
            list,
            selection: BTreeSet::new(),
            bulk_category,
            pattern,
            match_type: MatchType::Prefix,
            rule_category,
            preview: RulePreview::default(),
            rule_error: None,
            pending_pattern: None,
            pending_category: None,
            min_support: SuggestConfig::default().min_support,
            suggestions: Vec::new(),
            rules_filter,
            rules_table,
            rules_shown: Vec::new(),
            rules_selection: BTreeSet::new(),
            _subscriptions: subscriptions,
        };
        page.start_analysis(cx);
        page
    }

    /// Computes the analysis of the current snapshot in the background, then refreshes.
    fn start_analysis(&mut self, cx: &mut Context<Self>) {
        self.analyzing = true;
        self.analysis_requests += 1;
        let request = self.analysis_requests;
        let snapshot = app_state::data(cx).snapshot.clone();
        let task = cx
            .background_executor()
            .spawn(async move { Analysis::new(&snapshot) });
        cx.spawn(async move |this, cx| {
            let analysis = task.await;
            let _ = this.update(cx, |this, cx| {
                if request == this.analysis_requests {
                    this.analysis = Arc::new(analysis);
                    this.analyzing = false;
                    this.refresh(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// New snapshot or language: recompute, rebuild the selects.
    fn on_new_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key = app_state::view_key(cx);
        let snapshot = app_state::data(cx).snapshot.clone();
        self.start_analysis(cx);
        let keep = |select: &ChoiceSelect, cx: &App| forms::selected_value(select, cx);
        let (bulk, rule) = (keep(&self.bulk_category, cx), keep(&self.rule_category, cx));
        self.bulk_category =
            forms::choice_select(forms::category_choices(&snapshot), bulk, window, cx);
        self.rule_category =
            forms::choice_select(forms::category_choices(&snapshot), rule, window, cx);
    }

    /// Rebuilds the list, the suggestions, the preview and the rules table.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.rebuild_list(cx);
        self.compute_suggestions();
        self.update_preview(cx);
        self.refresh_rules(cx);
    }

    fn rebuild_list(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let analysis = self.analysis.clone();
        let mut rows = Vec::new();
        let mut cells = Vec::new();
        for (group, proposal) in analysis.groups.iter().zip(&analysis.proposals) {
            let proposal_cell = proposal_cell(&snapshot, proposal.as_ref());
            if self.grouped {
                cells.push(vec![
                    Cell::Text(group.label.clone().into()),
                    Cell::Text(group.tx_ids.len().to_string().into()),
                    Cell::MoneyColored(group.total),
                    Cell::Date(group.last_date),
                    proposal_cell,
                ]);
                rows.push(Row {
                    label: group.label.clone(),
                    tx_ids: group.tx_ids.clone(),
                    proposal: proposal.clone(),
                });
            } else {
                for tx in group.tx_ids.iter().filter_map(|id| snapshot.txs.get(*id)) {
                    cells.push(vec![
                        Cell::Text(tx.description.clone().into()),
                        Cell::Muted(snapshot.account_label(tx.account_id).into()),
                        Cell::MoneyConverted {
                            native: tx.amount,
                            currency: tx.currency.clone().into(),
                            value: snapshot.tx_amount(tx),
                            signed: true,
                        },
                        Cell::Date(tx.booking_date),
                        proposal_cell.clone(),
                    ]);
                    rows.push(Row {
                        label: group.label.clone(),
                        tx_ids: vec![tx.id],
                        proposal: proposal.clone(),
                    });
                }
            }
        }
        let columns = if self.grouped {
            vec![
                ColumnDef::text("label", tr("categorization.label"), 300.),
                ColumnDef::number("count", tr("categorization.count"), 60.),
                ColumnDef::number("total", tr("categorization.total"), 110.),
                ColumnDef::text("last", tr("categorization.last"), 100.),
                ColumnDef::text("proposal", tr("categorization.proposal"), 260.),
            ]
        } else {
            vec![
                ColumnDef::text("label", tr("categorization.label"), 300.),
                ColumnDef::text("account", tr("accounts.account"), 160.),
                ColumnDef::number("amount", tr("common.amount"), 110.),
                ColumnDef::text("date", tr("transactions.date"), 100.),
                ColumnDef::text("proposal", tr("categorization.proposal"), 260.),
            ]
        };
        self.rows = rows;
        self.selection.clear();
        self.list.update(cx, |state, cx| {
            state.delegate_mut().set_columns(columns);
            state.delegate_mut().set_rows(cells, None);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn on_selection(&mut self, selection: BTreeSet<usize>, cx: &mut Context<Self>) {
        // One row chosen: its label becomes the pattern of a new rule (PREFIX), and its
        // proposal the category.
        if selection.len() == 1
            && let Some(row) = selection.first().and_then(|index| self.rows.get(*index))
        {
            let (label, proposal) = (row.label.clone(), row.proposal.clone());
            self.match_type = MatchType::Prefix;
            self.set_pattern(&label, cx);
            if let Some(proposal) = proposal {
                self.set_rule_category(proposal.category_id, cx);
            }
        }
        self.selection = selection;
        cx.notify();
    }

    fn selected_tx_ids(&self) -> Vec<TxId> {
        self.selection
            .iter()
            .filter_map(|index| self.rows.get(*index))
            .flat_map(|row| row.tx_ids.iter().copied())
            .collect()
    }

    fn selected_proposals(&self) -> Vec<(TxId, CategoryId)> {
        self.selection
            .iter()
            .filter_map(|index| self.rows.get(*index))
            .filter_map(|row| Some((row, row.proposal.as_ref()?)))
            .flat_map(|(row, proposal)| row.tx_ids.iter().map(|id| (*id, proposal.category_id)))
            .collect()
    }

    /// The input needs the window to change its text: applied at the next render.
    pub(super) fn set_pattern(&mut self, pattern: &str, cx: &mut Context<Self>) {
        self.pending_pattern = Some(pattern.to_string());
        cx.notify();
    }

    fn set_rule_category(&mut self, category_id: CategoryId, cx: &mut Context<Self>) {
        self.pending_category = Some(category_id);
        cx.notify();
    }

    /// Applies `set_pattern` and `set_rule_category` (they need the window).
    fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pattern) = self.pending_pattern.take() {
            self.pattern
                .update(cx, |input, cx| input.set_value(pattern, window, cx));
            self.update_preview(cx);
        }
        if let Some(category_id) = self.pending_category.take() {
            self.rule_category.update(cx, |state, cx| {
                state.set_selected_value(&Some(category_id), window, cx);
            });
        }
    }

    pub(super) fn set_match_type(&mut self, match_type: MatchType, cx: &mut Context<Self>) {
        self.match_type = match_type;
        self.update_preview(cx);
    }

    fn update_preview(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let pattern = self.pattern.read(cx).value().to_string();
        self.preview = categorize::preview_rule(
            &self.analysis.index,
            &snapshot.rules,
            &pattern,
            self.match_type,
        );
        self.rule_error = None;
        cx.notify();
    }

    fn compute_suggestions(&mut self) {
        let labels: Vec<String> = self
            .analysis
            .groups
            .iter()
            .flat_map(|group| std::iter::repeat_n(group.label.clone(), group.tx_ids.len()))
            .collect();
        let config = SuggestConfig {
            min_support: self.min_support,
            noise_words: self.analysis.noise_words.clone(),
            ..SuggestConfig::default()
        };
        self.suggestions = categorize::suggest(&labels, &config);
        self.suggestions.truncate(SUGGESTIONS_SHOWN);
    }

    /// "Créer la règle et catégoriser": one write, the rule then the transactions.
    fn create_rule(&mut self, cx: &mut Context<Self>) {
        let pattern = self.preview.normalized_pattern.clone();
        if pattern.len() < MIN_PATTERN_LEN {
            self.rule_error = Some(tr("categorization.error.pattern"));
            cx.notify();
            return;
        }
        let Some(Some(category_id)) = forms::selected_value(&self.rule_category, cx) else {
            self.rule_error = Some(tr("categorization.error.category"));
            cx.notify();
            return;
        };
        let match_type = self.match_type;
        let shown = pattern.clone();
        let hits = self.preview.uncategorized_hits.clone();
        let count = hits.len();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| {
                    let saved =
                        paraige_store::rules::save(conn, category_id, &pattern, match_type)?;
                    paraige_store::txs::set_category(conn, &hits, Some(category_id))?;
                    Ok(saved)
                })
            },
            move |saved, cx| match saved {
                paraige_store::rules::RuleSaved::Created(_) => {
                    let message =
                        rust_i18n::t!("categorization.rule_created", count = count).into_owned();
                    feedback::notify_success(cx, message);
                }
                other => notify_existing_rule(cx, other, &shown, category_id),
            },
        );
        self.set_pattern("", cx);
    }

    /// Writes proposals (grouped by category) after the user's validation.
    fn validate(&mut self, proposals: Vec<(TxId, CategoryId)>, cx: &mut Context<Self>) {
        if proposals.is_empty() {
            return;
        }
        let count = proposals.len();
        let mut by_category: HashMap<CategoryId, Vec<TxId>> = HashMap::new();
        for (tx_id, category_id) in proposals {
            by_category.entry(category_id).or_default().push(tx_id);
        }
        app_state::run_write_then(
            cx,
            tr("transactions.category_failed"),
            move |db| {
                db.write(|conn| {
                    for (category_id, ids) in &by_category {
                        paraige_store::txs::set_category(conn, ids, Some(*category_id))?;
                    }
                    Ok(())
                })
            },
            move |_, cx| {
                let message =
                    rust_i18n::t!("transactions.category_done", count = count).into_owned();
                feedback::notify_success(cx, message);
            },
        );
    }

    fn render_to_categorize(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let sure = self.analysis.sure_proposals().len();
        let page = cx.entity().downgrade();
        // The switch and the button keep their size (the button goes to a second line if the
        // column is too narrow); the help text below, on its own line.
        let switch = filters::segmented(
            "categorization-grouped",
            vec![
                (true, tr("categorization.grouped")),
                (false, tr("categorization.detailed")),
            ],
            self.grouped,
            move |grouped: &bool, _, cx| {
                let grouped = *grouped;
                let _ = page.update(cx, |this, cx| {
                    this.grouped = grouped;
                    this.rebuild_list(cx);
                });
            },
        );
        let header = h_flex()
            .flex_wrap()
            .gap_3()
            .items_center()
            .child(div().flex_shrink_0().child(switch))
            .child(div().flex_1())
            .child(
                div().flex_shrink_0().child(
                    Button::new("validate-sure")
                        .label(
                            rust_i18n::t!("categorization.validate_sure", count = sure)
                                .into_owned(),
                        )
                        .primary()
                        .small()
                        .disabled(sure == 0)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let proposals = this.analysis.sure_proposals();
                            let count = proposals.len();
                            let page = cx.entity().downgrade();
                            feedback::confirm_dialog(
                                window,
                                cx,
                                tr("categorization.validate_sure_title"),
                                rust_i18n::t!(
                                    "categorization.validate_sure_message",
                                    count = count
                                )
                                .into_owned(),
                                tr("categorization.validate"),
                                false,
                                move |_, cx| {
                                    let proposals = proposals.clone();
                                    let _ =
                                        page.update(cx, |this, cx| this.validate(proposals, cx));
                                },
                            );
                        })),
                ),
            );

        let help = div()
            .text_sm()
            .text_color(muted)
            .child(tr("categorization.proposals_help"));
        let mut left = v_flex()
            .gap_3()
            .child(v_flex().gap_1().child(header).child(help));
        let selected = self.selected_tx_ids().len();
        if selected > 0 {
            let with_proposal = self.selected_proposals().len();
            let bar = tx_actions::category_bar(
                cx,
                selected,
                &self.bulk_category,
                cx.listener(|this, _, _, cx| {
                    if let Some(category) = forms::selected_value(&this.bulk_category, cx) {
                        tx_actions::apply_category(this.selected_tx_ids(), category, cx);
                    }
                }),
                cx.listener(|this, _, _, cx| {
                    this.selection.clear();
                    this.list.update(cx, |state, cx| {
                        state.delegate_mut().set_selection(BTreeSet::new());
                        cx.notify();
                    });
                    cx.notify();
                }),
            )
            .child(
                Button::new("validate-selection")
                    .label(
                        rust_i18n::t!("categorization.validate_selection", count = with_proposal)
                            .into_owned(),
                    )
                    .small()
                    .disabled(with_proposal == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let proposals = this.selected_proposals();
                        this.validate(proposals, cx);
                    })),
            );
            left = left.child(bar);
        }
        left = left.child(div().h(px(620.)).child(DataTable::new(&self.list)));

        let right = v_flex()
            .gap_4()
            .child(self.render_rule_builder(cx))
            .child(self.render_suggestions(cx));
        v_flex().child(layout::grid2_weighted(window, left, right, 2., 1.))
    }

    fn render_rule_builder(&mut self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let snapshot = app_state::data(cx).snapshot.clone();
        let page = cx.entity().downgrade();
        let types = [
            MatchType::Contains,
            MatchType::Prefix,
            MatchType::Suffix,
            MatchType::Exact,
        ]
        .into_iter()
        .map(|match_type| (match_type, tr(match_type.i18n_key())))
        .collect();
        let hits = self.preview.uncategorized_hits.len();
        let mut body = v_flex()
            .gap_3()
            .child(forms::form_row(
                cx,
                tr("categorization.pattern"),
                v_flex().gap_1().child(Input::new(&self.pattern)).child(
                    div().text_xs().text_color(muted).child(
                        rust_i18n::t!(
                            "categorization.compared_to",
                            pattern = self.preview.normalized_pattern.clone()
                        )
                        .into_owned(),
                    ),
                ),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("categorization.match_type"),
                filters::segmented(
                    "rule-type",
                    types,
                    self.match_type,
                    move |match_type: &MatchType, _, cx| {
                        let match_type = *match_type;
                        let _ = page.update(cx, |this, cx| this.set_match_type(match_type, cx));
                    },
                ),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("transactions.category"),
                Select::new(&self.rule_category)
                    .small()
                    .placeholder(tr("transactions.choose_category")),
                None,
            ));
        if !self.preview.normalized_pattern.is_empty() {
            let mut preview =
                v_flex()
                    .gap_1()
                    .text_sm()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(
                        rust_i18n::t!("categorization.preview_hits", count = hits).into_owned(),
                    ));
            if self.preview.categorized_hits > 0 {
                preview = preview.child(
                    div().text_color(muted).child(
                        rust_i18n::t!(
                            "categorization.preview_categorized",
                            count = self.preview.categorized_hits
                        )
                        .into_owned(),
                    ),
                );
            }
            let total = snapshot.txs.all().len().max(1);
            let touched = hits + self.preview.categorized_hits;
            if touched as f64 / total as f64 > BROAD_RULE_SHARE {
                preview = preview.child(
                    div()
                        .text_color(cx.theme().warning)
                        .child(tr("categorization.broad_rule")),
                );
            }
            // A few labels concerned.
            let mut examples: Vec<String> = self
                .preview
                .uncategorized_hits
                .iter()
                .filter_map(|id| snapshot.txs.get(*id))
                .map(|tx| tx.description.clone())
                .collect();
            examples.dedup();
            for example in examples.into_iter().take(5) {
                preview = preview.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(format!("• {example}")),
                );
            }
            body = body.child(preview);
        }
        if let Some(error) = &self.rule_error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        body = body.child(
            Button::new("create-rule")
                .label(rust_i18n::t!("categorization.create_rule", count = hits).into_owned())
                .primary()
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.create_rule(cx))),
        );
        layout::card(cx, Some(tr("categorization.new_rule")), body)
    }

    fn render_suggestions(&mut self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let page = cx.entity().downgrade();
        let supports = SUPPORT_CHOICES
            .into_iter()
            .map(|n| (n, SharedString::from(format!("≥ {n}"))))
            .collect();
        let mut body = v_flex().gap_2().child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(tr("categorization.min_support")),
                )
                .child(filters::segmented(
                    "min-support",
                    supports,
                    self.min_support,
                    move |support: &usize, _, cx| {
                        let support = *support;
                        let _ = page.update(cx, |this, cx| {
                            this.min_support = support;
                            this.compute_suggestions();
                            cx.notify();
                        });
                    },
                )),
        );
        if self.suggestions.is_empty() {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("categorization.no_suggestion")),
            );
        }
        for (index, suggestion) in self.suggestions.iter().enumerate() {
            let (pattern, match_type) = (suggestion.pattern.clone(), suggestion.match_type);
            body = body.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(crate::ui::values::badge(
                        tr(match_type.i18n_key()),
                        BadgeKind::Neutral,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(suggestion.pattern.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(suggestion.examples.join(" · ")),
                            ),
                    )
                    .child(
                        div()
                            .text_color(muted)
                            .child(suggestion.support.to_string()),
                    )
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "use-suggestion".into(),
                            index as u64,
                        ))
                        .label(tr("categorization.use"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.match_type = match_type;
                            this.set_pattern(&pattern, cx);
                        })),
                    ),
            );
        }
        layout::card(cx, Some(tr("categorization.suggestions")), body)
    }
}

/// "Courses" + "Règle" / "12/12 identiques" / "3/4 « CARREFOUR »".
fn proposal_cell(s: &Snapshot, proposal: Option<&Proposal>) -> Cell {
    let Some(proposal) = proposal else {
        return Cell::Empty;
    };
    let name = s
        .category(proposal.category_id)
        .map_or_else(|| format!("#{}", proposal.category_id), |c| c.name.clone());
    let badge = match &proposal.reason {
        Reason::Rule { .. } => tr("categorization.reason_rule").to_string(),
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
    Cell::TextBadge {
        text: name.into(),
        badge: badge.into(),
        kind: if proposal.sure {
            BadgeKind::Success
        } else {
            BadgeKind::Info
        },
    }
}

impl Render for CategorizationPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending(window, cx);
        let snapshot = app_state::data(cx).snapshot.clone();
        let page = cx.entity().downgrade();
        let to_categorize = self.analysis.index.uncategorized_count();
        let tabs = filters::segmented(
            "categorization-tab",
            vec![
                (
                    Tab::ToCategorize,
                    SharedString::from(
                        rust_i18n::t!("categorization.tab_todo", count = to_categorize)
                            .into_owned(),
                    ),
                ),
                (
                    Tab::Rules,
                    SharedString::from(
                        rust_i18n::t!("categorization.tab_rules", count = snapshot.rules.len())
                            .into_owned(),
                    ),
                ),
            ],
            self.tab,
            move |tab: &Tab, _, cx| {
                let tab = *tab;
                let _ = page.update(cx, |this, cx| {
                    this.tab = tab;
                    cx.notify();
                });
            },
        );
        let content = match self.tab {
            Tab::ToCategorize => self.render_to_categorize(window, cx),
            Tab::Rules => self.render_rules(cx),
        };
        layout::page(
            cx,
            tr("nav.categorization"),
            tabs,
            v_flex()
                .gap_4()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.analyzing {
                            tr("categorization.analyzing")
                        } else {
                            tr("categorization.help")
                        }),
                )
                .child(content),
        )
    }
}

/// A rule created again (same type and pattern): it was moved to the chosen category, or it
/// already put transactions there. Said plainly instead of failing on the unique rule.
pub fn notify_existing_rule(
    cx: &mut App,
    saved: paraige_store::rules::RuleSaved,
    pattern: &str,
    category_id: CategoryId,
) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let name = |id: CategoryId| {
        snapshot
            .category(id)
            .map(|category| category.name.clone())
            .unwrap_or_default()
    };
    let message = match saved {
        paraige_store::rules::RuleSaved::Moved { from, .. } => rust_i18n::t!(
            "categorization.rule_moved",
            pattern = pattern,
            category = name(category_id),
            from = name(from)
        ),
        _ => rust_i18n::t!(
            "categorization.rule_exists",
            pattern = pattern,
            category = name(category_id)
        ),
    };
    feedback::notify_success(cx, message.into_owned());
}
