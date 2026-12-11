//! Assets (ETF, stocks, gold, crypto, houses…), their prices and the trades on them.

use crate::ids::{AccountId, AssetId, TradeId};
use crate::ownership::OwnerShare;
use crate::{Date, Decimal, Money, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AssetType {
    Crypto,
    Etf,
    Stock,
    Gold,
    Silver,
    Watch,
    Car,
    House,
}

impl AssetType {
    pub const ALL: [AssetType; 8] = [
        AssetType::Crypto,
        AssetType::Etf,
        AssetType::Stock,
        AssetType::Gold,
        AssetType::Silver,
        AssetType::Watch,
        AssetType::Car,
        AssetType::House,
    ];

    pub fn code(self) -> &'static str {
        match self {
            AssetType::Crypto => "CRYPTO",
            AssetType::Etf => "ETF",
            AssetType::Stock => "STOCK",
            AssetType::Gold => "GOLD",
            AssetType::Silver => "SILVER",
            AssetType::Watch => "WATCH",
            AssetType::Car => "CAR",
            AssetType::House => "HOUSE",
        }
    }

    pub fn from_code(code: &str) -> Option<AssetType> {
        AssetType::ALL
            .into_iter()
            .find(|value| value.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            AssetType::Crypto => "asset_type.CRYPTO",
            AssetType::Etf => "asset_type.ETF",
            AssetType::Stock => "asset_type.STOCK",
            AssetType::Gold => "asset_type.GOLD",
            AssetType::Silver => "asset_type.SILVER",
            AssetType::Watch => "asset_type.WATCH",
            AssetType::Car => "asset_type.CAR",
            AssetType::House => "asset_type.HOUSE",
        }
    }

    /// Quoted on a market: can be sold quickly at a known price.
    pub fn is_liquid(self) -> bool {
        matches!(
            self,
            AssetType::Crypto
                | AssetType::Etf
                | AssetType::Stock
                | AssetType::Gold
                | AssetType::Silver
        )
    }

    /// Can be held in an account (RUST/33): ETFs and stocks in a brokerage account, crypto on a
    /// platform. Not gold or silver kept at home, nor a car or a house.
    pub fn can_be_in_account(self) -> bool {
        matches!(self, AssetType::Crypto | AssetType::Etf | AssetType::Stock)
    }
}

/// Where the price of an asset comes from (RUST/17-prix-automatiques.md).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PriceSource {
    /// Typed by the user.
    Manual,
    /// justetf.com, by ISIN. No API key.
    JustEtf,
    /// eodhd.com: stocks, ETF, funds. API key needed.
    Eodhd,
    /// coingecko.com: crypto. API key optional.
    CoinGecko,
    /// Gold or silver spot price (gold-api.com) × fine weight. No API key.
    MetalSpot,
    /// Lua script, by name (RUST/17b-scripts-cours.md).
    Script(String),
    /// External program declared in `local.json`, by name (RUST/17b-scripts-cours.md).
    Command(String),
}

impl PriceSource {
    pub fn code(&self) -> String {
        match self {
            PriceSource::Manual => "manual".to_string(),
            PriceSource::JustEtf => "justetf".to_string(),
            PriceSource::Eodhd => "eodhd".to_string(),
            PriceSource::CoinGecko => "coingecko".to_string(),
            PriceSource::MetalSpot => "metal_spot".to_string(),
            PriceSource::Script(name) => format!("script:{name}"),
            PriceSource::Command(name) => format!("command:{name}"),
        }
    }

    pub fn from_code(code: &str) -> Option<PriceSource> {
        match code {
            "manual" => Some(PriceSource::Manual),
            "justetf" => Some(PriceSource::JustEtf),
            "eodhd" => Some(PriceSource::Eodhd),
            "coingecko" => Some(PriceSource::CoinGecko),
            "metal_spot" => Some(PriceSource::MetalSpot),
            _ => {
                let named = |prefix: &str| {
                    code.strip_prefix(prefix)
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                };
                named("script:")
                    .map(PriceSource::Script)
                    .or_else(|| named("command:").map(PriceSource::Command))
            }
        }
    }

