//! Catégorisation › Règles (RUST/18-categorisation.md): search, number of transactions per
//! rule, edit, delete, "Tester" (back to the rule builder with this rule).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};
use paraige_core::ids::RuleId;
use paraige_core::model::{CategoryRule, MatchType};
use paraige_core::text::search_key;

use super::categorization::{CategorizationPage, Tab};
use crate::app_state;
use crate::i18n::tr;
use crate::pages::admin_forms::{open_sheet, text_input};
use crate::ui::forms::{self, ChoiceSelect};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::{feedback, filters};

impl CategorizationPage {
    pub(super) fn new_rules_table(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TableState<SimpleTable>> {
        let page = cx.entity().downgrade();
        SimpleTable::new(
            vec![
                ColumnDef::text("pattern", tr("categorization.pattern"), 300.),
                ColumnDef::text("type", tr("categorization.match_type"), 120.),
                ColumnDef::text("category", tr("transactions.category"), 200.),
                ColumnDef::number("hits", tr("categorization.hits"), 110.),
                ColumnDef::text("created", tr("categorization.created"), 110.),
            ],
            Vec::new(),
        )
        .empty_message(tr("categorization.no_rule"))
        .selectable(move |selection, _, cx| {
            let selection = selection.clone();
            let _ = page.update(cx, |this, cx| {
                this.rules_selection = selection;
                cx.notify();
            });
        })
        .into_state(window, cx)
    }

    /// Fills the rules table (filtered by the search text).
    pub(super) fn refresh_rules(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let needle = search_key(&self.rules_filter.read(cx).value());
        let mut shown = Vec::new();
        let mut rows = Vec::new();
        for rule in snapshot.rules.iter().rev() {
            let category = snapshot
                .category(rule.category_id)
                .map_or_else(|| format!("#{}", rule.category_id), |c| c.name.clone());
            if !needle.is_empty()
                && !search_key(&rule.pattern).contains(&needle)
                && !search_key(&category).contains(&needle)
            {
                continue;
            }
            shown.push(rule.id);
            let hits = self.analysis.hit_counts.get(&rule.id).copied().unwrap_or(0);
            let created = rule
                .created_at
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .date();
            rows.push(vec![
                Cell::Text(rule.pattern.clone().into()),
                Cell::Muted(tr(rule.match_type.i18n_key())),
                Cell::Text(category.into()),
                Cell::Text(hits.to_string().into()),
                Cell::Date(created),
            ]);
        }
        self.rules_shown = shown;
        self.rules_selection.clear();
        self.rules_table.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows, None);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn selected_rules(&self, cx: &App) -> Vec<CategoryRule> {
        let snapshot = app_state::data(cx).snapshot.clone();
        self.rules_selection
            .iter()
            .filter_map(|index| self.rules_shown.get(*index))
            .filter_map(|id| snapshot.rules.iter().find(|rule| rule.id == *id).cloned())
            .collect()
    }

    pub(super) fn render_rules(&mut self, cx: &mut Context<Self>) -> Div {
        let selected = self.selected_rules(cx);
        let one = (selected.len() == 1).then(|| selected[0].clone());
        let (edit_rule, test_rule) = (one.clone(), one.clone());
        let ids: Vec<RuleId> = selected.iter().map(|rule| rule.id).collect();
        let count = ids.len();
        let actions = h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(320.)).child(Input::new(&self.rules_filter)))
            .child(div().flex_1())
            .child(
                Button::new("test-rule")
                    .label(tr("categorization.test_rule"))
                    .small()
                    .disabled(one.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(rule) = &test_rule {
                            this.tab = Tab::ToCategorize;
                            this.set_match_type(rule.match_type, cx);
                            this.set_pattern(&rule.pattern, cx);
                        }
                    })),
            )
            .child(
                Button::new("edit-rule")
                    .label(tr("admin.edit"))
                    .small()
                    .disabled(one.is_none())
                    .on_click(move |_, window, cx| {
                        if let Some(rule) = &edit_rule {
                            RuleForm::open(rule.clone(), window, cx);
                        }
                    }),
            )
            .child(
                Button::new("delete-rules")
                    .label(rust_i18n::t!("admin.delete_selection", count = count).into_owned())
                    .danger()
                    .small()
                    .disabled(count == 0)
                    .on_click(move |_, window, cx| {
                        let ids = ids.clone();
                        feedback::confirm_dialog(
                            window,
                            cx,
                            tr("categorization.delete_rules_title"),
                            rust_i18n::t!("categorization.delete_rules_message", count = count)
                                .into_owned(),
                            tr("admin.delete"),
                            true,
                            move |_, cx| {
                                let ids = ids.clone();
                                app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                                    db.write(|conn| {
                                        for id in &ids {
                                            paraige_store::rules::delete(conn, *id)?;
                                        }
                                        Ok(())
                                    })
                                });
                            },
                        );
                    }),
            );
        v_flex()
            .gap_3()
            .child(actions)
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("categorization.rules_help")),
            )
            .child(div().h(px(640.)).child(DataTable::new(&self.rules_table)))
    }
}

