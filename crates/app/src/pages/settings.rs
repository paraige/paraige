//! Settings page (`cmd-,`): appearance, language, prices (RUST/17), data. Later fiches add
//! their sections.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div,
};
use paraige_core::Decimal;
use paraige_core::format;
use paraige_core::model::FetchStatus;
use paraige_core::price_fetch::{self, ApiKeys, FetchJob};
use paraige_core::settings::{FETCH_INTERVALS, Locale};
use paraige_core::{dates, model::AssetType, model::PriceSource};
use paraige_store::local_config;

use crate::app_state::{self, AppData, Notice};
use crate::i18n::tr;
use crate::nav::{NavSection, Route};
use crate::price_fetcher;
use crate::ui::{filters, layout};

/// A price provider that takes an API key.
#[derive(Clone, Copy, PartialEq)]
enum Provider {
    Eodhd,
    CoinGecko,
}

impl Provider {
    const ALL: [Provider; 2] = [Provider::Eodhd, Provider::CoinGecko];

    /// Name in `local.json` and suffix of the i18n keys.
    fn code(self) -> &'static str {
        match self {
            Provider::Eodhd => local_config::EODHD,
            Provider::CoinGecko => local_config::COINGECKO,
        }
    }

    fn signup_url(self) -> &'static str {
        match self {
            Provider::Eodhd => "https://eodhd.com/register",
            Provider::CoinGecko => "https://www.coingecko.com/en/developers/dashboard",
        }
    }

    fn saved_key(self, keys: &ApiKeys) -> Option<&String> {
        match self {
            Provider::Eodhd => keys.eodhd.as_ref(),
            Provider::CoinGecko => keys.coingecko.as_ref(),
        }
    }

    /// A request that should always work, to test the key.
    fn test_job(self) -> FetchJob {
        let today = dates::today();
        let (source, code) = match self {
            Provider::Eodhd => (PriceSource::Eodhd, "MCD.US"),
            Provider::CoinGecko => (PriceSource::CoinGecko, "bitcoin"),
        };
        FetchJob {
            asset_id: 0,
            source,
            code: code.to_string(),
            label: code.to_string(),
            asset_type: AssetType::Stock,
            fine_weight_g: None,
            from: today,
            to: today,
        }
    }
}

pub struct SettingsPage {
    /// Keys saved in `local.json` (re-read after each change).
    keys: ApiKeys,
    /// Lua scripts (bundled and the user's) and programs of `local.json`: see
    /// `settings_scripts.rs`.
    pub(super) scripts: Vec<paraige_fetch::ScriptInfo>,
    pub(super) commands: std::collections::BTreeMap<String, local_config::StoredCommand>,
    eodhd_key: Entity<InputState>,
    coingecko_key: Entity<InputState>,
    /// Result of a key test, per provider.
    test_results: Vec<(&'static str, Result<SharedString, SharedString>)>,
    tab: SettingsTab,
    /// Reference currency (General).
    currency: crate::ui::forms::ChoiceSelect,
    _currency: Subscription,
    _data: Subscription,
    /// About shows the result of the update check.
    _updates: Subscription,
    /// Synchronisation bancaire (RUST/27).
    bank_sync: Entity<super::settings_bank_sync::BankSyncSettings>,
}

/// Tabs of the Settings page, listed on the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Appearance,
    Prices,
    Import,
    BankSync,
    Alerts,
    Data,
    Assistant,
    Help,
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 10] = [
        SettingsTab::General,
        SettingsTab::Appearance,
        SettingsTab::Prices,
        SettingsTab::Import,
        SettingsTab::BankSync,
        SettingsTab::Alerts,
        SettingsTab::Data,
        SettingsTab::Assistant,
        SettingsTab::Help,
        SettingsTab::About,
    ];

    fn i18n_key(self) -> &'static str {
        match self {
            SettingsTab::General => "settings.tab.general",
            SettingsTab::Appearance => "settings.tab.appearance",
            SettingsTab::Prices => "settings.tab.prices",
            SettingsTab::Import => "settings.tab.import",
            SettingsTab::BankSync => "settings.tab.bank_sync",
            SettingsTab::Alerts => "settings.tab.alerts",
            SettingsTab::Data => "settings.tab.data",
            SettingsTab::Assistant => "settings.tab.assistant",
            SettingsTab::Help => "settings.tab.help",
            SettingsTab::About => "settings.tab.about",
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsTab::General => IconName::Settings2,
            SettingsTab::Appearance => IconName::Palette,
            SettingsTab::Prices => IconName::RefreshCw,
            SettingsTab::Import => IconName::Upload,
            SettingsTab::BankSync => IconName::Landmark,
            SettingsTab::Alerts => IconName::Bell,
            SettingsTab::Data => IconName::HardDrive,
            SettingsTab::Assistant => IconName::Bot,
            SettingsTab::Help => IconName::BookOpen,
            SettingsTab::About => IconName::Info,
        }
    }
}

