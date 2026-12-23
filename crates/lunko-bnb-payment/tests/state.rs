//! The control cases of the two questions about a state: whether a coin is what it calls itself, and which
//! wallet the registry of agents has for an agent. For each of them a yes, every kind of no, two operators
//! that differ, and an operator that gives no answer.
//!
//! SYNTHETIC ANSWERS, as in `control.rs`: written by hand in the chain's own form. The shape of every
//! refusal below was first seen on the real network from both operators.

use lunko_bnb_payment::read::{self, Ask, Call, Facts, Refused, Unreadable};
use lunko_bnb_payment::registry::REGISTRY;
use lunko_bnb_payment::verdict::verdict;
use lunko_bnb_payment::{AGENT, AGENT_WALLET, COIN, OPERATORS};
use serde_json::{json, Map, Value};

const USDT: &str = "55d398326f99059ff775485246999027b3197955";
const FAKE: &str = "9999999999999999999999999999999999999999";
const OWNER: &str = "1111111111111111111111111111111111111111";
const WALLET: &str = "2222222222222222222222222222222222222222";
const OTHER: &str = "3333333333333333333333333333333333333333";

fn ask(action: &str, pairs: &[(&str, &str)]) -> Ask {
    let args: Map<String, Value> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_string(), json!(value)))
        .collect();
    Ask::parse(action, &args).expect("the arguments are taken")
}

fn text(text: &str) -> Value {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize(bytes.len().div_ceil(32) * 32, 0);
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    json!(format!("0x{:064x}{:064x}{digits}", 32, text.len()))
}

fn word(number: u64) -> Value {
    json!(format!("0x{number:064x}"))
}

fn party(address: &str) -> Value {
    json!(format!("0x{}{address}", "0".repeat(24)))
}

/// An error in place of a result.
fn error(code: i64, message: &str, data: Option<&str>) -> Value {
    json!({"error": {"code": code, "message": message, "data": data}})
}

/// What one operator says: `of` gives the answer to each call of the second step.
fn told(ask: &Ask, of: &dyn Fn(&Call) -> Value) -> Result<Vec<Facts>, Unreadable> {
    let step = |index: u32, earlier: &[Facts], of: &dyn Fn(&Call) -> Value| {
        let calls = read::calls(ask, index, earlier).expect("the step is asked");
        let items: Vec<Value> = calls
            .iter()
            .map(|call| match of(call) {
                Value::Object(mut answer) if answer.contains_key("error") => {
                    json!({"jsonrpc": "2.0", "id": call.id, "error": answer.remove("error")})
                }
                result => json!({"jsonrpc": "2.0", "id": call.id, "result": result}),
            })
            .collect();
        read::read(
            ask,
            index,
            &calls,
            Value::Array(items).to_string().as_bytes(),
        )
    };
    let first = step(0, &[], &|call| match call.id {
        1 => json!("0x38"),
        _ => json!({"number": "0xc6"}),
    })?;
    let earlier = [first.clone(), first.clone()];
    let second = step(1, &earlier, &|call| match call.id {
        1 => json!("0x38"),
        _ => of(call),
    })?;
    Ok(vec![first, second])
}

fn both(ask: &Ask, first: &dyn Fn(&Call) -> Value, second: &dyn Fn(&Call) -> Value) -> Value {
    let read = |of| told(ask, of).expect("the answer is read");
    verdict(
        ask,
        &[(OPERATORS[0], read(first)), (OPERATORS[1], read(second))],
    )
}

fn same(ask: &Ask, of: &dyn Fn(&Call) -> Value) -> Value {
    both(ask, of, of)
}

/// A coin that says this of itself.
fn coin(symbol: &'static str, name: &'static str, decimals: u64) -> impl Fn(&Call) -> Value {
    move |call| match call.id {
        2 => text(symbol),
        3 => text(name),
        _ => word(decimals),
    }
}

#[test]
fn a_coin_is_what_it_calls_itself_only_when_its_contract_is_on_the_list() {
    let real = same(
        &ask(COIN, &[("contract", USDT)]),
        &coin("USDT", "Tether USD", 18),
    );
    assert_eq!(
        (&real["state"], &real["match"], &real["block"]),
        (&json!("final"), &json!("listed"), &json!(198))
    );
    assert_eq!(real["listed"]["contract"], format!("0x{USDT}"));

    let fake = ask(COIN, &[("contract", FAKE)]);
    for symbol in ["USDT", "usdt", "USD\u{422}", "USDT\u{200b}"] {
        let answer = same(&fake, &coin(symbol, "Tether USD", 18));
        assert_eq!(answer["match"], "namesake", "{symbol:?}");
        assert_eq!(answer["symbol"], symbol);
        // The coin it only calls itself is named by its own contract.
        assert_eq!(answer["listed"]["contract"], format!("0x{USDT}"));
        assert_eq!(answer["contract"], format!("0x{FAKE}"));
    }
    let other = same(&fake, &coin("CAKE", "PancakeSwap Token", 18));
    assert_eq!(
        (&other["match"], &other["listed"]),
        (&json!("not_listed"), &Value::Null)
    );
    // The list rules: what the contract of a coin on it says of itself changes nothing.
    let renamed = same(&ask(COIN, &[("contract", USDT)]), &coin("USDC", "", 6));
    assert_eq!(
        (&renamed["match"], &renamed["listed"]["symbol"]),
        (&json!("listed"), &json!("USDT"))
    );
}

