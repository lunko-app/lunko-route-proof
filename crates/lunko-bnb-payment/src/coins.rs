//! The coins this part names. A coin is the address of its contract on this list, never its name: a
//! fake USDT calls itself USDT too. A token not on the list is shown by its contract address and is
//! never given a name, and its amount is shown in its smallest units, since its decimals are not known.
//!
//! The decimals are the list's, not the chain's answer: a contract can say anything about itself. What it
//! says ([`Said`]) is read only to be shown, and to tell a coin that took the name of another
//! ([`looks_like`]).

use crate::chain::Address;

/// A coin of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coin {
    /// What the screen calls it.
    pub symbol: &'static str,
    /// Its contract, or none for BNB itself.
    pub contract: Option<Address>,
    /// How many of its smallest units make one coin, as a power of ten.
    pub decimals: u8,
}

/// BNB itself.
pub const BNB: Coin = Coin {
    symbol: "BNB",
    contract: None,
    decimals: 18,
};

/// The tokens of the list: their contracts on BNB Smart Chain (chain 56) and their decimals there.
const TOKENS: [(&str, &str, u8); 2] = [
    ("USDT", "55d398326f99059ff775485246999027b3197955", 18),
    ("USDC", "8ac76a51cc950d9822d68b83fe1ad97b32cd580d", 18),
];

/// The tokens of the list, in a fixed order.
pub fn tokens() -> Vec<Coin> {
    TOKENS
        .iter()
        .map(|&(symbol, contract, decimals)| Coin {
            symbol,
            contract: Address::from_arg(contract),
            decimals,
        })
        .collect()
}

/// The token of the list with this contract, if there is one.
pub fn token(contract: &Address) -> Option<Coin> {
    tokens()
        .into_iter()
        .find(|coin| coin.contract.as_ref() == Some(contract))
}

/// What a contract says of itself. It is shown and never believed.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Said {
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub decimals: Option<u8>,
}

/// The coin of the list that a symbol names, or seems to name to the eye: letters of other alphabets that
/// look the same are the same here, and marks, spaces and what cannot be seen count for nothing.
pub fn looks_like(symbol: &str) -> Option<Coin> {
    let seen: String = symbol.chars().filter_map(to_the_eye).collect();
    std::iter::once(BNB)
        .chain(tokens())
        .find(|coin| coin.symbol == seen)
}

/// A letter as the eye takes it, for the letters the list uses; nothing for a mark or a space.
fn to_the_eye(letter: char) -> Option<char> {
    /// The first of the letters of mathematics: thirteen alphabets, each of 26 capitals and 26 small ones.
    const MATHEMATICS: u32 = 0x1d400;
    let number = u32::from(letter);
    let letter = match number {
        // Letters as wide as a character of Chinese.
        0xff21..=0xff5a => char::from_u32(number - 0xfee0)?,
        MATHEMATICS..=0x1d6a3 => {
            let place = u8::try_from((number - MATHEMATICS) % 52).ok()?;
            char::from(if place < 26 {
                b'A' + place
            } else {
                b'a' + place - 26
            })
        }
        _ => letter,
    };
    let capital = letter.to_uppercase().next()?;
    let same = match capital {
        '\u{412}' | '\u{392}' | '\u{13f4}' => 'B',
        '\u{421}' | '\u{3f9}' | '\u{216d}' | '\u{13df}' => 'C',
        '\u{216e}' | '\u{13a0}' => 'D',
        '\u{39d}' => 'N',
        '\u{405}' | '\u{54f}' | '\u{13da}' => 'S',
        '\u{422}' | '\u{3a4}' | '\u{13a2}' | '\u{20ae}' => 'T',
        '\u{54d}' => 'U',
        other => other,
    };
    same.is_alphanumeric().then_some(same)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_only_looks_the_same_is_told() {
        let like = |symbol: &str| looks_like(symbol).map(|coin| coin.symbol);
        for symbol in [
            "USDT",
            "usdt",
            " U.S.D.T\u{200b}",
            "USD\u{422}",
            "U\u{405}D\u{442}",
            "USD\u{20ae}",
            "\u{ff35}\u{ff33}\u{ff24}\u{ff34}",
            "\u{1d414}\u{1d412}\u{1d403}\u{1d413}",
            "\u{1d69e}\u{1d69c}\u{1d68d}\u{1d69d}",
        ] {
            assert_eq!(like(symbol), Some("USDT"), "{symbol:?}");
        }
        assert_eq!(like("USD\u{421}"), Some("USDC"));
        assert_eq!(like("\u{412}NB"), Some("BNB"));
        for other in [
            "",
            "...",
            "USD",
            "USDT2",
            "vUSDT",
            "WBNB",
            "CAKE",
            "\u{7f8a}USDT",
        ] {
            assert_eq!(like(other), None, "{other:?}");
        }
    }

    #[test]
    fn every_token_has_a_contract_and_a_symbol_of_its_own() {
        let tokens = tokens();
        assert_eq!(tokens.len(), TOKENS.len());
        assert!(tokens.iter().all(|coin| coin.contract.is_some()));
        let mut symbols: Vec<_> = tokens.iter().map(|coin| coin.symbol).collect();
        symbols.push(BNB.symbol);
        symbols.sort_unstable();
        symbols.dedup();
        assert_eq!(symbols.len(), TOKENS.len() + 1);
    }

    #[test]
    fn a_token_is_found_by_its_contract_only() {
        let usdt = Address::from_arg("55d398326f99059ff775485246999027b3197955").unwrap();
        assert_eq!(token(&usdt).map(|coin| coin.symbol), Some("USDT"));
        let other = Address::from_arg("55d398326f99059ff775485246999027b3197956").unwrap();
        assert_eq!(token(&other), None);
    }
}
