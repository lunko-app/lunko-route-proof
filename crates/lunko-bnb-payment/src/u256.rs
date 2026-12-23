//! A whole number below 2^256, for amounts and fees as the chain writes them: no floating point and no
//! rounding anywhere. The block reads it from the chain's hexadecimal, adds and multiplies it with a
//! check for overflow, and writes it in decimal digits, which is how an amount travels to the screen.

use std::cmp::Ordering;
use std::fmt;

/// An unsigned whole number below 2^256: four 64-bit parts, the least significant first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct U256([u64; 4]);

impl U256 {
    pub const ZERO: U256 = U256([0; 4]);

    pub fn from_u64(value: u64) -> U256 {
        U256([value, 0, 0, 0])
    }

    /// A quantity of the chain's JSON-RPC: `0x`, then 1–64 hex digits with no leading zero (`0x0` is
    /// zero). Anything else is not a quantity.
    pub fn from_quantity(text: &str) -> Option<U256> {
        let digits = text.strip_prefix("0x")?;
        if digits.is_empty() || digits.len() > 64 || (digits.len() > 1 && digits.starts_with('0')) {
            return None;
        }
        U256::from_hex_digits(digits)
    }

    /// One 32-byte word of an event's data: `0x` and exactly 64 hex digits.
    pub fn from_word(text: &str) -> Option<U256> {
        let digits = text.strip_prefix("0x")?;
        if digits.len() != 64 {
            return None;
        }
        U256::from_hex_digits(digits)
    }

    fn from_hex_digits(digits: &str) -> Option<U256> {
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut parts = [0u64; 4];
        for (part, chunk) in parts.iter_mut().zip(digits.as_bytes().rchunks(16)) {
            *part = u64::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
        }
        Some(U256(parts))
    }

    /// Decimal digits without a sign or a leading zero, as an integer argument is written.
    pub fn from_decimal(text: &str) -> Option<U256> {
        if text.is_empty()
            || text.len() > 78
            || (text.len() > 1 && text.starts_with('0'))
            || !text.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        text.bytes().try_fold(U256::ZERO, |value, digit| {
            value
                .checked_mul(U256::from_u64(10))?
                .checked_add(U256::from_u64(u64::from(digit - b'0')))
        })
    }

    /// The 32-byte word an argument of a contract call carries: 64 hex digits without `0x`.
    pub fn word(&self) -> String {
        let [low, second, third, high] = self.0;
        format!("{high:016x}{third:016x}{second:016x}{low:016x}")
    }

    pub fn is_zero(self) -> bool {
        self == U256::ZERO
    }

    /// The value if it fits 64 bits: a block number, a count of gas.
    pub fn to_u64(self) -> Option<u64> {
        (self.0[1..].iter().all(|&part| part == 0)).then_some(self.0[0])
    }

    pub fn checked_add(self, other: U256) -> Option<U256> {
        let mut out = [0u64; 4];
        let mut carry = false;
        for (index, slot) in out.iter_mut().enumerate() {
            let (sum, first) = self.0[index].overflowing_add(other.0[index]);
            let (sum, second) = sum.overflowing_add(u64::from(carry));
            *slot = sum;
            carry = first || second;
        }
        (!carry).then_some(U256(out))
    }

    pub fn checked_mul(self, other: U256) -> Option<U256> {
        let mut out = [0u64; 8];
        for i in 0..4 {
            let mut carry: u128 = 0;
            for j in 0..4 {
                // At most (2^64 - 1) + (2^64 - 1)^2 + (2^64 - 1) = 2^128 - 1: it fits.
                let now =
                    u128::from(out[i + j]) + u128::from(self.0[i]) * u128::from(other.0[j]) + carry;
                out[i + j] = now as u64;
                carry = now >> 64;
            }
            out[i + 4] = carry as u64;
        }
        out[4..]
            .iter()
            .all(|&part| part == 0)
            .then_some(U256([out[0], out[1], out[2], out[3]]))
    }

    /// The quotient and the remainder of a division by a number of 64 bits, not zero.
    fn div_rem_u64(self, divisor: u64) -> (U256, u64) {
        let mut out = [0u64; 4];
        let mut rest: u128 = 0;
        for index in (0..4).rev() {
            let now = (rest << 64) | u128::from(self.0[index]);
            out[index] = (now / u128::from(divisor)) as u64;
            rest = now % u128::from(divisor);
        }
        (U256(out), rest as u64)
    }
}

