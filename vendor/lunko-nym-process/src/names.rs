//! Names looked up inside the tunnel: DNS over HTTPS first, DNS over TLS as the second candidate.
//! The system's resolver never sees a recipient's name, and nothing goes to a resolver outside the tunnel.
//! This module holds the DNS messages; `tunnel` carries them.

use std::net::Ipv4Addr;

use lunko_nym::passport;

/// The resolvers asked inside the tunnel, by address, from the path's passport: the first over HTTPS, the
/// second over TLS. Their certificates name these addresses.
pub const RESOLVERS: [Ipv4Addr; 2] = [at(passport::RESOLVERS[0]), at(passport::RESOLVERS[1])];

/// A resolver of the passport as an address.
const fn at(resolver: passport::Resolver) -> Ipv4Addr {
    let [a, b, c, d] = resolver.address;
    Ipv4Addr::new(a, b, c, d)
}

/// What a lookup found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The first IPv4 address of the answer.
    Address(Ipv4Addr),
    /// The resolver says the name does not exist, or has no IPv4 address.
    NoSuchName,
}

/// A DNS query for the A record of `host`, with the message id `id` (RFC 1035).
pub fn query(host: &str, id: u16) -> Vec<u8> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in host.split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    q
}

/// The answer to `asked`: `None` when it is not an answer to it or does not parse.
pub fn answer(reply: &[u8], asked: &[u8]) -> Option<Found> {
    if reply.len() < 12 || asked.len() < 2 || reply[0..2] != asked[0..2] || reply[2] & 0x80 == 0 {
        return None;
    }
    match reply[3] & 0x0f {
        0 => {}
        3 => return Some(Found::NoSuchName),
        _ => return None,
    }
    let questions = u16::from_be_bytes([reply[4], reply[5]]);
    let answers = u16::from_be_bytes([reply[6], reply[7]]);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(reply, at)? + 4;
    }
    for _ in 0..answers {
        at = skip_name(reply, at)?;
        let kind = u16::from_be_bytes([*reply.get(at)?, *reply.get(at + 1)?]);
        let class = u16::from_be_bytes([*reply.get(at + 2)?, *reply.get(at + 3)?]);
        let len = u16::from_be_bytes([*reply.get(at + 8)?, *reply.get(at + 9)?]) as usize;
        at += 10;
        if kind == 1 && class == 1 && len == 4 {
            let a = reply.get(at..at + 4)?;
            return Some(Found::Address(Ipv4Addr::new(a[0], a[1], a[2], a[3])));
        }
        at += len;
    }
    Some(Found::NoSuchName)
}

/// The first byte after the name that starts at `at`.
fn skip_name(b: &[u8], mut at: usize) -> Option<usize> {
    for _ in 0..128 {
        let len = *b.get(at)? as usize;
        if len & 0xc0 == 0xc0 {
            return Some(at + 2);
        }
        if len == 0 {
            return Some(at + 1);
        }
        at += 1 + len;
    }
    None
}

/// An address the tunnel must not be sent to: private, loopback, link-local, multicast and the like.
/// A resolver that answers with one is not believed.
pub fn public(address: Ipv4Addr) -> bool {
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_broadcast()
        || address.is_unspecified()
        || address.is_documentation()
        || address.octets()[0] == 0
        || address.octets()[0] >= 240
        || (address.octets()[0] == 100 && (64..128).contains(&address.octets()[1])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer to `q` with the given rcode and A records.
    fn reply(q: &[u8], rcode: u8, records: &[[u8; 4]]) -> Vec<u8> {
        let mut r = q.to_vec();
        r[2] = 0x81;
        r[3] = 0x80 | rcode;
        r[7] = records.len() as u8;
        for a in records {
            // A pointer to the question's name, type A, class IN, a TTL, four bytes.
            r.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 1, 0, 0, 4]);
            r.extend_from_slice(a);
        }
        r
    }

    #[test]
    fn a_query_asks_for_the_a_record_of_the_name() {
        let q = query("api.example.com", 0x1234);
        assert_eq!(&q[0..2], &[0x12, 0x34]);
        assert_eq!(&q[12..], b"\x03api\x07example\x03com\x00\x00\x01\x00\x01");
    }

    #[test]
    fn the_first_address_of_the_answer_is_taken() {
        let q = query("api.example.com", 7);
        assert_eq!(
            answer(&reply(&q, 0, &[[93, 184, 216, 34], [1, 2, 3, 4]]), &q),
            Some(Found::Address(Ipv4Addr::new(93, 184, 216, 34)))
        );
    }

    #[test]
    fn a_name_that_does_not_exist_is_said_so() {
        let q = query("nothing.example.com", 7);
        assert_eq!(answer(&reply(&q, 3, &[]), &q), Some(Found::NoSuchName));
        assert_eq!(answer(&reply(&q, 0, &[]), &q), Some(Found::NoSuchName));
    }

    #[test]
    fn an_answer_to_another_question_or_a_broken_one_is_not_taken() {
        let q = query("api.example.com", 7);
        let other = query("api.example.com", 8);
        assert_eq!(
            answer(&reply(&other, 0, &[[1, 2, 3, 4]]), &q),
            None,
            "another id was taken"
        );
        let mut not_reply = reply(&q, 0, &[[1, 2, 3, 4]]);
        not_reply[2] = 0x01;
        assert_eq!(
            answer(&not_reply, &q),
            None,
            "a query was taken for an answer"
        );
        assert_eq!(
            answer(&reply(&q, 2, &[[1, 2, 3, 4]]), &q),
            None,
            "a server failure was taken"
        );
        let whole = reply(&q, 0, &[[1, 2, 3, 4]]);
        for cut in 0..whole.len() {
            assert_ne!(
                answer(&whole[..cut], &q),
                Some(Found::Address(Ipv4Addr::new(1, 2, 3, 4))),
                "a cut answer at {cut} gave an address"
            );
        }
        let mut endless = whole[..12].to_vec();
        endless.extend(std::iter::repeat_n([1u8, b'a'], 200).flatten());
        assert_eq!(answer(&endless, &q), None, "a name without an end was read");
    }

    #[test]
    fn a_private_address_is_not_believed() {
        for a in [
            "10.0.0.1",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.1.2.3",
            "224.0.0.1",
            "240.0.0.1",
        ] {
            assert!(!public(a.parse().unwrap()), "{a}");
        }
        for a in ["1.1.1.1", "93.184.216.34", "100.128.0.1"] {
            assert!(public(a.parse().unwrap()), "{a}");
        }
    }
}
