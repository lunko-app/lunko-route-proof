//! What the person reads: the text shown before the yes, and the verdict in words. The words only ever
//! repeat the verdict of `lunko-bnb-payment`; nothing is decided here. What a contract or the owner of an
//! agent wrote stands in quotes, with everything that cannot be seen spelt out.

use std::fmt::Write;

use lunko_bnb_payment::coins::BNB;
use lunko_bnb_payment::read::{self, Ask, Facts};
use lunko_bnb_payment::OPERATORS;
use lunko_nym::passport::{Reached, PARTIES};
use serde_json::Value;

use crate::question::{shown, Question};

/// How a question ended, and the code the program ends with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    NotYet,
    CannotSay,
}

impl Answer {
    pub fn code(self) -> u8 {
        match self {
            Answer::Yes => 0,
            Answer::No => 1,
            Answer::NotYet => 3,
            Answer::CannotSay => 4,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Answer::Yes => "YES",
            Answer::No => "NO",
            Answer::NotYet => "NOT YET",
            Answer::CannotSay => "CANNOT SAY",
        }
    }
}

/// Who runs an operator.
pub fn runs(operator: &str) -> &'static str {
    match operator {
        "bsc-dataseed.bnbchain.org" => "BNB Chain",
        "bsc-rpc.publicnode.com" => "PublicNode, run by Allnodes",
        _ => "",
    }
}

/// The very bytes each network step sends. The second step of a balance asks at a block nobody knows yet:
/// its number is written `<final block>` here and is the only thing that differs.
pub fn bodies(ask: &Ask) -> Vec<String> {
    let nothing_yet = Facts {
        finalized: Some(0),
        ..Facts::default()
    };
    let earlier = vec![nothing_yet; OPERATORS.len()];
    (0..ask.network_steps())
        .filter_map(|index| {
            let calls = read::calls(ask, index, &earlier)?;
            let body = String::from_utf8(read::body(&calls)).ok()?;
            Some(if index == 0 {
                body
            } else {
                body.replace("\"0x0\"", "\"<final block>\"")
            })
        })
        .collect()
}

/// The text before the yes: the question, every recipient, the exact words, what stays here, and who is on
/// the way.
pub fn before(question: &Question) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}\n", question.say());
    let _ = writeln!(
        out,
        "Nothing has been sent yet. With your yes this goes out, through the Nym mixnet only:\n"
    );
    match question.ask() {
        Some(ask) => {
            for operator in OPERATORS {
                let _ = writeln!(out, "  to {operator}  ({})", runs(operator));
            }
            let _ = writeln!(out, "\n  the same to each, word for word:");
            for body in bodies(ask) {
                let _ = writeln!(out, "  {body}");
            }
        }
        None => {
            let _ = writeln!(out, "  to {}  ({})", OPERATORS[0], runs(OPERATORS[0]));
            let _ = writeln!(
                out,
                "\n  questions about recent blocks and their operations, one after another, up to {} of them",
                crate::find::MAX_ASKS
            );
        }
    }
    let _ = writeln!(out, "\n  {}", learn(question));
    let _ = writeln!(
        out,
        "  They see the address of a Nym exit, not the address of this computer.\n\nOn the way:"
    );
    out.push_str(&parties());
    out
}

/// What the operators learn from the question, and what stays here.
fn learn(question: &Question) -> &'static str {
    match question {
        Question::Paid { .. } => {
            "They learn which operation you ask about. The amount and the address you expect stay on this\n  \
             computer: they are compared here."
        }
        Question::Look { .. } => "They learn which operation you ask about.",
        Question::Holds { .. } => "They learn which address you ask about.",
        Question::Coin { .. } => {
            "In words: which symbol, name and number of digits does this contract give itself?\n  \
             They learn which coin you ask about."
        }
        Question::Agent { ask } => match ask {
            Ask::Agent {
                wallet: Some(_), ..
            } => {
                "In words: who owns this agent, which wallet takes its payments, where is its card?\n  \
                 They learn which agent you ask about. The address you expect stays on this computer: it is\n  \
                 compared here."
            }
            _ => {
                "In words: who owns this agent, which wallet takes its payments, where is its card?\n  \
                 They learn which agent you ask about."
            }
        },
        Question::Find { .. } => "The questions name nothing of yours.",
    }
}

