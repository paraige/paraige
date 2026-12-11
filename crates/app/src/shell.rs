//! Root view of the window: sidebar navigation on the left, current page on the right.

use gpui_kit::assets::IconName;
use gpui_kit::component::Collapsible;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarGroup, SidebarItem, SidebarMenu, SidebarMenuItem,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, Theme, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyView, App, Context, ElementId, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};
use paraige_core::Decimal;
use paraige_core::analytics::recap::{RecapFilter, RecapPeriod};
use paraige_core::format;
use paraige_core::settings::{Locale, ThemePreference};

use crate::app_state::{self, AppData, NoticeKind};
use crate::i18n::tr;
use crate::nav::{CurrentRoute, NavSection, Route};
use crate::pages;
use crate::{
    GoAccounts, GoAssets, GoBack, GoCashflow, GoHome, GoRecap, GoTransactions, OpenGallery,
    OpenSettings, ReloadData,
};
use paraige_core::analytics::assets::AssetsFilter;

/// How many previous pages `cmd-[` can go back to.
const MAX_HISTORY: usize = 50;

pub struct Shell {
    route: Route,
    page: AnyView,
    history: Vec<Route>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Keep following the macOS light/dark appearance while the "System" theme is selected.
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            if app_state::settings(cx).theme == ThemePreference::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        });
        // New snapshot, loading state or messages: show the messages, repaint.
        let data = cx.observe_global_in::<AppData>(window, |this, window, cx| {
            if let Some(route) = app_state::take_navigation_request(cx) {
                this.navigate(route, window, cx);
            }
            for notice in app_state::take_notices(cx) {
                let notification = match notice.kind {
                    NoticeKind::Success => Notification::success(notice.message),
                    NoticeKind::Error => Notification::error(notice.message).autohide(false),
                };
                window.push_notification(notification, cx);
            }
            cx.notify();
        });

        // Keyboard shortcuts travel along the focused element's path: focus the shell so that
        // its action handlers (navigation, back…) are always reachable.
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let route = debug_start_route().unwrap_or(Route::Home);
        cx.set_global(CurrentRoute(route.clone()));
        let page = pages::build(&route, window, cx);
        Shell {
            route,
            page,
            history: Vec::new(),
            focus_handle,
            _subscriptions: vec![
                appearance,
                data,
                cx.observe_global::<crate::alerts_state::AlertsState>(|_, cx| cx.notify()),
            ],
        }
    }

    /// Shows `route`, remembering the current page for `cmd-[`.
    fn navigate(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        if route == self.route {
            return;
        }
        self.history.push(self.route.clone());
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
        self.route = route;
        self.show_current_page(window, cx);
    }

    /// Goes back to the previous page (`cmd-[`), if any.
    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.history.pop() {
            self.route = previous;
            self.show_current_page(window, cx);
        }
    }

    /// Builds the view of `self.route` and displays it.
    fn show_current_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Take the focus back before building the page: if it was in a field of the old page,
        // shortcuts would stop working once that field is gone. The new page may then focus
        // one of its own fields.
        self.focus_handle.focus(window, cx);
        cx.set_global(CurrentRoute(self.route.clone()));
        self.page = pages::build(&self.route, window, cx);
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = app_state::settings(cx).clone();
        let mut groups = Vec::new();
        for section in NavSection::ALL {
            let routes: Vec<&Route> = Route::SIDEBAR
                .iter()
                .filter(|route| route.section() == section)
                .filter(|route| !route.can_hide() || !settings.is_hidden_in_sidebar(route.code()))
                .collect();
            if routes.is_empty() {
                continue; // every page of the section is hidden
            }
            let mut menu = SidebarMenu::new();
            for route in routes {
                menu = menu.child(self.menu_item(route, cx));
            }
            groups.push(SpacedGroup {
                group: SidebarGroup::new(tr(section.title_key())).child(menu),
                space_above: !groups.is_empty(),
            });
        }

        Sidebar::new("paraige-sidebar")
            .collapsible(false)
            .header(self.render_brand(cx))
            .children(groups)
            .footer(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(self.render_status(cx))
                    .child(self.render_preferences(cx)),
            )
    }

    /// "Chargement…" while a reload runs, otherwise "6 189 mouvements · 12 ms".
    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let data = app_state::data(cx);
        let text = if data.loading {
            tr("status.loading")
        } else {
            let count = format::decimal(
                Decimal::from(data.snapshot.txs.len()),
                0,
                data.settings.locale,
            );
            let millis = data.last_load_ms.unwrap_or(0).to_string();
            rust_i18n::t!("status.loaded", count = count, ms = millis)
                .into_owned()
                .into()
        };
        div()
            .px_2()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    }

    fn menu_item(&self, route: &Route, cx: &mut Context<Self>) -> SidebarMenuItem {
        let target = route.clone();
        let mut item = SidebarMenuItem::new(tr(route.title_key()));
        // Alerts: number of warnings and errors (hidden at 0).
        if *route == Route::AdminAlerts {
            let count = crate::alerts_state::state(cx).attention_count();
            if count > 0 {
                item = item.suffix(move |_, cx| {
                    div()
                        .px_1p5()
                        .rounded_full()
                        .bg(cx.theme().warning)
                        .text_color(cx.theme().warning_foreground)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(count.to_string())
                });
            }
        }
        item.icon(route.icon())
            .active(route.same_page(&self.route.sidebar_entry()))
            .on_click(cx.listener(move |this, _, window, cx| {
                let route = target
                    .clone()
                    .with_default_holder(crate::ui::filters::default_holder(cx));
                this.navigate(route, window, cx)
            }))
    }

    fn render_brand(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .child(Icon::new(IconName::Landmark).text_color(cx.theme().primary))
            .child(
                v_flex()
                    .child(div().font_weight(FontWeight::BOLD).child(tr("app.name")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("app.tagline")),
                    ),
            )
    }

    /// Theme (light / dark / system) and language (FR / EN) switches.
    fn render_preferences(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = app_state::settings(cx).clone();

        let mut themes = h_flex().gap_1();
        for theme in ThemePreference::BASIC {
            themes = themes.child(theme_button(theme, prefs.theme));
        }

        let mut languages = h_flex().gap_1();
        for locale in Locale::ALL {
            languages = languages.child(locale_button(locale, prefs.locale));
        }

        h_flex()
            .w_full()
            .justify_between()
            .child(themes)
            .child(languages)
    }
}