    /// Name shown in the UI: an i18n key, except for scripts (their name).
    pub fn i18n_key(&self) -> &'static str {
        match self {
            PriceSource::Manual => "price_source.manual",
            PriceSource::JustEtf => "price_source.justetf",
            PriceSource::Eodhd => "price_source.eodhd",
            PriceSource::CoinGecko => "price_source.coingecko",
            PriceSource::MetalSpot => "price_source.metal_spot",
            PriceSource::Script(_) => "price_source.script",
            PriceSource::Command(_) => "price_source.command",
        }
    }

    /// Built-in sources offered for a type, the default one first (scripts and programs are
    /// added by the UI, from the ones installed).
    pub fn for_type(asset_type: AssetType) -> Vec<PriceSource> {
        match asset_type {
            AssetType::Etf => vec![
                PriceSource::JustEtf,
                PriceSource::Eodhd,
                PriceSource::Manual,
            ],
            AssetType::Stock => vec![PriceSource::Eodhd, PriceSource::Manual],
            AssetType::Crypto => vec![PriceSource::CoinGecko, PriceSource::Manual],
            AssetType::Gold | AssetType::Silver => {
                vec![PriceSource::MetalSpot, PriceSource::Manual]
            }
            AssetType::Watch | AssetType::Car | AssetType::House => vec![PriceSource::Manual],
        }
    }

    /// Fetched by Paraige: everything but `Manual`.
    pub fn is_automatic(&self) -> bool {
        *self != PriceSource::Manual
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub id: AssetId,
    /// Ticker, ISIN or free code, e.g. "IE00B4L5Y983", "BTC".
    pub code: String,
    pub label: String,
    pub asset_type: AssetType,
    pub image_url: Option<String>,
    pub price_source: PriceSource,
    /// Code of the asset for its price source (e.g. "MC.PA", "bitcoin"). None: `code`.
    pub source_code: Option<String>,
    /// Gold, silver: grams of fine metal per unit. None: from the catalog.
    pub fine_weight_g: Option<Decimal>,
    /// The account holding it (a brokerage account, a PEA…): that account is then worth the
    /// value of its assets (RUST/33-actifs-dans-un-compte.md). None: held outside any account.
    pub account_id: Option<AccountId>,
    pub created_at: Timestamp,
}

impl Asset {
    /// Code to give to the price source.
    pub fn code_for_source(&self) -> &str {
        self.source_code
            .as_deref()
            .filter(|code| !code.trim().is_empty())
            .unwrap_or(&self.code)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAsset {
    pub code: String,
    pub label: String,
    pub asset_type: AssetType,
    pub image_url: Option<String>,
    pub price_source: PriceSource,
    pub source_code: Option<String>,
    pub fine_weight_g: Option<Decimal>,
    pub account_id: Option<AccountId>,
}

/// Result of the last automatic price update of an asset.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchStatus {
    pub asset_id: AssetId,
    pub last_attempt_at: Timestamp,
    pub last_ok_at: Option<Timestamp>,
    /// None: the last attempt succeeded.
    pub last_error: Option<String>,
}

/// Price of one unit of an asset on a day.
#[derive(Debug, Clone, PartialEq)]
pub struct PricePoint {
    pub asset_id: AssetId,
    pub date: Date,
    pub currency: String,
    pub price: Decimal,
    /// "manual", "legacy", or the name of the fetcher.
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TradeSide {
    Buy,
    Sell,
    /// Dividend, coupon or distribution received: money in, quantity unchanged. Stored as
    /// quantity 1 × price = gross amount; the fees are the taxes and fees withheld.
    Dividend,
}

impl TradeSide {
    pub const ALL: [TradeSide; 3] = [TradeSide::Buy, TradeSide::Sell, TradeSide::Dividend];

    pub fn code(self) -> &'static str {
        match self {
            TradeSide::Buy => "BUY",
            TradeSide::Sell => "SELL",
            TradeSide::Dividend => "DIVIDEND",
        }
    }

    pub fn from_code(code: &str) -> Option<TradeSide> {
        TradeSide::ALL
            .into_iter()
            .find(|value| value.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            TradeSide::Buy => "trade_side.BUY",
            TradeSide::Sell => "trade_side.SELL",
            TradeSide::Dividend => "trade_side.DIVIDEND",
        }
    }
}

/// Purchase or sale of an asset by an owner, or a dividend received on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    pub id: TradeId,
    /// Owners of what is bought (or sold) and their shares: gold coins bought together, a house
    /// owned 60/40… The quantity held by an owner is the signed quantity × their share.
    pub owners: Vec<OwnerShare>,
    pub asset_id: AssetId,
    pub date: Date,
    pub side: TradeSide,
    /// Always positive; `side` gives the direction.
    pub quantity: Decimal,
    /// Unit price.
    pub price: Decimal,
    pub currency: String,
    pub fees: Money,
    pub created_at: Timestamp,
}