/// Tab to open the next time the Settings page is built (e.g. "Paramètres des alertes").
struct RequestedTab(SettingsTab);

impl gpui_kit::Global for RequestedTab {}

/// Opens the Settings page on `tab`.
pub fn open_settings(tab: SettingsTab, cx: &mut App) {
    cx.set_global(RequestedTab(tab));
    app_state::navigate_to(Route::Settings, cx);
}

impl SettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key_input = |window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("settings.key_placeholder")))
        };
        let local = price_fetcher::load_local(cx);
        let reference = app_state::settings(cx).reference_currency.clone();
        let currency = crate::ui::forms::currency_select(&reference, window, cx);
        let currency_changed = cx.subscribe_in(
            &currency,
            window,
            |_,
             select,
             _: &gpui_kit::component::select::SelectEvent<Vec<crate::ui::forms::Choice>>,
             _,
             cx| {
                let code = crate::ui::forms::selected_currency(select, cx);
                let mut settings = app_state::settings(cx).clone();
                if settings.reference_currency != code {
                    settings.reference_currency = code;
                    app_state::save_settings(settings, cx);
                }
            },
        );
        SettingsPage {
            keys: local.api_keys(),
            scripts: paraige_fetch::script::list(price_fetcher::scripts_dir().as_deref()),
            commands: local.commands,
            eodhd_key: key_input(window, cx),
            coingecko_key: key_input(window, cx),
            test_results: Vec::new(),
            tab: if cx.has_global::<RequestedTab>() {
                cx.remove_global::<RequestedTab>().0
            } else {
                SettingsTab::default()
            },
            currency,
            _currency: currency_changed,
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
            _updates: cx.observe_global::<crate::update_check::UpdateState>(|_, cx| cx.notify()),
            bank_sync: cx.new(|cx| super::settings_bank_sync::BankSyncSettings::new(window, cx)),
        }
    }

    /// The currency every total is shown in.
    fn currency_card(&self, cx: &Context<Self>) -> gpui_kit::Div {
        layout::card(
            cx,
            Some(tr("settings.currency")),
            v_flex()
                .gap_2()
                .child(
                    div()
                        .w(gpui_kit::px(200.))
                        .child(gpui_kit::component::select::Select::new(&self.currency)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("settings.currency_help")),
                ),
        )
    }

    fn input(&self, provider: Provider) -> &Entity<InputState> {
        match provider {
            Provider::Eodhd => &self.eodhd_key,
            Provider::CoinGecko => &self.coingecko_key,
        }
    }

    /// Saves (or removes, `remove`) the key of a provider in `local.json`.
    fn save_key(
        &mut self,
        provider: Provider,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.input(provider).read(cx).value().trim().to_string();
        if !remove && typed.is_empty() {
            return;
        }
        let saved = local_config::default_path().and_then(|path| {
            let mut config = local_config::load(&path)?;
            config.set_api_key(provider.code(), (!remove).then_some(typed.as_str()));
            local_config::save(&path, &config)?;
            Ok(config.api_keys())
        });
        match saved {
            Ok(keys) => {
                self.keys = keys;
                self.test_results
                    .retain(|(code, _)| *code != provider.code());
                self.input(provider)
                    .update(cx, |input, cx| input.set_value("", window, cx));
                app_state::push_notice(Notice::success(tr("admin.saved")), cx);
            }
            Err(error) => {
                log::error!("cannot save the API key: {error:#}");
                app_state::push_notice(Notice::error(format!("{error:#}")), cx);
            }
        }
        cx.notify();
    }

    /// Fetches a known price with the saved key.
    fn test_key(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        let locale = crate::ui::locale(cx);
        price_fetcher::test_source(cx, provider.test_job(), move |result, cx| {
            let result = result
                .map(|(date, price)| {
                    SharedString::from(format!(
                        "OK — {} {}",
                        format::date(date, locale),
                        format::price(price, 2, locale)
                    ))
                })
                .map_err(SharedString::from);
            page.update(cx, |page, cx| {
                page.test_results
                    .retain(|(code, _)| *code != provider.code());
                page.test_results.push((provider.code(), result));
                cx.notify();
            })
            .ok();
        });
    }

    /// Section "Cours": automatic updates, last update, API keys.
    /// The list of tabs on the left: icon and name, the current one highlighted.
    fn render_tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut list = v_flex().w(gpui_kit::px(200.)).flex_none().gap_0p5();
        for tab in SettingsTab::ALL {
            let selected = tab == self.tab;
            let hover = cx.theme().accent;
            let mut row = h_flex()
                .id(ElementId::Name(format!("settings-tab-{tab:?}").into()))
                .gap_2()
                .items_center()
                .px_3()
                .py_1p5()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .child(Icon::new(tab.icon()).small())
                .child(tr(tab.i18n_key()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    cx.notify();
                }));
            row = if selected {
                row.bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
                    .font_weight(FontWeight::MEDIUM)
            } else {
                row.text_color(cx.theme().foreground)
                    .hover(move |style| style.bg(hover))
            };
            list = list.child(row);
        }
        list
    }

    fn render_prices(&self, cx: &mut Context<Self>) -> Div {
        let data = app_state::data(cx);
        let settings = data.settings.clone();
        let snapshot = data.snapshot.clone();
        let running = data.fetch_running;
        let locale = settings.locale;
        let muted = cx.theme().muted_foreground;

        let intervals = FETCH_INTERVALS
            .into_iter()
            .map(|hours| (hours, SharedString::from(format!("{hours} h"))))
            .collect();
        let automatic = v_flex()
            .gap_2()
            .child(
                Checkbox::new("fetch-enabled")
                    .label(tr("settings.fetch_enabled"))
                    .checked(settings.fetch_enabled)
                    .on_click(|checked: &bool, _, cx| {
                        let mut settings = app_state::settings(cx).clone();
                        settings.fetch_enabled = *checked;
                        app_state::save_settings(settings, cx);
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().child(tr("settings.fetch_interval")))
                    .child(filters::segmented(
                        "fetch-interval",
                        intervals,
                        settings.fetch_interval_hours,
                        |hours: &u32, _, cx| {
                            let mut settings = app_state::settings(cx).clone();
                            settings.fetch_interval_hours = *hours;
                            app_state::save_settings(settings, cx);
                        },
                    )),
            );

        // Last update: the latest attempt, and the assets in error.
        let statuses: Vec<&FetchStatus> = snapshot.fetch_statuses().collect();
        let last = statuses.iter().map(|status| status.last_attempt_at).max();
        let mut failed: Vec<&FetchStatus> = statuses
            .iter()
            .copied()
            .filter(|status| status.last_error.is_some())
            .collect();
        failed.sort_by_key(|status| status.asset_id);
        let summary = match last {
            Some(last) => rust_i18n::t!(
                "settings.fetch_summary",
                when = price_fetcher::local_time(last, locale),
                ok = statuses.len() - failed.len(),
                errors = failed.len()
            )
            .into_owned(),
            None => tr("fetch.never").to_string(),
        };
        let mut status = v_flex().gap_1().child(
            h_flex()
                .gap_3()
                .items_center()
                .child(div().flex_1().text_sm().text_color(muted).child(summary))
                .child(
                    Button::new("fetch-now")
                        .label(tr("fetch.update_all"))
                        .icon(IconName::RefreshCw)
                        .small()
                        .loading(running)
                        .disabled(running)
                        .on_click(|_, _, cx| price_fetcher::run_now(cx, None)),
                ),
        );
        for status_row in failed {
            let Some(asset) = snapshot.asset(status_row.asset_id) else {
                continue;
            };
            let asset_id = asset.id;
            status = status.child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "fetch-error".into(),
                            asset_id as u64,
                        ))
                        .label(asset.label.clone())
                        .link()
                        .small()
                        .on_click(move |_, _, cx| {
                            app_state::navigate_to(
                                Route::AdminAssetDetail {
                                    asset_id,
                                    owner: None,
                                },
                                cx,
                            )
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(cx.theme().danger)
                            .child(status_row.last_error.clone().unwrap_or_default()),
                    ),
            );
        }

        let mut providers = v_flex().gap_4();
        for provider in Provider::ALL {
            providers = providers.child(self.render_provider(provider, cx));
        }

        v_flex()
            .gap_4()
            .child(automatic)
            .child(status)
            .child(self.render_extensions(cx))
            .child(layout::section_title(cx, tr("settings.api_keys")))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("settings.api_keys_help")),
            )
            .child(providers)
    }

    /// One provider: what it covers, saved key, field, test, link to create a key.
    fn render_provider(&self, provider: Provider, cx: &mut Context<Self>) -> Div {
        let code = provider.code();
        let muted = cx.theme().muted_foreground;
        let saved = provider.saved_key(&self.keys);
        let state = match saved {
            Some(key) => {
                rust_i18n::t!("settings.key_saved", key = price_fetch::masked_key(key)).into_owned()
            }
            None => tr("settings.key_none").to_string(),
        };
        let url = provider.signup_url();
        let mut actions = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(gpui_kit::px(260.))
                    .child(Input::new(self.input(provider))),
            )
            .child(
                Button::new(SharedString::from(format!("save-key-{code}")))
                    .label(tr("common.save"))
                    .primary()
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_key(provider, false, window, cx)
                    })),
            );
        if saved.is_some() {
            actions = actions
                .child(
                    Button::new(SharedString::from(format!("test-key-{code}")))
                        .label(tr("asset.test_source"))
                        .small()
                        .on_click(cx.listener(move |this, _, _, cx| this.test_key(provider, cx))),
                )
                .child(
                    Button::new(SharedString::from(format!("remove-key-{code}")))
                        .label(tr("admin.delete"))
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.save_key(provider, true, window, cx)
                        })),
                );
        }
        let mut block = v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr(&format!("price_source.{code}"))),
                    )
                    .child(div().text_sm().text_color(muted).child(state))
                    .child(div().flex_1())
                    .child(
                        Button::new(SharedString::from(format!("signup-{code}")))
                            .label(tr("settings.create_key"))
                            .icon(IconName::ExternalLink)
                            .link()
                            .small()
                            .on_click(move |_, _, cx| cx.open_url(url)),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr(&format!("settings.provider.{code}"))),
            )
            .child(actions);
        if let Some((_, result)) = self.test_results.iter().find(|(id, _)| *id == code) {
            let (text, color) = match result {
                Ok(text) => (text.clone(), cx.theme().success),
                Err(text) => (text.clone(), cx.theme().danger),
            };
            block = block.child(div().text_sm().text_color(color).child(text));
        }
        block
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = app_state::data(cx);
        let settings = data.settings.clone();
        let locale = settings.locale;
        let path = data.db.path().to_path_buf();
        let snapshot = data.snapshot.clone();
        let count = |n: usize| format::decimal(Decimal::from(n), 0, locale);
        let counts = rust_i18n::t!(
            "settings.data_counts",
            tx = count(snapshot.txs.len()),
            accounts = count(snapshot.accounts.len()),
            assets = count(snapshot.assets.len())
        )
        .into_owned();
        // Size on disk: the database and its write-ahead log.
        let bytes: u64 = ["", "-wal"]
            .iter()
            .filter_map(|suffix| {
                let mut name = path.as_os_str().to_owned();
                name.push(suffix);
                std::fs::metadata(name).ok().map(|m| m.len())
            })
            .sum();
        let counts = format!("{counts} · {}", format::megabytes(bytes, locale));
        let load = rust_i18n::t!(
            "settings.last_load",
            ms = data
                .last_load_ms
                .map_or("—".to_string(), |ms| ms.to_string())
        )
        .into_owned();

        let languages = Locale::ALL
            .into_iter()
            .map(|locale| (locale, tr(locale.i18n_key())))
            .collect();

        let appearance = layout::card(
            cx,
            Some(tr("settings.appearance")),
            super::settings_themes::theme_picker(cx, settings.theme),
        );
        let language = layout::card(
            cx,
            Some(tr("settings.language")),
            filters::segmented(
                "settings-language",
                languages,
                settings.locale,
                |locale, _, cx| app_state::set_locale(*locale, cx),
            ),
        );
        let general = layout::card(
            cx,
            Some(tr("settings.general")),
            v_flex()
                .gap_2()
                .child(
                    Checkbox::new("sections-open")
                        .label(tr("settings.sections_open"))
                        .checked(!settings.sections_collapsed)
                        .on_click(|checked, _, cx| {
                            app_state::set_sections_open_by_default(*checked, cx)
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("settings.sections_open_help")),
                ),
        );
        let reveal_path = path.clone();
        let data_card = layout::card(
            cx,
            Some(tr("settings.data")),
            v_flex()
                .gap_2()
                .text_sm()
                .child(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(crate::paths::shown(&path)),
                        )
                        .child(
                            Button::new("reveal-db")
                                .label(tr(reveal_key()))
                                .icon(IconName::FolderOpen)
                                .small()
                                .on_click(move |_, _, cx| cx.reveal_path(&reveal_path)),
                        ),
                )
                .child(div().text_color(cx.theme().foreground).child(counts))
                .child(div().text_color(cx.theme().muted_foreground).child(load)),
        );

        let prices_body = self.render_prices(cx);
        let prices = layout::card(cx, Some(tr("settings.prices")), prices_body);
        let sidebar = layout::card(
            cx,
            Some(tr("settings.sidebar")),
            sidebar_choices(&settings, cx),
        );

        let content = match self.tab {
            SettingsTab::General => v_flex()
                .gap_4()
                .child(language)
                .child(self.currency_card(cx))
                .child(general)
                .child(available_card(&settings, cx)),
            SettingsTab::Appearance => v_flex().gap_4().child(appearance).child(sidebar),
            SettingsTab::Prices => v_flex().gap_4().child(prices),
            SettingsTab::Import => v_flex().gap_4().child(import_card(&settings, cx)),
            SettingsTab::BankSync => v_flex().gap_4().child(self.bank_sync.clone()),
            SettingsTab::Alerts => v_flex().gap_4().child(alerts_card(&settings, cx)),
            SettingsTab::Data => v_flex()
                .gap_4()
                .child(backups_card(&settings, &path, cx))
                .child(super::settings_encryption::encryption_card(cx))
                .child(super::settings_secrets::secrets_card(cx))
                .child(data_card),
            SettingsTab::Assistant => v_flex().gap_4().child(assistant_card(&settings, &path, cx)),
            SettingsTab::Help => v_flex().gap_4().child(help_card(cx)),
            SettingsTab::About => v_flex()
                .gap_4()
                .child(about_card(&path, cx))
                .child(update_card(&settings, cx)),
        };
        let tabs = self.render_tabs(cx);
        layout::page(
            cx,
            tr("nav.settings"),
            div(),
            h_flex().items_start().gap_6().child(tabs).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(gpui_kit::px(760.))
                    .child(content),
            ),
        )
    }
}