/// A sidebar group with some space above it, to separate the sections.
#[derive(Clone)]
struct SpacedGroup {
    group: SidebarGroup<SidebarMenu>,
    space_above: bool,
}

// Required by gpui-component's Sidebar to accept our group.
impl Collapsible for SpacedGroup {
    fn collapsed(mut self, collapsed: bool) -> Self {
        self.group = self.group.collapsed(collapsed);
        self
    }

    fn is_collapsed(&self) -> bool {
        self.group.is_collapsed()
    }
}

impl SidebarItem for SpacedGroup {
    fn render(
        self,
        id: impl Into<ElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let top = if self.space_above { px(14.) } else { px(0.) };
        div().pt(top).child(self.group.render(id, window, cx))
    }
}

/// Debug builds: `PARAIGE_START_PAGE=home|accounts|settings|gallery[:tab]` opens that page first
/// (handy for screenshots). Ignored in release builds.
fn debug_start_route() -> Option<Route> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let page = std::env::var("PARAIGE_START_PAGE").ok()?;
    match page.split(':').next() {
        Some("settings") => Some(Route::Settings),
        Some("home") => Some(Route::Home),
        Some("cashflow") => Some(Route::Cashflow),
        // `recap:2025` opens one year, `recap:all` the whole period; `holdings:…` the details.
        Some(name @ ("recap" | "holdings")) => {
            let period = page.split(':').nth(1).map(|period| match period.parse() {
                Ok(year) => RecapPeriod::Year(year),
                Err(_) => RecapPeriod::All,
            });
            let filter = RecapFilter {
                period,
                owner: None,
            };
            Some(if name == "recap" {
                Route::recap(filter)
            } else {
                Route::RecapHoldings { filter }
            })
        }
        Some("transactions") => Some(Route::Transactions { filter: None }),
        Some("categorization") => Some(Route::Categorization { prefill: None }),
        Some("accounts") => Some(Route::accounts(Default::default())),
        Some("assets") => {
            // `assets:GOLD` opens one type.
            let asset_type = page
                .split(':')
                .nth(1)
                .and_then(paraige_core::model::AssetType::from_code);
            Some(Route::assets(AssetsFilter {
                asset_type,
                owner: None,
            }))
        }
        Some("gallery") => Some(Route::Gallery),
        // Administration: `bank:3` and `account:12` open a detail page.
        Some("owners") => Some(Route::AdminOwners),
        Some("banks") => Some(Route::AdminBanks),
        Some("categories") => Some(Route::AdminCategories),
        Some("admin-assets") => Some(Route::AdminAssets),
        Some("loans") => Some(Route::Loans),
        Some("admin-loans") => Some(Route::AdminLoans),
        Some("loan") => Some(Route::LoanDetail {
            id: page.split(':').nth(1)?.parse().ok()?,
        }),
        Some("admin-loan") => Some(Route::AdminLoanDetail {
            id: page.split(':').nth(1)?.parse().ok()?,
        }),
        Some("asset") => Some(Route::AdminAssetDetail {
            asset_id: page.split(':').nth(1)?.parse().ok()?,
            owner: None,
        }),
        Some("budgets") => Some(Route::AdminBudgets),
        Some("admin-accounts") => Some(Route::AdminAccounts),
        Some("bank") => Some(Route::AdminBankDetail {
            id: page.split(':').nth(1)?.parse().ok()?,
        }),
        Some("csv-editor") => Some(Route::CsvFormatEditor {
            bank_id: page.split(':').nth(1)?.parse().ok()?,
            row_id: page.split(':').nth(2).and_then(|id| id.parse().ok()),
        }),
        Some("csv-wizard") => Some(Route::CsvFormatWizard {
            bank_id: page.split(':').nth(1)?.parse().ok()?,
            sample: None,
        }),
        Some("import") => Some(Route::Import),
        Some("recurring") => Some(Route::Recurring),
        Some("projection") => Some(Route::Projection),
        Some("alerts") => Some(Route::AdminAlerts),
        Some("holidays") => Some(Route::Holidays),
        Some("holiday") => Some(Route::HolidayDetail {
            id: page.split(':').nth(1)?.parse().ok()?,
        }),
        Some("import-file") => Some(Route::ImportPreview {
            path: page.split_once(':')?.1.into(),
        }),
        Some("account") => Some(Route::AdminAccountDetail {
            id: page.split(':').nth(1)?.parse().ok()?,
        }),
        _ => None,
    }
}

