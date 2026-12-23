//! The control transfers of the check: an ordinary transfer, a token, a failed one, another amount,
//! another address, one still pending, one with several events, an unknown token, and the two sources
//! differing; with them executed against final, an unknown operation, the wrong chain, a source that
//! gives no answer, answers that cannot be read, and a balance.
//!
//! SYNTHETIC ANSWERS. Every operator answer in this file is made up by hand: written in the chain's
//! own JSON-RPC form, it goes through the same calls, reading and verdict as a real one, but no line of
//! it came from the network. The real answers, through Nym from both operators, are what `lunko-check`
//! reads. Some states exist here only: an operation still pending and two sources
//! that differ cannot be found on the network on demand, nor can a wrong chain or a silent source.

use lunko_bnb_payment::read::{self, Ask, Call, Facts, Refused, Unreadable, TRANSFER};
use lunko_bnb_payment::verdict::verdict;
use lunko_bnb_payment::{BALANCE, BNB_TRANSFER, CHECK, OPERATORS, TOKEN_TRANSFER};
use serde_json::{json, Map, Value};

const TX: &str = "5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
const OTHER_TX: &str = "5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22061";
const ALICE: &str = "1111111111111111111111111111111111111111";
const BOB: &str = "2222222222222222222222222222222222222222";
const CAROL: &str = "3333333333333333333333333333333333333333";
const ROUTER: &str = "4444444444444444444444444444444444444444";
const USDT: &str = "55d398326f99059ff775485246999027b3197955";
const USDC: &str = "8ac76a51cc950d9822d68b83fe1ad97b32cd580d";
/// A token not on the list, whatever it calls itself.
const FAKE: &str = "9999999999999999999999999999999999999999";
const ONE_BNB: &str = "1000000000000000000";
/// 21 000 gas at 1 gwei.
const FEE: &str = "21000000000000";

fn args(pairs: &[(&str, &str)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), json!(value)))
        .collect()
}

fn ask(action: &str, pairs: &[(&str, &str)]) -> Ask {
    Ask::parse(action, &args(pairs)).expect("the arguments are taken")
}

fn hex(decimal: &str) -> String {
    let value: u128 = decimal.parse().unwrap();
    format!("0x{value:x}")
}

fn topic(address: &str) -> String {
    format!("0x{}{address}", "0".repeat(24))
}

/// What one operator knows about the operation.
#[derive(Clone)]
struct Node {
    chain: Value,
    finalized: u64,
    tx: Value,
    receipt: Value,
}

impl Node {
    fn new(tx: Value, receipt: Value, finalized: u64) -> Node {
        Node {
            chain: json!("0x38"),
            finalized,
            tx,
            receipt,
        }
    }
}

fn tx(from: &str, to: Option<&str>, units: &str, input: &str) -> Value {
    json!({
        "hash": format!("0x{TX}"),
        "blockHash": format!("0x{}", "ab".repeat(32)),
        "blockNumber": "0x64",
        "from": format!("0x{from}"),
        "to": to.map(|to| format!("0x{to}")),
        "value": hex(units),
        "input": input,
        "gas": "0x5208",
        "gasPrice": "0x3b9aca00",
        "nonce": "0x7",
        "type": "0x0",
    })
}

fn receipt(block: u64, status: &str, logs: Vec<Value>) -> Value {
    json!({
        "transactionHash": format!("0x{TX}"),
        "blockNumber": format!("0x{block:x}"),
        "status": status,
        "gasUsed": "0x5208",
        "cumulativeGasUsed": "0x10000",
        "effectiveGasPrice": "0x3b9aca00",
        "logs": logs,
    })
}

fn transfer_log(index: u64, contract: &str, from: &str, to: &str, units: &str) -> Value {
    let units: u128 = units.parse().unwrap();
    json!({
        "address": format!("0x{contract}"),
        "topics": [TRANSFER, topic(from), topic(to)],
        "data": format!("0x{units:064x}"),
        "logIndex": format!("0x{index:x}"),
        "transactionHash": format!("0x{TX}"),
        "removed": false,
    })
}

