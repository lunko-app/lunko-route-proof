//! Real answers of both operators, kept byte for byte: what they said on 23 December 2026 about public things.
//! One payment is here twice, first while its block was not final yet and then eight seconds later. Every
//! question has its yes and its no from the same answers; made up is only what somebody expected.

use lunko_bnb_payment::read::{self, Ask, Facts};
use lunko_bnb_payment::verdict::verdict;
use lunko_bnb_payment::{AGENT_WALLET, COIN, OPERATORS, TOKEN_TRANSFER};
use serde_json::{json, Map, Value};

const PAYMENT: &str = "bc77019fe61b141eeb6d8e0022c0c53e60792c21757b4b44dbcb90fe5dd611ce";
const PAID_TO: &str = "d0c8bf04e1b6e3c8a663205116bb5eade3639aa4";
const PAID: &str = "308344653906392357680";
const USDT: &str = "55d398326f99059ff775485246999027b3197955";
const USDC: &str = "8ac76a51cc950d9822d68b83fe1ad97b32cd580d";
const NAMESAKE: &str = "694747f292c81f43b5198c97033a61c839b25bcc";
const WALLET_OF_5000: &str = "bf0e0e7afde9b7f42f5d93d3aebde53af14bba70";
const OWNER_OF_2: &str = "6446ad9821021eeb9f85b8a18b0153d58166d161";

/// The verdict on a question from the answers kept under `names`, one name for each step to the network.
fn from(names: &[&str], action: &str, args: &[(&str, &str)]) -> Value {
    let args: Map<String, Value> = args
        .iter()
        .map(|(name, value)| ((*name).to_string(), json!(value)))
        .collect();
    let ask = Ask::parse(action, &args).expect("the arguments are taken");
    assert_eq!(ask.network_steps() as usize, names.len());
    let mut sources = OPERATORS.map(|operator| (operator, Vec::<Facts>::new()));
    for (step, name) in (0..).zip(names) {
        let earlier: Vec<Facts> = sources
            .iter()
            .filter_map(|(_, facts)| facts.last().cloned())
            .collect();
        let calls = read::calls(&ask, step, &earlier).expect("the step is asked");
        for ((_, facts), who) in sources.iter_mut().zip(["bnbchain", "publicnode"]) {
            let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/recorded");
            let body = std::fs::read(format!("{folder}/{name}-{who}.json")).expect("it is kept");
            facts.push(read::read(&ask, step, &calls, &body).expect("the answer is read"));
        }
    }
    verdict(&ask, &sources)
}

fn payment(moment: &str, to: &str, amount: &str, token: &str) -> Value {
    let args = [
        ("tx", PAYMENT),
        ("to", to),
        ("amount", amount),
        ("token", token),
    ];
    from(&[moment], TOKEN_TRANSFER, &args)
}

#[test]
fn the_same_payment_is_not_final_and_then_it_is() {
    let early = payment("not-final", PAID_TO, PAID, USDT);
    assert_eq!(
        (&early["state"], &early["match"]),
        (&json!("executed"), &json!("arrived"))
    );
    assert!(early["block"].as_u64() > early["finalized"].as_u64());
    let late = payment("final", PAID_TO, PAID, USDT);
    assert_eq!(
        (&late["state"], &late["match"]),
        (&json!("final"), &json!("arrived"))
    );
    assert!(late["block"].as_u64() <= late["finalized"].as_u64());
    assert_eq!(early["block"], late["block"]);
    assert_eq!(early["transfers"], late["transfers"]);
}

#[test]
fn a_real_payment_is_not_the_one_somebody_else_expected() {
    for (to, amount, token, is) in [
        (PAID_TO, "308344653906392357681", USDT, "other_amount"),
        (OWNER_OF_2, PAID, USDT, "other_address"),
        (PAID_TO, PAID, USDC, "other_coin"),
    ] {
        let said = payment("final", to, amount, token);
        assert_eq!(
            (&said["state"], &said["match"]),
            (&json!("final"), &json!(is))
        );
    }
}

#[test]
fn two_coins_say_the_same_of_themselves_and_only_one_is_it() {
    let coin = |name: &str, contract| {
        let names = [format!("{name}-0"), format!("{name}-1")];
        from(&[&names[0], &names[1]], COIN, &[("contract", contract)])
    };
    let (real, other) = (coin("usdt", USDT), coin("namesake", NAMESAKE));
    for said in [&real, &other] {
        assert_eq!(said["symbol"], "USDT");
        assert_eq!(said["name"], "Tether USD");
        assert_eq!(said["decimals"], 18);
    }
    assert_eq!(real["match"], "listed");
    assert_eq!(other["match"], "namesake");
}

#[test]
fn the_registry_says_which_wallet_an_agent_has() {
    for (name, agent, wallet, is) in [
        ("agent-5000", "5000", WALLET_OF_5000, "wallet"),
        ("agent-5000", "5000", OWNER_OF_2, "other_wallet"),
        ("agent-2", "2", OWNER_OF_2, "no_wallet"),
        ("agent-none", "9999999999", OWNER_OF_2, "no_agent"),
    ] {
        let names = [format!("{name}-0"), format!("{name}-1")];
        let args = [("agent", agent), ("wallet", wallet)];
        let said = from(&[&names[0], &names[1]], AGENT_WALLET, &args);
        assert_eq!(
            (&said["state"], &said["match"]),
            (&json!("final"), &json!(is)),
            "{name}"
        );
    }
    let nobody = from(
        &["agent-2-0", "agent-2-1"],
        AGENT_WALLET,
        &[("agent", "2"), ("wallet", OWNER_OF_2)],
    );
    assert_eq!(nobody["owner"], format!("0x{OWNER_OF_2}"));
    assert_eq!(nobody["wallet"], Value::Null);
}