/// The `paraige-mcp` program: next to Paraige's own executable (in the app bundle, or
/// `target/debug` in development).
fn mcp_program() -> Option<std::path::PathBuf> {
    let name = format!("paraige-mcp{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.exists().then_some(path)
}

/// Configuration to paste in the assistant: the program, and the database when it is not the
/// default one (`PARAIGE_DB_PATH`).
fn mcp_config(program: &std::path::Path, db_path: &std::path::Path) -> String {
    let mut server = serde_json::json!({ "command": program.display().to_string() });
    if std::env::var_os("PARAIGE_DB_PATH").is_some() {
        server["args"] = serde_json::json!(["--db", db_path.display().to_string()]);
    }
    serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": { "paraige": server } }))
        .unwrap_or_default()
}

/// "Dernier accès" written by `paraige-mcp` in `logs/paraige-mcp.last`.
fn mcp_last_access(
    db_path: &std::path::Path,
    locale: paraige_core::settings::Locale,
) -> Option<String> {
    let file = crate::logging::logs_dir(db_path).join("paraige-mcp.last");
    let note: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let at: jiff::Timestamp = note.get("at")?.as_str()?.parse().ok()?;
    let when = at
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime(paraige_core::format::date_time_pattern(locale))
        .to_string();
    Some(
        rust_i18n::t!(
            "assistant.last_access",
            date = when,
            tool = note.get("tool")?.as_str()?.to_string()
        )
        .into_owned(),
    )
}

/// Assistant (RUST/29): what is shared, the switches, the configuration to paste.
fn assistant_card(
    settings: &paraige_core::settings::Settings,
    db_path: &std::path::Path,
    cx: &App,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let mut body = v_flex()
        .gap_4()
        .child(div().text_sm().child(tr("assistant.intro")))
        .child(
            v_flex()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(cx.theme().warning.opacity(0.10))
                .text_sm()
                .child(tr("assistant.consent"))
                .child(
                    div()
                        .text_color(muted)
                        .child(tr("assistant.aggregates_explain")),
                ),
        )
        .child(
            Checkbox::new("mcp-enabled")
                .label(tr("assistant.enable"))
                .checked(settings.mcp_enabled)
                .on_click(|checked: &bool, _, cx| {
                    let mut settings = app_state::settings(cx).clone();
                    settings.mcp_enabled = *checked;
                    app_state::save_settings(settings, cx);
                }),
        )
        .child(
            Checkbox::new("mcp-aggregates")
                .label(tr("assistant.aggregates_only"))
                .checked(settings.mcp_aggregates_only)
                .on_click(|checked: &bool, _, cx| {
                    let mut settings = app_state::settings(cx).clone();
                    settings.mcp_aggregates_only = *checked;
                    app_state::save_settings(settings, cx);
                }),
        );
    // Password mode (RUST/30): the assistant server has no key to open the database.
    if super::settings_encryption::current_mode(cx)
        == Some(paraige_store::encryption::Mode::Password)
    {
        body = body.child(crate::pages::admin_forms::note(
            cx,
            tr("assistant.password_mode"),
            true,
        ));
    }
    match mcp_program() {
        Some(program) => {
            let config = mcp_config(&program, db_path);
            let copied = config.clone();
            body = body
                .child(layout::section_title(cx, tr("assistant.config_title")))
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(tr("assistant.config_help")),
                )
                .child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .font_family("Menlo")
                        .text_xs()
                        .child(config),
                )
                .child(
                    h_flex().child(
                        Button::new("mcp-copy")
                            .label(tr("assistant.copy"))
                            .icon(IconName::Copy)
                            .small()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                    copied.clone(),
                                ));
                                crate::ui::feedback::notify_success(cx, tr("assistant.copied"));
                            }),
                    ),
                );
        }
        None => {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(tr("assistant.program_missing")),
            );
        }
    }
    let last = mcp_last_access(db_path, settings.locale)
        .unwrap_or_else(|| tr("assistant.never").to_string());
    body = body.child(div().text_xs().text_color(muted).child(last));
    layout::card(cx, Some(tr("settings.tab.assistant")), body)
}

