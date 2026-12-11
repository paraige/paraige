//! Forms: field layout, selects fed by the snapshot, owners-and-shares editor.
//!
//! Validation happens **on submit** with the core parsers (`Money::parse_user_input`,
//! `Share::parse_percent_input`…); errors are kept per field and shown under it.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div,
};
use paraige_core::ids::OwnerId;
use paraige_core::model::Account;
use paraige_core::ownership::{self, OwnerShare, Share};
use paraige_core::settings::Locale;
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, format};

use crate::app_state;
use crate::i18n::tr;
use crate::ui::locale;

/// Label above the field, error in red below it.
pub fn form_row(
    cx: &App,
    label: impl Into<SharedString>,
    field: impl IntoElement,
    error: Option<&SharedString>,
) -> Div {
    let mut row = v_flex()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().foreground)
                .child(label.into()),
        )
        .child(field);
    if let Some(error) = error {
        row = row.child(
            div()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(error.clone()),
        );
    }
    row
}

/// "Annuler" and "Enregistrer", aligned right at the bottom of a form.
pub fn form_actions(save: Button, cancel: Button) -> Div {
    h_flex()
        .pt_2()
        .gap_2()
        .justify_end()
        .child(cancel)
        .child(save.primary())
}

/// An option of a select: what is shown, the id it stands for (`None` = "no category",
/// "new bank"…), and whether it is shown dimmed (closed account).
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub label: SharedString,
    pub value: Option<i64>,
    pub muted: bool,
}

impl Choice {
    pub fn new(label: impl Into<SharedString>, value: Option<i64>) -> Choice {
        Choice {
            label: label.into(),
            value,
            muted: false,
        }
    }
}

// Required by gpui-component's Select to list our options.
impl SearchableListItem for Choice {
    type Value = Option<i64>;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Option<i64> {
        &self.value
    }
}

/// Owners, by name.
pub fn owner_choices(s: &Snapshot) -> Vec<Choice> {
    s.owners
        .iter()
        .map(|owner| Choice::new(owner.display_name.clone(), Some(owner.id)))
        .collect()
}

/// "Nom - Banque (Détenteurs)"; accounts closed on `today` come last, dimmed.
pub fn account_choices(s: &Snapshot, today: Date, locale: Locale) -> Vec<Choice> {
    let mut accounts: Vec<&Account> = s.accounts.iter().collect();
    accounts.sort_by_key(|account| (!account.is_open_at(today), account.name.to_lowercase()));
    accounts
        .into_iter()
        .map(|account| Choice {
            label: format!(
                "{} ({})",
                s.account_label(account.id),
                owners_label(s, &account.owners, locale)
            )
            .into(),
            value: Some(account.id),
            muted: !account.is_open_at(today),
        })
        .collect()
}

/// "Non catégorisé" (`None`) first, then the categories by name.
pub fn category_choices(s: &Snapshot) -> Vec<Choice> {
    let mut choices = vec![Choice::new(tr("category.none"), None)];
    choices.extend(
        s.categories
            .iter()
            .map(|category| Choice::new(category.name.clone(), Some(category.id))),
    );
    choices
}

/// Banks by name, then "+ Nouvelle banque…" (`None`): the form then asks for its name and
/// creates it in the same write.
pub fn bank_choices(s: &Snapshot) -> Vec<Choice> {
    let mut choices: Vec<Choice> = s
        .banks
        .iter()
        .map(|bank| Choice::new(bank.name.clone(), Some(bank.id)))
        .collect();
    choices.push(Choice::new(tr("bank.new"), None));
    choices
}

/// In a category *filter*, the value of "Non catégorisé" (`None` there means "Toutes").
/// Category ids are always positive.
pub const UNCATEGORIZED_CHOICE: i64 = -1;

/// Owner filter selects: "Tous" (`None`) first, then what the owner filter offers (owners,
/// groups); values from `Holder::to_choice`.
pub fn owner_filter_choices(
    s: &Snapshot,
    settings: &paraige_core::settings::Settings,
) -> Vec<Choice> {
    let mut choices = vec![Choice::new(tr("common.all"), None)];
    choices.extend(
        crate::ui::filters::holder_choices(s, settings)
            .into_iter()
            .map(|(holder, name)| Choice::new(name, Some(holder.to_choice()))),
    );
    choices
}

