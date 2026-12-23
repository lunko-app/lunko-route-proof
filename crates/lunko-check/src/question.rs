//! What a person asks, in the person's own form: an operation number with or without `0x`, an amount with a
//! dot (`92.5`), a coin by its symbol or by the address of its contract, an agent by its number. It becomes
//! the exact question of `lunko-bnb-payment`, or a sentence that says what is wrong with it. Nothing is
//! guessed.

use lunko_bnb_payment::coins::{self, Coin, BNB};
use lunko_bnb_payment::read::Ask;
use lunko_bnb_payment::{AGENT, AGENT_WALLET, BALANCE, BNB_TRANSFER, CHECK, COIN, TOKEN_TRANSFER};
use serde_json::{json, Map, Value};

/// How the program is used.
pub const USAGE: &str = "\
Read-only questions about BNB Smart Chain, asked through the Nym mixnet. No wallet, no key, no signature.

  lunko-check paid <operation> <to> <amount> <coin>   did this payment arrive?
  lunko-check look <operation>                        what happened in this operation?
  lunko-check holds <address>                         how much does this address hold?
  lunko-check coin <contract>                         is this coin what it calls itself?
  lunko-check agent <number> [<address>]              is this the wallet the registry of agents has for it?
  lunko-check find [blocks]                           recent operations to try it on
  lunko-check reread <receipt.json>                   the verdict once more, from a saved receipt, offline
  lunko-check parties                                 who is on the way and what each of them sees

  <coin> is BNB, USDT, USDC, or the address of the contract of one of them.

  --yes               say yes in advance (for scripts); the text that goes out is shown all the same
  --receipt <file>    keep the receipt: what was asked, what each operator answered, by which road
  --json              the receipt on the standard output instead of words
  --nym <program>     the Nym process, when lunko-nym is not next to this program
  --phases <file>     what the Nym process says about its phases and times
  --unsealed          run without the container of Windows; the receipt says so

Ends with 0 yes, 1 no, 2 not a question, 3 not yet, 4 cannot say, 5 you said no, 6 no road.";

/// A question that can be asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// Did exactly this payment arrive?
    Paid {
        ask: Ask,
        coin: Coin,
        amount: String,
    },
    /// What happened in one operation?
    Look { ask: Ask },
    /// How much does one address hold?
    Holds { ask: Ask },
    /// Is a coin what it calls itself?
    Coin { ask: Ask },
    /// What does the registry of agents say of one of them, and is this its wallet?
    Agent { ask: Ask },
    /// Recent operations to try the program on.
    Find { blocks: u64 },
}