/// About (RUST/25 §4): version, where the data and the logs are.
/// The online documentation (RUST/31), and where to report a problem.
const ISSUES_URL: &str = "https://github.com/paraige/paraige/issues";

use crate::ui::help::docs_url;

/// Help: the detailed guide on the website, its FAQ, and GitHub to report a problem.
fn help_card(cx: &App) -> Div {
    let note = |key: &'static str| {
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(tr(key))
    };
    layout::card(
        cx,
        Some(tr("settings.tab.help")),
        v_flex()
            .gap_4()
            .child(div().text_sm().child(tr("help.intro")))
            .child(
                h_flex().gap_2().child(
                    Button::new("help-guide")
                        .label(tr("help.guide"))
                        .icon(IconName::BookOpen)
                        .primary()
                        .on_click(|_, _, cx| cx.open_url(&docs_url("", cx))),
                ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex().child(
                            Button::new("help-faq")
                                .label(tr("help.faq"))
                                .icon(IconName::ExternalLink)
                                .small()
                                .on_click(|_, _, cx| cx.open_url(&docs_url("faq.html", cx))),
                        ),
                    )
                    .child(note("help.faq_help")),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex().child(
                            Button::new("help-report")
                                .label(tr("help.report"))
                                .icon(IconName::Github)
                                .small()
                                .on_click(|_, _, cx| cx.open_url(ISSUES_URL)),
                        ),
                    )
                    .child(note("help.report_help")),
            ),
    )
}