impl Ord for U256 {
    fn cmp(&self, other: &U256) -> Ordering {
        self.0.iter().rev().cmp(other.0.iter().rev())
    }
}

impl PartialOrd for U256 {
    fn partial_cmp(&self, other: &U256) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Decimal digits, no sign, no leading zero, no separators.
impl fmt::Display for U256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const CHUNK: u64 = 10_000_000_000_000_000_000;
        let mut chunks = Vec::new();
        let mut value = *self;
        loop {
            let (rest, chunk) = value.div_rem_u64(CHUNK);
            chunks.push(chunk);
            if rest.is_zero() {
                break;
            }
            value = rest;
        }
        let mut chunks = chunks.into_iter().rev();
        if let Some(first) = chunks.next() {
            write!(f, "{first}")?;
        }
        for chunk in chunks {
            write!(f, "{chunk:019}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: &str =
        "115792089237316195423570985008687907853269984665640564039457584007913129639935";

    #[test]
    fn quantities_read_as_the_chain_writes_them() {
        assert_eq!(U256::from_quantity("0x0"), Some(U256::ZERO));
        assert_eq!(U256::from_quantity("0x1"), Some(U256::from_u64(1)));
        assert_eq!(
            U256::from_quantity("0xde0b6b3a7640000").map(|v| v.to_string()),
            Some("1000000000000000000".into())
        );
        let max = format!("0x{}", "f".repeat(64));
        assert_eq!(
            U256::from_quantity(&max).map(|v| v.to_string()),
            Some(MAX.into())
        );
        for bad in [
            "",
            "0x",
            "0x00",
            "0x01",
            "1",
            "0xg",
            "0x-1",
            "0x 1",
            &format!("0x1{}", "0".repeat(64)),
        ] {
            assert_eq!(U256::from_quantity(bad), None, "{bad:?} is not a quantity");
        }
    }

    #[test]
    fn a_word_is_exactly_32_bytes() {
        let word = format!("0x{}{}", "0".repeat(48), "00000000000f4240");
        assert_eq!(U256::from_word(&word), Some(U256::from_u64(1_000_000)));
        assert_eq!(U256::from_u64(1_000_000).word(), word[2..]);
        let max = "f".repeat(64);
        assert_eq!(
            U256::from_word(&format!("0x{max}")).map(|v| v.word()),
            Some(max)
        );
        assert_eq!(U256::from_word("0x0f4240"), None);
        assert_eq!(U256::from_word(&format!("0x{}", "0".repeat(66))), None);
        assert_eq!(U256::from_word(&"0".repeat(64)), None);
    }

    #[test]
    fn decimals_read_back_the_same() {
        for text in [
            "0",
            "1",
            "9",
            "10",
            "18446744073709551615",
            "18446744073709551616",
            MAX,
        ] {
            assert_eq!(
                U256::from_decimal(text).map(|v| v.to_string()),
                Some(text.into())
            );
        }
        // 2^256 does not fit.
        let over = "115792089237316195423570985008687907853269984665640564039457584007913129639936";
        for bad in ["", "01", "-1", "+1", "1.0", "1e3", " 1", over] {
            assert_eq!(
                U256::from_decimal(bad),
                None,
                "{bad:?} is not a whole number here"
            );
        }
    }

    #[test]
    fn sums_and_products_never_wrap() {
        let max = U256::from_decimal(MAX).unwrap();
        assert_eq!(max.checked_add(U256::from_u64(1)), None);
        assert_eq!(max.checked_add(U256::ZERO), Some(max));
        let two_to_128 = U256::from_quantity(&format!("0x1{}", "0".repeat(32))).unwrap();
        assert_eq!(two_to_128.checked_mul(two_to_128), None);
        assert_eq!(
            U256::from_u64(21_000)
                .checked_mul(U256::from_u64(3_000_000_000))
                .map(|v| v.to_string()),
            Some("63000000000000".into())
        );
        let carried = U256::from_u64(u64::MAX).checked_mul(U256::from_u64(u64::MAX));
        assert_eq!(
            carried.map(|v| v.to_string()),
            Some("340282366920938463426481119284349108225".into())
        );
    }

    #[test]
    fn order_follows_the_value() {
        let small = U256::from_u64(u64::MAX);
        let large = U256::from_decimal("18446744073709551616").unwrap();
        assert!(small < large);
        assert_eq!(large.to_u64(), None);
        assert_eq!(small.to_u64(), Some(u64::MAX));
    }
}