impl Question {
    /// The question of these words, or what is wrong with them.
    pub fn parse(words: &[String]) -> Result<Question, String> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["paid", tx, to, amount, coin] => paid(tx, to, amount, coin),
            ["look", tx] => Ok(Question::Look {
                ask: ask(CHECK, &[("tx", &operation(tx)?)])?,
            }),
            ["holds", address_] => Ok(Question::Holds {
                ask: ask(BALANCE, &[("address", &address(address_, "the address")?)])?,
            }),
            ["coin", contract] => Ok(Question::Coin {
                ask: ask(COIN, &[("contract", &address(contract, "the coin")?)])?,
            }),
            ["agent", number] => Ok(Question::Agent {
                ask: ask(AGENT, &[("agent", agent(number)?)])?,
            }),
            ["agent", number, wallet] => {
                let wallet = address(wallet, "the address of the wallet")?;
                Ok(Question::Agent {
                    ask: ask(
                        AGENT_WALLET,
                        &[("agent", agent(number)?), ("wallet", &wallet)],
                    )?,
                })
            }
            ["find"] => Ok(Question::Find { blocks: 4 }),
            ["find", blocks] => match blocks.parse() {
                Ok(blocks @ 1..=20) => Ok(Question::Find { blocks }),
                _ => Err("Say how many blocks to look through: 1 to 20.".into()),
            },
            _ => Err(USAGE.into()),
        }
    }

    /// The question an exact one came from: how a receipt is read back.
    pub fn of(ask: Ask) -> Question {
        let paid = |ask: &Ask, coin: Coin, units: String| Question::Paid {
            ask: ask.clone(),
            coin,
            amount: shown(&units, coin.decimals),
        };
        match &ask {
            Ask::Bnb { amount, .. } => paid(&ask, BNB, amount.to_string()),
            Ask::Token { coin, amount, .. } => paid(&ask, *coin, amount.to_string()),
            Ask::Check { .. } => Question::Look { ask },
            Ask::Balance { .. } => Question::Holds { ask },
            Ask::Coin { .. } => Question::Coin { ask },
            Ask::Agent { .. } => Question::Agent { ask },
        }
    }

    /// The question in words.
    pub fn say(&self) -> String {
        match self {
            Question::Paid { ask, coin, amount } => {
                let to = match ask {
                    Ask::Bnb { to, .. } | Ask::Token { to, .. } => to.to_string(),
                    _ => String::new(),
                };
                format!("Did {amount} {} arrive at {to}?", coin.symbol)
            }
            Question::Look { ask } => match ask {
                Ask::Check { tx } => format!("What happened in operation {tx}?"),
                _ => String::new(),
            },
            Question::Holds { ask } => match ask {
                Ask::Balance { address } => format!("How much does {address} hold?"),
                _ => String::new(),
            },
            Question::Coin { ask } => match ask {
                Ask::Coin { contract } => format!("Is the coin {contract} what it calls itself?"),
                _ => String::new(),
            },
            Question::Agent { ask } => match ask {
                Ask::Agent {
                    number,
                    wallet: Some(wallet),
                } => format!("Is {wallet} the wallet of agent {number} in the registry of agents?"),
                Ask::Agent { number, .. } => {
                    format!("What does the registry of agents say of agent {number}?")
                }
                _ => String::new(),
            },
            Question::Find { blocks } => {
                format!("Which operations of the last {blocks} final blocks can this be tried on?")
            }
        }
    }

    /// The exact question, unless this is only a search.
    pub fn ask(&self) -> Option<&Ask> {
        match self {
            Question::Paid { ask, .. }
            | Question::Look { ask }
            | Question::Holds { ask }
            | Question::Coin { ask }
            | Question::Agent { ask } => Some(ask),
            Question::Find { .. } => None,
        }
    }
}

/// The action and the arguments `Ask::parse` takes back: what a receipt keeps of a question.
pub fn spell(ask: &Ask) -> Value {
    let bare = |text: String| text.trim_start_matches("0x").to_string();
    match ask {
        Ask::Check { tx } => json!({"action": CHECK, "args": {"tx": bare(tx.to_string())}}),
        Ask::Bnb { tx, to, amount } => json!({
            "action": BNB_TRANSFER,
            "args": {"tx": bare(tx.to_string()), "to": bare(to.to_string()), "amount": amount.to_string()},
        }),
        Ask::Token {
            tx,
            to,
            coin,
            amount,
        } => json!({
            "action": TOKEN_TRANSFER,
            "args": {
                "tx": bare(tx.to_string()),
                "to": bare(to.to_string()),
                "token": bare(coin.contract.map(|c| c.to_string()).unwrap_or_default()),
                "amount": amount.to_string(),
            },
        }),
        Ask::Balance { address } => {
            json!({"action": BALANCE, "args": {"address": bare(address.to_string())}})
        }
        Ask::Coin { contract } => {
            json!({"action": COIN, "args": {"contract": bare(contract.to_string())}})
        }
        Ask::Agent {
            number,
            wallet: None,
        } => json!({"action": AGENT, "args": {"agent": number.to_string()}}),
        Ask::Agent {
            number,
            wallet: Some(wallet),
        } => json!({
            "action": AGENT_WALLET,
            "args": {"agent": number.to_string(), "wallet": bare(wallet.to_string())},
        }),
    }
}

/// The question a receipt keeps.
pub fn unspell(value: &Value) -> Option<Ask> {
    Ask::parse(
        value.get("action")?.as_str()?,
        value.get("args")?.as_object()?,
    )
    .ok()
}

