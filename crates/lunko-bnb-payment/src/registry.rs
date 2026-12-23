//! The registry of agents on BNB Smart Chain (ERC-8004, "Trustless Agents"): who owns an agent, the wallet
//! it takes payments at, and where the card is that describes it. Read-only, like everything here.
//!
//! The wallet is worth asking for before a payment: when an agent is registered it is the address of its
//! owner; it is changed only with a signature of the new wallet; and it is cleared when the agent goes to
//! another owner. A page or a message can name any address at all.
//!
//! What it does not say: whether the agent is good or honest. The standard is still a draft, and whoever
//! runs the registry can put another contract in its place.

use crate::chain::Address;

/// The registry's contract on BNB Smart Chain, from the list its authors keep:
/// <https://github.com/erc-8004/erc-8004-contracts>.
pub const REGISTRY: &str = "0x8004a169fb4a3325136eb29fa0ceb6d2e539a432";

/// `ownerOf(uint256)`
pub(crate) const OWNER_OF: &str = "0x6352211e";
/// `getAgentWallet(uint256)`
pub(crate) const WALLET_OF: &str = "0x00339509";
/// `tokenURI(uint256)`
pub(crate) const CARD_OF: &str = "0xc87b56dd";
/// `ERC721NonexistentToken(uint256)`: how the registry refuses a number that no agent has.
pub(crate) const NO_SUCH_AGENT: &str = "0x7e273289";

/// What the registry says of one number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// `None`: no agent has this number.
    pub owner: Option<Address>,
    /// Where it takes payments. `None`: it was cleared, and nobody has set another.
    pub wallet: Option<Address>,
    /// Where its card is, as its owner wrote it.
    pub card: Option<String>,
}
