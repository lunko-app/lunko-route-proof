//! The passport of the Nym path: who the process itself talks to, apart from the recipients of a permit,
//! and what each of them sees. The shell shows these parties next to the permit's recipients before the
//! person's yes; the process takes the addresses of its resolvers from here, so the two cannot drift.
//!
//! Nym 4.0.0 offers no resolver of the exit itself: `nym-smolmix` has no lookup of names, and the IP
//! packet router answers a connect with the tunnel's addresses only. So the name of a recipient is
//! looked up inside the tunnel at a public resolver, which is one more party that sees that name.

/// One party of the path, besides the recipients of a permit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Party {
    /// Who it is.
    pub who: &'static str,
    /// Where the process reaches it: outside the tunnel or inside it.
    pub reached: Reached,
    /// What it sees.
    pub sees: &'static str,
    /// What it does not see.
    pub never: &'static str,
}

/// Where a party is reached from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    /// Straight from the computer: the party sees the computer's address.
    Outside,
    /// Through the tunnel: the party sees the address of the Nym exit, not the computer's.
    Inside,
}

/// A resolver asked inside the tunnel: its address, its port and its name in `PARTIES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolver {
    pub address: [u8; 4],
    pub port: u16,
    pub who: &'static str,
}

/// The resolvers, in the order they are asked: the second only when the first does not answer. Each is
/// asked without the EDNS client subnet, so it gets no part of any address but the exit's.
pub const RESOLVERS: [Resolver; 2] = [
    Resolver {
        address: [1, 1, 1, 1],
        port: 443,
        who: "Cloudflare DNS",
    },
    Resolver {
        address: [9, 9, 9, 9],
        port: 853,
        who: "Quad9 DNS",
    },
];

/// Every party of the path besides the recipients of a permit.
pub const PARTIES: [Party; 5] = [
    Party {
        who: "Nym directory",
        reached: Reached::Outside,
        sees: "the computer's address and that it uses Nym",
        never: "any recipient, any name, any content",
    },
    Party {
        who: "Nym entry gateway",
        reached: Reached::Outside,
        sees: "the computer's address and how much it sends",
        never: "any recipient, any name, any content",
    },
    Party {
        who: "Nym exit",
        reached: Reached::Inside,
        sees: "the recipient's address and name (the name travels in the TLS hello) and how much is sent",
        never: "the computer's address, the content",
    },
    Party {
        who: "Cloudflare DNS",
        reached: Reached::Inside,
        sees: "the recipient's name and when it is asked, from the exit's address",
        never: "the computer's address, the content",
    },
    Party {
        who: "Quad9 DNS",
        reached: Reached::Inside,
        sees: "the recipient's name and when it is asked, from the exit's address; only when Cloudflare does not answer",
        never: "the computer's address, the content",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_resolver_is_a_party_reached_inside_the_tunnel() {
        for resolver in RESOLVERS {
            let party = PARTIES.iter().find(|party| party.who == resolver.who);
            assert!(
                party.is_some_and(
                    |party| party.reached == Reached::Inside && party.sees.contains("name")
                ),
                "{} looks up names but the passport does not name it as a party inside the tunnel",
                resolver.who
            );
        }
    }

    #[test]
    fn no_party_outside_the_tunnel_sees_a_recipient() {
        for party in PARTIES
            .iter()
            .filter(|party| party.reached == Reached::Outside)
        {
            assert!(
                party.never.contains("any recipient") && !party.sees.contains("recipient"),
                "{} is reached outside the tunnel yet sees a recipient",
                party.who
            );
        }
    }
}
