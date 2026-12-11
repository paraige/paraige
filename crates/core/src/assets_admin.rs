//! Rules of the asset administration: holders, codes by type, trade checks, gold and silver
//! catalog of gold.fr (RUST/15-admin-actifs.md).

use std::collections::BTreeMap;

use crate::analytics::valuation;
use crate::ids::{AssetId, OwnerId};
use crate::model::{Asset, AssetType, NewTrade};
use crate::ownership;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal};

/// An owner and the quantity they hold.
#[derive(Debug, Clone, PartialEq)]
pub struct Holder {
    pub owner_id: OwnerId,
    pub quantity: Decimal,
}

/// Owners who ever held a share of the asset, with their quantity on `today` (each trade ×
/// the owner's share). Current holders first (largest quantity first), then past holders
/// (quantity 0), by owner name.
pub fn holders(s: &Snapshot, asset_id: AssetId, today: Date) -> Vec<Holder> {
    let mut owners: Vec<OwnerId> = s
        .trades_of(asset_id)
        .iter()
        .flat_map(|trade| trade.owners.iter().map(|share| share.owner_id))
        .collect();
    owners.sort_unstable();
    owners.dedup();
    let mut holders: Vec<Holder> = owners
        .into_iter()
        .map(|owner_id| Holder {
            owner_id,
            quantity: valuation::quantity_at(
                s,
                Some(crate::ownership::Holder::Owner(owner_id)),
                asset_id,
                today,
            ),
        })
        .collect();
    let name = |id: OwnerId| {
        s.owner(id)
            .map(|owner| crate::text::search_key(&owner.display_name))
            .unwrap_or_default()
    };
    // Current holders (false < true) first, largest quantity first, then by name.
    holders.sort_by(|a, b| {
        a.quantity
            .is_zero()
            .cmp(&b.quantity.is_zero())
            .then(b.quantity.cmp(&a.quantity))
            .then_with(|| name(a.owner_id).cmp(&name(b.owner_id)))
    });
    holders
}

/// Shape of an ISIN: 2 letters, 9 letters or digits, 1 digit (upper case, no checksum).
pub fn is_plausible_isin(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    chars.len() == 12
        && chars[..2].iter().all(|c| c.is_ascii_uppercase())
        && chars[2..11]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && chars[11].is_ascii_digit()
}

/// The code of a new or edited asset, cleaned for its type: ISIN and tickers upper-cased.
/// Error (i18n key) when empty, or not an ISIN for an ETF.
pub fn normalize_asset_code(asset_type: AssetType, input: &str) -> Result<String, &'static str> {
    let code = input.trim();
    if code.is_empty() {
        return Err("admin.error.required");
    }
    match asset_type {
        AssetType::Etf => {
            let isin = code.to_ascii_uppercase();
            if is_plausible_isin(&isin) {
                Ok(isin)
            } else {
                Err("asset.error.isin")
            }
        }
        AssetType::Crypto => Ok(code.to_ascii_uppercase()),
        _ => Ok(code.to_string()),
    }
}

/// Another asset of the same type already has this code (the database refuses it).
pub fn code_taken(
    s: &Snapshot,
    asset_type: AssetType,
    code: &str,
    except: Option<AssetId>,
) -> bool {
    s.assets.iter().any(|asset| {
        Some(asset.id) != except && asset.asset_type == asset_type && asset.code == code
    })
}

/// Error key if `trade` would make the quantity of one of its owners negative at some date
/// (sold before bought, or more than held), else `None`. Quantity, price and fees must also
/// be valid (quantity > 0, price ≥ 0, fees ≥ 0).
/// Currency proposed for a new price or trade of the asset: that of its last trade, else of its
/// last price, else the reference currency.
pub fn usual_currency(s: &Snapshot, asset_id: AssetId) -> String {
    s.trades_of(asset_id)
        .last()
        .map(|trade| trade.currency.clone())
        .or_else(|| {
            s.quotes_of(asset_id)
                .last()
                .map(|price| price.currency.clone())
        })
        .unwrap_or_else(|| s.reference_currency().to_string())
}

