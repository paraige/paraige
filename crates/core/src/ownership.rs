//! Shared ownership: an account, a loan or an asset trade can belong to several owners,
//! each with a share (joint account, house owned 60/40…). See RUST/00-architecture.md §4.1.

use std::fmt;

use rust_decimal::prelude::ToPrimitive;

use crate::Money;
use crate::decimal::{self, Decimal, InputError};
use crate::ids::{OwnerGroupId, OwnerId};

/// A share of ownership in basis points: 10 000 = 100 %, 5 000 = 50 %, 3 333 = 33.33 %.
/// Always between 1 and 10 000. Integers keep sums exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Share(u16);

impl Share {
    pub const FULL: Share = Share(10_000);

    /// `None` unless 1 <= `basis_points` <= 10 000.
    pub fn from_basis_points(basis_points: u16) -> Option<Share> {
        (1..=10_000)
            .contains(&basis_points)
            .then_some(Share(basis_points))
    }

    pub fn basis_points(self) -> u16 {
        self.0
    }

    /// The share as a percentage: 33.33.
    pub fn percent(self) -> Decimal {
        Decimal::new(i64::from(self.0), 2)
    }

    /// The share as a fraction: 0.3333.
    pub fn fraction(self) -> Decimal {
        Decimal::new(i64::from(self.0), 4)
    }

    /// Parses a percentage typed by the user: "50", "33,33". At most 2 decimals, > 0, <= 100.
    pub fn parse_percent_input(input: &str) -> Result<Share, InputError> {
        let percent = decimal::parse_user_input(input)?;
        if percent.scale() > 2 {
            return Err(InputError::TooManyDecimals);
        }
        let basis_points = (percent * Decimal::ONE_HUNDRED)
            .to_u16()
            .ok_or(InputError::OutOfRange)?;
        Share::from_basis_points(basis_points).ok_or(InputError::OutOfRange)
    }

    /// `amount` × share, rounded half away from zero to the cent.
    pub fn apply(self, amount: Money) -> Money {
        let product = i128::from(amount.cents()) * i128::from(self.0);
        let rounded = (product.abs() + 5_000) / 10_000 * product.signum();
        Money::from_cents(rounded as i64)
    }

    /// `value` × share, exact (quantities, costs).
    pub fn apply_decimal(self, value: Decimal) -> Decimal {
        value * self.fraction()
    }

    /// `count` equal shares adding up to 100 %; the first ones get the leftover basis points
    /// (3 owners: 33.34 %, 33.33 %, 33.33 %). `count` must be between 1 and 10 000.
    pub fn split_equally(count: usize) -> Vec<Share> {
        assert!(
            (1..=10_000).contains(&count),
            "invalid owner count: {count}"
        );
        let count = count as u16;
        let base = 10_000 / count;
        let leftover = 10_000 % count;
        (0..count)
            .map(|index| Share(base + u16::from(index < leftover)))
            .collect()
    }
}

/// One owner of an account, a loan or a trade, with their share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OwnerShare {
    pub owner_id: OwnerId,
    pub share: Share,
}

/// A single owner at 100 %.
pub fn sole_owner(owner_id: OwnerId) -> Vec<OwnerShare> {
    vec![OwnerShare {
        owner_id,
        share: Share::FULL,
    }]
}

/// Why a list of owners is invalid. The UI shows the text of `i18n_key()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnershipError {
    NoOwner,
    DuplicateOwner(OwnerId),
    /// The shares do not add up to 100 %; `total` is their sum in basis points.
    TotalNot100 {
        total: u32,
    },
}

impl OwnershipError {
    pub fn i18n_key(self) -> &'static str {
        match self {
            OwnershipError::NoOwner => "ownership_error.no_owner",
            OwnershipError::DuplicateOwner(_) => "ownership_error.duplicate_owner",
            OwnershipError::TotalNot100 { .. } => "ownership_error.total_not_100",
        }
    }
}