/// Everyone on the way besides the operators, and what each of them sees.
pub fn parties() -> String {
    let mut out = String::new();
    for party in PARTIES {
        let _ = writeln!(
            out,
            "  {} ({})\n      sees {}\n      never {}",
            party.who,
            match party.reached {
                Reached::Outside => "straight from this computer",
                Reached::Inside => "inside the mixnet",
            },
            party.sees,
            party.never
        );
    }
    out
}

/// The verdict in words: the answer, the sentence, and the lines under it.
pub fn after(question: &Question, verdict: &Value) -> (Answer, String) {
    let (answer, sentence) = said(question, verdict);
    let mut out = format!("{}. {sentence}\n", answer.word());
    if let Some(block) = verdict["block"].as_u64() {
        let finality = match verdict["state"].as_str() {
            Some("final") => ", final",
            Some("executed") => ", not final yet",
            _ => "",
        };
        let _ = write!(out, "  block {block}{finality}");
        if let Some(fee) = verdict["fee"].as_str() {
            let _ = write!(out, "; fee {} BNB", shown(fee, BNB.decimals));
        }
        out.push('\n');
    }
    let settled = matches!(verdict["state"].as_str(), Some("final" | "executed"));
    match question {
        Question::Paid { .. } | Question::Look { .. } if settled => moved(verdict, &mut out),
        Question::Coin { .. } if settled => named(verdict, &mut out),
        Question::Agent { .. } if settled => registered(verdict, &mut out),
        _ => {}
    }
    for coin in verdict["balances"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  {}", amount(&coin["coin"], coin["units"].as_str()));
    }
    let agreed = !matches!(
        verdict["state"].as_str(),
        Some("no_data" | "sources_differ")
    );
    if agreed {
        let _ = writeln!(out, "  Both operators say the same.");
    }
    (answer, out)
}