fn ask(action: &str, args: &[(&str, &str)]) -> Result<Ask, String> {
    let args: Map<String, Value> = args
        .iter()
        .map(|(name, value)| ((*name).to_string(), json!(value)))
        .collect();
    Ask::parse(action, &args).map_err(|refused| match refused.code() {
        "not_listed" => not_listed(),
        _ => USAGE.into(),
    })
}

fn not_listed() -> String {
    let symbols: Vec<&str> = coins::tokens().iter().map(|coin| coin.symbol).collect();
    format!(
        "This coin is not on the list: BNB, {}. A coin is known here by the address of its contract, never \
         by the name it gives itself.",
        symbols.join(", ")
    )
}

fn paid(tx: &str, to: &str, amount: &str, coin: &str) -> Result<Question, String> {
    let tx = operation(tx)?;
    let to = address(to, "the address the payment went to")?;
    let coin = the_coin(coin)?;
    let units = units(amount, coin.decimals)?;
    let ask = match coin.contract {
        None => ask(
            BNB_TRANSFER,
            &[("tx", &tx), ("to", &to), ("amount", &units)],
        )?,
        Some(contract) => {
            let token = contract.to_string();
            let token = token.trim_start_matches("0x");
            ask(
                TOKEN_TRANSFER,
                &[
                    ("tx", &tx),
                    ("to", &to),
                    ("token", token),
                    ("amount", &units),
                ],
            )?
        }
    };
    Ok(Question::of(ask))
}

fn the_coin(text: &str) -> Result<Coin, String> {
    let listed = std::iter::once(BNB).chain(coins::tokens());
    let by_address = address(text, "the coin")
        .ok()
        .map(|bare| format!("0x{bare}"));
    listed
        .into_iter()
        .find(|coin| match &by_address {
            Some(address) => coin.contract.is_some_and(|c| c.to_string() == *address),
            None => coin.symbol.eq_ignore_ascii_case(text),
        })
        .ok_or_else(not_listed)
}

/// Hexadecimal digits without `0x`, in lowercase: how the question carries them.
fn digits(text: &str, count: usize) -> Option<String> {
    let bare = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    (bare.len() == count && bare.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| bare.to_ascii_lowercase())
}

fn operation(text: &str) -> Result<String, String> {
    digits(text, 64)
        .ok_or_else(|| "An operation number is 0x and 64 digits, as an explorer shows it.".into())
}

fn address(text: &str, what: &str) -> Result<String, String> {
    digits(text, 40).ok_or_else(|| format!("Check {what}: an address is 0x and 40 digits."))
}

/// The number of an agent, as a registry counts them.
fn agent(text: &str) -> Result<&str, String> {
    let whole = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let good = whole && (text == "0" || !text.starts_with('0')) && text.len() <= 77;
    good.then_some(text)
        .ok_or_else(|| "An agent is a number in the registry, for example 5000.".into())
}

/// An amount as people write it, in the coin's smallest units.
pub fn units(text: &str, decimals: u8) -> Result<String, String> {
    let wrong = || {
        "Write the amount with a dot and nothing else between the digits, for example 92.5."
            .to_string()
    };
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let all_digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !all_digits(whole) || !all_digits(part) || text.ends_with('.') {
        return Err(wrong());
    }
    let decimals = usize::from(decimals);
    if part.len() > decimals {
        return Err(format!(
            "This coin has {decimals} digits after the dot, no more."
        ));
    }
    let units = format!("{whole}{part:0<decimals$}");
    let units = units.trim_start_matches('0');
    if units.is_empty() {
        return Err("Zero is not a payment.".into());
    }
    Ok(units.to_string())
}

