//! Gallery (debug builds only, `cmd-shift-g`): every UI building block with fake data, to check
//! them in light and dark themes. Not a real page: no user data is shown.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::table::TableDelegate as _;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::chart_data::PeriodRange;
use paraige_core::ownership::Holder;
use paraige_core::ownership::sole_owner;
use paraige_core::{Date, Money, YearMonth, dates};

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::ui::charts::{self, Item, Series};
use crate::ui::forms::{self, ChoiceSelect, OwnershipEditor};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::values::{self, BadgeKind};
use crate::ui::{feedback, filters, kpi, layout, palette};

pub struct GalleryPage {
    section: Section,
    owner: Option<Holder>,
    year: Option<i16>,
    period: PeriodRange,
    month: YearMonth,
    table: Entity<TableState<SimpleTable>>,
    /// 20 years of daily dates, and three series over them.
    dates: Vec<Date>,
    series: Vec<Vec<f64>>,
    form: DemoForm,
    _data: Subscription,
}

struct DemoForm {
    name: Entity<InputState>,
    amount: Entity<InputState>,
    category: ChoiceSelect,
    account: ChoiceSelect,
    bank: ChoiceSelect,
    owners: Entity<OwnershipEditor>,
    name_error: Option<SharedString>,
    amount_error: Option<SharedString>,
    owners_error: Option<SharedString>,
}

