//! Read-only BNB Smart Chain: did a transfer of BNB or a token arrive, how much, which coin, what fee;
//! how much an address holds; whether a coin is what it calls itself; which wallet the registry of agents
//! has for an agent. No wallet, no key, no signature and no transfer. A coin is the address of its contract
//! on the list, never its name.
//!
//! No network code lives here either: this part says what to ask each of two independent operators
//! ([`OPERATORS`], [`read::calls`]), reads each answer on its own ([`read::read`]) and puts the two side
//! by side on the device ([`verdict::verdict`]). Whoever uses it brings the road the questions travel on.

pub mod abi;
pub mod chain;
pub mod coins;
pub mod read;
pub mod registry;
pub mod u256;
pub mod verdict;

/// What happened in one operation.
pub const CHECK: &str = "transfer.check";
/// Whether a transfer of BNB arrived.
pub const BNB_TRANSFER: &str = "transfer.bnb";
/// Whether a transfer of a token of the list arrived.
pub const TOKEN_TRANSFER: &str = "transfer.token";
/// How much an address holds.
pub const BALANCE: &str = "balance.check";
/// Whether a coin is what it calls itself.
pub const COIN: &str = "coin.check";
/// What the registry of agents says of an agent.
pub const AGENT: &str = "agent.check";
/// Whether an address is the wallet of an agent.
pub const AGENT_WALLET: &str = "agent.wallet";

/// The two operators every network step asks, each in a conversation of its own: BNB Chain's own
/// nodes, and a public node run by another company.
pub const OPERATORS: [&str; 2] = ["bsc-dataseed.bnbchain.org", "bsc-rpc.publicnode.com"];

/// Where an operator answers the chain's JSON-RPC.
pub fn url(operator: &str) -> String {
    format!("https://{operator}/")
}
