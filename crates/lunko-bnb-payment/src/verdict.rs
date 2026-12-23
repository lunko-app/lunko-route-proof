//! The last step, on the device: what the two operators said, side by side. Facts are computed here and
//! only here; the screen turns the codes into words.
//!
//! - Both operators must say the same: where they differ, the answer is `sources_differ` and never
//!   "arrived".
//! - Executed and final are two states: an operation counts as final only at or below the lower of the
//!   two finalized blocks.
//! - Every transfer of the operation is listed, each under its own id (`native`, `log-<index>`), and
//!   none is summed or guessed: several transfers of one coin to one address are `several`.
//! - An operation that calls a contract may move BNB inside the call, where no event shows it: a BNB
//!   transfer not seen at the top level is then `too_complex`, not "not arrived".
//! - Amounts and the fee are whole numbers of the coin's smallest units, in decimal digits.
//! - A coin is what it calls itself only when its contract is on the list. One that is not and takes the
//!   name of one that is, or a name that looks the same, is a `namesake`.
//! - The wallet of an agent is what the registry says at one final block, and nothing else.

use serde_json::{json, Value};

use crate::chain::Address;
use crate::coins::{self, Coin, BNB};
use crate::read::{Ask, Facts, Receipt, Tx, CHAIN, TRANSFER};
use crate::u256::U256;

/// One transfer of an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    /// `native` for the operation's own BNB, `log-<index>` for a token's event.
    pub id: String,
    /// The coin of the list, or `None` for a token not on it.
    pub coin: Option<Coin>,
    /// The token's contract; `None` for BNB.
    pub contract: Option<Address>,
    pub from: Address,
    pub to: Option<Address>,
    pub amount: U256,
}

/// The transfers an executed operation made that this part can see, and how many token events it
/// could not read as a transfer.
pub fn transfers(tx: &Tx, receipt: &Receipt) -> (Vec<Transfer>, Vec<Address>) {
    let mut seen = Vec::new();
    let mut odd = Vec::new();
    if !tx.value.is_zero() {
        seen.push(Transfer {
            id: "native".into(),
            coin: Some(BNB),
            contract: None,
            from: tx.from,
            to: tx.to,
            amount: tx.value,
        });
    }
    for log in &receipt.logs {
        if log.topics.first().map(String::as_str) != Some(TRANSFER) {
            continue;
        }
        let parties = (log.topics.len() == 3)
            .then(|| Address::from_topic(&log.topics[1]).zip(Address::from_topic(&log.topics[2])))
            .flatten();
        match (parties, U256::from_word(&log.data)) {
            (Some((from, to)), Some(amount)) => seen.push(Transfer {
                id: format!("log-{}", log.index),
                coin: coins::token(&log.contract),
                contract: Some(log.contract),
                from,
                to: Some(to),
                amount,
            }),
            // Another shape under the same name: an item of a collection, or a contract's own event.
            _ => odd.push(log.contract),
        }
    }
    (seen, odd)
}

/// The answer of the last step: `sources` holds each operator's name and its facts, one per network
/// step in order.
pub fn verdict(ask: &Ask, sources: &[(&str, Vec<Facts>)]) -> Value {
    let names: Vec<&str> = sources.iter().map(|(name, _)| *name).collect();
    let steps = ask.network_steps() as usize;
    let mut answer = match ask {
        Ask::Balance { address } => balance(*address, sources, steps),
        Ask::Coin { contract } => coin(*contract, sources, steps),
        Ask::Agent { number, wallet } => agent(*number, wallet.as_ref(), sources, steps),
        Ask::Check { .. } | Ask::Bnb { .. } | Ask::Token { .. } => transfer(ask, sources, steps),
    };
    answer["sources"] = json!(names);
    answer
}

fn no_data(why: &str) -> Value {
    json!({"state": "no_data", "why": why})
}

/// The facts of every source, if the sources are the two operators, each once, and
/// each has all its steps and is on this chain.
fn complete<'a>(
    sources: &'a [(&str, Vec<Facts>)],
    steps: usize,
) -> Result<Vec<&'a [Facts]>, Value> {
    // One operator twice, or a stranger, is not a second source.
    let mut named: Vec<&str> = sources.iter().map(|(name, _)| *name).collect();
    named.sort_unstable();
    let mut operators = crate::OPERATORS.to_vec();
    operators.sort_unstable();
    if named != operators || sources.iter().any(|(_, facts)| facts.len() != steps) {
        return Err(no_data("no_answer"));
    }
    let all = sources.iter().flat_map(|(_, facts)| facts);
    if all.clone().any(|facts| facts.chain.is_none()) {
        return Err(no_data("no_answer"));
    }
    if all.clone().any(|facts| facts.chain != Some(CHAIN)) {
        return Err(no_data("wrong_chain"));
    }
    Ok(sources.iter().map(|(_, facts)| facts.as_slice()).collect())
}