fn about_card(db_path: &std::path::Path, cx: &App) -> Div {
    let data_dir = db_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let logs = crate::logging::logs_dir(db_path);
    let folder_row = |id: &'static str, label: SharedString, dir: std::path::PathBuf| {
        let shown = crate::paths::shown(&dir);
        h_flex()
            .gap_3()
            .text_sm()
            .child(div().w(gpui_kit::px(150.)).child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(shown),
            )
            .child(
                Button::new(id)
                    .label(tr("settings.open"))
                    .icon(IconName::FolderOpen)
                    .small()
                    .on_click(move |_, _, cx| {
                        let _ = std::fs::create_dir_all(&dir);
                        cx.open_with_system(&dir)
                    }),
            )
    };
    let build = if cfg!(debug_assertions) {
        tr("about.debug")
    } else {
        tr("about.release")
    };
    layout::card(
        cx,
        Some(tr("settings.tab.about")),
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_baseline()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Paraige"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} {} · {build}",
                                tr("about.version"),
                                env!("CARGO_PKG_VERSION")
                            )),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("about.text")),
            )
            .child(folder_row("about-data", tr("about.data_folder"), data_dir))
            .child(folder_row("about-logs", tr("about.logs_folder"), logs))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("about.disclaimer")),
            ),
    )
}