#[test]
fn an_address_that_says_nothing_is_no_coin_and_a_silent_operator_is_no_answer() {
    let fake = ask(COIN, &[("contract", FAKE)]);
    // No contract there at all, and a contract that has no such words.
    assert_eq!(same(&fake, &|_| json!("0x"))["match"], "no_coin");
    for refused in [
        error(-32000, "execution reverted", None),
        error(3, "execution reverted: no", Some("0x08c379a0")),
    ] {
        assert_eq!(same(&fake, &|_| refused.clone())["match"], "no_coin");
    }
    // The operator's own trouble is not the contract's silence.
    let busy = |call: &Call| match call.id {
        2 => error(-32005, "limit exceeded", None),
        _ => word(18),
    };
    let answer = both(&fake, &coin("USDT", "Tether USD", 18), &busy);
    assert_eq!(
        (&answer["state"], &answer["why"]),
        (&json!("no_data"), &json!("no_answer"))
    );
    let answer = both(
        &fake,
        &coin("USDT", "Tether USD", 18),
        &coin("CAKE", "Tether USD", 18),
    );
    assert_eq!(
        (&answer["state"], &answer["differ"], answer.get("match")),
        (&json!("sources_differ"), &json!(["coin"]), None)
    );
}

/// An agent with this owner, this wallet and this card.
fn agent(owner: &'static str, wallet: Value, card: Value) -> impl Fn(&Call) -> Value {
    move |call| match call.id {
        2 => party(owner),
        3 => wallet.clone(),
        _ => card.clone(),
    }
}

/// How the registry refuses a number that no agent has.
fn nobody(number: u64) -> Value {
    error(
        3,
        "execution reverted",
        Some(&format!("0x7e273289{number:064x}")),
    )
}

#[test]
fn the_wallet_of_an_agent_is_the_one_the_registry_has() {
    let card = "https://example.org/agent.json";
    let says = agent(OWNER, party(WALLET), text(card));
    let wallet = |address: &str| ask(AGENT_WALLET, &[("agent", "5000"), ("wallet", address)]);
    let answer = same(&wallet(WALLET), &says);
    assert_eq!(
        answer,
        json!({
            "state": "final", "match": "wallet", "block": 198, "agent": "5000",
            "owner": format!("0x{OWNER}"), "wallet": format!("0x{WALLET}"), "card": card,
            "sources": OPERATORS,
        })
    );
    // Its owner is not its wallet, and a stranger is neither.
    for address in [OWNER, OTHER] {
        assert_eq!(same(&wallet(address), &says)["match"], "other_wallet");
    }
    // Cleared when the agent changed hands: no address is the right one.
    let cleared = same(&wallet(OWNER), &agent(OWNER, word(0), text("")));
    assert_eq!(
        (&cleared["match"], &cleared["wallet"], &cleared["card"]),
        (&json!("no_wallet"), &Value::Null, &Value::Null)
    );
    // Asked without an address, nothing is compared.
    let look = same(&ask(AGENT, &[("agent", "5000")]), &says);
    assert_eq!(
        (&look["state"], &look["match"]),
        (&json!("final"), &Value::Null)
    );
}

#[test]
fn a_number_no_agent_has_is_told_from_an_operator_that_does_not_answer() {
    let ask_ = ask(AGENT_WALLET, &[("agent", "7"), ("wallet", WALLET)]);
    let says = |refusal: Value| {
        move |call: &Call| match call.id {
            3 => word(0),
            _ => refusal.clone(),
        }
    };
    let answer = same(&ask_, &says(nobody(7)));
    assert_eq!(
        (&answer["state"], &answer["match"], &answer["owner"]),
        (&json!("final"), &json!("no_agent"), &Value::Null)
    );
    // Refused in other words, for another number, or by the operator itself: no answer, and no "no".
    for refusal in [
        nobody(8),
        error(3, "execution reverted", Some("0x7e273289")),
        error(-32000, "execution reverted", None),
        error(-32005, "limit exceeded", None),
    ] {
        let answer = same(&ask_, &says(refusal.clone()));
        assert_eq!(answer["why"], "no_answer", "{refusal}");
    }
    let there = agent(OWNER, party(WALLET), text(""));
    let answer = both(&ask_, &there, &says(nobody(7)));
    assert_eq!(
        (&answer["state"], &answer["differ"]),
        (&json!("sources_differ"), &json!(["agent"]))
    );
    // An owner that is no address is not read at all.
    let odd = |call: &Call| match call.id {
        2 => json!(format!("0x{}", "f".repeat(64))),
        _ => word(0),
    };
    assert_eq!(told(&ask_, &odd), Err(Unreadable::Field));
}

#[test]
fn the_operators_hear_the_number_and_never_the_expected_wallet() {
    let ask_ = ask(AGENT_WALLET, &[("agent", "5000"), ("wallet", WALLET)]);
    let earlier = |finalized| Facts {
        finalized: Some(finalized),
        ..Facts::default()
    };
    let calls = read::calls(&ask_, 1, &[earlier(200), earlier(198)]).expect("asked");
    let number = format!("{:064x}", 5000);
    for (call, what) in calls[1..].iter().zip(["6352211e", "00339509", "c87b56dd"]) {
        assert_eq!(call.method, "eth_call");
        assert_eq!(
            call.params,
            json!([{"to": REGISTRY, "data": format!("0x{what}{number}")}, "0xc6"])
        );
    }
    let sent = String::from_utf8(read::body(&calls)).expect("text");
    assert!(!sent.contains(WALLET));
    assert_eq!(read::calls(&ask_, 1, &[earlier(200)]), None);
    // The same without an address asks the very same.
    assert_eq!(
        read::calls(
            &ask(AGENT, &[("agent", "5000")]),
            1,
            &[earlier(200), earlier(198)]
        ),
        Some(calls)
    );
    for bad in ["", "-1", "0x1388", "05", "1.0"] {
        let args = Map::from_iter([("agent".to_string(), json!(bad))]);
        assert_eq!(Ask::parse(AGENT, &args), Err(Refused::BadArg), "{bad:?}");
    }
}