impl GalleryPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = demo_table().into_state(window, cx);
        let (dates, series) = demo_series();
        let snapshot = app_state::data(cx).snapshot.clone();
        let first_owner = snapshot.owners.first().map_or(1, |owner| owner.id);
        let form = DemoForm {
            name: cx
                .new(|cx| InputState::new(window, cx).placeholder(tr("gallery.name_placeholder"))),
            amount: cx.new(|cx| InputState::new(window, cx).placeholder("1 234,56")),
            category: forms::choice_select(
                forms::category_choices(&snapshot),
                Some(None),
                window,
                cx,
            ),
            account: forms::choice_select(
                forms::account_choices(&snapshot, dates::today(), crate::ui::locale(cx)),
                None,
                window,
                cx,
            ),
            bank: forms::choice_select(forms::bank_choices(&snapshot), None, window, cx),
            owners: cx.new(|cx| OwnershipEditor::new(&sole_owner(first_owner), window, cx)),
            name_error: None,
            amount_error: None,
            owners_error: None,
        };
        GalleryPage {
            section: Section::from_start_page(),
            owner: None,
            year: None,
            period: PeriodRange::default(),
            month: YearMonth::current(),
            table,
            dates,
            series,
            form,
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }

    /// Empties the table (to see its empty state), or fills it again.
    fn toggle_table_rows(&mut self, cx: &mut Context<Self>) {
        let empty = self.table.read(cx).delegate().rows_count(cx) == 0;
        let (rows, footer) = if empty {
            demo_rows()
        } else {
            (Vec::new(), None)
        };
        self.table.update(cx, |table, cx| {
            table.delegate_mut().set_rows(rows, footer);
            table.refresh(cx);
        });
    }

    /// Checks the demo form like a real one: errors under the fields, success notice otherwise.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let form = &mut self.form;
        let name = form.name.read(cx).value();
        form.name_error = name.trim().is_empty().then(|| tr("input_error.empty"));
        form.amount_error = Money::parse_user_input(&form.amount.read(cx).value())
            .err()
            .map(|error| tr(error.i18n_key()));
        form.owners_error = form.owners.read(cx).value(cx).err();
        if form.name_error.is_none() && form.amount_error.is_none() && form.owners_error.is_none() {
            feedback::notify_success(cx, tr("gallery.form_ok"));
        }
        cx.notify();
    }

    fn render_values(&self, cx: &mut Context<Self>) -> Div {
        let money = Money::from_cents;
        h_flex()
            .flex_wrap()
            .gap_6()
            .items_center()
            .child(values::money(cx, money(123_456)))
            .child(values::money_colored(cx, money(4_210)))
            .child(values::money_colored(cx, money(-12_550)))
            .child(values::money_colored(cx, Money::ZERO))
            .child(values::money_vs(cx, money(80_000), money(100_000)))
            .child(values::percent_colored(cx, Some(12.5)))
            .child(values::percent_colored(cx, Some(-3.2)))
            .child(values::percent_colored(cx, None))
            .child(values::badge("Info", BadgeKind::Info))
            .child(values::badge(
                "Bloqué jusqu'au 31/12/2026",
                BadgeKind::Warning,
            ))
            .child(values::badge("Erreur", BadgeKind::Danger))
            .child(values::badge("OK", BadgeKind::Success))
            .child(values::badge("Neutre", BadgeKind::Neutral))
            .child(div().child(values::date_text(cx, dates::today())))
            .child(
                h_flex()
                    .gap_0p5()
                    .child(div().size_4().rounded_sm().bg(cx.theme().muted))
                    .children((1..=4).map(|level| {
                        div()
                            .size_4()
                            .rounded_sm()
                            .bg(palette::sequential(level, cx))
                    })),
            )
    }

    /// What the editor currently holds, written as in lists ("Alex 50 % · Eva 50 %").
    fn render_owners_label(&self, cx: &mut Context<Self>) -> Div {
        let text = match self.form.owners.read(cx).value(cx) {
            Ok(owners) => forms::owners_label(
                &app_state::data(cx).snapshot,
                &owners,
                crate::ui::locale(cx),
            ),
            Err(error) => error.to_string(),
        };
        div().text_sm().child(format!("→ {text}"))
    }

    fn render_filters(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_3()
            .child(filters::owner_filter(
                cx,
                self.owner,
                cx.listener(|this, owner: &Option<Holder>, _, cx| {
                    this.owner = *owner;
                    cx.notify();
                }),
            ))
            .child(filters::year_filter(
                &[2026, 2025, 2024, 2023],
                self.year,
                cx.listener(|this, year: &Option<i16>, _, cx| {
                    this.year = *year;
                    cx.notify();
                }),
            ))
            .child(filters::period_range(
                self.period,
                cx.listener(|this, period: &PeriodRange, _, cx| {
                    this.period = *period;
                    cx.notify();
                }),
            ))
            .child(filters::month_nav(
                cx,
                self.month,
                cx.listener(|this, month: &YearMonth, _, cx| {
                    this.month = *month;
                    cx.notify();
                }),
            ))
    }

    fn render_charts(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // Pie with 9 slices: the two smallest are grouped into "Autres".
        let slices: Vec<Item> = [420.0, 310.0, 180.0, 150.0, 90.0, 60.0, 45.0, 20.0, 10.0]
            .into_iter()
            .enumerate()
            .map(|(index, value)| Item {
                label: format!("Catégorie {}", index + 1).into(),
                value,
                color: palette::series(index, cx),
            })
            .collect();
        let slices = charts::group_others(slices, cx);

        let names = ["Compte courant", "Livret A", "Assurance vie"];
        let series: Vec<Series> = self
            .series
            .iter()
            .enumerate()
            .map(|(index, values)| Series {
                name: names[index].into(),
                values: values.clone(),
                color: palette::series(index, cx),
            })
            .collect();
        let legend: Vec<Item> = series
            .iter()
            .map(|one| Item {
                label: one.name.clone(),
                value: *one.values.last().unwrap_or(&0.0),
                color: one.color,
            })
            .collect();

        let months: Vec<Item> = (1..=12)
            .map(|month| Item {
                label: paraige_core::format::month_short(month, crate::ui::locale(cx)).into(),
                value: 1_500.0 + f64::from(month) * 120.0,
                color: palette::series(0, cx),
            })
            .collect();

        let mut nodes = vec![
            Item {
                label: "Salaire".into(),
                value: 0.0,
                color: palette::series(2, cx),
            },
            Item {
                label: "Loyers".into(),
                value: 0.0,
                color: palette::series(2, cx),
            },
            Item {
                label: "Remboursements".into(),
                value: 0.0,
                color: palette::series(2, cx),
            },
            Item {
                label: "Budget".into(),
                value: 0.0,
                color: palette::series(0, cx),
            },
        ];
        let mut links = vec![(0, 3, 3_800.0), (1, 3, 900.0), (2, 3, 300.0)];
        let outflows = [1_200.0, 800.0, 650.0, 600.0, 500.0, 450.0, 400.0, 400.0];
        for (index, value) in outflows.into_iter().enumerate() {
            nodes.push(Item {
                label: format!("Dépense {}", index + 1).into(),
                value: 0.0,
                color: palette::series(index + 1, cx),
            });
            links.push((3, 4 + index, value));
        }

        let first = self.dates.first().copied().unwrap_or_else(dates::today);
        let price: Vec<f64> = self.series[2].iter().map(|value| value / 100.0).collect();

        let pie_legend = charts::legend(cx, &slices, false);
        let pie_and_bars = layout::grid2(
            window,
            layout::card(
                cx,
                Some("Camembert (9 parts → « Autres »)".into()),
                v_flex()
                    .gap_2()
                    .child(charts::pie(cx, "gallery-pie", slices))
                    .child(pie_legend),
            ),
            layout::card(
                cx,
                Some("Barres".into()),
                charts::bars(cx, "gallery-bars", months),
            ),
        );
        let line_and_sankey = layout::grid2(
            window,
            layout::card(
                cx,
                Some("Sankey (3 → Budget → 8)".into()),
                charts::sankey(cx, "gallery-sankey", nodes, links),
            ),
            layout::card(
                cx,
                Some("Ligne".into()),
                charts::line(
                    cx,
                    "gallery-line",
                    &self.dates,
                    &price,
                    palette::series(6, cx),
                ),
            ),
        );

        v_flex()
            .gap_4()
            .child(line_and_sankey)
            .child(layout::card(
                cx,
                Some(format!("Aires empilées, 20 ans journaliers depuis le {first}").into()),
                v_flex()
                    .gap_2()
                    .child(charts::stacked_area(
                        cx,
                        "gallery-area",
                        &self.dates,
                        series,
                    ))
                    .child(charts::legend(cx, &legend, true)),
            ))
            .child(pie_and_bars)
    }

    fn render_feedback(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        layout::grid2(
            window,
            layout::card(
                cx,
                Some("État vide".into()),
                feedback::empty_state(
                    cx,
                    IconName::Inbox,
                    "Aucun mouvement",
                    "Importez un relevé CSV pour commencer.",
                    Some(Button::new("empty-action").label("Importer").small()),
                ),
            ),
            layout::card(
                cx,
                Some("Dialogues et notifications".into()),
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Button::new("confirm").label("Supprimer…").small().on_click(
                        |_, window, cx| {
                            feedback::confirm_dialog(
                                window,
                                cx,
                                "Supprimer le compte « Livret A » ?",
                                "Cette action est définitive.",
                                tr("common.delete"),
                                true,
                                |_, cx| feedback::notify_success(cx, "Supprimé (démo)"),
                            )
                        },
                    ))
                    .child(
                        Button::new("notify-ok")
                            .label("Succès")
                            .small()
                            .on_click(|_, _, cx| feedback::notify_success(cx, "Compte enregistré")),
                    )
                    .child(
                        Button::new("notify-error")
                            .label("Erreur")
                            .small()
                            .on_click(|_, _, cx| {
                                feedback::notify_error(
                                    cx,
                                    "Enregistrement impossible : exemple d'erreur",
                                )
                            }),
                    ),
            ),
        )
    }

    fn render_form(&self, cx: &mut Context<Self>) -> Div {
        let form = &self.form;
        v_flex()
            .gap_3()
            .max_w(px(560.))
            .child(forms::form_row(
                cx,
                "Nom",
                Input::new(&form.name),
                form.name_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                "Montant",
                Input::new(&form.amount),
                form.amount_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                "Catégorie",
                Select::new(&form.category),
                None,
            ))
            .child(forms::form_row(
                cx,
                "Compte",
                Select::new(&form.account),
                None,
            ))
            .child(forms::form_row(cx, "Banque", Select::new(&form.bank), None))
            .child(forms::form_row(
                cx,
                "Détenteurs",
                form.owners.clone(),
                form.owners_error.as_ref(),
            ))
            .child(self.render_owners_label(cx))
            .child(forms::form_actions(
                Button::new("form-save")
                    .label(tr("common.save"))
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                Button::new("form-cancel")
                    .label(tr("common.cancel"))
                    .ghost(),
            ))
    }
}

