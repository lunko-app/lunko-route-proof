//! What a contract returns for a call: one word, or a text of any length. A text is read the way wallets
//! read it, wherever the contract says it starts, so that nobody can show a person one name and this
//! program another.

use crate::chain::hex;
use crate::u256::U256;

/// The bytes of a call's data as the chain writes them: `0x` and two hex digits for each.
pub fn bytes(data: &str) -> Option<Vec<u8>> {
    let digits = data.strip_prefix("0x")?.as_bytes();
    if digits.len() % 2 != 0 {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// A text as a contract returns it: where it starts, its length, its bytes; or, as some old coins do it,
/// one word with zeros after the text. What is not text in it is replaced by a mark, as wallets do.
pub fn text(data: &str) -> Option<String> {
    let bytes = bytes(data)?;
    let number = |at: usize| {
        let word = bytes.get(at..at.checked_add(32)?)?;
        let word = U256::from_word(&format!("0x{}", hex(word)))?;
        usize::try_from(word.to_u64()?).ok()
    };
    let text = if bytes.len() == 32 {
        bytes.split(|&byte| byte == 0).next()?
    } else {
        let start = number(0)?;
        let first = start.checked_add(32)?;
        bytes.get(first..first.checked_add(number(start)?)?)?
    };
    Some(String::from_utf8_lossy(text).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(number: u64) -> String {
        format!("{number:064x}")
    }

    #[test]
    fn a_text_is_read_where_the_contract_says_it_starts() {
        let usdt = format!("{:0<64}", "55534454");
        let plain = format!("0x{}{}{usdt}", word(32), word(4));
        assert_eq!(text(&plain).as_deref(), Some("USDT"));
        // Another text in the usual place, and the one that wallets show further on.
        let other = format!("{:0<64}", "43414b45");
        let moved = format!("0x{}{}{other}{}{usdt}", word(96), word(4), word(4));
        assert_eq!(text(&moved).as_deref(), Some("USDT"));
        // Without the zeros after it, and as one word.
        assert_eq!(
            text(&format!("0x{}{}55534454", word(32), word(4))).as_deref(),
            Some("USDT")
        );
        assert_eq!(text(&format!("0x{usdt}")).as_deref(), Some("USDT"));
        assert_eq!(
            text(&format!("0x{}{}", word(32), word(0))).as_deref(),
            Some("")
        );
    }

    #[test]
    fn a_text_that_is_not_there_is_not_read() {
        for bad in [
            "".to_string(),
            "0x".into(),
            "0x5".into(),
            "0xzz".into(),
            format!("0x{}{}", word(32), word(4)),
            format!("0x{}{}", word(32), word(u64::MAX)),
            format!("0x{}{}", word(u64::MAX), word(4)),
            format!("0x{}{}", word(4096), word(4)),
        ] {
            assert_eq!(text(&bad), None, "{bad}");
        }
        let odd = format!("0x{}{}ff000000", word(32), word(4));
        assert_eq!(text(&odd).as_deref(), Some("\u{fffd}\0\0\0"));
    }
}
