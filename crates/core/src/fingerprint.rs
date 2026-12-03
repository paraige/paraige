//! Fingerprint of imported transactions, used to never import the same transaction twice.

use std::fmt::Write as _;

use sha1::{Digest, Sha1};

use crate::ids::AccountId;
use crate::{Date, Money};

/// SHA-1 (lower-case hex) of `"{account_id}-{booking_date}-{amount}-{currency}-{description}"`.
///
/// Must stay identical to the Kotlin version, otherwise migrated transactions would be
/// imported again. `description` is the cleaned label, as stored.
pub fn tx_fingerprint(
    account_id: AccountId,
    booking_date: Date,
    amount: Money,
    currency: &str,
    description: &str,
) -> String {
    let input = format!(
        "{account_id}-{booking_date}-{}-{currency}-{description}",
        amount.plain_string()
    );
    let digest = Sha1::digest(input.as_bytes());
    let mut hex = String::with_capacity(40);
    for byte in digest.iter() {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    /// Vectors computed in Python and checked against the Kotlin database.
    #[test]
    fn matches_kotlin_fingerprints() {
        let cases = [
            (
                7,
                date(2025, 3, 14),
                -1250,
                "CB CARREFOUR 13/03",
                "4037ce901a7da6d25dc1bd58813b58f3c08ca8fd",
            ),
            (
                3,
                date(2024, 1, 2),
                10000,
                "VIR SEPA SALAIRE",
                "0487791eaf6574b73fb9bfe85f55bcab059ad742",
            ),
            (
                12,
                date(2023, 12, 31),
                0,
                "FRAIS",
                "7cb18d1cd7b782fe421cd718f5b3616a8e5d8268",
            ),
            (
                1,
                date(2026, 11, 6),
                -5,
                "PRLV SEPA FREE MOBILE",
                "d6294df5b8867207b75770229072b6a3a20872af",
            ),
            (
                5,
                date(2025, 7, 1),
                123410,
                "Café de la Gare",
                "90cfdc0fd0c7b5aff022de6f3201b13e6ccb692b",
            ),
        ];
        for (account_id, booking_date, cents, description, expected) in cases {
            let fingerprint = tx_fingerprint(
                account_id,
                booking_date,
                Money::from_cents(cents),
                "EUR",
                description,
            );
            assert_eq!(fingerprint, expected, "{description}");
        }
    }
}