impl Trade {
    /// `+quantity` for a purchase, `-quantity` for a sale, zero for a dividend.
    pub fn signed_quantity(&self) -> Decimal {
        match self.side {
            TradeSide::Buy => self.quantity,
            TradeSide::Sell => -self.quantity,
            TradeSide::Dividend => Decimal::ZERO,
        }
    }

    /// `quantity × price + fees`.
    pub fn cost(&self) -> Decimal {
        self.quantity * self.price + self.fees.to_decimal()
    }

    /// Money that went out (negative: a purchase, fees included) or came in (positive: a sale
    /// or a dividend, net of fees), in the trade's currency.
    pub fn cash_flow(&self) -> Decimal {
        let gross = self.quantity * self.price;
        let fees = self.fees.to_decimal();
        match self.side {
            TradeSide::Buy => -(gross + fees),
            TradeSide::Sell | TradeSide::Dividend => gross - fees,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewTrade {
    pub owners: Vec<OwnerShare>,
    pub asset_id: AssetId,
    pub date: Date,
    pub side: TradeSide,
    pub quantity: Decimal,
    pub price: Decimal,
    pub currency: String,
    pub fees: Money,
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;

    #[test]
    fn codes_round_trip() {
        for value in AssetType::ALL {
            assert_eq!(AssetType::from_code(value.code()), Some(value));
            assert!(value.i18n_key().ends_with(value.code()));
        }
        for value in TradeSide::ALL {
            assert_eq!(TradeSide::from_code(value.code()), Some(value));
            assert!(value.i18n_key().ends_with(value.code()));
        }
        assert_eq!(AssetType::from_code("BOND"), None);
    }

    #[test]
    fn liquid_types() {
        assert!(AssetType::Gold.is_liquid());
        assert!(AssetType::Etf.is_liquid());
        assert!(!AssetType::Watch.is_liquid());
    }

    #[test]
    fn only_securities_and_crypto_are_held_in_an_account() {
        assert!(AssetType::Etf.can_be_in_account());
        assert!(AssetType::Stock.can_be_in_account());
        assert!(AssetType::Crypto.can_be_in_account());
        assert!(!AssetType::Gold.can_be_in_account());
        assert!(!AssetType::Car.can_be_in_account());
    }

    #[test]
    fn price_source_codes() {
        let sources = [
            PriceSource::Manual,
            PriceSource::JustEtf,
            PriceSource::Eodhd,
            PriceSource::CoinGecko,
            PriceSource::MetalSpot,
            PriceSource::Script("goldfr".to_string()),
            PriceSource::Command("argus".to_string()),
        ];
        for source in sources {
            assert_eq!(PriceSource::from_code(&source.code()), Some(source));
        }
        assert_eq!(PriceSource::from_code("script:"), None);
        assert_eq!(PriceSource::from_code("command:"), None);
        assert_eq!(PriceSource::from_code("yahoo"), None);
        for asset_type in AssetType::ALL {
            let sources = PriceSource::for_type(asset_type);
            assert!(sources.contains(&PriceSource::Manual));
        }
        assert_eq!(
            PriceSource::for_type(AssetType::Etf)[0],
            PriceSource::JustEtf
        );
    }

    #[test]
    fn trade_quantity_and_cost() {
        let dec = |text: &str| Decimal::from_str(text).unwrap();
        let mut trade = Trade {
            id: 1,
            owners: crate::ownership::sole_owner(1),
            asset_id: 1,
            date: date(2025, 1, 2),
            side: TradeSide::Buy,
            quantity: dec("2.5"),
            price: dec("100.10"),
            currency: "EUR".to_string(),
            fees: Money::from_cents(199),
            created_at: Timestamp::UNIX_EPOCH,
        };
        assert_eq!(trade.signed_quantity(), dec("2.5"));
        assert_eq!(trade.cost(), dec("252.24"));
        assert_eq!(trade.cash_flow(), dec("-252.24"));
        trade.side = TradeSide::Sell;
        assert_eq!(trade.signed_quantity(), dec("-2.5"));
        assert_eq!(trade.cash_flow(), dec("248.26"));
        trade.side = TradeSide::Dividend;
        assert_eq!(trade.signed_quantity(), Decimal::ZERO);
        assert_eq!(trade.cash_flow(), dec("248.26"));
    }
}