fn transfer(ask: &Ask, sources: &[(&str, Vec<Facts>)], steps: usize) -> Value {
    let facts = match complete(sources, steps) {
        Ok(facts) => facts,
        Err(answer) => return answer,
    };
    let (first, second) = (&facts[0][0], &facts[1][0]);
    // One operator knows nothing of the operation and the other, which answered the rest, will not say:
    // the number is wrong, or the operation is older than what the operators show to everyone.
    let unknown = |facts: &Facts| facts.tx == Some(None) && facts.receipt == Some(None);
    let unsaid =
        |facts: &Facts| facts.tx.is_none() && facts.receipt.is_none() && facts.finalized.is_some();
    if (unknown(first) && unsaid(second)) || (unsaid(first) && unknown(second)) {
        return no_data("not_shown");
    }
    // Both know the operation, but one of them does not say how it ended: a public node shows that to
    // everyone only for a while.
    let ended = |facts: &Facts| matches!(facts.receipt, Some(Some(_)));
    let untold = |facts: &Facts| matches!(facts.tx, Some(Some(_))) && facts.receipt.is_none();
    if (ended(first) && untold(second)) || (untold(first) && ended(second)) {
        return no_data("no_receipt");
    }
    let (Some(tx), Some(receipt)) = (&first.tx, &first.receipt) else {
        return no_data("no_answer");
    };
    if second.tx.is_none() || second.receipt.is_none() {
        return no_data("no_answer");
    }
    let mut differ = Vec::new();
    if first.tx != second.tx {
        differ.push("tx");
    }
    if first.receipt != second.receipt {
        differ.push("receipt");
    }
    if !differ.is_empty() {
        return json!({"state": "sources_differ", "differ": differ});
    }
    let tx_hash = match ask {
        Ask::Check { tx } | Ask::Bnb { tx, .. } | Ask::Token { tx, .. } => tx.to_string(),
        Ask::Balance { .. } | Ask::Coin { .. } | Ask::Agent { .. } => return no_data("no_answer"),
    };
    let Some(tx) = tx else {
        return json!({"state": "no_data", "why": "unknown_tx", "tx": tx_hash});
    };
    let Some(receipt) = receipt else {
        return json!({"state": "pending", "tx": tx_hash});
    };
    let finalized = first.finalized.zip(second.finalized).map(|(a, b)| a.min(b));
    let fee = receipt
        .gas_used
        .checked_mul(receipt.price.unwrap_or(tx.gas_price))
        .map(|fee| fee.to_string());
    let mut answer = json!({
        "tx": tx_hash,
        "block": receipt.block,
        "finalized": finalized,
        "fee": fee,
        "calls": tx.calls,
    });
    if !receipt.success {
        answer["state"] = json!("failed");
        return answer;
    }
    let is_final = finalized.is_some_and(|finalized| receipt.block <= finalized);
    answer["state"] = json!(if is_final { "final" } else { "executed" });
    let (seen, odd) = transfers(tx, receipt);
    answer["transfers"] = Value::Array(seen.iter().map(shown).collect());
    answer["odd"] = json!(odd.len());
    match ask {
        Ask::Bnb { to, amount, .. } => {
            answer["match"] = json!(matched(&seen, None, to, amount, tx.calls, false));
        }
        Ask::Token {
            to, coin, amount, ..
        } => {
            let odd_here = coin
                .contract
                .is_some_and(|contract| odd.contains(&contract));
            answer["match"] = json!(matched(&seen, coin.contract, to, amount, false, odd_here));
        }
        _ => {}
    }
    answer
}

/// How the expected transfer compares with what the operation did. `contract` is `None` for BNB.
fn matched(
    seen: &[Transfer],
    contract: Option<Address>,
    to: &Address,
    amount: &U256,
    hidden_bnb: bool,
    odd: bool,
) -> &'static str {
    let of_coin: Vec<&Transfer> = seen
        .iter()
        .filter(|transfer| transfer.contract == contract)
        .collect();
    let to_them: Vec<&&Transfer> = of_coin
        .iter()
        .filter(|transfer| transfer.to.as_ref() == Some(to))
        .collect();
    match to_them.as_slice() {
        [one] if one.amount == *amount => "arrived",
        // What cannot be seen could change the answer: it is not guessed.
        _ if hidden_bnb || odd => "too_complex",
        [_] => "other_amount",
        [] if of_coin.is_empty() => "other_coin",
        [] => "other_address",
        _ => "several",
    }
}