/// Every transfer both operators named, none of them summed or left out.
fn moved(verdict: &Value, out: &mut String) {
    let transfers = verdict["transfers"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if transfers.is_empty() {
        let _ = writeln!(out, "  no transfer that an event shows");
    }
    for transfer in transfers {
        let to = transfer["to"].as_str().unwrap_or("a new contract");
        let _ = writeln!(
            out,
            "  {} from {} to {to}",
            amount(&transfer["coin"], transfer["units"].as_str()),
            transfer["from"].as_str().unwrap_or("?")
        );
    }
    let nameless = transfers
        .iter()
        .map(|transfer| &transfer["coin"])
        .find(|coin| coin["symbol"].is_null());
    if let Some(contract) = nameless.and_then(|coin| coin["contract"].as_str()) {
        let _ = writeln!(
            out,
            "  What does that coin call itself? lunko-check coin {contract}"
        );
    }
    if let Some(odd @ 1..) = verdict["odd"].as_u64() {
        let _ = writeln!(
            out,
            "  {odd} more events that are not a plain transfer of a coin"
        );
    }
}

/// What a coin says of itself.
fn named(verdict: &Value, out: &mut String) {
    if verdict["match"] == "no_coin" {
        return;
    }
    let symbol = verdict["symbol"].as_str();
    let _ = write!(
        out,
        "  it calls itself {}",
        symbol.map_or("nothing".into(), quoted)
    );
    if let Some(name) = verdict["name"].as_str() {
        let _ = write!(out, ", {}", quoted(name));
    }
    if let Some(decimals) = verdict["decimals"].as_u64() {
        let _ = write!(out, ", with {decimals} digits after the dot");
    }
    out.push('\n');
    let odd: Vec<String> = symbol
        .unwrap_or_default()
        .chars()
        .filter(|letter| !letter.is_ascii())
        .map(|letter| format!("U+{:04X}", u32::from(letter)))
        .collect();
    if verdict["match"] == "namesake" && !odd.is_empty() {
        let _ = writeln!(
            out,
            "  not plain letters, whatever they look like: {}",
            odd.join(", ")
        );
    }
}

/// What the registry has about an agent.
fn registered(verdict: &Value, out: &mut String) {
    let Some(owner) = verdict["owner"].as_str() else {
        return;
    };
    let _ = writeln!(out, "  its owner is {owner}");
    let _ = match verdict["wallet"].as_str() {
        Some(wallet) if wallet == owner => writeln!(out, "  its wallet is the same address"),
        Some(wallet) => writeln!(out, "  its wallet is {wallet}"),
        None => writeln!(out, "  it has no wallet at the moment"),
    };
    let _ = match verdict["card"].as_str() {
        Some(card) => writeln!(out, "  its card, which is not opened: {}", quoted(card)),
        None => writeln!(out, "  it has no card"),
    };
}

/// Words of a stranger: in quotes, cut when they are long, with what cannot be seen spelt out.
fn quoted(words: &str) -> String {
    const LONGEST: usize = 90;
    let length = words.chars().count();
    if length <= LONGEST {
        return format!("{words:?}");
    }
    let start: String = words.chars().take(LONGEST).collect();
    format!("{start:?} and {} characters more", length - LONGEST)
}

/// An amount with its coin; a coin that is not on the list is its address, and its amount stays in its
/// smallest units, because nobody vouches for how many digits it has.
fn amount(coin: &Value, units: Option<&str>) -> String {
    let units = units.unwrap_or("?");
    match (coin["symbol"].as_str(), coin["decimals"].as_u64()) {
        (Some(symbol), Some(decimals)) => {
            format!(
                "{} {symbol}",
                shown(units, u8::try_from(decimals).unwrap_or(0))
            )
        }
        _ => format!(
            "{units} smallest units of a coin that is not on the list, {}",
            coin["contract"].as_str().unwrap_or("?")
        ),
    }
}

fn said(question: &Question, verdict: &Value) -> (Answer, String) {
    let state = verdict["state"].as_str().unwrap_or_default();
    match (state, verdict["why"].as_str()) {
        ("no_data", Some("unknown_tx")) => {
            return (
                Answer::CannotSay,
                "Neither operator knows this operation. Check its number.".into(),
            )
        }
        ("no_data", Some("not_shown")) => {
            return (
                Answer::CannotSay,
                "The operators do not show this operation. Either its number is wrong, or it is older \
                 than what they keep for everyone."
                    .into(),
            )
        }
        ("no_data", Some("no_receipt")) => {
            return (
                Answer::CannotSay,
                "Both operators know this operation, but only one of them says how it ended, and one alone \
                 is not enough. The public node shows that to everyone for about an hour; if the operation is \
                 newer than that, ask once more."
                    .into(),
            )
        }
        ("no_data", Some("wrong_chain")) => {
            return (
                Answer::CannotSay,
                "An operator answered for another network.".into(),
            )
        }
        ("no_data", Some("nobody_answered")) => {
            return (
                Answer::CannotSay,
                "Neither operator answered. The question went through the mixnet or nowhere: there is no \
                 other road."
                    .into(),
            )
        }
        ("no_data", _) => {
            return (
                Answer::CannotSay,
                "One of the two operators gave no answer that can be read, and one alone is not enough."
                    .into(),
            )
        }
        ("sources_differ", _) => {
            return (
                Answer::CannotSay,
                "The two operators say different things, and neither is taken at its word.".into(),
            )
        }
        ("pending", _) => {
            return (
                Answer::NotYet,
                "The operators know this operation, but it is not in a block yet.".into(),
            )
        }
        ("failed", _) => {
            return (
                Answer::No,
                "The operation failed: nothing moved, only its fee was paid.".into(),
            )
        }
        _ => {}
    }
    match question {
        Question::Paid { ask, coin, amount } => paid(ask, coin.symbol, amount, state, verdict),
        Question::Look { .. } => (Answer::Yes, "This is what the operation did:".into()),
        Question::Holds { .. } => (Answer::Yes, "At this block the address holds:".into()),
        Question::Coin { .. } => coin(verdict),
        Question::Agent { ask } => agent(ask, verdict),
        Question::Find { .. } => (Answer::Yes, String::new()),
    }
}

fn coin(verdict: &Value) -> (Answer, String) {
    let listed = verdict["listed"]["symbol"].as_str().unwrap_or_default();
    match verdict["match"].as_str() {
        Some("listed") => (
            Answer::Yes,
            format!("This is {listed}: its contract is the one on this program's list."),
        ),
        Some("namesake") => {
            let is = match verdict["listed"]["contract"].as_str() {
                Some(contract) => format!("{listed} is {contract}"),
                None => format!("{listed} is the coin of the network itself and has no contract"),
            };
            let taken = if verdict["symbol"] == listed {
                format!("It calls itself {listed}, and it is not")
            } else {
                format!("Its name is made to look like {listed}, and it is not {listed}")
            };
            (Answer::No, format!("{taken}: {is}."))
        }
        Some("not_listed") => (
            Answer::CannotSay,
            "This coin is not on this program's list, so nothing here can tell whether the name is its own."
                .into(),
        ),
        _ => (
            Answer::CannotSay,
            "Nothing at this address gives itself the name of a coin.".into(),
        ),
    }
}

fn agent(ask: &Ask, verdict: &Value) -> (Answer, String) {
    let number = verdict["agent"].as_str().unwrap_or("?");
    let asked = match ask {
        Ask::Agent { wallet, .. } => wallet.map(|wallet| wallet.to_string()),
        _ => None,
    };
    let asked = asked.unwrap_or_default();
    match verdict["match"].as_str() {
        Some("wallet") => (
            Answer::Yes,
            format!("{asked} is the wallet of agent {number}."),
        ),
        Some("other_wallet") => (
            Answer::No,
            format!("{asked} is not the wallet of agent {number}: the registry has another one."),
        ),
        Some("no_wallet") => (
            Answer::No,
            format!(
                "Agent {number} has no wallet at the moment: it was taken away, or the agent went to another \
                 owner and nobody has set a new one. No address is the right one until somebody does."
            ),
        ),
        Some("no_agent") => (
            Answer::No,
            format!("There is no agent {number} in the registry."),
        ),
        _ => (
            Answer::Yes,
            format!("This is what the registry has about agent {number}:"),
        ),
    }
}

fn paid(ask: &Ask, symbol: &str, expected: &str, state: &str, verdict: &Value) -> (Answer, String) {
    let to = match ask {
        Ask::Bnb { to, .. } | Ask::Token { to, .. } => to.to_string(),
        _ => String::new(),
    };
    match verdict["match"].as_str() {
        Some("arrived") if state == "final" => {
            (Answer::Yes, format!("{expected} {symbol} arrived at {to}."))
        }
        Some("arrived") => (
            Answer::NotYet,
            format!(
                "{expected} {symbol} is on its way to {to}: the block that holds it is not final yet. Ask \
                 again in a few seconds."
            ),
        ),
        Some("other_amount") => {
            let came = verdict["transfers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|transfer| {
                    transfer["to"].as_str() == Some(&to)
                        && transfer["coin"]["symbol"].as_str() == Some(symbol)
                })
                .map(|transfer| amount(&transfer["coin"], transfer["units"].as_str()));
            (
                Answer::No,
                format!(
                    "A different amount arrived at {to}: {}, not {expected} {symbol}.",
                    came.as_deref().unwrap_or("see below")
                ),
            )
        }
        Some("other_address") => (
            Answer::No,
            format!("The operation moved {symbol}, but not to {to}."),
        ),
        Some("other_coin") => (
            Answer::No,
            format!("The operation moved no {symbol} at all."),
        ),
        Some("several") => (
            Answer::CannotSay,
            format!(
                "Several transfers of {symbol} went to {to} in this one operation. They are listed below; \
                 none is picked or summed for you."
            ),
        ),
        _ => (
            Answer::CannotSay,
            format!("{symbol} may have moved in a way that no event shows. It is not guessed."),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TX: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
    const TO: &str = "0x2222222222222222222222222222222222222222";
    const FROM: &str = "0x1111111111111111111111111111111111111111";
    const USDT: &str = "0x55d398326f99059ff775485246999027b3197955";

    fn question(text: &str) -> Question {
        let words: Vec<String> = text.split(' ').map(String::from).collect();
        Question::parse(&words).expect("a good question")
    }

    fn paid_question() -> Question {
        question(&format!("paid {TX} {TO} 92.5 USDT"))
    }

    fn transfer(units: &str, to: &str) -> Value {
        json!({
            "id": "log-1", "from": FROM, "to": to, "units": units,
            "coin": {"symbol": "USDT", "decimals": 18, "contract": USDT},
        })
    }

    #[test]
    fn the_text_before_the_yes_names_every_recipient_and_the_exact_words() {
        let question = paid_question();
        let text = before(&question);
        for operator in OPERATORS {
            assert!(text.contains(operator), "{operator} is not named");
            assert!(
                !runs(operator).is_empty(),
                "nobody is said to run {operator}"
            );
        }
        for party in PARTIES {
            assert!(text.contains(party.who), "{} is not named", party.who);
        }
        let ask = question.ask().expect("a question to operators");
        let calls = read::calls(ask, 0, &[]).expect("calls");
        let body = String::from_utf8(read::body(&calls)).expect("text");
        assert!(text.contains(&body), "the exact words are not shown");
        // What is said to stay here is not among the words that go out.
        let mut sent = bodies(ask).concat();
        sent.make_ascii_lowercase();
        assert!(!sent.contains(&TO[2..]) && !sent.contains("92500000000000000000"));
        assert!(sent.contains(&TX[2..]));
    }

    #[test]
    fn a_balance_shows_both_texts_and_marks_the_one_thing_not_known_yet() {
        let question = question(&format!("holds {TO}"));
        let bodies = bodies(question.ask().expect("a question to operators"));
        assert_eq!(bodies.len(), 2);
        assert!(!bodies[0].contains("<final block>"));
        assert!(bodies[1].contains("<final block>") && !bodies[1].contains("\"0x0\""));
        assert!(before(&question).contains(&bodies[1]));
    }

    #[test]
    fn every_verdict_has_its_own_words_and_code() {
        let arrived = json!({
            "state": "final", "match": "arrived", "block": 7, "finalized": 9, "fee": "21000000000000",
            "transfers": [transfer("92500000000000000000", TO)], "odd": 0,
        });
        let with = |key: &str, value: Value| {
            let mut verdict = arrived.clone();
            verdict[key] = value;
            verdict
        };
        let cases = [
            (arrived.clone(), Answer::Yes, "YES. 92.5 USDT arrived at"),
            (
                with("state", json!("executed")),
                Answer::NotYet,
                "not final yet",
            ),
            (
                with("match", json!("other_address")),
                Answer::No,
                "but not to",
            ),
            (
                with("match", json!("other_coin")),
                Answer::No,
                "no USDT at all",
            ),
            (
                with("match", json!("several")),
                Answer::CannotSay,
                "none is picked",
            ),
            (
                with("match", json!("too_complex")),
                Answer::CannotSay,
                "not guessed",
            ),
            (with("match", Value::Null), Answer::CannotSay, "not guessed"),
            (json!({"state": "failed", "block": 7}), Answer::No, "failed"),
            (
                json!({"state": "pending"}),
                Answer::NotYet,
                "not in a block",
            ),
            (
                json!({"state": "sources_differ"}),
                Answer::CannotSay,
                "different things",
            ),
            (
                json!({"state": "no_data", "why": "unknown_tx"}),
                Answer::CannotSay,
                "Check its number",
            ),
            (
                json!({"state": "no_data", "why": "not_shown"}),
                Answer::CannotSay,
                "older than what they keep",
            ),
            (
                json!({"state": "no_data", "why": "no_receipt"}),
                Answer::CannotSay,
                "only one of them says how it ended",
            ),
            (
                json!({"state": "no_data", "why": "wrong_chain"}),
                Answer::CannotSay,
                "another network",
            ),
            (
                json!({"state": "no_data", "why": "no_answer"}),
                Answer::CannotSay,
                "one alone is not enough",
            ),
            (
                json!({"state": "no_data", "why": "nobody_answered"}),
                Answer::CannotSay,
                "through the mixnet or nowhere",
            ),
            (json!({}), Answer::CannotSay, "not guessed"),
        ];
        let mut sentences = Vec::new();
        for (verdict, answer, part) in &cases {
            let (got, text) = after(&paid_question(), verdict);
            assert_eq!(got, *answer, "{verdict}");
            assert!(text.contains(part), "{verdict} says: {text}");
            assert_eq!(answer.code() == 0, text.starts_with("YES"), "{text}");
            sentences.push(text);
        }
        let less = json!({
            "state": "final", "match": "other_amount", "block": 7, "odd": 2,
            "transfers": [transfer("1000000000000000000", TO)],
        });
        let (answer, text) = after(&paid_question(), &less);
        assert_eq!(answer, Answer::No);
        assert!(text.contains("1 USDT, not 92.5 USDT"), "{text}");
        assert!(text.contains("2 more events"), "{text}");
    }

    #[test]
    fn a_coin_is_answered_by_its_contract_and_shown_in_its_own_words() {
        let question = question(&format!("coin {FROM}"));
        assert!(before(&question).contains("which symbol, name and number of digits"));
        let usdt = json!({"symbol": "USDT", "decimals": 18, "contract": USDT});
        let bnb = json!({"symbol": "BNB", "decimals": 18, "contract": null});
        let coin = |is: &str, symbol: Value, listed: &Value| {
            json!({
                "state": "final", "block": 7, "contract": FROM, "match": is, "symbol": symbol,
                "name": "Tether USD\n", "decimals": 18, "listed": listed,
            })
        };
        let fake = format!("It calls itself USDT, and it is not: USDT is {USDT}.");
        for (verdict, answer, parts) in [
            (
                coin("listed", json!("USDT"), &usdt),
                Answer::Yes,
                vec![
                    "This is USDT",
                    "\"USDT\", \"Tether USD\\n\", with 18 digits",
                ],
            ),
            (
                coin("namesake", json!("USDT"), &usdt),
                Answer::No,
                vec![fake.as_str()],
            ),
            (
                coin("namesake", json!("USD\u{422}"), &usdt),
                Answer::No,
                vec!["made to look like USDT", "U+0422"],
            ),
            (
                coin("namesake", json!("BNB"), &bnb),
                Answer::No,
                vec!["BNB is the coin of the network itself"],
            ),
            (
                coin("not_listed", json!("CAKE"), &Value::Null),
                Answer::CannotSay,
                vec!["not on this program's list", "\"CAKE\""],
            ),
            (
                json!({"state": "final", "match": "no_coin"}),
                Answer::CannotSay,
                vec!["Nothing at this address"],
            ),
        ] {
            let (got, text) = after(&question, &verdict);
            assert_eq!(got, answer, "{verdict}");
            for part in parts {
                assert!(text.contains(part), "{part} is not in: {text}");
            }
        }
    }

    #[test]
    fn an_agent_is_answered_by_the_wallet_the_registry_has() {
        let asked = question(&format!("agent 5000 {TO}"));
        let text = before(&asked);
        assert!(text.contains("stays on this computer"));
        let sent = bodies(asked.ask().expect("a question to operators")).concat();
        assert!(!sent.contains(&TO[2..]) && sent.contains(&format!("{:064x}", 5000)));
        let agent = |is: Value, owner: Value, wallet: Value| {
            json!({
                "state": "final", "block": 7, "agent": "5000", "match": is, "owner": owner,
                "wallet": wallet, "card": format!("data:{}", "x".repeat(200)),
            })
        };
        let (owner, wallet) = (json!(FROM), json!(TO));
        for (verdict, answer, parts) in [
            (
                agent(json!("wallet"), owner.clone(), wallet.clone()),
                Answer::Yes,
                vec!["is the wallet of agent 5000", "and 115 characters more"],
            ),
            (
                agent(json!("other_wallet"), owner.clone(), owner.clone()),
                Answer::No,
                vec!["another one", "its wallet is the same address"],
            ),
            (
                agent(json!("no_wallet"), owner.clone(), Value::Null),
                Answer::No,
                vec!["No address is the right one", "it has no wallet"],
            ),
            (
                agent(json!("no_agent"), Value::Null, Value::Null),
                Answer::No,
                vec!["There is no agent 5000"],
            ),
        ] {
            let (got, text) = after(&asked, &verdict);
            assert_eq!(got, answer, "{verdict}");
            for part in parts {
                assert!(text.contains(part), "{part} is not in: {text}");
            }
        }
        let look = question("agent 5000");
        let (got, text) = after(&look, &agent(Value::Null, owner, wallet));
        assert_eq!(got, Answer::Yes);
        assert!(text.contains("what the registry has"), "{text}");
        assert!(!before(&look).contains("you expect"));
    }

    #[test]
    fn a_coin_that_is_not_on_the_list_gets_no_name_and_no_dot() {
        let verdict = json!({
            "state": "final", "block": 7, "odd": 0,
            "transfers": [{"id": "log-1", "from": FROM, "to": TO, "units": "5000", "coin": {"contract": FROM}}],
        });
        let (_, text) = after(&question(&format!("look {TX}")), &verdict);
        assert!(
            text.contains(&format!(
                "5000 smallest units of a coin that is not on the list, {FROM}"
            )),
            "{text}"
        );
        assert!(text.contains(&format!("lunko-check coin {FROM}")), "{text}");
    }
}
