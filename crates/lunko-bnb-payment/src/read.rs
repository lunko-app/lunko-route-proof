//! What one operator says. An action of this part asks each of the two operators the same calls of
//! the chain's JSON-RPC, in one batch per network step, and reads each answer into [`Facts`] on its own;
//! only the last step, on the device, puts the two side by side ([`crate::verdict`]).
//!
//! Reading is strict: an answer that is not exactly the asked calls, each answered once, or that names
//! another operation than the one asked, is [`Unreadable`] and never becomes a fact.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::abi;
use crate::chain::{Address, TxHash};
use crate::coins::{self, Coin, Said};
use crate::registry::{self, Agent, REGISTRY};
use crate::u256::U256;

/// BNB Smart Chain.
pub const CHAIN: u64 = 56;
/// The event every token transfer writes: `Transfer(address,address,uint256)`.
pub const TRANSFER: &str = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// `balanceOf(address)`.
const BALANCE_OF: &str = "0x70a08231";
/// `symbol()`.
const SYMBOL: &str = "0x95d89b41";
/// `name()`.
const NAME: &str = "0x06fdde03";
/// `decimals()`.
const DECIMALS: &str = "0x313ce567";

/// What the person or the agent asked, read from the action and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// What happened in one operation: every transfer in it, the fee, executed and final.
    Check { tx: TxHash },
    /// Whether exactly this much BNB arrived at this address in that operation.
    Bnb {
        tx: TxHash,
        to: Address,
        amount: U256,
    },
    /// Whether exactly this much of a token of the list arrived at this address in that operation.
    Token {
        tx: TxHash,
        to: Address,
        coin: Coin,
        amount: U256,
    },
    /// How much BNB and how much of each token of the list one address holds.
    Balance { address: Address },
    /// Whether a coin is one of the list, and what it calls itself.
    Coin { contract: Address },
    /// What the registry of agents says of one of them and, when an address is given, whether that is the
    /// wallet it takes payments at.
    Agent {
        number: U256,
        wallet: Option<Address>,
    },
}

/// Why an action's arguments were not taken. Nothing is asked then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// There is no such action.
    NoAction,
    /// An argument is missing or not of its type.
    BadArg,
    /// The token is not on the list: an unknown coin is never checked by its name.
    NotListed,
}

impl Refused {
    pub fn code(self) -> &'static str {
        match self {
            Refused::NoAction => "no_action",
            Refused::BadArg => "bad_arg",
            Refused::NotListed => "not_listed",
        }
    }
}

impl Ask {
    /// An action by its name ([`crate::CHECK`] and the others) and its arguments: hexadecimal in
    /// lowercase without `0x`, amounts in decimal digits of the coin's smallest units.
    pub fn parse(action: &str, args: &Map<String, Value>) -> Result<Ask, Refused> {
        let text = |name: &str| match args.get(name) {
            Some(Value::String(text)) => Ok(text.as_str()),
            _ => Err(Refused::BadArg),
        };
        let tx = || TxHash::from_arg(text("tx")?).ok_or(Refused::BadArg);
        let address = |name: &str| Address::from_arg(text(name)?).ok_or(Refused::BadArg);
        let whole = |name: &str| U256::from_decimal(text(name)?).ok_or(Refused::BadArg);
        let amount = || whole("amount");
        match action {
            crate::CHECK => Ok(Ask::Check { tx: tx()? }),
            crate::BNB_TRANSFER => Ok(Ask::Bnb {
                tx: tx()?,
                to: address("to")?,
                amount: amount()?,
            }),
            crate::TOKEN_TRANSFER => {
                let contract = address("token")?;
                Ok(Ask::Token {
                    tx: tx()?,
                    to: address("to")?,
                    coin: coins::token(&contract).ok_or(Refused::NotListed)?,
                    amount: amount()?,
                })
            }
            crate::BALANCE => Ok(Ask::Balance {
                address: address("address")?,
            }),
            crate::COIN => Ok(Ask::Coin {
                contract: address("contract")?,
            }),
            crate::AGENT => Ok(Ask::Agent {
                number: whole("agent")?,
                wallet: None,
            }),
            crate::AGENT_WALLET => Ok(Ask::Agent {
                number: whole("agent")?,
                wallet: Some(address("wallet")?),
            }),
            _ => Err(Refused::NoAction),
        }
    }

