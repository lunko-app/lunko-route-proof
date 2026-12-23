//! `find`: looks through the last final blocks of BNB Smart Chain for one operation of each kind worth
//! trying this program on, and writes the question to ask about each. It reads one operator only, so what
//! it finds is a suggestion: the question itself is then put to both.
//!
//! An answer through the mixnet arrives in time only while it is small, so it asks for the numbers of a
//! block's operations, then for the operations eight in a request, then only for the receipts it still
//! needs, four in a request; a few requests go at once. It also compares the list of coins with what their
//! contracts say of themselves.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use lunko_bnb_payment::abi;
use lunko_bnb_payment::coins::{self, BNB};
use lunko_bnb_payment::read::{self, Call};
use lunko_bnb_payment::u256::U256;
use lunko_bnb_payment::OPERATORS;
use lunko_nym::client::{Client, Ended};
use serde_json::{json, Value};

use crate::inside::{post, NO_ROAD};
use crate::question::shown;

/// How long one request may take: these answers are bigger than those of a question.
const DEADLINE_MS: u64 = 120_000;
/// Operations asked for in one request.
const TXS_PER_ASK: usize = 8;
/// Receipts asked for in one request.
const RECEIPTS_PER_ASK: usize = 4;
/// Requests sent at once.
const AT_ONCE: usize = 4;
/// Requests one search makes at most.
pub const MAX_ASKS: usize = 80;
/// `transfer(address,uint256)`, the one call of a plain token transfer, with its two arguments.
const TRANSFER_CALL: &str = "0xa9059cbb";
const TRANSFER_CALL_LEN: usize = 2 + 8 + 64 + 64;
/// Where the network gathers the fees of a block. What goes there is nobody's payment.
const FEES: &str = "0xfffffffffffffffffffffffffffffffffffffffe";

/// The kinds of operation worth trying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Bnb,
    Token,
    UnknownToken,
    Failed,
    Several,
    IntoCall,
}

const KINDS: [(Kind, &str); 6] = [
    (Kind::Bnb, "a payment in BNB"),
    (Kind::Token, "a payment in a coin of the list"),
    (
        Kind::UnknownToken,
        "a transfer of a coin that is not on the list: it gets no name",
    ),
    (Kind::Failed, "an operation that failed: nothing moved"),
    (Kind::Several, "an operation with several transfers"),
    (
        Kind::IntoCall,
        "BNB into a contract, which may pass it on where no event shows it",
    ),
];

/// An operation found, with the question to ask about it.
struct Found {
    kind: Kind,
    ask: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// BNB with no call.
    Bnb,
    /// One `transfer` call to a contract, without BNB.
    TokenCall,
    /// BNB into a contract call.
    ValueCall,
    /// Any other call.
    Other,
}

/// An operation as its own fields show it, before its receipt is read.
struct Seen {
    hash: String,
    to: String,
    value: U256,
    shape: Shape,
}

struct Finder<'a> {
    client: &'a Client,
    say: &'a (dyn Fn(&str) + Sync),
    asks: AtomicUsize,
}

impl Finder<'_> {
    /// One batch to the first operator: each call's result in order, or nothing when the request failed or
    /// a call has no result.
    fn ask(&self, calls: &[Call]) -> Option<Vec<Value>> {
        let number = self.asks.fetch_add(1, Ordering::Relaxed) + 1;
        if number > MAX_ASKS {
            return None;
        }
        let id = format!("find{number}");
        let body = read::body(calls);
        let ((ended, _), ms) = post(self.client, &id, OPERATORS[0], &body, DEADLINE_MS);
        let answer = match ended {
            Ended::Response {
                status: 200, body, ..
            } => body,
            other => {
                let other: String = format!("{other:?}").chars().take(120).collect();
                (self.say)(&format!("  request {number} in {ms} ms: {other}\n"));
                return None;
            }
        };
        let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(&answer) else {
            return None;
        };
        calls
            .iter()
            .map(|call| {
                items
                    .iter()
                    .find(|item| item["id"] == json!(call.id))
                    .and_then(|item| item.get("result").cloned())
            })
            .collect()
    }

    /// Several batches at once: what came for each, in order.
    fn ask_all(&self, batches: &[Vec<Call>]) -> Vec<Option<Vec<Value>>> {
        thread::scope(|scope| {
            let runs: Vec<_> = batches
                .iter()
                .map(|calls| scope.spawn(|| self.ask(calls)))
                .collect();
            runs.into_iter()
                .map(|run| run.join().ok().flatten())
                .collect()
        })
    }

    /// The requests made so far.
    fn made(&self) -> usize {
        self.asks.load(Ordering::Relaxed).min(MAX_ASKS)
    }

    /// The numbers of a block's operations, and the block's own number.
    fn block(&self, at: &str) -> Option<(u64, Vec<Value>)> {
        let call = Call {
            id: 1,
            method: "eth_getBlockByNumber",
            params: json!([at, false]),
        };
        let block = self.ask(&[call])?.pop()?;
        let number = U256::from_quantity(block["number"].as_str()?)?.to_u64()?;
        Some((number, block["transactions"].as_array()?.clone()))
    }
}