/// A batch answer to `calls`, last call first: an operator may answer a batch in any order.
fn batch(calls: &[Call], answer: impl Fn(&Call) -> Value) -> Vec<u8> {
    let items: Vec<Value> = calls
        .iter()
        .rev()
        .map(|call| json!({"jsonrpc": "2.0", "id": call.id, "result": answer(call)}))
        .collect();
    Value::Array(items).to_string().into_bytes()
}

fn reply(node: &Node, call: &Call) -> Value {
    match call.method {
        "eth_chainId" => node.chain.clone(),
        "eth_getBlockByNumber" => {
            json!({"number": format!("0x{:x}", node.finalized), "hash": format!("0x{}", "cd".repeat(32))})
        }
        "eth_getTransactionByHash" => node.tx.clone(),
        "eth_getTransactionReceipt" => node.receipt.clone(),
        other => panic!("not asked here: {other}"),
    }
}

fn facts(ask: &Ask, node: &Node) -> Facts {
    let calls = read::calls(ask, 0, &[]).unwrap();
    read::read(ask, 0, &calls, &batch(&calls, |call| reply(node, call)))
        .expect("the answer is read")
}

fn both(ask: &Ask, first: &Node, second: &Node) -> Value {
    verdict(
        ask,
        &[
            (OPERATORS[0], vec![facts(ask, first)]),
            (OPERATORS[1], vec![facts(ask, second)]),
        ],
    )
}

fn same(ask: &Ask, node: &Node) -> Value {
    both(ask, node, node)
}

fn check() -> Ask {
    ask(CHECK, &[("tx", TX)])
}

fn bnb(to: &str, amount: &str) -> Ask {
    ask(BNB_TRANSFER, &[("tx", TX), ("to", to), ("amount", amount)])
}

fn token(to: &str, coin: &str, amount: &str) -> Ask {
    ask(
        TOKEN_TRANSFER,
        &[("tx", TX), ("to", to), ("token", coin), ("amount", amount)],
    )
}

#[test]
fn an_ordinary_transfer_of_bnb_arrived_and_is_final() {
    let node = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    let answer = same(&check(), &node);
    assert_eq!(answer["state"], "final");
    assert_eq!(answer["fee"], FEE);
    assert_eq!(answer["calls"], false);
    assert_eq!(
        answer["transfers"],
        json!([{
            "id": "native",
            "coin": {"symbol": "BNB", "decimals": 18, "contract": null},
            "from": format!("0x{ALICE}"),
            "to": format!("0x{BOB}"),
            "units": ONE_BNB,
        }])
    );
    assert_eq!(answer["sources"], json!(OPERATORS));
    assert_eq!(same(&bnb(BOB, ONE_BNB), &node)["match"], "arrived");
}

#[test]
fn a_token_transfer_arrived() {
    let logs = vec![transfer_log(3, USDT, ALICE, BOB, "25000000000000000000")];
    let call = format!(
        "0xa9059cbb{}{:064x}",
        topic(BOB).trim_start_matches("0x"),
        25u128 * 10u128.pow(18)
    );
    let node = Node::new(
        tx(ALICE, Some(USDT), "0", &call),
        receipt(100, "0x1", logs),
        101,
    );
    let answer = same(&check(), &node);
    assert_eq!(answer["state"], "final");
    assert_eq!(answer["calls"], true);
    assert_eq!(
        answer["transfers"],
        json!([{
            "id": "log-3",
            "coin": {"symbol": "USDT", "decimals": 18, "contract": format!("0x{USDT}")},
            "from": format!("0x{ALICE}"),
            "to": format!("0x{BOB}"),
            "units": "25000000000000000000",
        }])
    );
    assert_eq!(
        same(&token(BOB, USDT, "25000000000000000000"), &node)["match"],
        "arrived"
    );
}

