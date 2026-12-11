//! Administration › Détenteurs: the groups of owners ("Couple", "Parents"…) and the owner
//! filter's settings (what it offers, its choice when a page opens).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
};
use paraige_core::admin;
use paraige_core::ids::{OwnerGroupId, OwnerId};
use paraige_core::ownership::Holder;
use paraige_core::settings::OwnerFilterShows;

use crate::app_state;
use crate::i18n::tr;
use crate::pages::admin_forms::{delete_button, note, open_sheet, text_input};
use crate::ui::mini_table::{flex_col, mini_table_clickable};
use crate::ui::{feedback, filters, forms, layout};

/// The "Groupes de détenteurs" card: what a group is, the groups (a click edits one), and
/// "Nouveau groupe".
pub fn groups_card(cx: &App) -> Div {
    let snapshot = &app_state::data(cx).snapshot;
    let enough_owners = snapshot.owners.len() >= 2;
    let new_group = Button::new("new-owner-group")
        .label(tr("owners.group_new"))
        .icon(IconName::Plus)
        .small()
        .disabled(!enough_owners)
        .on_click(|_, window, cx| OwnerGroupForm::open(None, window, cx));
    let muted = cx.theme().muted_foreground;
    let mut body = v_flex().gap_3().child(
        div()
            .text_sm()
            .text_color(muted)
            .child(tr("owners.groups_help")),
    );
    if !enough_owners {
        body = body.child(note(cx, tr("owners.groups_need_owners"), false));
    } else if snapshot.owner_groups.is_empty() {
        body = body.child(
            div()
                .text_sm()
                .text_color(muted)
                .child(tr("owners.groups_empty")),
        );
    } else {
        let ids: Vec<OwnerGroupId> = snapshot.owner_groups.iter().map(|group| group.id).collect();
        let rows: Vec<Vec<AnyElement>> = snapshot
            .owner_groups
            .iter()
            .map(|group| {
                let members: Vec<&str> = group
                    .members
                    .iter()
                    .filter_map(|id| snapshot.owner(*id).map(|owner| owner.display_name.as_str()))
                    .collect();
                vec![
                    div().child(group.name.clone()).into_any_element(),
                    div()
                        .text_color(muted)
                        .child(members.join(" + "))
                        .into_any_element(),
                ]
            })
            .collect();
        body = body.child(mini_table_clickable(
            cx,
            "owner-group-row",
            &[
                flex_col(tr("owners.group_name")),
                flex_col(tr("owners.group_members")),
            ],
            rows,
            move |index, window, cx| OwnerGroupForm::open(Some(ids[index]), window, cx),
        ));
    }
    layout::card(
        cx,
        None,
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(layout::section_title(cx, tr("owners.groups")))
                    .child(new_group),
            )
            .child(body),
    )
}

/// The "Filtre Détenteur" card: what the filter at the top right of the pages offers besides
/// "Tous", and its choice when a page opens.
pub fn filter_card(cx: &App) -> Div {
    let snapshot = &app_state::data(cx).snapshot;
    let settings = app_state::settings(cx);
    let muted = cx.theme().muted_foreground;
    let shows = filters::segmented(
        "owner-filter-shows",
        OwnerFilterShows::ALL
            .iter()
            .map(|shows| (*shows, tr(shows.i18n_key())))
            .collect(),
        settings.owner_filter_shows,
        |shows: &OwnerFilterShows, _, cx| {
            let mut settings = app_state::settings(cx).clone();
            settings.owner_filter_shows = *shows;
            app_state::save_settings(settings, cx);
        },
    );
    // Every owner and group, whatever the filter offers: the default may be any of them.
    let mut choices = vec![(None, tr("common.all"))];
    choices.extend(snapshot.owners.iter().map(|owner| {
        (
            Some(Holder::Owner(owner.id)),
            owner.display_name.clone().into(),
        )
    }));
    choices.extend(
        snapshot
            .owner_groups
            .iter()
            .map(|group| (Some(Holder::Group(group.id)), group.name.clone().into())),
    );
    let default = filters::segmented(
        "owner-filter-default",
        choices,
        filters::default_holder(cx),
        |holder: &Option<Holder>, _, cx| {
            let mut settings = app_state::settings(cx).clone();
            settings.default_holder = *holder;
            app_state::save_settings(settings, cx);
        },
    );
    let field = |label: SharedString, control: Div, help: Option<SharedString>| {
        v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .child(label),
            )
            .child(control)
            .children(help.map(|help| div().text_xs().text_color(muted).child(help)))
    };
    let body = if snapshot.owners.len() < 2 {
        v_flex().child(note(cx, tr("owners.filter_single_owner"), false))
    } else {
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("owners.filter_help")),
            )
            .child(field(tr("owners.filter_shows"), shows, None))
            .child(field(
                tr("owners.filter_default"),
                default,
                Some(tr("owners.filter_default_help")),
            ))
    };
    layout::card(cx, Some(tr("owners.filter")), body)
}

