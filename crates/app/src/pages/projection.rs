//! Projection (RUST/26-prevision.md, 26a): "et dans X ans ?". The net worth over 30 years as a
//! fan (prudent to favorable, central line), the year chosen with a slider, what the wealth is
//! made of then, the goal, and the assumptions in plain words.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::analytics::projection::{
    Hypothesis, Projection, ProjectionParams, ProjectionPoint, class_rates, projection,
};
use paraige_core::dates::{self, YearMonth};
use paraige_core::ownership::Holder;
use paraige_core::settings::ProjectionPrefs;
use paraige_core::{Money, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::pages::admin_forms::text_input;
use crate::ui::charts;
use crate::ui::mini_table::{mini_table, num_col, text_col};
use crate::ui::{filters, layout, locale, palette, values};

/// The projection always covers 30 years; the slider picks the year shown.
const YEARS: u32 = 30;

pub struct ProjectionPage {
    owner: Option<Holder>,
    /// The owner filter was changed on the page: it no longer follows the default choice.
    owner_chosen: bool,
    /// Year shown (1..=30), follows the slider while it moves.
    year: u32,
    projection: Projection,
    slider: Entity<SliderState>,
    savings_input: Entity<InputState>,
    target_input: Entity<InputState>,
    show_returns: bool,
    key: ViewKey,
    _subscriptions: Vec<Subscription>,
}

fn prefs(cx: &App) -> ProjectionPrefs {
    app_state::settings(cx).projection
}

fn save_prefs(cx: &mut App, change: impl FnOnce(&mut ProjectionPrefs)) {
    let mut settings = app_state::settings(cx).clone();
    change(&mut settings.projection);
    app_state::save_settings(settings, cx);
}

fn params(prefs: &ProjectionPrefs, owner: Option<Holder>) -> ProjectionParams {
    ProjectionParams {
        owner,
        years: YEARS,
        monthly_savings: prefs.monthly_savings_cents.map(Money::from_cents),
        invested_share: prefs.invested_pct.map(|pct| f64::from(pct) / 100.0),
        inflation: f64::from(prefs.inflation_bp) / 10_000.0,
    }
}

fn money(euros: f64) -> Money {
    Money::from_cents((euros * 100.0).round() as i64)
}

/// A projected amount, to the hundred euros: more precision would be misleading.
fn estimate(euros: f64, signed: bool, cx: &App) -> String {
    let rounded = (euros / 100.0).round() * 100.0;
    format::money_whole(money(rounded), signed, locale(cx))
}

/// The amount typed: `Some(None)` when empty (back to the default), `None` when invalid.
fn typed_amount(text: &str) -> Option<Option<i64>> {
    if text.trim().is_empty() {
        return Some(None);
    }
    Money::parse_user_input(text)
        .ok()
        .map(|amount| Some(amount.cents()))
}

impl ProjectionPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = prefs(cx);
        let year = current.horizon_years.clamp(1, YEARS);
        let locale = locale(cx);
        let amount_text = |cents: Option<i64>| {
            cents.map_or_else(String::new, |cents| {
                format::decimal(Money::from_cents(cents).to_decimal(), 0, locale)
            })
        };
        let savings_input = text_input(
            &amount_text(current.monthly_savings_cents),
            &tr("projection.savings_placeholder"),
            window,
            cx,
        );
        let target_input = text_input(
            &amount_text(current.target_cents),
            &tr("projection.target_placeholder"),
            window,
            cx,
        );
        let slider = cx.new(|_| {
            SliderState::new()
                .min(1.0)
                .max(YEARS as f32)
                .step(1.0)
                .default_value(year as f32)
        });
        let on_amount = |set: fn(&mut ProjectionPrefs, Option<i64>)| {
            move |_: &mut ProjectionPage,
                  input: &Entity<InputState>,
                  event: &InputEvent,
                  _: &mut Window,
                  cx: &mut Context<ProjectionPage>| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                    && let Some(value) = typed_amount(&input.read(cx).value())
                {
                    save_prefs(cx, |prefs| set(prefs, value));
                }
            }
        };
        let subscriptions = vec![
            cx.observe_global_in::<AppData>(window, |this: &mut Self, _, cx| {
                // New data, language, or a choice saved in the settings.
                this.key = app_state::view_key(cx);
                this.refresh(cx);
            }),
            cx.subscribe_in(
                &slider,
                window,
                |this, _, event: &SliderEvent, _, cx| match event {
                    SliderEvent::Change(value) => {
                        this.year = (value.start().round() as u32).clamp(1, YEARS);
                        cx.notify();
                    }
                    SliderEvent::Release(value) => {
                        let year = (value.start().round() as u32).clamp(1, YEARS);
                        save_prefs(cx, |prefs| prefs.horizon_years = year);
                    }
                },
            ),
            cx.subscribe_in(
                &savings_input,
                window,
                on_amount(|prefs, value| prefs.monthly_savings_cents = value),
            ),
            cx.subscribe_in(
                &target_input,
                window,
                on_amount(|prefs, value| prefs.target_cents = value),
            ),
        ];
        let owner = crate::ui::filters::default_holder(cx);
        let projection = projection(
            &app_state::data(cx).snapshot,
            &params(&current, owner),
            dates::today(),
        );
        ProjectionPage {
            owner,
            owner_chosen: false,
            year,
            projection,
            slider,
            savings_input,
            target_input,
            show_returns: false,
            key: app_state::view_key(cx),
            _subscriptions: subscriptions,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        // Until changed on the page, the filter follows the default choice: the page may have
        // opened before the data was loaded (Home, at start).
        if !self.owner_chosen {
            self.owner = crate::ui::filters::default_holder(cx);
        }
        let params = params(&prefs(cx), self.owner);
        self.projection = projection(&app_state::data(cx).snapshot, &params, dates::today());
        cx.notify();
    }

    fn point(&self, hypothesis: Hypothesis) -> ProjectionPoint {
        self.projection
            .at_years(hypothesis, self.year)
            .copied()
            .unwrap_or_default()
    }

    fn today(&self) -> ProjectionPoint {
        self.projection.path(Hypothesis::Central)[0]
    }

    /// The headline: the central value of the chosen year, its range, the change since today;
    /// the slider; the fan chart.
    fn render_hero(&self, cx: &App) -> Div {
        let locale = locale(cx);
        let muted = cx.theme().muted_foreground;
        let central = self.point(Hypothesis::Central);
        let (low, high) = (
            self.point(Hypothesis::Prudent),
            self.point(Hypothesis::Favorable),
        );
        let today = self.today().net();
        let compact = |euros: f64| format::money_compact(euros, locale);
        let title = if self.year == 1 {
            rust_i18n::t!("projection.in_one_year", year = central.date.year()).into_owned()
        } else {
            rust_i18n::t!(
                "projection.in_year",
                count = self.year,
                year = central.date.year()
            )
            .into_owned()
        };
        let change = central.net() - today;
        let multiple = (today > 0.0).then(|| central.net() / today);

        let headline = v_flex()
            .gap_1()
            .child(div().text_sm().text_color(muted).child(title))
            .child(
                h_flex()
                    .items_baseline()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_features(values::tabular_numbers())
                            .child(estimate(central.net(), false, cx)),
                    )
                    .child(
                        div()
                            .text_color(if change < 0.0 {
                                cx.theme().danger
                            } else {
                                cx.theme().success
                            })
                            .child(estimate(change, true, cx)),
                    )
                    .children(multiple.map(|m| {
                        div().text_sm().text_color(muted).child(
                            rust_i18n::t!(
                                "projection.multiple",
                                value = paraige_core::Decimal::from_f64_retain(m)
                                    .map(|m| format::decimal(m.round_dp(1), 1, locale))
                                    .unwrap_or_default()
                            )
                            .into_owned(),
                        )
                    })),
            )
            .child(
                div().text_sm().text_color(muted).child(
                    rust_i18n::t!(
                        "projection.range",
                        low = compact(low.net()),
                        high = compact(high.net()),
                        today = compact(today)
                    )
                    .into_owned(),
                ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(tr("projection.tax_note")),
            );

        let slider = h_flex()
            .gap_3()
            .items_center()
            .text_xs()
            .text_color(muted)
            .child(tr("projection.one_year"))
            .child(div().flex_1().child(Slider::new(&self.slider).horizontal()))
            .child(rust_i18n::t!("projection.years", count = YEARS).into_owned());

        // One point a year, the year as label.
        let path = |h| self.projection.path(h);
        let yearly = |h| -> Vec<f64> { path(h).iter().step_by(12).map(|p| p.net()).collect() };
        let labels = path(Hypothesis::Central)
            .iter()
            .step_by(12)
            .map(|p| SharedString::from(p.date.year().to_string()))
            .collect();
        let target = prefs(cx).target_cents.map(|cents| cents as f64 / 100.0);
        let chart = charts::fan(
            cx,
            "projection-fan",
            charts::Fan {
                labels,
                low: yearly(Hypothesis::Prudent),
                mid: yearly(Hypothesis::Central),
                high: yearly(Hypothesis::Favorable),
                names: Hypothesis::ALL.map(|h| tr(h.i18n_key())),
                target,
            },
        );
        let primary = cx.theme().primary;
        let mut band = primary;
        band.a = 0.22;
        let legend_item = |swatch: Div, label: SharedString| {
            h_flex().gap_2().items_center().child(swatch).child(label)
        };
        let mut legend = h_flex()
            .gap_5()
            .flex_wrap()
            .text_xs()
            .text_color(muted)
            .child(legend_item(
                div().w(px(16.)).h(px(3.)).rounded_full().bg(primary),
                tr("projection.legend_central"),
            ))
            .child(legend_item(
                div().w(px(16.)).h(px(10.)).rounded_sm().bg(band),
                tr("projection.legend_range"),
            ));
        if target.is_some() {
            let dash = || div().w(px(4.)).h(px(1.5)).bg(muted);
            legend = legend.child(legend_item(
                h_flex()
                    .w(px(16.))
                    .gap(px(2.))
                    .child(dash())
                    .child(dash())
                    .child(dash()),
                tr("projection.legend_target"),
            ));
        }
        layout::card(
            cx,
            None,
            v_flex()
                .gap_5()
                .child(headline)
                .child(slider)
                .child(v_flex().gap_2().child(chart).child(legend)),
        )
    }

    /// Today and the chosen year side by side: what the wealth is made of (central hypothesis).
    fn render_composition(&self, cx: &App) -> Div {
        let locale = locale(cx);
        let muted = cx.theme().muted_foreground;
        let today = self.today();
        let then = self.point(Hypothesis::Central);
        let parts =
            |p: &ProjectionPoint| [p.investments.max(0.0), p.cash.max(0.0), p.goods.max(0.0)];
        let widest = parts(&today)
            .iter()
            .sum::<f64>()
            .max(parts(&then).iter().sum::<f64>())
            .max(1.0);
        let colors: Vec<_> = (0..3).map(|i| palette::series(i, cx)).collect();
        let bar = |p: &ProjectionPoint, label: String| {
            let mut track = h_flex()
                .h(px(14.))
                .w_full()
                .rounded_sm()
                .overflow_hidden()
                .gap(px(2.));
            for (index, value) in parts(p).iter().enumerate() {
                if *value > 0.0 {
                    track = track.child(
                        div()
                            .h_full()
                            .flex_basis(gpui_kit::relative((*value / widest) as f32))
                            .flex_shrink_0()
                            .bg(colors[index]),
                    );
                }
            }
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child(div().text_color(muted).child(label))
                        .child(div().font_weight(FontWeight::MEDIUM).child(estimate(
                            p.net(),
                            false,
                            cx,
                        ))),
                )
                .child(track)
        };
        let value_of = |p: &ProjectionPoint, index: usize| match index {
            0 => p.investments,
            1 => p.cash,
            2 => p.goods,
            _ => -p.debts,
        };
        let labels = [
            tr("projection.investments"),
            tr("projection.cash"),
            tr("projection.goods"),
            tr("projection.debts"),
        ];
        let column = |content: AnyElement| div().w(px(110.)).flex().justify_end().child(content);
        let mut rows = v_flex().gap_1().text_sm().child(
            h_flex()
                .text_xs()
                .text_color(muted)
                .child(div().flex_1())
                .child(column(tr("projection.now").into_any_element()))
                .child(column(then.date.year().to_string().into_any_element())),
        );
        for (index, label) in labels.into_iter().enumerate() {
            let color = colors.get(index).copied().unwrap_or(cx.theme().danger);
            rows = rows.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().size(px(8.)).rounded_full().bg(color))
                    .child(div().flex_1().text_color(muted).child(label))
                    .child(column(
                        div()
                            .text_color(muted)
                            .child(format::money_compact(value_of(&today, index), locale))
                            .into_any_element(),
                    ))
                    .child(column(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format::money_compact(value_of(&then, index), locale))
                            .into_any_element(),
                    )),
            );
        }
        layout::card(
            cx,
            Some(
                rust_i18n::t!("projection.composition_title", year = then.date.year())
                    .into_owned()
                    .into(),
            ),
            v_flex()
                .gap_4()
                .child(bar(&today, tr("projection.now").to_string()))
                .child(bar(&then, then.date.year().to_string()))
                .child(rows),
        )
    }

    fn render_target(&self, cx: &App) -> Div {
        let locale = locale(cx);
        let muted = cx.theme().muted_foreground;
        let body = v_flex().gap_3().child(
            h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(div().text_color(muted).child(tr("projection.target_label")))
                .child(
                    div()
                        .w(px(150.))
                        .child(Input::new(&self.target_input).small()),
                ),
        );
        let Some(target) = prefs(cx).target_cents.map(|cents| cents as f64 / 100.0) else {
            return layout::card(
                cx,
                Some(tr("projection.target_title")),
                body.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(tr("projection.target_help")),
                ),
            );
        };
        let start = self.projection.inputs.start;
        let when = |hypothesis| self.projection.reached(hypothesis, target);
        let year = |hypothesis| when(hypothesis).map(|date| date.year().to_string());
        let (sentence, detail) = match when(Hypothesis::Central) {
            Some(date) if date == start => (tr("projection.reached_already").to_string(), None),
            Some(date) => {
                let detail = match (year(Hypothesis::Favorable), year(Hypothesis::Prudent)) {
                    (Some(early), Some(late)) if early != late => Some(
                        rust_i18n::t!("projection.reached_range", early = early, late = late)
                            .into_owned(),
                    ),
                    (Some(_), None) => Some(tr("projection.reached_maybe").to_string()),
                    _ => None,
                };
                (
                    rust_i18n::t!(
                        "projection.reached",
                        month = format::month_label(YearMonth::of(date), locale)
                    )
                    .into_owned(),
                    detail,
                )
            }
            None => (
                rust_i18n::t!("projection.not_reached", years = YEARS).into_owned(),
                None,
            ),
        };
        let body = body
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(sentence),
            )
            .children(detail.map(|detail| div().text_sm().text_color(muted).child(detail)));
        layout::card(cx, Some(tr("projection.target_title")), body)
    }

    /// The assumptions in plain words, each with its control.
    fn render_assumptions(&self, cx: &mut Context<Self>) -> Div {
        let locale = locale(cx);
        let inputs = &self.projection.inputs;
        let current = prefs(cx);
        let muted = cx.theme().muted_foreground;
        let money_text = |amount: Money| format::money(amount, locale);
        let row = |label: SharedString, control: AnyElement, note: Option<String>| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .flex_wrap()
                        .child(div().w(px(200.)).text_sm().child(label))
                        .child(control),
                )
                .children(
                    note.map(|note| div().pl(px(216.)).text_xs().text_color(muted).child(note)),
                )
        };

        let savings_note = if inputs.savings_measured {
            rust_i18n::t!(
                "projection.savings_measured",
                from = format::date(inputs.measured_from, locale),
                to = format::date(inputs.measured_to, locale)
            )
            .into_owned()
        } else {
            rust_i18n::t!(
                "projection.savings_typed",
                amount = money_text(inputs.measured_savings)
            )
            .into_owned()
        };
        let savings = row(
            tr("projection.savings"),
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div().text_lg().font_weight(FontWeight::MEDIUM).child(
                        rust_i18n::t!(
                            "projection.per_month",
                            amount = format::money_whole(inputs.monthly_savings, false, locale)
                        )
                        .into_owned(),
                    ),
                )
                .child(
                    div()
                        .w(px(130.))
                        .child(Input::new(&self.savings_input).small()),
                )
                .into_any_element(),
            Some(savings_note),
        );

        let measured_pct = (inputs.invested_share * 100.0).round() as u32;
        let current_label = if inputs.share_measured {
            rust_i18n::t!("projection.share_current", pct = measured_pct)
        } else {
            rust_i18n::t!("projection.share_current_short")
        };
        let share_choices: Vec<(Option<u32>, SharedString)> =
            std::iter::once((None, current_label.into_owned().into()))
                .chain([0, 25, 50, 75, 100].map(|pct| (Some(pct), format!("{pct} %").into())))
                .collect();
        let share = row(
            tr("projection.invested_share"),
            filters::segmented(
                "projection-share",
                share_choices,
                current.invested_pct,
                |pct, _, cx| {
                    let pct = *pct;
                    save_prefs(cx, |prefs| prefs.invested_pct = pct);
                },
            )
            .into_any_element(),
            Some(tr("projection.share_note").to_string()),
        );
        let inflation_choices: Vec<(u32, SharedString)> = [100, 200, 300]
            .map(|bp| (bp, format!("{} %", bp / 100).into()))
            .to_vec();
        let inflation = row(
            tr("projection.inflation"),
            filters::segmented(
                "projection-inflation",
                inflation_choices,
                current.inflation_bp,
                |bp, _, cx| {
                    let bp = *bp;
                    save_prefs(cx, |prefs| prefs.inflation_bp = bp);
                },
            )
            .into_any_element(),
            Some(tr("projection.constant_euros").to_string()),
        );
        let mut body = v_flex()
            .gap_4()
            .child(savings)
            .child(share)
            .child(inflation);
        for loan in &inputs.loans {
            body = body.child(
                div().text_sm().child(
                    rust_i18n::t!(
                        "projection.loan_end",
                        name = loan.name.clone(),
                        month = format::month_label(YearMonth::of(loan.end), locale),
                        amount = money_text(loan.installment)
                    )
                    .into_owned(),
                ),
            );
        }
        body = body.child(
            div()
                .text_xs()
                .text_color(muted)
                .child(tr("projection.explain")),
        );

        // Returns used, folded by default.
        let pct = |rate: f64| format::percent(rate * 100.0, 1, locale);
        let mut headers = vec![text_col(tr("projection.class"), 200.)];
        headers.extend(
            Hypothesis::ALL
                .iter()
                .map(|hypothesis| num_col(tr(hypothesis.i18n_key()), 110.)),
        );
        let mut rows: Vec<Vec<AnyElement>> = inputs
            .investments
            .keys()
            .chain(inputs.goods.keys())
            .map(|asset_type| {
                let mut row = vec![div().child(tr(asset_type.i18n_key())).into_any_element()];
                row.extend(
                    class_rates(*asset_type)
                        .iter()
                        .map(|rate| div().child(pct(*rate)).into_any_element()),
                );
                row
            })
            .collect();
        let mut cash_row = vec![div().child(tr("projection.cash")).into_any_element()];
        cash_row.extend((0..3).map(|_| div().child(pct(inputs.cash_rate)).into_any_element()));
        rows.push(cash_row);
        let page = cx.entity().downgrade();
        let returns = layout::collapsible_card(
            cx,
            "projection-returns",
            tr("projection.returns_title"),
            self.show_returns,
            move |_, cx| {
                let _ = page.update(cx, |this, cx| {
                    this.show_returns = !this.show_returns;
                    cx.notify();
                });
            },
            None,
            mini_table(cx, &headers, rows, None),
        );
        v_flex()
            .gap_4()
            .child(layout::card(cx, Some(tr("projection.hypotheses")), body))
            .child(returns)
    }
}