/// Compares the list with what each contract says of itself. The list rules: a contract can say anything.
/// Neither answer changes with the block, so the latest one serves.
fn coins(finder: &Finder<'_>) {
    let listed = coins::tokens();
    let mut calls = Vec::new();
    for (n, coin) in listed.iter().enumerate() {
        let contract = coin.contract.map(|c| c.to_string()).unwrap_or_default();
        for (k, data) in ["0x313ce567", "0x95d89b41"].into_iter().enumerate() {
            calls.push(Call {
                id: (2 * n + k + 1) as u64,
                method: "eth_call",
                params: json!([{"to": contract, "data": data}, "latest"]),
            });
        }
    }
    let Some(answers) = finder.ask(&calls) else {
        return;
    };
    for (n, coin) in listed.iter().enumerate() {
        let decimals = answers[2 * n]
            .as_str()
            .and_then(U256::from_word)
            .and_then(U256::to_u64);
        let symbol = answers[2 * n + 1].as_str().and_then(abi::text);
        let same =
            decimals == Some(u64::from(coin.decimals)) && symbol.as_deref() == Some(coin.symbol);
        let contract = coin.contract.map(|c| c.to_string()).unwrap_or_default();
        (finder.say)(&format!(
            "  {} is {contract}, {} digits after the dot; its contract says {}\n",
            coin.symbol,
            coin.decimals,
            if same { "the same" } else { "something else" }
        ));
    }
}

/// What an operation is by its own fields; nothing for one of the network itself, which pays no fee or
/// goes to where the fees are gathered: that is no operation of a person.
fn shape(tx: &Value) -> Option<Seen> {
    let input = tx["input"].as_str()?;
    let value = U256::from_quantity(tx["value"].as_str()?)?;
    let to = tx["to"].as_str().unwrap_or_default().to_ascii_lowercase();
    if U256::from_quantity(tx["gasPrice"].as_str()?)?.is_zero() || to == FEES {
        return None;
    }
    let shape = if input == "0x" && !value.is_zero() {
        Shape::Bnb
    } else if input.len() == TRANSFER_CALL_LEN
        && input.starts_with(TRANSFER_CALL)
        && value.is_zero()
    {
        Shape::TokenCall
    } else if input != "0x" && !value.is_zero() {
        Shape::ValueCall
    } else {
        Shape::Other
    };
    Some(Seen {
        hash: tx["hash"].as_str()?.to_ascii_lowercase(),
        to,
        value,
        shape,
    })
}

/// The kind an operation gives once its receipt is read, and the question to ask about it.
fn classify(seen: &Seen, receipt: &Value) -> Option<Found> {
    let hash = &seen.hash;
    let look = |kind| {
        Some(Found {
            kind,
            ask: format!("look {hash}"),
        })
    };
    let paid = |kind, to: &str, units: U256, decimals, coin: &str| {
        Some(Found {
            kind,
            ask: format!(
                "paid {hash} {to} {} {coin}",
                shown(&units.to_string(), decimals)
            ),
        })
    };
    if receipt["status"] != json!("0x1") {
        return look(Kind::Failed);
    }
    let transfers: Vec<&Value> = receipt["logs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|log| {
            log["topics"][0] == json!(read::TRANSFER)
                && log["topics"].as_array().map(Vec::len) == Some(3)
        })
        .collect();
    match seen.shape {
        Shape::Bnb => paid(Kind::Bnb, &seen.to, seen.value, BNB.decimals, BNB.symbol),
        Shape::ValueCall => paid(
            Kind::IntoCall,
            &seen.to,
            seen.value,
            BNB.decimals,
            BNB.symbol,
        ),
        Shape::TokenCall if transfers.len() == 1 => {
            let log = transfers[0];
            let contract = log["address"].as_str()?.to_ascii_lowercase();
            if contract != seen.to {
                return None;
            }
            let to = log["topics"][2].as_str()?.get(26..)?.to_ascii_lowercase();
            let units = U256::from_word(log["data"].as_str()?)?;
            match listed(&contract) {
                Some(_) if units.is_zero() => None,
                Some(coin) => paid(
                    Kind::Token,
                    &format!("0x{to}"),
                    units,
                    coin.decimals,
                    coin.symbol,
                ),
                None => look(Kind::UnknownToken),
            }
        }
        Shape::Other if transfers.len() >= 3 => look(Kind::Several),
        _ => None,
    }
}