/// Forgets the default filter when it names `holder` (deleted): an id can be given again.
pub fn forget_default_holder(holder: Holder, cx: &mut App) {
    if app_state::settings(cx).default_holder == Some(holder) {
        let mut settings = app_state::settings(cx).clone();
        settings.default_holder = None;
        app_state::save_settings(settings, cx);
    }
}

/// New group (`id: None`) or edit / delete a group: its name and its members.
pub struct OwnerGroupForm {
    id: Option<OwnerGroupId>,
    name: Entity<InputState>,
    members: Vec<OwnerId>,
    error: Option<SharedString>,
}

impl OwnerGroupForm {
    pub fn open(id: Option<OwnerGroupId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let group = id.and_then(|id| snapshot.owner_group(id));
        let name = text_input(
            group.map_or("", |group| group.name.as_str()),
            &tr("owners.group_name_placeholder"),
            window,
            cx,
        );
        let members = group.map(|group| group.members.clone()).unwrap_or_default();
        let form = cx.new(|_| OwnerGroupForm {
            id,
            name,
            members,
            error: None,
        });
        let title = if id.is_some() {
            tr("owners.group_edit")
        } else {
            tr("owners.group_new")
        };
        open_sheet(title, form, window, cx);
    }

    fn toggle(&mut self, owner_id: OwnerId, checked: bool, cx: &mut Context<Self>) {
        self.members.retain(|member| *member != owner_id);
        if checked {
            self.members.push(owner_id);
            self.members.sort_unstable();
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let name = self.name.read(cx).value().to_string();
        let name = match admin::validate_owner_group(&snapshot, &name, &self.members, self.id) {
            Ok(name) => name,
            Err(key) => {
                self.error = Some(tr(key));
                cx.notify();
                return;
            }
        };
        let (id, members) = (self.id, self.members.clone());
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match id {
                    Some(id) => paraige_store::owners::update_group(conn, id, &name, &members),
                    None => paraige_store::owners::insert_group(conn, &name, &members).map(|_| ()),
                })
            },
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for OwnerGroupForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut members = v_flex().gap_2();
        for owner in &snapshot.owners {
            let owner_id = owner.id;
            members = members.child(
                Checkbox::new(ElementId::NamedInteger(
                    "group-member".into(),
                    owner_id as u64,
                ))
                .label(owner.display_name.clone())
                .checked(self.members.contains(&owner_id))
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    this.toggle(owner_id, *checked, cx)
                })),
            );
        }
        let mut body = v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("owners.group_name"),
                Input::new(&self.name),
                self.error.as_ref(),
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(tr("owners.group_members")),
                    )
                    .child(members)
                    .child(note(cx, tr("owners.group_members_help"), false)),
            );
        if let Some(id) = self.id {
            body = body.child(delete_button(cx, None, false, move |window, cx| {
                feedback::confirm_dialog(
                    window,
                    cx,
                    tr("owners.group_delete_title"),
                    tr("owners.group_delete_message"),
                    tr("admin.delete"),
                    true,
                    move |window, cx| {
                        forget_default_holder(Holder::Group(id), cx);
                        app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                            db.write(|conn| paraige_store::owners::delete_group(conn, id))
                        });
                        window.close_sheet(cx);
                    },
                );
            }));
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