    /// How many network steps the action takes before its last step on the device.
    pub fn network_steps(&self) -> u32 {
        match self {
            Ask::Balance { .. } | Ask::Coin { .. } | Ask::Agent { .. } => 2,
            Ask::Check { .. } | Ask::Bnb { .. } | Ask::Token { .. } => 1,
        }
    }
}

/// One call of the chain's JSON-RPC.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: u64,
    pub method: &'static str,
    pub params: Value,
}

/// The calls of network step `index` of `ask`, the same to each operator. What is asked about a state and
/// not about an operation takes a second step: it asks at the lower of the two finalized blocks the first
/// step found, so both operators answer for the same block; `earlier` holds what the first step read from
/// each.
pub fn calls(ask: &Ask, index: u32, earlier: &[Facts]) -> Option<Vec<Call>> {
    let call = |id, method, params| Call { id, method, params };
    let finalized = || call(2, "eth_getBlockByNumber", json!(["finalized", false]));
    let chain = call(1, "eth_chainId", json!([]));
    match (ask, index) {
        (Ask::Check { tx } | Ask::Bnb { tx, .. } | Ask::Token { tx, .. }, 0) => {
            let hash = tx.to_string();
            Some(vec![
                chain,
                finalized(),
                call(3, "eth_getTransactionByHash", json!([hash])),
                call(4, "eth_getTransactionReceipt", json!([hash])),
            ])
        }
        (Ask::Balance { .. } | Ask::Coin { .. } | Ask::Agent { .. }, 0) => {
            Some(vec![chain, finalized()])
        }
        (Ask::Balance { address }, 1) => {
            let at = both_finalized(earlier)?;
            let mut calls = vec![
                chain,
                call(2, "eth_getBalance", json!([address.to_string(), at])),
            ];
            for (id, coin) in (3..).zip(coins::tokens()) {
                let to = coin.contract?.to_string();
                let data = format!("{BALANCE_OF}{}", address.word());
                calls.push(call(id, "eth_call", json!([{"to": to, "data": data}, at])));
            }
            Some(calls)
        }
        (Ask::Coin { contract }, 1) => {
            let at = both_finalized(earlier)?;
            let say = |id, what: &str| {
                let to = contract.to_string();
                call(id, "eth_call", json!([{"to": to, "data": what}, at]))
            };
            Some(vec![chain, say(2, SYMBOL), say(3, NAME), say(4, DECIMALS)])
        }
        (Ask::Agent { number, .. }, 1) => {
            let at = both_finalized(earlier)?;
            let say = |id, what: &str| {
                let data = format!("{what}{}", number.word());
                call(id, "eth_call", json!([{"to": REGISTRY, "data": data}, at]))
            };
            Some(vec![
                chain,
                say(2, registry::OWNER_OF),
                say(3, registry::WALLET_OF),
                say(4, registry::CARD_OF),
            ])
        }
        _ => None,
    }
}

/// The lower of the two finalized blocks, once both operators named theirs.
fn both_finalized(earlier: &[Facts]) -> Option<String> {
    if earlier.len() != crate::OPERATORS.len() {
        return None;
    }
    let at = earlier
        .iter()
        .map(|facts| facts.finalized)
        .collect::<Option<Vec<u64>>>()?
        .into_iter()
        .min()?;
    Some(format!("0x{at:x}"))
}

/// The body of one POST: the calls as a JSON-RPC batch.
pub fn body(calls: &[Call]) -> Vec<u8> {
    let batch: Vec<Value> = calls
        .iter()
        .map(|call| json!({"jsonrpc": "2.0", "id": call.id, "method": call.method, "params": call.params}))
        .collect();
    Value::Array(batch).to_string().into_bytes()
}