impl fmt::Display for OwnershipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OwnershipError::NoOwner => write!(f, "at least one owner is required"),
            OwnershipError::DuplicateOwner(id) => write!(f, "owner {id} is listed twice"),
            OwnershipError::TotalNot100 { total } => {
                write!(f, "shares add up to {total} basis points instead of 10000")
            }
        }
    }
}

impl std::error::Error for OwnershipError {}

/// Checks the invariant: at least one owner, no duplicate, shares adding up to 100 %.
/// (Each share is already > 0 by construction of `Share`.)
pub fn validate(owners: &[OwnerShare]) -> Result<(), OwnershipError> {
    if owners.is_empty() {
        return Err(OwnershipError::NoOwner);
    }
    for (index, owner) in owners.iter().enumerate() {
        if owners[..index]
            .iter()
            .any(|other| other.owner_id == owner.owner_id)
        {
            return Err(OwnershipError::DuplicateOwner(owner.owner_id));
        }
    }
    let total: u32 = owners
        .iter()
        .map(|owner| u32::from(owner.share.basis_points()))
        .sum();
    if total != 10_000 {
        return Err(OwnershipError::TotalNot100 { total });
    }
    Ok(())
}

/// Sorts owners for display: largest share first, then by owner id.
pub fn sort(owners: &mut [OwnerShare]) {
    owners.sort_by(|a, b| b.share.cmp(&a.share).then(a.owner_id.cmp(&b.owner_id)));
}

/// Whose part the figures show, when not everyone's (`None`): one owner, or a group of owners
/// whose shares add up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Holder {
    Owner(OwnerId),
    Group(OwnerGroupId),
}

impl Holder {
    /// Code in the settings: "owner:3", "group:1".
    pub fn code(self) -> String {
        match self {
            Holder::Owner(id) => format!("owner:{id}"),
            Holder::Group(id) => format!("group:{id}"),
        }
    }

    pub fn from_code(code: &str) -> Option<Holder> {
        let (kind, id) = code.split_once(':')?;
        let id = id.parse().ok()?;
        match kind {
            "owner" => Some(Holder::Owner(id)),
            "group" => Some(Holder::Group(id)),
            _ => None,
        }
    }

    /// One number for a select's value: the owner id, or minus the group id (ids are positive).
    pub fn to_choice(self) -> i64 {
        match self {
            Holder::Owner(id) => id,
            Holder::Group(id) => -id,
        }
    }

    pub fn from_choice(value: i64) -> Holder {
        if value < 0 {
            Holder::Group(-value)
        } else {
            Holder::Owner(value)
        }
    }
}

/// The share of one owner in an item, `None` when they do not hold it.
pub fn share_of_owner(owners: &[OwnerShare], owner_id: OwnerId) -> Option<Share> {
    owners
        .iter()
        .find(|owner| owner.owner_id == owner_id)
        .map(|owner| owner.share)
}