/// New versions: the daily check (on/off), its last result, "Vérifier maintenant".
fn update_card(settings: &paraige_core::settings::Settings, cx: &App) -> Div {
    use crate::update_check::{self, UpdateStatus};
    let muted = cx.theme().muted_foreground;
    let state = update_check::state(cx);
    let when = state
        .checked_at
        .map(|at| price_fetcher::local_time(at, settings.locale))
        .unwrap_or_default();
    let (text, color) = match &state.status {
        UpdateStatus::NotChecked => (tr("update.not_checked").to_string(), muted),
        UpdateStatus::Checking => (tr("update.checking").to_string(), muted),
        UpdateStatus::UpToDate(_) => (
            rust_i18n::t!("update.up_to_date", date = when).into_owned(),
            cx.theme().success,
        ),
        UpdateStatus::Available(release) => (
            rust_i18n::t!("update.available", version = release.version).into_owned(),
            cx.theme().info,
        ),
        UpdateStatus::Failed(error) => (
            rust_i18n::t!("update.failed", error = error).into_owned(),
            cx.theme().danger,
        ),
    };
    let available = matches!(state.status, UpdateStatus::Available(_));
    let mut actions = h_flex().gap_2().child(
        Button::new("update-check-now")
            .label(tr("update.check_now"))
            .icon(IconName::RefreshCw)
            .small()
            .disabled(state.status == UpdateStatus::Checking)
            .on_click(|_, _, cx| update_check::check_now(cx)),
    );
    if available {
        actions = actions.child(
            Button::new("update-download")
                .label(tr("update.download"))
                .icon(IconName::ExternalLink)
                .primary()
                .small()
                .on_click(|_, _, cx| cx.open_url(&update_check::release_url(cx))),
        );
    }
    layout::card(
        cx,
        Some(tr("update.title")),
        v_flex()
            .gap_3()
            .child(
                Checkbox::new("update-check")
                    .label(tr("update.setting"))
                    .checked(settings.update_check)
                    .on_click(|checked: &bool, _, cx| {
                        let mut settings = app_state::settings(cx).clone();
                        settings.update_check = *checked;
                        app_state::save_settings(settings, cx);
                        if *checked {
                            update_check::check_now(cx);
                        }
                    }),
            )
            .child(div().text_sm().text_color(muted).child(tr("update.help")))
            .child(div().text_sm().text_color(color).child(text))
            .child(actions),
    )
}