/// "Tous" (`None`), then the accounts.
pub fn account_filter_choices(s: &Snapshot, today: Date, locale: Locale) -> Vec<Choice> {
    let mut choices = vec![Choice::new(tr("common.all"), None)];
    choices.extend(account_choices(s, today, locale));
    choices
}

/// "Toutes" (`None`), "Non catégorisé" (`UNCATEGORIZED_CHOICE`), then the categories.
pub fn category_filter_choices(s: &Snapshot) -> Vec<Choice> {
    let mut choices = vec![
        Choice::new(tr("common.all_feminine"), None),
        Choice::new(tr("category.none"), Some(UNCATEGORIZED_CHOICE)),
    ];
    choices.extend(
        s.categories
            .iter()
            .map(|category| Choice::new(category.name.clone(), Some(category.id))),
    );
    choices
}

pub type ChoiceSelect = Entity<SelectState<Vec<Choice>>>;

/// A currency code as the value of a choice (its three letters packed).
fn currency_value(code: &str) -> i64 {
    code.bytes()
        .fold(0, |value, byte| value << 8 | i64::from(byte))
}

fn currency_of_value(value: i64) -> String {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
        .iter()
        .map(|byte| *byte as char)
        .collect()
}

/// The currencies of `fx::CURRENCIES` ("USD · $", "CHF"), with `selected` chosen; a currency out
/// of the list (an older record) is added, so that it stays as it is.
pub fn currency_select(selected: &str, window: &mut Window, cx: &mut App) -> ChoiceSelect {
    let mut codes: Vec<&str> = paraige_core::fx::CURRENCIES.to_vec();
    if !codes.contains(&selected) && selected.len() == 3 {
        codes.push(selected);
    }
    let choices = codes
        .into_iter()
        .map(|code| {
            let label = match format::currency_symbol(code) {
                Some(symbol) => format!("{code} · {symbol}"),
                None => code.to_string(),
            };
            Choice::new(label, Some(currency_value(code)))
        })
        .collect();
    choice_select(choices, Some(Some(currency_value(selected))), window, cx)
}

/// The chosen currency (the euro when none is).
pub fn selected_currency(select: &ChoiceSelect, cx: &App) -> String {
    selected_value(select, cx)
        .flatten()
        .map_or_else(|| paraige_core::fx::EUR.to_string(), currency_of_value)
}

/// A select over `choices`, with `selected` chosen (if present). Draw it with
/// `Select::new(&state)`.
pub fn choice_select(
    choices: Vec<Choice>,
    selected: Option<Option<i64>>,
    window: &mut Window,
    cx: &mut App,
) -> ChoiceSelect {
    let index = selected
        .and_then(|value| choices.iter().position(|choice| choice.value == value))
        .map(IndexPath::new);
    cx.new(|cx| SelectState::new(choices, index, window, cx))
}

/// The chosen option's value: `None` when nothing is chosen.
pub fn selected_value(select: &ChoiceSelect, cx: &App) -> Option<Option<i64>> {
    select.read(cx).selected_value().cloned()
}

/// "Alex" (100 %) or "Alex 50 % · Eva 50 %".
pub fn owners_label(s: &Snapshot, owners: &[OwnerShare], locale: Locale) -> String {
    let name = |owner_id: OwnerId| {
        s.owner(owner_id).map_or_else(
            || format!("#{owner_id}"),
            |owner| owner.display_name.clone(),
        )
    };
    match owners {
        [only] if only.share == Share::FULL => name(only.owner_id),
        _ => owners
            .iter()
            .map(|owner| {
                let percent =
                    format::percent(owner.share.percent().try_into().unwrap_or(0.0), 0, locale);
                format!("{} {percent}", name(owner.owner_id))
            })
            .collect::<Vec<_>>()
            .join(" · "),
    }
}

/// Editor of the owners of an account, a trade or a loan: one row per owner (owner + share in
/// %), "Ajouter un détenteur", "Parts égales", live total (red if not 100 %).
/// RUST/00-architecture.md §4.1.
pub struct OwnershipEditor {
    rows: Vec<ShareRow>,
    _subscriptions: Vec<Subscription>,
}

struct ShareRow {
    owner: ChoiceSelect,
    share: Entity<InputState>,
}

