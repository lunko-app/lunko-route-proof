//! The chain's fixed-size names: an address of 20 bytes and the number of an operation, 32 bytes. Read
//! strictly from the chain's hexadecimal and from an action's arguments, written back as the chain
//! writes them: `0x` and lowercase digits. No checksum is checked or made: the chain ignores case, and a
//! checksum would need a hash this part does not carry.

use std::fmt;

/// An account or a contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address(pub [u8; 20]);

/// The number of an operation (its hash).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TxHash(pub [u8; 32]);

impl Address {
    /// As the chain writes it: `0x` and 40 hex digits, either case.
    pub fn parse(text: &str) -> Option<Address> {
        bytes(text.strip_prefix("0x")?).map(Address)
    }

    /// As an action's argument carries it: 40 lowercase hex digits without `0x`.
    pub fn from_arg(text: &str) -> Option<Address> {
        lowercase(text).then(|| bytes(text)).flatten().map(Address)
    }

    /// From an indexed topic of an event: 32 bytes, the first 12 of them zero.
    pub fn from_topic(text: &str) -> Option<Address> {
        let word: [u8; 32] = bytes(text.strip_prefix("0x")?)?;
        if word[..12].iter().any(|&b| b != 0) {
            return None;
        }
        let mut address = [0u8; 20];
        address.copy_from_slice(&word[12..]);
        Some(Address(address))
    }

    /// The 32-byte word an argument of a contract call carries: 12 zero bytes, then the address.
    pub fn word(&self) -> String {
        format!("{}{}", "0".repeat(24), hex(&self.0))
    }
}

impl TxHash {
    /// As the chain writes it: `0x` and 64 hex digits, either case.
    pub fn parse(text: &str) -> Option<TxHash> {
        bytes(text.strip_prefix("0x")?).map(TxHash)
    }

    /// As an action's argument carries it: 64 lowercase hex digits without `0x`.
    pub fn from_arg(text: &str) -> Option<TxHash> {
        lowercase(text).then(|| bytes(text)).flatten().map(TxHash)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{}", hex(&self.0))
    }
}

impl fmt::Display for TxHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{}", hex(&self.0))
    }
}

/// Lowercase hex digits, two per byte.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn lowercase(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Exactly `N` bytes from `2N` hex digits, either case.
fn bytes<const N: usize>(digits: &str) -> Option<[u8; N]> {
    if digits.len() != 2 * N || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; N];
    for (slot, pair) in out.iter_mut().zip(digits.as_bytes().chunks(2)) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const USDT: &str = "0x55d398326f99059ff775485246999027b3197955";

    #[test]
    fn an_address_reads_back_in_lowercase() {
        let mixed = "0x55d398326f99059fF775485246999027B3197955";
        assert_eq!(
            Address::parse(mixed).map(|a| a.to_string()),
            Some(USDT.into())
        );
        assert_eq!(
            Address::from_arg(&USDT[2..]).map(|a| a.to_string()),
            Some(USDT.into())
        );
        for bad in [
            "",
            "0x",
            &USDT[2..],
            &USDT[..41],
            &format!("{USDT}00"),
            "0xzz5d398326f99059ff775485246999027b3197955",
        ] {
            assert_eq!(Address::parse(bad), None, "{bad:?}");
        }
        // An argument is lowercase and has no 0x.
        assert_eq!(Address::from_arg(USDT), None);
        assert_eq!(Address::from_arg(&mixed[2..]), None);
    }

    #[test]
    fn a_topic_holds_an_address_after_twelve_zero_bytes() {
        let topic = format!("0x{}{}", "0".repeat(24), &USDT[2..]);
        assert_eq!(
            Address::from_topic(&topic).map(|a| a.to_string()),
            Some(USDT.into())
        );
        let dirty = format!("0x{}1{}", "0".repeat(23), &USDT[2..]);
        assert_eq!(Address::from_topic(&dirty), None);
        assert_eq!(Address::from_topic(USDT), None);
        assert_eq!(Address::parse(USDT).unwrap().word(), topic[2..]);
    }

    #[test]
    fn an_operation_number_is_32_bytes() {
        let hash = format!("0x{}", "ab".repeat(32));
        assert_eq!(
            TxHash::parse(&hash).map(|h| h.to_string()),
            Some(hash.clone())
        );
        assert_eq!(
            TxHash::parse(&hash.to_uppercase().replacen("0X", "0x", 1)).map(|h| h.to_string()),
            Some(hash.clone())
        );
        assert_eq!(
            TxHash::from_arg(&hash[2..]).map(|h| h.to_string()),
            Some(hash.clone())
        );
        assert_eq!(TxHash::from_arg(&hash[2..].to_uppercase()), None);
        assert_eq!(TxHash::parse(&hash[..65]), None);
    }
}