/// Why an answer is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// Not a JSON-RPC batch answer.
    NotBatch,
    /// An asked call has no answer, or one has two, or an answer was not asked.
    Calls,
    /// A field is missing or not of its form.
    Field,
    /// The answer is about another operation than the one asked.
    OtherTx,
    /// A log of the receipt was taken back.
    Removed,
}

/// What one operator said in one network step. `None` where it said nothing: an unknown operation, a
/// call it answered with an error.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Facts {
    pub chain: Option<u64>,
    pub finalized: Option<u64>,
    /// `Some(None)`: the operator does not know the operation.
    pub tx: Option<Option<Tx>>,
    /// `Some(None)`: not executed yet.
    pub receipt: Option<Option<Receipt>>,
    /// BNB first, then the tokens of the list in their order; `None` for a coin it gave no answer for.
    pub balances: Vec<Option<U256>>,
    /// What the coin says of itself.
    pub coin: Option<Said>,
    /// What the registry says of the agent.
    pub agent: Option<Agent>,
}

/// The operation as the operator sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tx {
    pub from: Address,
    /// None when the operation made a contract.
    pub to: Option<Address>,
    /// The BNB it sends at its top level.
    pub value: U256,
    /// True when it calls a contract: BNB may move inside the call, where no event shows it.
    pub calls: bool,
    pub gas_price: U256,
}

/// The result of executing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub block: u64,
    pub success: bool,
    pub gas_used: U256,
    /// What one unit of gas cost; older answers leave it out, and the operation's gas price holds.
    pub price: Option<U256>,
    pub logs: Vec<Log>,
}

/// One event of the receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Log {
    pub index: u64,
    pub contract: Address,
    pub topics: Vec<String>,
    pub data: String,
}

/// Reads one operator's answer to network step `index` of `ask`.
pub fn read(ask: &Ask, index: u32, calls: &[Call], body: &[u8]) -> Result<Facts, Unreadable> {
    let answers = answers(calls, body)?;
    let result = |id: u64| match answers.get(&id) {
        Some(Answer::Result(result)) => Some(result),
        _ => None,
    };
    let mut facts = Facts {
        chain: result(1).map(quantity_u64).transpose()?,
        ..Facts::default()
    };
    match (ask, index) {
        (Ask::Check { tx } | Ask::Bnb { tx, .. } | Ask::Token { tx, .. }, 0) => {
            facts.finalized = result(2).map(block_number).transpose()?.flatten();
            facts.tx = result(3).map(|value| read_tx(tx, value)).transpose()?;
            facts.receipt = result(4).map(|value| read_receipt(tx, value)).transpose()?;
        }
        (Ask::Balance { .. } | Ask::Coin { .. } | Ask::Agent { .. }, 0) => {
            facts.finalized = result(2).map(block_number).transpose()?.flatten();
        }
        (Ask::Balance { .. }, 1) => {
            facts.balances.push(result(2).map(quantity).transpose()?);
            for (id, _) in (3..).zip(coins::tokens()) {
                facts.balances.push(result(id).map(word).transpose()?);
            }
        }
        (Ask::Coin { .. }, 1) => facts.coin = read_coin([2, 3, 4].map(|id| answers.get(&id))),
        (Ask::Agent { number, .. }, 1) => {
            facts.agent = read_agent(*number, [2, 3, 4].map(|id| answers.get(&id)))?;
        }
        _ => return Err(Unreadable::Calls),
    }
    Ok(facts)
}

/// How an operator answered one call.
enum Answer {
    Result(Value),
    /// The contract itself refused the call, with these data.
    Refused(Option<String>),
    /// The operator gave an error of its own.
    Error,
}

impl Answer {
    fn of(error: &Value) -> Answer {
        let message = error["message"].as_str().unwrap_or_default();
        if error["code"] == json!(3) || message.starts_with("execution reverted") {
            Answer::Refused(error["data"].as_str().map(str::to_ascii_lowercase))
        } else {
            Answer::Error
        }
    }
}