/// Backups (RUST/25): automatic daily backup, how many are kept, by hand, restore, the last
/// ones.
/// "Afficher dans le Finder", named after the file manager of each system.
fn reveal_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "settings.reveal"
    } else if cfg!(target_os = "windows") {
        "settings.reveal_windows"
    } else {
        "settings.reveal_linux"
    }
}

fn backups_card(
    settings: &paraige_core::settings::Settings,
    db_path: &std::path::Path,
    cx: &App,
) -> Div {
    use paraige_store::backup;
    let locale = settings.locale;
    let dir = backup::backups_dir(db_path);
    let keep: Vec<(u32, SharedString)> = paraige_core::settings::BACKUP_KEEP_CHOICES
        .into_iter()
        .map(|n| (n, SharedString::from(n.to_string())))
        .collect();
    let when = |time: std::time::SystemTime| -> String {
        jiff::Timestamp::try_from(time)
            .map(|ts| {
                ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                    .strftime(format::date_time_pattern(locale))
                    .to_string()
            })
            .unwrap_or_default()
    };
    let last = match settings.backup_last {
        Some(ts) => rust_i18n::t!(
            "backup.last",
            date = ts
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime(format::date_time_pattern(locale))
                .to_string()
        )
        .into_owned(),
        None => tr("backup.never").to_string(),
    };
    let mut recent = v_flex().gap_0p5();
    for file in backup::list_backups(&dir).into_iter().take(5) {
        let size = format::megabytes(file.bytes, locale);
        recent = recent.child(
            h_flex()
                .gap_3()
                .text_sm()
                .child(div().flex_1().min_w_0().truncate().child(file.name.clone()))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(file.modified.map(when).unwrap_or_default()),
                )
                .child(
                    div()
                        .w(gpui_kit::px(70.))
                        .flex()
                        .justify_end()
                        .text_color(cx.theme().muted_foreground)
                        .child(size),
                ),
        );
    }
    let reveal = dir.clone();
    layout::card(
        cx,
        Some(tr("backup.title")),
        v_flex()
            .gap_3()
            .child(
                Checkbox::new("backup-auto")
                    .label(tr("backup.auto"))
                    .checked(settings.backup_auto)
                    .on_click(|checked: &bool, _, cx| {
                        let mut settings = app_state::settings(cx).clone();
                        settings.backup_auto = *checked;
                        app_state::save_settings(settings, cx);
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().child(tr("backup.keep")))
                    .child(filters::segmented(
                        "backup-keep",
                        keep,
                        settings.backup_keep,
                        |n, _, cx| {
                            let mut settings = app_state::settings(cx).clone();
                            settings.backup_keep = *n;
                            app_state::save_settings(settings, cx);
                        },
                    )),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(last),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("backup-now")
                            .label(tr("backup.now"))
                            .icon(IconName::HardDrive)
                            .small()
                            .on_click(|_, _, cx| crate::backups::backup_now(cx)),
                    )
                    .child(
                        Button::new("backup-restore")
                            .label(tr("backup.restore"))
                            .icon(IconName::Undo2)
                            .small()
                            .on_click(|_, window, cx| crate::backups::restore(window, cx)),
                    )
                    .child(
                        Button::new("backup-folder")
                            .label(tr("backup.open_folder"))
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .small()
                            .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                    ),
            )
            .child(recent)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("backup.help")),
            ),
    )
}