/// One button of the theme switch. A theme change repaints every window, which also updates
/// the selected button.
fn theme_button(theme: ThemePreference, current: ThemePreference) -> Button {
    let icon = match theme {
        ThemePreference::Light => IconName::Sun,
        ThemePreference::Dark => IconName::Moon,
        ThemePreference::System => IconName::Monitor,
        // Colour themes are chosen in the Settings.
        ThemePreference::Premium | ThemePreference::Ocean | ThemePreference::Sand => {
            IconName::Palette
        }
    };
    Button::new(theme.code())
        .icon(icon)
        .ghost()
        .small()
        .selected(theme == current)
        .tooltip(tr(theme.i18n_key()))
        .on_click(move |_, _, cx| app_state::set_theme(theme, cx))
}

/// One button of the language switch.
fn locale_button(locale: Locale, current: Locale) -> Button {
    Button::new(locale.code())
        .label(locale.code().to_uppercase())
        .ghost()
        .small()
        .selected(locale == current)
        .tooltip(tr(locale.i18n_key()))
        .on_click(move |_, _, cx| app_state::set_locale(locale, cx))
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("paraige-shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &GoBack, window, cx| this.go_back(window, cx)))
            .on_action(
                cx.listener(|this, _: &GoHome, window, cx| this.navigate(Route::Home, window, cx)),
            )
            .on_action(cx.listener(|this, _: &GoCashflow, window, cx| {
                this.navigate(Route::Cashflow, window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoRecap, window, cx| {
                this.navigate(Route::recap(Default::default()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoAccounts, window, cx| {
                this.navigate(Route::accounts(Default::default()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoAssets, window, cx| {
                this.navigate(Route::assets(Default::default()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoTransactions, window, cx| {
                this.navigate(Route::Transactions { filter: None }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.navigate(Route::Settings, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenGallery, window, cx| {
                this.navigate(Route::Gallery, window, cx)
            }))
            .on_action(|_: &ReloadData, _, cx| app_state::reload_snapshot(cx))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .child(self.page.clone()),
            )
    }
}