impl OwnershipEditor {
    /// Starts with `initial` (one row at 100 % for a new item: pass `sole_owner(id)`).
    pub fn new(initial: &[OwnerShare], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut editor = OwnershipEditor {
            rows: Vec::new(),
            _subscriptions: Vec::new(),
        };
        for owner in initial {
            editor.add_row(Some(owner.owner_id), owner.share, window, cx);
        }
        if editor.rows.is_empty() {
            editor.add_row(None, Share::FULL, window, cx);
        }
        editor
    }

    /// The owners entered, checked (at least one, no duplicate, total 100 %).
    /// On error, the translated message to show under the editor.
    pub fn value(&self, cx: &App) -> Result<Vec<OwnerShare>, SharedString> {
        let mut owners = Vec::new();
        for row in &self.rows {
            let Some(Some(owner_id)) = selected_value(&row.owner, cx) else {
                return Err(tr("ownership_error.no_owner"));
            };
            let share = Share::parse_percent_input(&row.share.read(cx).value())
                .map_err(|error| tr(error.i18n_key()))?;
            owners.push(OwnerShare { owner_id, share });
        }
        ownership::validate(&owners).map_err(|error| tr(error.i18n_key()))?;
        ownership::sort(&mut owners);
        Ok(owners)
    }

    fn add_row(
        &mut self,
        owner: Option<OwnerId>,
        share: Share,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = owner_choices(&app_state::data(cx).snapshot);
        let owner = choice_select(choices, owner.map(Some), window, cx);
        let text = share_text(share, locale(cx));
        let share = cx.new(|cx| InputState::new(window, cx).default_value(text));
        // Repaint on each keystroke: the total is shown live.
        self._subscriptions
            .push(cx.subscribe(&share, |_, _, _: &InputEvent, cx| cx.notify()));
        self.rows.push(ShareRow { owner, share });
    }

    /// Splits 100 % equally between the rows (33,34 / 33,33 / 33,33).
    fn split_equally(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = locale(cx);
        for (row, share) in self.rows.iter().zip(Share::split_equally(self.rows.len())) {
            row.share.update(cx, |input, cx| {
                input.set_value(share_text(share, locale), window, cx)
            });
        }
        cx.notify();
    }

    fn remove_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.rows.len() > 1 {
            self.rows.remove(index);
            cx.notify();
        }
    }

    /// Sum of the shares typed so far, in basis points (`None` if one is not a number yet).
    fn total(&self, cx: &App) -> Option<u32> {
        self.rows
            .iter()
            .map(|row| {
                Share::parse_percent_input(&row.share.read(cx).value())
                    .ok()
                    .map(|share| u32::from(share.basis_points()))
            })
            .sum()
    }
}

impl Render for OwnershipEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().gap_2();
        let can_remove = self.rows.len() > 1;
        for (index, row) in self.rows.iter().enumerate() {
            let mut line = h_flex()
                .gap_2()
                .child(
                    div().w_48().child(
                        Select::new(&row.owner)
                            .small()
                            .placeholder(tr("owner.choose")),
                    ),
                )
                .child(div().w_24().child(Input::new(&row.share).small()))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("%"),
                );
            if can_remove {
                line = line.child(
                    Button::new(("remove-owner", index as u64))
                        .icon(IconName::X)
                        .ghost()
                        .xsmall()
                        .tooltip(tr("common.delete"))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_row(index, cx))),
                );
            }
            list = list.child(line);
        }

        let total = self.total(cx);
        let total_color = if total == Some(10_000) {
            cx.theme().muted_foreground
        } else {
            cx.theme().danger
        };
        let total_text = match total {
            Some(total) => format!(
                "{} {}",
                tr("common.total"),
                format::percent(f64::from(total) / 100.0, 2, locale(cx))
            ),
            None => format!("{} —", tr("common.total")),
        };

        list.child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("add-owner")
                        .label(tr("owner.add"))
                        .icon(IconName::Plus)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.add_row(None, Share::FULL, window, cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("equal-shares")
                        .label(tr("owner.equal_shares"))
                        .ghost()
                        .small()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.split_equally(window, cx)),
                        ),
                )
                .child(
                    div()
                        .ml_auto()
                        .text_sm()
                        .text_color(total_color)
                        .child(total_text),
                ),
        )
    }
}

/// Share as typed in the editor: "50", "33,33".
fn share_text(share: Share, locale: Locale) -> String {
    format::decimal(share.percent(), 2, locale)
}