pub fn validate_trade(s: &Snapshot, trade: &NewTrade) -> Option<&'static str> {
    if trade.quantity <= Decimal::ZERO {
        return Some("asset.error.quantity");
    }
    if trade.price < Decimal::ZERO || trade.fees.is_negative() {
        return Some("asset.error.negative");
    }
    if trade.side == crate::model::TradeSide::Dividend {
        // Money in, nothing held changes: only the amount matters.
        return (trade.price.is_zero()).then_some("asset.error.dividend_amount");
    }
    for share in &trade.owners {
        // The owner's movements by date, the new trade included (on its day, after the
        // existing trades: a sale the same day as the purchase is allowed).
        let mut movements: BTreeMap<(Date, u8), Decimal> = BTreeMap::new();
        for existing in s.trades_of(trade.asset_id) {
            if let Some(part) = ownership::share_of_owner(&existing.owners, share.owner_id) {
                *movements.entry((existing.date, 0)).or_default() +=
                    part.apply_decimal(existing.signed_quantity());
            }
        }
        let signed = match trade.side {
            crate::model::TradeSide::Buy => trade.quantity,
            crate::model::TradeSide::Sell => -trade.quantity,
            crate::model::TradeSide::Dividend => Decimal::ZERO,
        };
        *movements.entry((trade.date, 1)).or_default() += share.share.apply_decimal(signed);
        let mut held = Decimal::ZERO;
        for quantity in movements.values() {
            held += quantity;
            if held < Decimal::ZERO {
                return Some("asset.error.oversell");
            }
        }
    }
    None
}

/// Error key if deleting the trade would leave one of its owners with a negative quantity at
/// some date (a later sale would no longer be covered), else `None`.
pub fn validate_trade_deletion(
    s: &Snapshot,
    trade_id: crate::ids::TradeId,
) -> Option<&'static str> {
    let trade = s.trades.iter().find(|trade| trade.id == trade_id)?;
    for share in &trade.owners {
        let mut held = Decimal::ZERO;
        for other in s
            .trades_of(trade.asset_id)
            .iter()
            .filter(|other| other.id != trade_id)
        {
            if let Some(part) = ownership::share_of_owner(&other.owners, share.owner_id) {
                held += part.apply_decimal(other.signed_quantity());
                if held < Decimal::ZERO {
                    return Some("asset.error.delete_trade");
                }
            }
        }
    }
    None
}

/// A product of the gold.fr catalog: its slug is the asset code (price fetching, RUST/17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogItem {
    pub slug: &'static str,
    pub label: &'static str,
    /// Milligrams of fine metal (e.g. Napoléon 20 F: 5.806 g of gold).
    pub fine_mg: u32,
}

const fn item(slug: &'static str, label: &'static str, fine_mg: u32) -> CatalogItem {
    CatalogItem {
        slug,
        label,
        fine_mg,
    }
}

impl CatalogItem {
    pub fn fine_weight_g(&self) -> Decimal {
        Decimal::new(i64::from(self.fine_mg), 3)
    }
}

/// Grams of fine metal of a gold or silver asset: its own value, else the catalog's (by code).
pub fn fine_weight_g(asset: &Asset) -> Option<Decimal> {
    asset.fine_weight_g.or_else(|| {
        catalog(asset.asset_type)
            .iter()
            .find(|item| item.slug.eq_ignore_ascii_case(&asset.code))
            .map(CatalogItem::fine_weight_g)
    })
}

pub const GOLD_CATALOG: &[CatalogItem] = &[
    item("lingot-d-or-1-kg", "Lingot Or 1 Kg", 995000),
    item("lingotin-d-or-500g", "Lingotin 500g", 500000),
    item("lingotin-d-or-250g", "Lingotin 250g", 250000),
    item("lingotin-d-or-100g", "Lingotin 100g", 100000),
    item("lingotin-d-or-50g", "Lingotin 50g", 50000),
    item("lingotin-d-or-20g", "Lingotin 20g", 20000),
    item("once-dor", "Once d'Or", 31103),
    item("lingotin-d-or-10g", "Lingotin 10g", 10000),
    item("lingotin-d-or-5g", "Lingotin 5g", 5000),
    item("20-us", "20 $ US", 30093),
    item("10-us", "10 $ US", 15046),
    item("5-us", "5 $ US", 7523),
    item(
        "napoleon-or-20-francs-louis-or",
        "Napoléon 20 Frs (Louis d'Or)",
        5806,
    ),
    item("20-francs-suisses", "Croix Suisse 20 Frs", 5806),
    item("50-pesos", "50 Pesos", 37500),
    item("krugerrand", "Krugerrand", 31103),
    item("souverain", "Souverain George V", 7322),
    item("elisabeth-ii", "Elisabeth II", 7322),
    item("demi-napoleon", "Demi Napoléon / 10 Frs Napoléon", 2903),
    item("demi-souverain", "Demi Souverain", 3661),
    item("10-florins", "10 Florins", 6056),
    item("20-francs-tunisie", "20 Frs Tunisie", 5806),
    item("union-latine", "Union Latine", 5806),
    item("reichmark", "Reichsmark", 7168),
    item(
        "napoleon-20-francs-non-boursable",
        "20 francs Or (toutes effigies)",
        5806,
    ),
    item(
        "20-francs-suisses-non-boursable",
        "Croix Suisse 20 Frs (non boursable)",
        5806,
    ),
    item(
        "souverain-non-boursable",
        "Souverain (toutes effigies)",
        7322,
    ),
    item(
        "10-frs-napoleon-non-boursable",
        "Demi Napoléon / 10 Frs Napoléon (non boursable)",
        2903,
    ),
    item(
        "demi-souverain-non-boursable",
        "Demi Souverain (non boursable)",
        3661,
    ),
    item(
        "10-florins-non-boursables",
        "10 Florins (non boursable)",
        6056,
    ),
    item(
        "20-francs-tunisie-non-boursables",
        "20 francs Tunisie (non boursable)",
        5806,
    ),
    item(
        "union-latine-non-boursable",
        "Union Latine (non boursable)",
        5806,
    ),
    item(
        "reichmark-non-boursable",
        "Reichsmark (non boursable)",
        7168,
    ),
    item("20-us-non-boursable", "20 $ US (non boursable)", 30093),
    item("10-us-non-boursable", "10 $ US (non boursable)", 15046),
    item("5-us-non-boursable", "5 $ US (non boursable)", 7523),
];