fn listed(contract: &str) -> Option<coins::Coin> {
    coins::tokens()
        .into_iter()
        .find(|coin| coin.contract.is_some_and(|c| c.to_string() == contract))
}

/// The receipts worth reading among these operations, for the kinds still missing.
fn wanted<'s>(seen: &'s [Seen], found: &[Found]) -> Vec<&'s Seen> {
    let missing = |kind: Kind| !found.iter().any(|found| found.kind == kind);
    let mut wanted = Vec::new();
    let mut take = |keep: &dyn Fn(&Seen) -> bool, at_most: usize| {
        wanted.extend(seen.iter().filter(|s| keep(s)).take(at_most));
    };
    if missing(Kind::Bnb) {
        take(&|s| s.shape == Shape::Bnb, 1);
    }
    if missing(Kind::Token) {
        take(
            &|s| s.shape == Shape::TokenCall && listed(&s.to).is_some(),
            1,
        );
    }
    if missing(Kind::UnknownToken) {
        take(
            &|s| s.shape == Shape::TokenCall && listed(&s.to).is_none(),
            1,
        );
    }
    if missing(Kind::IntoCall) {
        take(&|s| s.shape == Shape::ValueCall, 1);
    }
    if missing(Kind::Failed) || missing(Kind::Several) {
        take(&|s| s.shape == Shape::Other, 2 * RECEIPTS_PER_ASK);
    }
    wanted
}

/// Looks through the last `blocks` final blocks and says what to ask about what it finds.
pub fn find(client: &Client, blocks: u64, say: &(dyn Fn(&str) + Sync)) -> u8 {
    let finder = Finder {
        client,
        say,
        asks: AtomicUsize::new(0),
    };
    say("The coins this program knows:\n");
    let head = thread::scope(|scope| {
        let head = scope.spawn(|| finder.block("finalized"));
        coins(&finder);
        head.join().ok().flatten()
    });
    let Some((newest, mut hashes)) = head else {
        say("The last final block did not come. Try once more.\n");
        return NO_ROAD;
    };
    let mut found: Vec<Found> = Vec::new();
    let mut looked = 0;
    'blocks: for back in 0..blocks {
        if back > 0 {
            match finder.block(&format!("0x{:x}", newest.saturating_sub(back))) {
                Some((_, more)) => hashes = more,
                None => break,
            }
        }
        for part in hashes.chunks(TXS_PER_ASK * AT_ONCE) {
            let batches: Vec<Vec<Call>> = part
                .chunks(TXS_PER_ASK)
                .map(|chunk| each("eth_getTransactionByHash", chunk.iter().cloned()))
                .collect();
            let txs: Vec<Value> = finder
                .ask_all(&batches)
                .into_iter()
                .flatten()
                .flatten()
                .collect();
            looked += txs.len();
            let seen: Vec<Seen> = txs.iter().filter_map(shape).collect();
            let wanted = wanted(&seen, &found);
            let groups: Vec<&[&Seen]> = wanted.chunks(RECEIPTS_PER_ASK).collect();
            let batches: Vec<Vec<Call>> = groups
                .iter()
                .map(|group| {
                    let hashes = group.iter().map(|s| json!(s.hash));
                    each("eth_getTransactionReceipt", hashes)
                })
                .collect();
            for (group, receipts) in groups.iter().zip(finder.ask_all(&batches)) {
                for (s, receipt) in group.iter().zip(receipts.iter().flatten()) {
                    if let Some(new) = classify(s, receipt) {
                        if !found.iter().any(|old| old.kind == new.kind) {
                            found.push(new);
                        }
                    }
                }
            }
            if found.len() == KINDS.len() || finder.made() >= MAX_ASKS {
                break 'blocks;
            }
        }
    }
    say(&format!(
        "\nLooked at {looked} operations from the final block {newest} back, in {} requests. Try:\n",
        finder.made()
    ));
    for (kind, name) in KINDS {
        match found.iter().find(|found| found.kind == kind) {
            Some(found) => say(&format!("\n  {name}\n  lunko-check {}\n", found.ask)),
            None => say(&format!("\n  {name}: none in these blocks\n")),
        }
    }
    0
}