/// The smallest units as people write an amount.
pub fn shown(units: &str, decimals: u8) -> String {
    let decimals = usize::from(decimals);
    let padded = format!("{units:0>width$}", width = decimals + 1);
    let (whole, part) = padded.split_at(padded.len() - decimals);
    let part = part.trim_end_matches('0');
    if part.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{part}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TX: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
    const TO: &str = "0x2222222222222222222222222222222222222222";
    const USDT: &str = "0x55d398326f99059fF775485246999027B3197955";

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(String::from).collect()
    }

    fn question(text: &str) -> Result<Question, String> {
        Question::parse(&words(text))
    }

    #[test]
    fn a_payment_is_asked_as_people_write_it() {
        let Ok(Question::Paid { ask, coin, amount }) =
            question(&format!("paid {TX} {TO} 92.50 usdt"))
        else {
            panic!("the question was not taken");
        };
        assert_eq!((coin.symbol, amount.as_str()), ("USDT", "92.5"));
        let Ask::Token { amount, .. } = &ask else {
            panic!("a token was asked for");
        };
        assert_eq!(amount.to_string(), "92500000000000000000");
        // By the address of its contract, whatever its case: the same question.
        let same = question(&format!(
            "paid {} {} 92.5 {USDT}",
            &TX[2..],
            TO.to_uppercase()
        ));
        assert_eq!(same.ok().and_then(|q| q.ask().cloned()), Some(ask));
        let bnb = question(&format!("paid {TX} {TO} 0.00005 BNB")).expect("taken");
        assert!(
            matches!(bnb.ask(), Some(Ask::Bnb { amount, .. }) if amount.to_string() == "50000000000000")
        );
        assert_eq!(bnb.say(), format!("Did 0.00005 BNB arrive at {TO}?"));
    }

    #[test]
    fn an_unclear_question_is_never_guessed() {
        for bad in [
            "".to_string(),
            "paid".into(),
            format!("paid {TX} {TO} 1"),
            format!("paid {} {TO} 1 BNB", &TX[..65]),
            format!("paid {TX} {} 1 BNB", &TO[..41]),
            format!("paid {TX} {TO} 1,5 BNB"),
            format!("paid {TX} {TO} 1. BNB"),
            format!("paid {TX} {TO} .5 BNB"),
            format!("paid {TX} {TO} -1 BNB"),
            format!("paid {TX} {TO} 1e3 BNB"),
            format!("paid {TX} {TO} 0 BNB"),
            format!("paid {TX} {TO} 0.0000000000000000001 BNB"),
            format!("paid {TX} {TO} 1 DOGE"),
            format!("paid {TX} {TO} 1 {TO}"),
            format!("look {TO}"),
            format!("holds {TX}"),
            format!("coin {TX}"),
            "coin USDT".into(),
            "agent".into(),
            "agent five".into(),
            "agent -1".into(),
            "agent 05".into(),
            format!("agent {TO}"),
            format!("agent 5000 {TX}"),
            format!("agent 5000 {TO} {TO}"),
            "find 0".into(),
            "find 21".into(),
        ] {
            assert!(question(&bad).is_err(), "taken: {bad}");
        }
        let fake = question(&format!("paid {TX} {TO} 1 USDT2")).unwrap_err();
        assert!(fake.contains("BNB, USDT, USDC"), "{fake}");
    }

    #[test]
    fn an_amount_reads_back_as_it_was_written() {
        for (text, units_, back) in [
            ("1", "1000000000000000000", "1"),
            ("0.000000000000000001", "1", "0.000000000000000001"),
            ("007.5", "7500000000000000000", "7.5"),
            ("1000", "1000000000000000000000", "1000"),
        ] {
            assert_eq!(units(text, 18).as_deref(), Ok(units_));
            assert_eq!(shown(units_, 18), back);
        }
        assert_eq!(shown("0", 18), "0");
        assert_eq!(shown("123", 0), "123");
        assert_eq!(units("5", 0).as_deref(), Ok("5"));
    }

    #[test]
    fn a_question_is_read_back_from_what_a_receipt_keeps() {
        for text in [
            format!("paid {TX} {TO} 92.5 USDT"),
            format!("paid {TX} {TO} 1 BNB"),
            format!("look {TX}"),
            format!("holds {TO}"),
            format!("coin {USDT}"),
            "agent 0".into(),
            format!("agent 5000 {TO}"),
        ] {
            let question = question(&text).expect("taken");
            let ask = question.ask().expect("a question to operators");
            assert_eq!(unspell(&spell(ask)).as_ref(), Some(ask), "{text}");
            assert_eq!(Question::of(ask.clone()), question);
        }
        assert_eq!(
            unspell(&json!({"action": "transfer.send", "args": {}})),
            None
        );
    }
}