pub const SILVER_CATALOG: &[CatalogItem] = &[
    item("lingot-argent-1kg", "Lingot Argent 1Kg", 999000),
    item("canadian-maple-leaf-silver", "Maple Leaf 1 Oz", 31103),
    item(
        "austrian-philharmonic-silver",
        "Vienna Philharmonic 1 Oz",
        31103,
    ),
    item("Kangourou-1-Once-Argent", "Kangourou 1 Oz", 31103),
    item("britannia-1oz", "Britannia 1 Oz", 31103),
    item("american-silver-eagle", "American Eagle 1 Oz", 31103),
    item("krugerrand-argent-1-oz", "Krugerrand Argent 1 Oz", 31103),
    item("china-panda", "China Panda 30g", 29970),
    item("kookaburra-1-oz-en-argent", "Kookaburra 1 Oz", 31103),
    item("1-oz-koala-argent-2019", "Koala 1 Oz", 31103),
    item("kookaburra-1kg-argent", "Kookaburra 1Kg", 999900),
    item("koala-argent-1kilo", "Koala Argent 1Kg", 999900),
    item("20-francs-turin", "20 Francs Turin", 13600),
    item("50-francs-hercule", "50 Francs Hercule", 27000),
    item("5-francs-semeuse", "5 Francs Semeuse", 10020),
    item("10-francs-hercule", "10 Francs Hercule", 22500),
    item("10-francs-turin", "10 Francs Turin", 6800),
    item("5-francs-hercule", "5 Francs Hercule (Écu)", 22500),
    item("100-francs-pantheon", "100 Francs Panthéon", 13500),
];