impl Render for GalleryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = filters::segmented(
            "gallery-section",
            Section::ALL
                .map(|section| (section, section.title()))
                .to_vec(),
            self.section,
            cx.listener(|this, section: &Section, _, cx| {
                this.section = *section;
                cx.notify();
            }),
        );
        let body = match self.section {
            Section::Values => self.render_values_section(cx),
            Section::Table => self.render_table_section(cx),
            Section::Charts => self.render_charts(window, cx).into_any_element(),
            Section::Forms => self.render_forms_section(window, cx),
        };
        layout::page(cx, tr("nav.gallery"), tabs, body)
    }
}

/// The gallery's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Values,
    Table,
    Charts,
    Forms,
}

impl Section {
    const ALL: [Section; 4] = [
        Section::Values,
        Section::Table,
        Section::Charts,
        Section::Forms,
    ];

    fn title(self) -> SharedString {
        match self {
            Section::Values => "Valeurs et filtres",
            Section::Table => "Tableau",
            Section::Charts => "Graphiques",
            Section::Forms => "Retours et formulaire",
        }
        .into()
    }

    /// Debug: `PARAIGE_START_PAGE=gallery:charts` opens that tab first (screenshots).
    fn from_start_page() -> Section {
        match std::env::var("PARAIGE_START_PAGE").as_deref() {
            Ok("gallery:table") => Section::Table,
            Ok("gallery:charts") => Section::Charts,
            Ok("gallery:forms") => Section::Forms,
            _ => Section::Values,
        }
    }
}