fn each(method: &'static str, hashes: impl Iterator<Item = Value>) -> Vec<Call> {
    (1..)
        .zip(hashes)
        .map(|(id, hash)| Call {
            id,
            method,
            params: json!([hash]),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::question::Question;

    const HASH: &str = "0x5C504ED432CB51138BCF09AA5E8A410DD4A1E204EF84BFED1BE16DFBA1B22060";
    const USDT: &str = "0x55D398326f99059fF775485246999027B3197955";
    const OTHER: &str = "0x9999999999999999999999999999999999999999";

    fn tx(to: &str, value: &str, input: &str, price: &str) -> Value {
        json!({"hash": HASH, "to": to, "value": value, "input": input, "gasPrice": price})
    }

    fn transfer(contract: &str, units: u64) -> Value {
        json!({
            "address": contract, "data": format!("0x{units:064x}"),
            "topics": [read::TRANSFER, format!("0x{:064}", 1), format!("0x{:064}", 2)],
        })
    }

    fn kind(tx: &Value, receipt: &Value) -> Option<(Kind, String)> {
        let found = classify(&shape(tx)?, receipt)?;
        // Every suggestion is a question this very program takes.
        let words: Vec<String> = found.ask.split(' ').map(String::from).collect();
        Question::parse(&words).expect("a question");
        Some((found.kind, found.ask))
    }

    #[test]
    fn every_kind_is_told_apart_and_its_question_is_one_the_program_takes() {
        let good = |logs: Vec<Value>| json!({"status": "0x1", "logs": logs});
        let call = format!("{TRANSFER_CALL}{}", "0".repeat(128));
        let gwei = "0x3b9aca00";
        let one = |tx: Value, receipt: Value| kind(&tx, &receipt).map(|(kind, _)| kind);
        assert_eq!(
            one(tx(OTHER, "0x5", "0x", gwei), good(vec![])),
            Some(Kind::Bnb)
        );
        assert_eq!(
            one(tx(OTHER, "0x5", "0x1234", gwei), good(vec![])),
            Some(Kind::IntoCall)
        );
        let (kind_, ask) = kind(
            &tx(USDT, "0x0", &call, gwei),
            &good(vec![transfer(USDT, 1_500_000_000_000_000_000)]),
        )
        .expect("found");
        assert_eq!(kind_, Kind::Token);
        assert!(ask.ends_with(" 1.5 USDT"), "{ask}");
        assert_eq!(
            one(
                tx(OTHER, "0x0", &call, gwei),
                good(vec![transfer(OTHER, 5)])
            ),
            Some(Kind::UnknownToken)
        );
        assert_eq!(
            one(
                tx(OTHER, "0x0", "0x12", gwei),
                good(vec![transfer(OTHER, 5); 3])
            ),
            Some(Kind::Several)
        );
        assert_eq!(
            one(
                tx(OTHER, "0x0", "0x12", gwei),
                json!({"status": "0x0", "logs": []})
            ),
            Some(Kind::Failed)
        );
        // A contract that writes the event of another one, no money at all, and the validators' own.
        assert_eq!(
            one(tx(OTHER, "0x0", &call, gwei), good(vec![transfer(USDT, 5)])),
            None
        );
        assert_eq!(
            one(tx(USDT, "0x0", &call, gwei), good(vec![transfer(USDT, 0)])),
            None
        );
        assert_eq!(one(tx(OTHER, "0x5", "0x", "0x0"), good(vec![])), None);
        assert_eq!(one(tx(FEES, "0x5", "0x", gwei), good(vec![])), None);
    }
}