/// The catalog of a type (gold, silver), empty for the others.
pub fn catalog(asset_type: AssetType) -> &'static [CatalogItem] {
    match asset_type {
        AssetType::Gold => GOLD_CATALOG,
        AssetType::Silver => SILVER_CATALOG,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;
    use crate::Money;
    use crate::model::{AccountType, TradeSide};
    use crate::ownership::{OwnerShare, Share};
    use crate::test_support::SnapshotBuilder;

    fn dec(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn shares(parts: &[(OwnerId, u16)]) -> Vec<OwnerShare> {
        parts
            .iter()
            .map(|&(owner_id, points)| OwnerShare {
                owner_id,
                share: Share::from_basis_points(points).unwrap(),
            })
            .collect()
    }

    fn trade(owners: &[(OwnerId, u16)], day: Date, side: TradeSide, quantity: &str) -> NewTrade {
        NewTrade {
            owners: shares(owners),
            asset_id: 1,
            date: day,
            side,
            quantity: dec(quantity),
            price: dec("300"),
            currency: "EUR".to_string(),
            fees: Money::ZERO,
        }
    }

    fn snapshot() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .owner(3, "Léa")
            .account(1, 1, AccountType::Checking)
            .asset(1, AssetType::Gold, "Napoléon")
            // 10 coins bought together, 60/40.
            .trade_shared(
                &[(1, 6000), (2, 4000)],
                1,
                date(2024, 1, 10),
                TradeSide::Buy,
                "10",
                "300",
            )
            .trade(3, 1, date(2024, 2, 1), TradeSide::Buy, "1", "300")
            .trade(3, 1, date(2024, 3, 1), TradeSide::Sell, "1", "320")
            .build()
    }

    #[test]
    fn usual_currency_of_an_asset() {
        let s = snapshot();
        assert_eq!(usual_currency(&s, 1), "EUR");
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "S&P 500")
            .asset(2, AssetType::Etf, "World")
            .asset(3, AssetType::Watch, "Montre")
            .price_in(1, date(2024, 1, 10), "100", "USD")
            .trade(1, 2, date(2024, 1, 10), TradeSide::Buy, "1", "100")
            .last_trade_currency("CHF")
            .price_in(2, date(2024, 1, 11), "100", "USD")
            .reference_currency("GBP")
            .build();
        assert_eq!(usual_currency(&s, 1), "USD", "its price");
        assert_eq!(usual_currency(&s, 2), "CHF", "its last trade first");
        assert_eq!(usual_currency(&s, 3), "GBP", "the reference currency");
    }

    #[test]
    fn holders_have_their_share_of_each_trade() {
        let s = snapshot();
        let holders = holders(&s, 1, date(2025, 1, 1));
        let summary: Vec<(OwnerId, Decimal)> = holders
            .iter()
            .map(|holder| (holder.owner_id, holder.quantity))
            .collect();
        assert_eq!(summary, [(1, dec("6")), (2, dec("4")), (3, dec("0"))]);
    }

    #[test]
    fn isin_shape() {
        assert!(is_plausible_isin("LU1681043599"));
        assert!(is_plausible_isin("IE00B4L5Y983"));
        assert!(!is_plausible_isin("LU168104359"), "too short");
        assert!(
            !is_plausible_isin("lu1681043599"),
            "lower case (the caller upper-cases)"
        );
        assert!(
            !is_plausible_isin("LU168104359X"),
            "last character is a digit"
        );
        assert_eq!(
            normalize_asset_code(AssetType::Etf, " lu1681043599 "),
            Ok("LU1681043599".into())
        );
        assert_eq!(
            normalize_asset_code(AssetType::Etf, "World"),
            Err("asset.error.isin")
        );
        assert_eq!(
            normalize_asset_code(AssetType::Crypto, "btc"),
            Ok("BTC".into())
        );
        assert_eq!(
            normalize_asset_code(AssetType::Watch, " "),
            Err("admin.error.required")
        );
        assert!(code_taken(&snapshot(), AssetType::Gold, "ASSET1", None));
        assert!(!code_taken(&snapshot(), AssetType::Gold, "ASSET1", Some(1)));
    }

    #[test]
    fn trades_cannot_sell_more_than_held() {
        let s = snapshot();
        let sell = |owners: &[(OwnerId, u16)], day, quantity| {
            validate_trade(&s, &trade(owners, day, TradeSide::Sell, quantity))
        };
        assert_eq!(
            sell(&[(1, 10_000)], date(2024, 6, 1), "6"),
            None,
            "Alex holds 6"
        );
        assert_eq!(
            sell(&[(1, 10_000)], date(2024, 6, 1), "7"),
            Some("asset.error.oversell")
        );
        assert_eq!(
            sell(&[(2, 10_000)], date(2024, 6, 1), "5"),
            Some("asset.error.oversell"),
            "Eva holds 4 (her 40 %)"
        );
        assert_eq!(
            sell(&[(1, 6000), (2, 4000)], date(2024, 6, 1), "11"),
            Some("asset.error.oversell"),
            "more than the 10 held together"
        );
        assert_eq!(
            sell(&[(1, 10_000)], date(2024, 1, 1), "1"),
            Some("asset.error.oversell"),
            "before the purchase"
        );
        assert_eq!(
            sell(&[(1, 6000), (2, 4000)], date(2024, 6, 1), "5"),
            None,
            "partial sale"
        );
        let mut zero = trade(&[(1, 10_000)], date(2024, 6, 1), TradeSide::Buy, "0");
        assert_eq!(validate_trade(&s, &zero), Some("asset.error.quantity"));
        zero.quantity = dec("1");
        zero.price = dec("-1");
        assert_eq!(validate_trade(&s, &zero), Some("asset.error.negative"));
    }

    #[test]
    fn deleting_a_purchase_needed_by_a_sale_is_refused() {
        let s = snapshot();
        let purchase = s
            .trades
            .iter()
            .find(|t| t.owners[0].owner_id == 3 && t.side == TradeSide::Buy);
        let sale = s.trades.iter().find(|t| t.side == TradeSide::Sell);
        assert_eq!(
            validate_trade_deletion(&s, purchase.unwrap().id),
            Some("asset.error.delete_trade")
        );
        assert_eq!(validate_trade_deletion(&s, sale.unwrap().id), None);
    }

    #[test]
    fn catalog_slugs_are_unique_and_labelled() {
        let mut seen = HashSet::new();
        for item in GOLD_CATALOG.iter().chain(SILVER_CATALOG) {
            assert!(seen.insert(item.slug), "duplicate slug {}", item.slug);
            assert!(!item.label.trim().is_empty());
        }
        assert!(catalog(AssetType::Etf).is_empty());
    }
}
