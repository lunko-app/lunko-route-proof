//! A stand-in for `lunko-nym` in this program's own tests: it speaks the same lines over the same pipes and
//! answers from the made-up operation below, without any network. Its file name says how it behaves, because
//! the program that starts it gives it neither arguments nor an environment:
//!
//! - `stand-in` answers as both operators would;
//! - `stand-in-down` never gets its tunnel up;
//! - `stand-in-dies` ends when it is asked to bring the tunnel up;
//! - `stand-in-lost` ends when it is asked the first thing through the tunnel;
//! - `stand-in-differs` lets the second operator name another amount;
//! - `stand-in-silent` lets the second operator answer nothing.

use std::io::{self, BufRead, Write};

use lunko_nym::client::base64;
use lunko_nym::protocol::{self, Answer, Ask, Fetch, Nodes, Sent, Why};
use serde_json::{json, Value};

/// The number of an agent that is not in the registry; every other one is.
const NOBODY: u64 = 404;

fn text(text: &str) -> Value {
    let digits: String = text.bytes().map(|byte| format!("{byte:02x}")).collect();
    json!(format!("0x{:064x}{:064x}{digits:0<64}", 32, text.len()))
}

fn party(digit: &str) -> Value {
    json!(format!("0x{}{}", "0".repeat(24), digit.repeat(40)))
}

/// A coin that calls itself USDT, whatever its address; an agent with an owner, a wallet and a card; and
/// five of every coin.
fn said(data: &str) -> Result<Value, Value> {
    let number = format!("{NOBODY:064x}");
    let nobody = data.ends_with(&number);
    match data.get(..10).unwrap_or_default() {
        "0x95d89b41" => Ok(text("USDT")),
        "0x06fdde03" => Ok(text("Tether USD")),
        "0x313ce567" => Ok(json!(format!("0x{:064x}", 18))),
        "0x00339509" if nobody => Ok(json!(format!("0x{:064x}", 0))),
        "0x6352211e" | "0xc87b56dd" if nobody => {
            let data = format!("0x7e273289{number}");
            Err(json!({"code": 3, "message": "execution reverted", "data": data}))
        }
        "0x6352211e" => Ok(party("1")),
        "0x00339509" => Ok(party("2")),
        "0xc87b56dd" => Ok(text("https://example.org/agent.json")),
        _ => Ok(json!(format!("0x{:064x}", 5))),
    }
}

/// One BNB from one address to another, in block 100 of 105 final ones.
fn result(call: &Value, units: &str) -> Result<Value, Value> {
    if call["method"] == "eth_call" {
        return said(call["params"][0]["data"].as_str().unwrap_or_default());
    }
    let hash = &call["params"][0];
    Ok(match call["method"].as_str() {
        Some("eth_chainId") => json!("0x38"),
        Some("eth_getBlockByNumber") => json!({"number": "0x69"}),
        Some("eth_getTransactionByHash") => json!({
            "hash": hash, "from": format!("0x{}", "1".repeat(40)), "to": format!("0x{}", "2".repeat(40)),
            "value": units, "input": "0x", "gasPrice": "0x3b9aca00",
        }),
        Some("eth_getTransactionReceipt") => json!({
            "transactionHash": hash, "blockNumber": "0x64", "status": "0x1", "gasUsed": "0x5208",
            "effectiveGasPrice": "0x3b9aca00", "logs": [],
        }),
        _ => json!("0xde0b6b3a7640000"),
    })
}

fn nodes() -> Option<Nodes> {
    Some(Nodes {
        entry: "EntryGatewayOfTheStandIn".into(),
        exit: "ExitOfTheStandIn".into(),
    })
}

fn respond(fetch: &Fetch, how: &str) -> Answer {
    let second = fetch.url.contains("publicnode");
    if second && how == "silent" {
        return Answer::Failed {
            id: fetch.id.clone(),
            why: Why::TimedOut,
            sent: Sent::Unknown,
        };
    }
    let units = if second && how == "differs" {
        "0x1"
    } else {
        "0xde0b6b3a7640000"
    };
    let asked = fetch.body.as_deref().and_then(base64::decode);
    let calls: Vec<Value> = asked
        .and_then(|body| serde_json::from_slice(&body).ok())
        .unwrap_or_default();
    let answers: Vec<Value> = calls
        .iter()
        .map(|call| match result(call, units) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": call["id"], "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": call["id"], "error": error}),
        })
        .collect();
    Answer::Response {
        id: fetch.id.clone(),
        status: 200,
        headers: vec![("content-type".into(), "application/json".into())],
        body: base64::encode(Value::Array(answers).to_string().as_bytes()),
        ms: 1,
        nodes: nodes(),
    }
}

fn main() {
    let me = std::env::current_exe().unwrap_or_default();
    let me = me
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let how = me.strip_prefix("stand-in-").unwrap_or_default();
    for line in io::stdin().lock().lines() {
        let Ok(ask) = line
            .map_err(|_| ())
            .and_then(|line| protocol::ask(&line).map_err(|_| ()))
        else {
            eprintln!("asked: something it does not take");
            continue;
        };
        let answer = match &ask {
            Ask::Open => {
                eprintln!("asked: open");
                match how {
                    "dies" => return,
                    "down" => Answer::NotOpened {
                        why: Why::NymUnreachable,
                        tries: 3,
                    },
                    _ => Answer::Opened {
                        ms: 5,
                        tries: 1,
                        nodes: nodes(),
                    },
                }
            }
            Ask::Fetch(fetch) => {
                eprintln!("asked: {} of {}", fetch.id, fetch.url);
                if how == "lost" {
                    return;
                }
                respond(fetch, how)
            }
            _ => {
                eprintln!("asked: close");
                Answer::Closed
            }
        };
        println!("{}", protocol::line(&answer));
        let _ = io::stdout().flush();
        if answer == Answer::Closed {
            return;
        }
    }
}