fn shown(transfer: &Transfer) -> Value {
    let coin = match &transfer.coin {
        Some(coin) => of_list(coin),
        None => json!({"contract": transfer.contract.map(|contract| contract.to_string())}),
    };
    json!({
        "id": transfer.id,
        "coin": coin,
        "from": transfer.from.to_string(),
        "to": transfer.to.map(|to| to.to_string()),
        "units": transfer.amount.to_string(),
    })
}

/// What a question about a state gives: the final block both operators were asked at, and what each of them
/// said there.
fn at_one_block<'a>(
    sources: &'a [(&str, Vec<Facts>)],
    steps: usize,
) -> Result<(u64, &'a Facts, &'a Facts), Value> {
    let facts = complete(sources, steps)?;
    facts[0][0]
        .finalized
        .zip(facts[1][0].finalized)
        .map(|(a, b)| (a.min(b), &facts[0][1], &facts[1][1]))
        .ok_or_else(|| no_data("no_answer"))
}

fn coin(contract: Address, sources: &[(&str, Vec<Facts>)], steps: usize) -> Value {
    let (at, first, second) = match at_one_block(sources, steps) {
        Ok(facts) => facts,
        Err(answer) => return answer,
    };
    let (Some(said), Some(second)) = (&first.coin, &second.coin) else {
        return no_data("no_answer");
    };
    let mut answer = json!({"contract": contract.to_string(), "block": at});
    if said != second {
        answer["state"] = json!("sources_differ");
        answer["differ"] = json!(["coin"]);
        return answer;
    }
    let listed = coins::token(&contract);
    let named = said.symbol.as_deref().and_then(coins::looks_like);
    answer["state"] = json!("final");
    answer["symbol"] = json!(said.symbol);
    answer["name"] = json!(said.name);
    answer["decimals"] = json!(said.decimals);
    answer["match"] = json!(match (listed, named) {
        (Some(_), _) => "listed",
        (None, Some(_)) => "namesake",
        (None, None) if said == &Default::default() => "no_coin",
        (None, None) => "not_listed",
    });
    // The coin of the list it is, or the one whose name it took.
    answer["listed"] = listed.or(named).as_ref().map_or(Value::Null, of_list);
    answer
}

fn agent(
    number: U256,
    wallet: Option<&Address>,
    sources: &[(&str, Vec<Facts>)],
    steps: usize,
) -> Value {
    let (at, first, second) = match at_one_block(sources, steps) {
        Ok(facts) => facts,
        Err(answer) => return answer,
    };
    let (Some(said), Some(second)) = (&first.agent, &second.agent) else {
        return no_data("no_answer");
    };
    let mut answer = json!({"agent": number.to_string(), "block": at});
    if said != second {
        answer["state"] = json!("sources_differ");
        answer["differ"] = json!(["agent"]);
        return answer;
    }
    answer["state"] = json!("final");
    answer["owner"] = json!(said.owner.map(|owner| owner.to_string()));
    answer["wallet"] = json!(said.wallet.map(|wallet| wallet.to_string()));
    answer["card"] = json!(said.card);
    answer["match"] = match (said.owner, said.wallet, wallet) {
        (None, _, _) => json!("no_agent"),
        (_, _, None) => Value::Null,
        (_, None, Some(_)) => json!("no_wallet"),
        (_, Some(has), Some(asked)) if has == *asked => json!("wallet"),
        _ => json!("other_wallet"),
    };
    answer
}

fn of_list(coin: &Coin) -> Value {
    json!({
        "symbol": coin.symbol,
        "decimals": coin.decimals,
        "contract": coin.contract.map(|contract| contract.to_string()),
    })
}

fn balance(address: Address, sources: &[(&str, Vec<Facts>)], steps: usize) -> Value {
    let (at, first, second) = match at_one_block(sources, steps) {
        Ok(facts) => facts,
        Err(answer) => return answer,
    };
    let (first, second) = (&first.balances, &second.balances);
    let coins: Vec<Coin> = std::iter::once(BNB).chain(coins::tokens()).collect();
    if first.len() != coins.len()
        || second.len() != coins.len()
        || first.iter().chain(second).any(Option::is_none)
    {
        return no_data("no_answer");
    }
    if first != second {
        return json!({"state": "sources_differ", "differ": ["balances"], "address": address.to_string(), "block": at});
    }
    let balances: Vec<Value> = coins
        .iter()
        .zip(first.iter().flatten())
        .map(|(coin, units)| json!({"coin": of_list(coin), "units": units.to_string()}))
        .collect();
    json!({"state": "final", "address": address.to_string(), "block": at, "balances": balances})
}