/// Alerts (RUST/24): one switch per kind, the two thresholds.
fn alerts_card(settings: &paraige_core::settings::Settings, cx: &App) -> Div {
    let mut kinds = v_flex().gap_2();
    for code in paraige_core::alerts::AlertKind::CODES {
        kinds = kinds.child(
            Checkbox::new(SharedString::from(format!("alert-kind-{code}")))
                .label(tr(&format!("alerts.kind.{code}")))
                .checked(settings.alert_enabled(code))
                .on_click(move |checked: &bool, _, cx| {
                    let mut settings = app_state::settings(cx).clone();
                    settings.set_alert_enabled(code, *checked);
                    app_state::save_settings(settings, cx);
                }),
        );
    }
    let days = |values: [u32; 4]| -> Vec<(u32, SharedString)> {
        values
            .into_iter()
            .map(|d| {
                (
                    d,
                    SharedString::from(rust_i18n::t!("alerts.days", count = d).into_owned()),
                )
            })
            .collect()
    };
    let price_days = filters::segmented(
        "alerts-price-days",
        days([3, 7, 14, 30]),
        settings.alerts_stale_price_days,
        |days, _, cx| {
            let mut settings = app_state::settings(cx).clone();
            settings.alerts_stale_price_days = *days;
            app_state::save_settings(settings, cx);
        },
    );
    let balance_days = filters::segmented(
        "alerts-balance-days",
        days([30, 45, 60, 90]),
        settings.alerts_stale_balance_days,
        |days, _, cx| {
            let mut settings = app_state::settings(cx).clone();
            settings.alerts_stale_balance_days = *days;
            app_state::save_settings(settings, cx);
        },
    );
    let eb_days = filters::segmented(
        "alerts-eb-days",
        days([7, 15, 30, 45]),
        settings.alerts_eb_expiry_days,
        |days, _, cx| {
            let mut settings = app_state::settings(cx).clone();
            settings.alerts_eb_expiry_days = *days;
            app_state::save_settings(settings, cx);
        },
    );
    let threshold = |label: SharedString, control: Div| {
        h_flex()
            .gap_3()
            .items_center()
            .child(div().text_sm().w(gpui_kit::px(260.)).child(label))
            .child(control)
    };
    layout::card(
        cx,
        Some(tr("settings.alerts")),
        v_flex()
            .gap_3()
            .child(kinds)
            .child(threshold(tr("settings.alerts_price_days"), price_days))
            .child(threshold(tr("settings.alerts_balance_days"), balance_days))
            .child(threshold(tr("settings.alerts_eb_days"), eb_days)),
    )
}

/// Import of statements (RUST/21): watched folder, move after import.
fn import_card(settings: &paraige_core::settings::Settings, cx: &App) -> Div {
    let folder = settings
        .import_dir
        .clone()
        .unwrap_or_else(|| tr("import.no_folder").to_string());
    layout::card(
        cx,
        Some(tr("settings.import")),
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{} {folder}", tr("import.folder_label"))),
                    )
                    .child(
                        Button::new("settings-import-folder")
                            .label(tr("import.change_folder"))
                            .small()
                            .on_click(|_, _, cx| super::import::choose_folder(cx)),
                    ),
            )
            .child(
                Checkbox::new("settings-import-move")
                    .label(tr("settings.import_move_after"))
                    .checked(settings.import_move_after)
                    .on_click(|checked: &bool, _, cx| {
                        let mut settings = app_state::settings(cx).clone();
                        settings.import_move_after = *checked;
                        app_state::save_settings(settings, cx);
                    }),
            ),
    )
}

/// "Patrimoine mobilisable": one checkbox per type of the financial wealth (Home).
fn available_card(settings: &paraige_core::settings::Settings, cx: &App) -> Div {
    use paraige_core::analytics::financial;
    let not_available = settings.not_available_keys();
    let mut choices = h_flex().flex_wrap().gap_x_6().gap_y_2();
    for key in financial::financial_keys() {
        let Some(code) = financial::key_code(key) else {
            continue;
        };
        let id = SharedString::from(format!("available-{code}"));
        choices = choices.child(
            Checkbox::new(id)
                .label(tr(key.i18n_key()))
                .checked(!not_available.contains(&key))
                .on_click(move |checked, _, cx| app_state::set_available(&code, *checked, cx)),
        );
    }
    layout::card(
        cx,
        Some(tr("settings.available")),
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("settings.available_help")),
            )
            .child(choices),
    )
}

/// One column per sidebar section, one checkbox per page ("Paramètres" always shown).
fn sidebar_choices(settings: &paraige_core::settings::Settings, cx: &App) -> Div {
    let mut columns = h_flex().items_start().gap_10();
    for section in NavSection::ALL {
        let mut column = v_flex().gap_2().child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(section.title_key()).to_uppercase()),
        );
        for route in Route::SIDEBAR
            .iter()
            .filter(|route| route.section() == section)
        {
            let code = route.code();
            column = column.child(
                Checkbox::new(code)
                    .label(tr(route.title_key()))
                    .checked(!settings.is_hidden_in_sidebar(code) || !route.can_hide())
                    .disabled(!route.can_hide())
                    .on_click(move |checked, _, cx| {
                        app_state::set_sidebar_visible(code, *checked, cx)
                    }),
            );
        }
        columns = columns.child(column);
    }
    v_flex()
        .gap_3()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("settings.sidebar_help")),
        )
        .child(columns)
}