impl GalleryPage {
    fn render_values_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let money = Money::from_cents;
        let kpis = kpi::kpi_row([
            kpi::kpi_tile(
                cx,
                "Patrimoine net",
                money(41_235_000),
                Some(money(1_250_000)),
            ),
            kpi::kpi_tile(cx, "Dettes", money(-18_400_000), Some(money(-320_000))),
            kpi::kpi_tile(cx, "Épargne du mois", money(85_000), None),
        ]);
        // Card contents first: they need `cx` mutably (listeners), `card` only reads it.
        let values = self.render_values(cx);
        let filters = self.render_filters(cx);
        v_flex()
            .gap_4()
            .child(layout::breadcrumb(
                cx,
                &["Galerie".into(), "Composants".into()],
            ))
            .child(layout::card(cx, Some("Indicateurs".into()), kpis))
            .child(layout::card(cx, Some("Valeurs".into()), values))
            .child(layout::card(cx, Some("Filtres".into()), filters))
            .into_any_element()
    }

    fn render_table_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let table = v_flex()
            .gap_2()
            .child(
                h_flex().child(
                    Button::new("table-toggle")
                        .label("Vider / remplir")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_table_rows(cx))),
                ),
            )
            .child(
                div()
                    .h(px(520.))
                    .child(DataTable::new(&self.table).stripe(true)),
            );
        layout::card(
            cx,
            Some("Tableau de 10 000 lignes (tri, total, clic)".into()),
            table,
        )
        .into_any_element()
    }

    fn render_forms_section(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let feedback_blocks = self.render_feedback(window, cx);
        let form = self.render_form(cx);
        v_flex()
            .gap_4()
            .child(feedback_blocks)
            .child(layout::card(cx, Some("Formulaire".into()), form))
            .child(layout::card(
                cx,
                Some("Squelette de chargement".into()),
                feedback::skeleton_page(),
            ))
            .into_any_element()
    }
}

/// The demo table: columns, rows, total, row click, empty message.
fn demo_table() -> SimpleTable {
    let columns = vec![
        ColumnDef::text("label", "Libellé", 220.),
        ColumnDef::text("date", "Date", 110.),
        ColumnDef::number("amount", "Montant", 130.),
        ColumnDef::number("delta", "Écart", 130.),
        ColumnDef::number("vs", "Vs objectif", 130.),
        ColumnDef::number("pct", "Évolution", 100.),
        ColumnDef::text("status", "Statut", 120.),
        ColumnDef::text("note", "Note", 160.),
    ];
    let (rows, footer) = demo_rows();
    SimpleTable::new(columns, rows)
        .footer(footer.expect("demo total"))
        .empty_message("Tableau vidé : cliquez à nouveau pour le remplir")
        .on_row_click(|index, _, cx| {
            feedback::notify_success(cx, format!("Ligne {index:05} cliquée"))
        })
}

/// 10 000 fake rows and their total.
fn demo_rows() -> (Vec<Vec<Cell>>, Option<Vec<Cell>>) {
    let mut total = 0;
    let mut day = Date::new(2020, 1, 1).expect("valid date");
    let rows = (0..10_000i64)
        .map(|n| {
            let cents = (n * 7_919) % 250_000 - 125_000;
            total += cents;
            day = day.tomorrow().unwrap_or(day);
            vec![
                Cell::Text(format!("Ligne {n:05}").into()),
                Cell::Date(day),
                Cell::Money(Money::from_cents(cents)),
                Cell::MoneyColored(Money::from_cents(cents / 3)),
                Cell::MoneyVs {
                    value: Money::from_cents(cents.abs()),
                    reference: Money::from_cents(60_000),
                },
                Cell::Percent((n % 7 != 0).then(|| (n % 41 - 20) as f64 / 2.0)),
                match n % 3 {
                    0 => Cell::Badge("OK".into(), BadgeKind::Success),
                    1 => Cell::Badge("À vérifier".into(), BadgeKind::Warning),
                    _ => Cell::Empty,
                },
                Cell::Muted(format!("note {}", n % 97).into()),
            ]
        })
        .collect();
    let mut footer = vec![
        Cell::Text(tr("common.total")),
        Cell::Empty,
        Cell::Money(Money::from_cents(total)),
    ];
    footer.resize(8, Cell::Empty);
    (rows, Some(footer))
}

/// 20 years of daily dates and three growing, noisy series (fake balances in euros).
fn demo_series() -> (Vec<Date>, Vec<Vec<f64>>) {
    let today = dates::today();
    let mut day = dates::add_months(today, -240);
    let mut all_dates = Vec::new();
    while day <= today {
        all_dates.push(day);
        day = day.tomorrow().expect("date in range");
    }
    let series = (0..3)
        .map(|k| {
            all_dates
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    let t = i as f64;
                    let base = [2_000.0, 8_000.0, 15_000.0][k];
                    base + t * (1.0 + k as f64) + (t / (30.0 + 10.0 * k as f64)).sin() * 800.0
                })
                .collect()
        })
        .collect();
    (all_dates, series)
}