/// The symbol, the name and the decimals. A contract may have none of them: then it says nothing. None when
/// the operator, and not the contract, left a call unanswered.
fn read_coin(answers: [Option<&Answer>; 3]) -> Option<Said> {
    let [symbol, name, decimals] = answers;
    let said = |answer: Option<&Answer>| match answer? {
        Answer::Result(value) => Some(value.as_str().map(String::from)),
        Answer::Refused(_) => Some(None),
        Answer::Error => None,
    };
    let text = |data: Option<String>| abi::text(&data?).filter(|text| !text.is_empty());
    let digits = |data: Option<String>| u8::try_from(U256::from_word(&data?)?.to_u64()?).ok();
    Some(Said {
        symbol: text(said(symbol)?),
        name: text(said(name)?),
        decimals: digits(said(decimals)?),
    })
}

/// The owner, the wallet and the card. A number that no agent has is refused by the registry in its own
/// words, with that very number; any other refusal is no answer.
fn read_agent(number: U256, answers: [Option<&Answer>; 3]) -> Result<Option<Agent>, Unreadable> {
    let party = |value: &Value| {
        value
            .as_str()
            .and_then(Address::from_topic)
            .ok_or(Unreadable::Field)
    };
    let [Some(owner), Some(Answer::Result(wallet)), Some(card)] = answers else {
        return Ok(None);
    };
    let nobody = format!("{}{}", registry::NO_SUCH_AGENT, number.word());
    let owner = match owner {
        Answer::Result(owner) => Some(party(owner)?),
        Answer::Refused(Some(why)) if *why == nobody => None,
        _ => return Ok(None),
    };
    let card = match card {
        Answer::Result(card) => abi::text(card.as_str().ok_or(Unreadable::Field)?),
        Answer::Refused(_) => None,
        Answer::Error => return Ok(None),
    };
    Ok(Some(Agent {
        owner,
        wallet: Some(party(wallet)?).filter(|wallet| *wallet != Address([0; 20])),
        card: card.filter(|card| !card.is_empty()),
    }))
}

/// The batch answer by id.
fn answers(calls: &[Call], body: &[u8]) -> Result<BTreeMap<u64, Answer>, Unreadable> {
    let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(body) else {
        return Err(Unreadable::NotBatch);
    };
    let mut answers = BTreeMap::new();
    for item in items {
        let Value::Object(mut item) = item else {
            return Err(Unreadable::NotBatch);
        };
        if item.get("jsonrpc") != Some(&json!("2.0")) {
            return Err(Unreadable::NotBatch);
        }
        let id = item
            .get("id")
            .and_then(Value::as_u64)
            .ok_or(Unreadable::Calls)?;
        if !calls.iter().any(|call| call.id == id) {
            return Err(Unreadable::Calls);
        }
        let answer = match (item.remove("result"), item.get("error")) {
            (Some(result), None) => Answer::Result(result),
            (None, Some(error)) => Answer::of(error),
            _ => return Err(Unreadable::NotBatch),
        };
        if answers.insert(id, answer).is_some() {
            return Err(Unreadable::Calls);
        }
    }
    if answers.len() != calls.len() {
        return Err(Unreadable::Calls);
    }
    Ok(answers)
}

fn quantity(value: &Value) -> Result<U256, Unreadable> {
    value
        .as_str()
        .and_then(U256::from_quantity)
        .ok_or(Unreadable::Field)
}

fn quantity_u64(value: &Value) -> Result<u64, Unreadable> {
    quantity(value)?.to_u64().ok_or(Unreadable::Field)
}

/// The result of `eth_call`: exactly one 32-byte word.
fn word(value: &Value) -> Result<U256, Unreadable> {
    value
        .as_str()
        .and_then(U256::from_word)
        .ok_or(Unreadable::Field)
}