/// The share of `members` together in an item: the sum of their shares (100 % at most), `None`
/// when none of them holds it (the item is left out).
pub fn share_of_members(owners: &[OwnerShare], members: &[OwnerId]) -> Option<Share> {
    let total: u32 = owners
        .iter()
        .filter(|owner| members.contains(&owner.owner_id))
        .map(|owner| u32::from(owner.share.basis_points()))
        .sum();
    Share::from_basis_points(total.min(10_000) as u16)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    fn share(basis_points: u16) -> Share {
        Share::from_basis_points(basis_points).unwrap()
    }

    fn owner(owner_id: OwnerId, basis_points: u16) -> OwnerShare {
        OwnerShare {
            owner_id,
            share: share(basis_points),
        }
    }

    #[test]
    fn share_bounds() {
        assert_eq!(Share::from_basis_points(0), None);
        assert_eq!(Share::from_basis_points(10_001), None);
        assert_eq!(Share::from_basis_points(10_000), Some(Share::FULL));
        assert_eq!(share(3333).percent(), Decimal::from_str("33.33").unwrap());
        assert_eq!(share(5000).fraction(), Decimal::from_str("0.5").unwrap());
    }

    #[test]
    fn parses_percent_input() {
        assert_eq!(Share::parse_percent_input("50"), Ok(share(5000)));
        assert_eq!(Share::parse_percent_input("33,33"), Ok(share(3333)));
        assert_eq!(Share::parse_percent_input("100 "), Ok(Share::FULL));
        assert_eq!(Share::parse_percent_input("0"), Err(InputError::OutOfRange));
        assert_eq!(
            Share::parse_percent_input("100,01"),
            Err(InputError::OutOfRange)
        );
        assert_eq!(
            Share::parse_percent_input("-5"),
            Err(InputError::OutOfRange)
        );
        assert_eq!(
            Share::parse_percent_input("33,333"),
            Err(InputError::TooManyDecimals)
        );
        assert_eq!(Share::parse_percent_input(""), Err(InputError::Empty));
    }

    #[test]
    fn applies_a_share_to_money_and_quantities() {
        assert_eq!(
            share(5000).apply(Money::from_cents(1001)),
            Money::from_cents(501)
        );
        assert_eq!(
            share(5000).apply(Money::from_cents(-1001)),
            Money::from_cents(-501)
        );
        assert_eq!(
            share(3333).apply(Money::from_cents(100_000)),
            Money::from_cents(33_330)
        );
        assert_eq!(
            Share::FULL.apply(Money::from_cents(-1234)),
            Money::from_cents(-1234)
        );
        let quantity = Decimal::from_str("10").unwrap();
        assert_eq!(
            share(2500).apply_decimal(quantity),
            Decimal::from_str("2.5").unwrap()
        );
    }

    #[test]
    fn splits_equally() {
        assert_eq!(Share::split_equally(1), vec![Share::FULL]);
        assert_eq!(Share::split_equally(2), vec![share(5000), share(5000)]);
        assert_eq!(
            Share::split_equally(3),
            vec![share(3334), share(3333), share(3333)]
        );
    }

    #[test]
    fn validates_owner_lists() {
        assert_eq!(validate(&sole_owner(1)), Ok(()));
        assert_eq!(validate(&[owner(1, 6000), owner(2, 4000)]), Ok(()));
        assert_eq!(validate(&[]), Err(OwnershipError::NoOwner));
        assert_eq!(
            validate(&[owner(1, 5000), owner(1, 5000)]),
            Err(OwnershipError::DuplicateOwner(1))
        );
        assert_eq!(
            validate(&[owner(1, 5000), owner(2, 4000)]),
            Err(OwnershipError::TotalNot100 { total: 9000 })
        );
    }

    #[test]
    fn shares_of_members_add_up() {
        let owners = [owner(1, 6000), owner(2, 4000)];
        assert_eq!(share_of_members(&owners, &[2]), Some(share(4000)));
        assert_eq!(share_of_members(&owners, &[1, 2]), Some(Share::FULL));
        assert_eq!(share_of_members(&owners, &[2, 3]), Some(share(4000)));
        assert_eq!(share_of_members(&owners, &[3]), None);
        assert_eq!(share_of_members(&owners, &[]), None);
    }

    #[test]
    fn holder_codes_round_trip() {
        for holder in [Holder::Owner(3), Holder::Group(1)] {
            assert_eq!(Holder::from_code(&holder.code()), Some(holder));
            assert_eq!(Holder::from_choice(holder.to_choice()), holder);
        }
        assert_eq!(Holder::from_code("team:1"), None);
        assert_eq!(Holder::from_code("owner:x"), None);
    }

    #[test]
    fn sorts_by_share_then_owner() {
        let mut owners = vec![owner(3, 2500), owner(1, 2500), owner(2, 5000)];
        sort(&mut owners);
        assert_eq!(owners, vec![owner(2, 5000), owner(1, 2500), owner(3, 2500)]);
    }
}