#[test]
fn a_failed_operation_shows_its_fee_and_no_transfer() {
    let node = Node::new(
        tx(ALICE, Some(USDT), "0", "0xa9059cbb"),
        receipt(100, "0x0", vec![]),
        105,
    );
    let answer = same(&check(), &node);
    assert_eq!(answer["state"], "failed");
    assert_eq!(answer["fee"], FEE);
    assert_eq!(answer.get("transfers"), None);
    let answer = same(&token(BOB, USDT, "1"), &node);
    assert_eq!(
        (answer["state"].as_str(), answer.get("match")),
        (Some("failed"), None)
    );
}

#[test]
fn another_amount_is_not_an_arrival() {
    let node = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    assert_eq!(
        same(&bnb(BOB, "2000000000000000000"), &node)["match"],
        "other_amount"
    );
    let logs = vec![transfer_log(0, USDT, ALICE, BOB, "5")];
    let node = Node::new(
        tx(ALICE, Some(USDT), "0", "0xa9059cbb"),
        receipt(100, "0x1", logs),
        105,
    );
    assert_eq!(same(&token(BOB, USDT, "6"), &node)["match"], "other_amount");
}

#[test]
fn another_address_is_not_an_arrival() {
    let node = Node::new(
        tx(ALICE, Some(CAROL), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    assert_eq!(same(&bnb(BOB, ONE_BNB), &node)["match"], "other_address");
    let logs = vec![transfer_log(0, USDT, ALICE, CAROL, "5")];
    let node = Node::new(
        tx(ALICE, Some(USDT), "0", "0xa9059cbb"),
        receipt(100, "0x1", logs),
        105,
    );
    assert_eq!(
        same(&token(BOB, USDT, "5"), &node)["match"],
        "other_address"
    );
}

/// Synthetic only: the network gives no pending operation on demand.
#[test]
fn an_operation_waiting_to_be_executed_is_pending() {
    let node = Node::new(tx(ALICE, Some(BOB), ONE_BNB, "0x"), Value::Null, 105);
    let answer = same(&bnb(BOB, ONE_BNB), &node);
    assert_eq!(answer["state"], "pending");
    assert_eq!(answer.get("match"), None);
}

/// Synthetic only: through the mixnet a fresh operation is final before its answer arrives.
#[test]
fn executed_is_not_final_until_both_operators_finalized_its_block() {
    let first = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        101,
    );
    let mut second = first.clone();
    second.finalized = 99;
    let answer = both(&bnb(BOB, ONE_BNB), &first, &second);
    assert_eq!(
        (answer["state"].as_str(), answer["finalized"].as_u64()),
        (Some("executed"), Some(99))
    );
    assert_eq!(answer["match"], "arrived");
    second.finalized = 100;
    assert_eq!(both(&bnb(BOB, ONE_BNB), &first, &second)["state"], "final");
}

#[test]
fn every_transfer_of_an_operation_with_several_events_is_shown_and_none_is_summed() {
    let mut collectible = transfer_log(8, CAROL, ALICE, BOB, "1");
    collectible["topics"]
        .as_array_mut()
        .unwrap()
        .push(json!(topic(CAROL)));
    collectible["data"] = json!("0x");
    let logs = vec![
        transfer_log(2, USDT, ROUTER, BOB, "5"),
        transfer_log(4, USDC, ROUTER, CAROL, "7"),
        transfer_log(6, FAKE, ROUTER, BOB, "9"),
        collectible,
    ];
    let node = Node::new(
        tx(ALICE, Some(ROUTER), "3", "0x12345678"),
        receipt(100, "0x1", logs.clone()),
        105,
    );
    let answer = same(&check(), &node);
    let ids: Vec<&str> = answer["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["native", "log-2", "log-4", "log-6"]);
    assert_eq!(answer["odd"], 1);
    assert_eq!(same(&token(BOB, USDT, "5"), &node)["match"], "arrived");
    assert_eq!(same(&token(CAROL, USDC, "7"), &node)["match"], "arrived");
    // Two transfers of one coin to one address: neither is picked and they are not added up.
    let mut twice = logs;
    twice.push(transfer_log(10, USDT, ROUTER, BOB, "5"));
    let node = Node::new(
        tx(ALICE, Some(ROUTER), "0", "0x12345678"),
        receipt(100, "0x1", twice),
        105,
    );
    assert_eq!(same(&token(BOB, USDT, "5"), &node)["match"], "several");
    assert_eq!(same(&token(BOB, USDT, "10"), &node)["match"], "several");
}

#[test]
fn an_unknown_token_is_shown_by_its_contract_and_never_checked_by_name() {
    let logs = vec![transfer_log(1, FAKE, ALICE, BOB, "25000000000000000000")];
    let node = Node::new(
        tx(ALICE, Some(FAKE), "0", "0xa9059cbb"),
        receipt(100, "0x1", logs),
        105,
    );
    let answer = same(&check(), &node);
    assert_eq!(
        answer["transfers"][0]["coin"],
        json!({"contract": format!("0x{FAKE}")})
    );
    // Asked for USDT, the operation moved another coin.
    assert_eq!(
        same(&token(BOB, USDT, "25000000000000000000"), &node)["match"],
        "other_coin"
    );
    // A coin that is not on the list is refused before anything is asked.
    let refused = Ask::parse(
        TOKEN_TRANSFER,
        &args(&[("tx", TX), ("to", BOB), ("token", FAKE), ("amount", "1")]),
    );
    assert_eq!(refused, Err(Refused::NotListed));
}

/// Synthetic only: two honest operators do not differ on demand.
#[test]
fn sources_that_differ_never_make_an_arrival() {
    let first = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    let mut failed = first.clone();
    failed.receipt = receipt(100, "0x0", vec![]);
    let answer = both(&bnb(BOB, ONE_BNB), &first, &failed);
    assert_eq!(
        (answer["state"].as_str(), answer.get("match")),
        (Some("sources_differ"), None)
    );
    assert_eq!(answer["differ"], json!(["receipt"]));
    let mut unseen = first.clone();
    unseen.tx = Value::Null;
    unseen.receipt = Value::Null;
    assert_eq!(
        both(&check(), &first, &unseen)["differ"],
        json!(["tx", "receipt"])
    );
    let logs = |units| vec![transfer_log(0, USDT, ALICE, BOB, units)];
    let first = Node::new(
        tx(ALICE, Some(USDT), "0", "0xa9059cbb"),
        receipt(100, "0x1", logs("5")),
        105,
    );
    let mut other = first.clone();
    other.receipt = receipt(100, "0x1", logs("6"));
    assert_eq!(
        both(&token(BOB, USDT, "5"), &first, &other)["state"],
        "sources_differ"
    );
}

#[test]
fn bnb_moved_inside_a_contract_call_is_not_guessed() {
    let node = Node::new(
        tx(ALICE, Some(ROUTER), "0", "0x12345678"),
        receipt(100, "0x1", vec![]),
        105,
    );
    assert_eq!(same(&bnb(BOB, ONE_BNB), &node)["match"], "too_complex");
    // What the call does show still counts.
    let node = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x1234"),
        receipt(100, "0x1", vec![]),
        105,
    );
    assert_eq!(same(&bnb(BOB, ONE_BNB), &node)["match"], "arrived");
}

#[test]
fn an_unknown_operation_the_wrong_chain_and_a_silent_source_give_no_data() {
    let unknown = Node::new(Value::Null, Value::Null, 105);
    let answer = same(&check(), &unknown);
    assert_eq!(
        (answer["state"].as_str(), answer["why"].as_str()),
        (Some("no_data"), Some("unknown_tx"))
    );
    let mut testnet = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    testnet.chain = json!("0x61");
    let good = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    assert_eq!(both(&check(), &good, &testnet)["why"], "wrong_chain");
    // A source that knows the operation and answered the receipt with an error: how it ended is not told.
    let ask = bnb(BOB, ONE_BNB);
    let calls = read::calls(&ask, 0, &[]).unwrap();
    let items: Vec<Value> = calls
        .iter()
        .map(|call| match call.method {
            "eth_getTransactionReceipt" => json!({"jsonrpc": "2.0", "id": call.id, "error": {"code": -32000, "message": "busy"}}),
            _ => json!({"jsonrpc": "2.0", "id": call.id, "result": reply(&good, call)}),
        })
        .collect();
    let silent = read::read(&ask, 0, &calls, Value::Array(items).to_string().as_bytes()).unwrap();
    for sources in [
        [facts(&ask, &good), silent.clone()],
        [silent.clone(), facts(&ask, &good)],
    ] {
        let [first, second] = sources;
        let answer = verdict(
            &ask,
            &[(OPERATORS[0], vec![first]), (OPERATORS[1], vec![second])],
        );
        assert_eq!(
            (answer["state"].as_str(), answer["why"].as_str()),
            (Some("no_data"), Some("no_receipt"))
        );
    }
    let both = [
        (OPERATORS[0], vec![silent.clone()]),
        (OPERATORS[1], vec![silent]),
    ];
    assert_eq!(verdict(&ask, &both)["why"], "no_answer");
    // A source that gave no answer at all.
    let answer = verdict(
        &ask,
        &[
            (OPERATORS[0], vec![facts(&ask, &good)]),
            (OPERATORS[1], vec![]),
        ],
    );
    assert_eq!(answer["why"], "no_answer");
}

#[test]
fn an_operation_one_operator_does_not_know_and_the_other_will_not_speak_of_is_not_shown() {
    // The public node refuses to look for what it does not hold; the other says null.
    let ask = bnb(BOB, ONE_BNB);
    let calls = read::calls(&ask, 0, &[]).unwrap();
    let unknown = Node::new(Value::Null, Value::Null, 105);
    let refusing = |finalized: bool| {
        let items: Vec<Value> = calls
            .iter()
            .map(|call| match call.method {
                "eth_chainId" => json!({"jsonrpc": "2.0", "id": call.id, "result": "0x38"}),
                "eth_getBlockByNumber" if finalized => {
                    json!({"jsonrpc": "2.0", "id": call.id, "result": reply(&unknown, call)})
                }
                _ => json!({"jsonrpc": "2.0", "id": call.id, "error": {"code": -32602, "message": "no"}}),
            })
            .collect();
        read::read(&ask, 0, &calls, Value::Array(items).to_string().as_bytes()).unwrap()
    };
    let why = |first: Facts, second: Facts| {
        let answer = verdict(
            &ask,
            &[(OPERATORS[0], vec![first]), (OPERATORS[1], vec![second])],
        );
        assert_eq!(answer["state"], "no_data");
        answer["why"].as_str().map(String::from)
    };
    let not_shown = Some("not_shown".to_string());
    assert_eq!(why(facts(&ask, &unknown), refusing(true)), not_shown);
    assert_eq!(why(refusing(true), facts(&ask, &unknown)), not_shown);
    // An operator that answers nothing else either has not spoken of this operation at all.
    let no_answer = Some("no_answer".to_string());
    assert_eq!(why(facts(&ask, &unknown), refusing(false)), no_answer);
    assert_eq!(why(refusing(true), refusing(true)), no_answer);
}

#[test]
fn an_answer_that_is_not_exactly_the_asked_calls_is_not_read() {
    let ask = check();
    let calls = read::calls(&ask, 0, &[]).unwrap();
    let node = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    let good: Vec<Value> = calls
        .iter()
        .map(|call| json!({"jsonrpc": "2.0", "id": call.id, "result": reply(&node, call)}))
        .collect();
    let read = |items: &[Value]| {
        read::read(
            &ask,
            0,
            &calls,
            Value::Array(items.to_vec()).to_string().as_bytes(),
        )
    };
    assert!(read(&good).is_ok());
    assert_eq!(read(&good[1..]), Err(Unreadable::Calls));
    let mut twice = good.clone();
    twice.push(good[0].clone());
    assert_eq!(read(&twice), Err(Unreadable::Calls));
    let mut stranger = good.clone();
    stranger.push(json!({"jsonrpc": "2.0", "id": 99, "result": "0x1"}));
    assert_eq!(read(&stranger), Err(Unreadable::Calls));
    // The receipt's answer under an id that was not asked. Taken as it is, it would leave the receipt
    // unanswered, and the operation would look pending.
    let swapped: Vec<Value> = good
        .iter()
        .map(|item| {
            let mut item = item.clone();
            if item["id"] == 4 {
                item["id"] = json!(99);
            }
            item
        })
        .collect();
    assert_eq!(read(&swapped), Err(Unreadable::Calls));
    assert_eq!(
        read::read(
            &ask,
            0,
            &calls,
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"0x38\"}"
        ),
        Err(Unreadable::NotBatch)
    );
    // An answer about another operation.
    let mut other = node.clone();
    other.tx["hash"] = json!(format!("0x{OTHER_TX}"));
    let items: Vec<Value> = calls
        .iter()
        .map(|call| json!({"jsonrpc": "2.0", "id": call.id, "result": reply(&other, call)}))
        .collect();
    assert_eq!(read(&items), Err(Unreadable::OtherTx));
    // A log taken back by the chain.
    let mut log = transfer_log(0, USDT, ALICE, BOB, "5");
    log["removed"] = json!(true);
    let taken_back = Node::new(node.tx.clone(), receipt(100, "0x1", vec![log]), 105);
    let items: Vec<Value> = calls
        .iter()
        .map(|call| json!({"jsonrpc": "2.0", "id": call.id, "result": reply(&taken_back, call)}))
        .collect();
    assert_eq!(read(&items), Err(Unreadable::Removed));
}

#[test]
fn arguments_are_taken_only_in_their_exact_form() {
    for bad in [
        args(&[("tx", &TX[1..])]),
        args(&[("tx", &TX.to_uppercase())]),
        args(&[("tx", &format!("0x{}", &TX[2..]))]),
        args(&[]),
    ] {
        assert_eq!(Ask::parse(CHECK, &bad), Err(Refused::BadArg));
    }
    let amount = |amount: &str| {
        Ask::parse(
            BNB_TRANSFER,
            &args(&[("tx", TX), ("to", BOB), ("amount", amount)]),
        )
    };
    assert!(amount("0").is_ok());
    for bad in ["", "01", "1.5", "-1", "1e18"] {
        assert_eq!(amount(bad), Err(Refused::BadArg), "{bad:?}");
    }
    assert_eq!(
        Ask::parse("transfer.send", &args(&[("tx", TX)])),
        Err(Refused::NoAction)
    );
}

#[test]
fn a_balance_is_read_at_the_same_final_block_from_both_operators() {
    let ask = ask(BALANCE, &[("address", BOB)]);
    let first_calls = read::calls(&ask, 0, &[]).unwrap();
    assert_eq!(
        first_calls
            .iter()
            .map(|call| call.method)
            .collect::<Vec<_>>(),
        ["eth_chainId", "eth_getBlockByNumber"]
    );
    let at = |finalized: u64| {
        let node = Node::new(Value::Null, Value::Null, finalized);
        read::read(
            &ask,
            0,
            &first_calls,
            &batch(&first_calls, |call| reply(&node, call)),
        )
        .unwrap()
    };
    let earlier = [at(200), at(198)];
    let second_calls = read::calls(&ask, 1, &earlier).unwrap();
    assert_eq!(second_calls[1].params, json!([format!("0x{BOB}"), "0xc6"]));
    assert_eq!(
        second_calls[2].params,
        json!([{"to": format!("0x{USDT}"), "data": format!("0x70a08231{}", topic(BOB).trim_start_matches("0x"))}, "0xc6"])
    );
    assert_eq!(second_calls[3].params[0]["to"], format!("0x{USDC}"));
    let holds = |usdt: u128| {
        let body = batch(&second_calls, |call| match call.id {
            1 => json!("0x38"),
            2 => json!("0xde0b6b3a7640000"),
            3 => json!(format!("0x{usdt:064x}")),
            _ => json!(format!("0x{:064x}", 0)),
        });
        read::read(&ask, 1, &second_calls, &body).unwrap()
    };
    let answer = verdict(
        &ask,
        &[
            (OPERATORS[0], vec![earlier[0].clone(), holds(5)]),
            (OPERATORS[1], vec![earlier[1].clone(), holds(5)]),
        ],
    );
    assert_eq!(
        (answer["state"].as_str(), answer["block"].as_u64()),
        (Some("final"), Some(198))
    );
    let units: Vec<&str> = answer["balances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["units"].as_str().unwrap())
        .collect();
    assert_eq!(units, [ONE_BNB, "5", "0"]);
    let answer = verdict(
        &ask,
        &[
            (OPERATORS[0], vec![earlier[0].clone(), holds(5)]),
            (OPERATORS[1], vec![earlier[1].clone(), holds(6)]),
        ],
    );
    assert_eq!(answer["state"], "sources_differ");
    // Without both finalized blocks there is no block to ask at.
    assert_eq!(read::calls(&ask, 1, &earlier[..1]), None);
    let unknown = Facts {
        chain: Some(56),
        ..Facts::default()
    };
    assert_eq!(read::calls(&ask, 1, &[earlier[0].clone(), unknown]), None);
}

#[test]
fn only_the_two_operators_are_two_sources() {
    let ask = bnb(BOB, ONE_BNB);
    let node = Node::new(
        tx(ALICE, Some(BOB), ONE_BNB, "0x"),
        receipt(100, "0x1", vec![]),
        105,
    );
    let read = facts(&ask, &node);
    let answer = |sources: &[(&str, Vec<Facts>)]| verdict(&ask, sources);
    let arrived = answer(&[
        (OPERATORS[0], vec![read.clone()]),
        (OPERATORS[1], vec![read.clone()]),
    ]);
    assert_eq!(
        (&arrived["state"], &arrived["match"]),
        (&json!("final"), &json!("arrived"))
    );
    // In the other order, the same.
    let swapped = answer(&[
        (OPERATORS[1], vec![read.clone()]),
        (OPERATORS[0], vec![read.clone()]),
    ]);
    assert_eq!(swapped["match"], "arrived");
    // One operator alone, one operator twice, an operator that is not one of the two, and a third
    // source: never "arrived".
    let no_answer = json!({"state": "no_data", "why": "no_answer"});
    for sources in [
        vec![(OPERATORS[0], vec![read.clone()])],
        vec![
            (OPERATORS[0], vec![read.clone()]),
            (OPERATORS[0], vec![read.clone()]),
        ],
        vec![
            (OPERATORS[0], vec![read.clone()]),
            ("rpc.example.org", vec![read.clone()]),
        ],
        vec![
            (OPERATORS[0], vec![read.clone()]),
            (OPERATORS[1], vec![read.clone()]),
            ("rpc.example.org", vec![read.clone()]),
        ],
    ] {
        let mut given = answer(&sources);
        given.as_object_mut().unwrap().remove("sources");
        assert_eq!(given, no_answer, "{sources:?}");
    }
}