/// Edit a rule: pattern, type, category.
struct RuleForm {
    rule: CategoryRule,
    pattern: Entity<InputState>,
    match_type: MatchType,
    category: ChoiceSelect,
    error: Option<SharedString>,
}

impl RuleForm {
    fn open(rule: CategoryRule, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let pattern = text_input(&rule.pattern, "", window, cx);
        let category = forms::choice_select(
            forms::category_choices(&snapshot),
            Some(Some(rule.category_id)),
            window,
            cx,
        );
        let match_type = rule.match_type;
        let form = cx.new(|_| RuleForm {
            rule,
            pattern,
            match_type,
            category,
            error: None,
        });
        open_sheet(tr("categorization.edit_rule"), form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pattern = self.pattern.read(cx).value().trim().to_string();
        if paraige_core::categorize::normalize(&pattern).len() < 2 {
            self.error = Some(tr("categorization.error.pattern"));
            cx.notify();
            return;
        }
        let Some(Some(category_id)) = forms::selected_value(&self.category, cx) else {
            self.error = Some(tr("categorization.error.category"));
            cx.notify();
            return;
        };
        let rule = CategoryRule {
            pattern,
            category_id,
            match_type: self.match_type,
            ..self.rule.clone()
        };
        // Type and pattern are unique: an edit must not turn this rule into another one.
        let snapshot = app_state::data(cx).snapshot.clone();
        if let Some(other) = snapshot.rules.iter().find(|other| {
            other.id != rule.id
                && other.match_type == rule.match_type
                && other.pattern == rule.pattern
        }) {
            let category = snapshot
                .category(other.category_id)
                .map(|category| category.name.clone())
                .unwrap_or_default();
            self.error = Some(
                rust_i18n::t!("categorization.error.rule_taken", category = category)
                    .into_owned()
                    .into(),
            );
            cx.notify();
            return;
        }
        app_state::run_write(cx, tr("admin.save_failed"), move |db| {
            db.write(|conn| paraige_store::rules::update(conn, &rule))
        });
        window.close_sheet(cx);
    }
}

impl Render for RuleForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = cx.entity().downgrade();
        let types = [
            MatchType::Contains,
            MatchType::Prefix,
            MatchType::Suffix,
            MatchType::Exact,
        ]
        .into_iter()
        .map(|match_type| (match_type, tr(match_type.i18n_key())))
        .collect();
        let mut body = v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("categorization.pattern"),
                Input::new(&self.pattern),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("categorization.match_type"),
                filters::segmented("edit-rule-type", types, self.match_type, move |t, _, cx| {
                    let match_type = *t;
                    let _ = form.update(cx, |this, cx| {
                        this.match_type = match_type;
                        cx.notify();
                    });
                }),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("transactions.category"),
                Select::new(&self.category),
                None,
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("categorization.edit_rule_help")),
            );
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        body.child(forms::form_actions(
            Button::new("save")
                .label(tr("common.save"))
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            Button::new("cancel")
                .label(tr("common.cancel"))
                .ghost()
                .on_click(|_, window, cx| window.close_sheet(cx)),
        ))
    }
}