impl Render for ProjectionPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity().downgrade();
        let actions = filters::owner_filter(cx, self.owner, move |owner, _, cx| {
            let owner = *owner;
            let _ = page.update(cx, |this, cx| {
                this.owner = owner;
                this.owner_chosen = true;
                this.refresh(cx);
            });
        });
        let hero = self.render_hero(cx);
        let composition = self.render_composition(cx);
        let target = self.render_target(cx);
        let assumptions = self.render_assumptions(cx);
        let inputs = &self.projection.inputs;
        let thin = inputs.thin_history().then(|| {
            let mut text = vec![tr("projection.thin_history").to_string()];
            if inputs.measured_months_with_data < 3 {
                text.push(
                    rust_i18n::t!(
                        "projection.thin_months",
                        months = inputs.measured_months_with_data
                    )
                    .into_owned(),
                );
            }
            if !inputs.measured_income.is_positive() {
                text.push(tr("projection.thin_income").to_string());
            }
            text.push(tr("projection.thin_typed").to_string());
            layout::banner(cx, text.join(" "))
        });
        let content = v_flex()
            .gap_4()
            .children(thin)
            .child(hero)
            .child(layout::grid2_weighted(window, composition, target, 3., 2.))
            .child(assumptions)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("projection.warning")),
            );
        layout::page(cx, tr("nav.projection"), actions, content)
    }
}
