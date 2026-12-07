//! Page structure: header, scrolling content, cards, two-column grids.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, relative,
};

use crate::app_state;
use crate::i18n::tr;
use crate::nav::{CurrentRoute, Route};

/// Below this window width, `grid2` stacks its two columns.
const TWO_COLUMNS_MIN_WIDTH: f32 = 1200.;

/// A full page: breadcrumb and title on the left, `actions` on the right, then the scrolling
/// `content`.
pub fn page(
    cx: &App,
    title: impl Into<SharedString>,
    actions: impl IntoElement,
    content: impl IntoElement,
) -> Div {
    page_scrolled(cx, title, actions, content, "page-content".into())
}

/// `page` whose scrolling content has the id `scroll_id`: a new id starts at the top again
/// (the steps of a wizard).
pub fn page_scrolled(
    cx: &App,
    title: impl Into<SharedString>,
    actions: impl IntoElement,
    content: impl IntoElement,
    scroll_id: ElementId,
) -> Div {
    let title = title.into();
    v_flex()
        .size_full()
        .child(
            h_flex()
                .px_6()
                .pt_4()
                .pb_3()
                .gap_4()
                .justify_between()
                .child(
                    v_flex()
                        .gap_1()
                        .min_w_0()
                        .child(page_breadcrumb(cx, &title))
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().foreground)
                                .child(title),
                        ),
                )
                .child(h_flex().gap_2().child(actions)),
        )
        .child(
            div()
                .id(scroll_id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(v_flex().px_6().pb_6().gap_4().child(content)),
        )
}

/// "Administration › Banques & formats CSV › Crédit Mutuel › CREDIT_MUTUEL_V1": the sidebar
/// section, the parent pages (clickable), then this page's `title`.
fn page_breadcrumb(cx: &App, title: &SharedString) -> Div {
    let muted = cx.theme().muted_foreground;
    let mut row = h_flex().gap_1().text_xs().text_color(muted);
    let Some(CurrentRoute(route)) = cx.try_global::<CurrentRoute>() else {
        return row;
    };
    row = row.child(tr(route.section().title_key()));
    let hover = cx.theme().foreground;
    for (index, parent) in route.ancestors().into_iter().enumerate() {
        let label = crumb_label(&parent, cx);
        row = row.child("›").child(
            div()
                .id(ElementId::NamedInteger("crumb".into(), index as u64))
                .cursor_pointer()
                .hover(move |style| style.text_color(hover))
                .child(label)
                .on_click(move |_, _, cx| app_state::navigate_to(parent.clone(), cx)),
        );
    }
    row.child("›").child(
        div()
            .text_color(cx.theme().foreground)
            .truncate()
            .child(title.clone()),
    )
}

/// Name of a parent page in the breadcrumb: the bank's name for a bank page.
fn crumb_label(route: &Route, cx: &App) -> SharedString {
    match route {
        Route::AdminBankDetail { id } => app_state::data(cx)
            .snapshot
            .bank(*id)
            .map(|bank| SharedString::from(bank.name.clone()))
            .unwrap_or_else(|| tr(route.title_key())),
        _ => tr(route.title_key()),
    }
}

/// A bordered block with an optional title.
pub fn card(cx: &App, title: Option<SharedString>, body: impl IntoElement) -> Div {
    let mut card = v_flex()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background);
    if let Some(title) = title {
        card = card.child(section_title(cx, title));
    }
    card.child(body)
}

/// A card whose body can be folded: a click on the title (with its chevron) calls `on_toggle`.
/// `trailing` sits at the right of the title (e.g. a "Gérer ›" link). Whether it starts open
/// is the page's choice, from `Settings::sections_collapsed`.
pub fn collapsible_card(
    cx: &App,
    id: &'static str,
    title: impl Into<SharedString>,
    open: bool,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    trailing: Option<AnyElement>,
    body: impl IntoElement,
) -> Div {
    let chevron = if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let header = h_flex()
        .justify_between()
        .child(
            h_flex()
                .id(id)
                .gap_2()
                .cursor_pointer()
                .child(
                    Icon::new(chevron)
                        .small()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(section_title(cx, title))
                .on_click(move |_, window, cx| on_toggle(window, cx)),
        )
        .children(trailing);
    let card = v_flex()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .child(header);
    if open { card.child(body) } else { card }
}

/// A warning above a page's content (pale warning background).
pub fn banner(cx: &App, text: impl Into<SharedString>) -> Div {
    div()
        .p_3()
        .rounded_md()
        .bg(cx.theme().warning.opacity(0.12))
        .text_sm()
        .child(text.into())
}

pub fn section_title(cx: &App, title: impl Into<SharedString>) -> Div {
    div()
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .child(title.into())
}

/// Two equal columns on a wide window, stacked otherwise.
pub fn grid2(window: &Window, left: impl IntoElement, right: impl IntoElement) -> AnyElement {
    grid2_weighted(window, left, right, 1., 1.)
}

/// Two columns sharing the width by weight (2., 1. = two thirds / one third).
pub fn grid2_weighted(
    window: &Window,
    left: impl IntoElement,
    right: impl IntoElement,
    left_weight: f32,
    right_weight: f32,
) -> AnyElement {
    if window.viewport_size().width < px(TWO_COLUMNS_MIN_WIDTH) {
        return v_flex().gap_4().child(left).child(right).into_any_element();
    }
    let total = left_weight + right_weight;
    h_flex()
        .items_start()
        .gap_4()
        .child(column(left_weight / total).child(left))
        .child(column(right_weight / total).child(right))
        .into_any_element()
}

fn column(share: f32) -> Div {
    div().flex_basis(relative(share)).flex_shrink(1.).min_w_0()
}

/// "Comptes › Compte courant", for detail pages.
pub fn breadcrumb(cx: &App, items: &[SharedString]) -> Div {
    let mut row = h_flex()
        .gap_1()
        .text_sm()
        .text_color(cx.theme().muted_foreground);
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            row = row.child("›");
        }
        row = row.child(item.clone());
    }
    row
}