/// The number of a block object; `None` for a null block.
fn block_number(value: &Value) -> Result<Option<u64>, Unreadable> {
    match value {
        Value::Null => Ok(None),
        Value::Object(block) => block
            .get("number")
            .map(quantity_u64)
            .transpose()?
            .map(Some)
            .ok_or(Unreadable::Field),
        _ => Err(Unreadable::Field),
    }
}

fn field<'a>(object: &'a Map<String, Value>, name: &str) -> Result<&'a Value, Unreadable> {
    object.get(name).ok_or(Unreadable::Field)
}

fn address(value: &Value) -> Result<Address, Unreadable> {
    value
        .as_str()
        .and_then(Address::parse)
        .ok_or(Unreadable::Field)
}

fn same_tx(asked: &TxHash, value: &Value) -> Result<(), Unreadable> {
    let hash = value
        .as_str()
        .and_then(TxHash::parse)
        .ok_or(Unreadable::Field)?;
    if &hash == asked {
        Ok(())
    } else {
        Err(Unreadable::OtherTx)
    }
}

fn read_tx(asked: &TxHash, value: &Value) -> Result<Option<Tx>, Unreadable> {
    let object = match value {
        Value::Null => return Ok(None),
        Value::Object(object) => object,
        _ => return Err(Unreadable::Field),
    };
    same_tx(asked, field(object, "hash")?)?;
    let to = match field(object, "to")? {
        Value::Null => None,
        value => Some(address(value)?),
    };
    let input = field(object, "input")?.as_str().ok_or(Unreadable::Field)?;
    let digits = input.strip_prefix("0x").ok_or(Unreadable::Field)?;
    if digits.len() % 2 != 0 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Unreadable::Field);
    }
    Ok(Some(Tx {
        from: address(field(object, "from")?)?,
        to,
        value: quantity(field(object, "value")?)?,
        calls: !digits.is_empty(),
        gas_price: quantity(field(object, "gasPrice")?)?,
    }))
}

fn read_receipt(asked: &TxHash, value: &Value) -> Result<Option<Receipt>, Unreadable> {
    let object = match value {
        Value::Null => return Ok(None),
        Value::Object(object) => object,
        _ => return Err(Unreadable::Field),
    };
    same_tx(asked, field(object, "transactionHash")?)?;
    let success = match field(object, "status")?.as_str() {
        Some("0x1") => true,
        Some("0x0") => false,
        _ => return Err(Unreadable::Field),
    };
    let price = match object.get("effectiveGasPrice") {
        None | Some(Value::Null) => None,
        Some(value) => Some(quantity(value)?),
    };
    let Value::Array(items) = field(object, "logs")? else {
        return Err(Unreadable::Field);
    };
    let mut logs = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(log) = item else {
            return Err(Unreadable::Field);
        };
        if log.get("removed") == Some(&Value::Bool(true)) {
            return Err(Unreadable::Removed);
        }
        same_tx(asked, field(log, "transactionHash")?)?;
        let Value::Array(topics) = field(log, "topics")? else {
            return Err(Unreadable::Field);
        };
        let topics = topics
            .iter()
            .map(|topic| {
                topic
                    .as_str()
                    .filter(|text| U256::from_word(text).is_some())
                    .map(str::to_ascii_lowercase)
                    .ok_or(Unreadable::Field)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let data = field(log, "data")?.as_str().ok_or(Unreadable::Field)?;
        let digits = data.strip_prefix("0x").ok_or(Unreadable::Field)?;
        if digits.len() % 2 != 0 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Unreadable::Field);
        }
        logs.push(Log {
            index: quantity_u64(field(log, "logIndex")?)?,
            contract: address(field(log, "address")?)?,
            topics,
            data: data.to_ascii_lowercase(),
        });
    }
    Ok(Some(Receipt {
        block: quantity_u64(field(object, "blockNumber")?)?,
        success,
        gas_used: quantity(field(object, "gasUsed")?)?,
        price,
        logs,
    }))
}
