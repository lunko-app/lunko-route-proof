//! The public directory of Nym, as anybody can read it: which nodes there are, the key, the addresses and
//! the ports of each. What the observers see is held against it, so that "this is an entry gateway of Nym"
//! is never the program's own word.

use std::net::{IpAddr, SocketAddr};

use serde_json::{json, Value};

/// Where the directory is read: the same host the Nym process reads it from.
pub const URL: &str =
    "https://validator.nymtech.net/api/v1/nym-nodes/described?page=0&per_page=5000";

/// The hosts the library of Nym (`nym-network-defaults` 4.0.0) reads the directory from: the first one, the
/// spare ones, and the hosts of two other companies it may go through when none of those answers.
pub const HOSTS: [&str; 9] = [
    "validator.nymtech.net",
    "cdn1.media-platform.net",
    "nym-frontdoor.global.ssl.fastly.net",
    "nym-frontdoor.vercel.app",
    "fastly-support.global.ssl.fastly.net",
    "yelp.global.ssl.fastly.net",
    "pypi.global.ssl.fastly.net",
    "vercel.app",
    "vercel.com",
];

/// A node as it describes itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub key: String,
    pub name: Option<String>,
    pub addresses: Vec<IpAddr>,
    /// Where it takes the connections of programs.
    pub ports: Vec<u16>,
    /// Whether requests may leave the mixnet from it.
    pub exit: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Directory(Vec<Node>);

impl Directory {
    /// Reads the answer of the directory. Nothing when it is not the whole list.
    pub fn read(answer: &[u8]) -> Option<Directory> {
        let answer: Value = serde_json::from_slice(answer).ok()?;
        let nodes = answer["data"].as_array()?;
        if answer["pagination"]["total"].as_u64() != Some(nodes.len() as u64) {
            return None;
        }
        Some(Directory(nodes.iter().filter_map(described).collect()))
    }

    /// The directory as the journal keeps it.
    pub fn keep(&self) -> Value {
        let nodes = self
            .0
            .iter()
            .map(|node| json!([node.key, node.name, node.addresses, node.ports, node.exit]));
        nodes.collect()
    }

    /// The directory a journal keeps.
    pub fn kept(value: &Value) -> Directory {
        let node = |node: &Value| {
            Some(Node {
                key: node[0].as_str()?.into(),
                name: node[1].as_str().map(String::from),
                addresses: serde_json::from_value(node[2].clone()).ok()?,
                ports: serde_json::from_value(node[3].clone()).ok()?,
                exit: node[4].as_bool()?,
            })
        };
        Directory(
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(node)
                .collect(),
        )
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The node that takes connections at this very address and port.
    pub fn door(&self, to: SocketAddr) -> Option<&Node> {
        self.0
            .iter()
            .find(|node| node.addresses.contains(&to.ip()) && node.ports.contains(&to.port()))
    }

    pub fn by_key(&self, key: &str) -> Option<&Node> {
        self.0.iter().find(|node| node.key == key)
    }

    pub fn by_name(&self, name: &str) -> Option<&Node> {
        self.0
            .iter()
            .find(|node| node.name.as_deref() == Some(name))
    }

    /// The nodes requests may leave from at this address.
    pub fn exits_at(&self, address: IpAddr) -> Vec<&Node> {
        self.0
            .iter()
            .filter(|node| node.exit && node.addresses.contains(&address))
            .collect()
    }
}

fn described(node: &Value) -> Option<Node> {
    let about = &node["description"];
    let host = &about["host_information"];
    let ports = &about["mixnet_websockets"];
    let port = |name: &str| {
        ports[name]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
    };
    Some(Node {
        key: host["keys"]["ed25519"].as_str()?.into(),
        name: host["hostname"]
            .as_str()
            .filter(|name| !name.is_empty())
            .map(str::to_ascii_lowercase),
        addresses: host["ip_address"]
            .as_array()?
            .iter()
            .filter_map(|address| address.as_str()?.parse().ok())
            .collect(),
        ports: [port("ws_port"), port("wss_port")]
            .into_iter()
            .flatten()
            .collect(),
        exit: about["declared_role"]["exit_ipr"] == json!(true),
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Two made-up nodes as the directory lists them.
    pub fn answer(total: u64) -> Value {
        let node = |key: &str, name: Value, address: &str, wss: Value, exit: bool| {
            json!({"node_id": 1, "description": {
                "host_information": {
                    "ip_address": [address, "2001:db8::7"], "hostname": name, "keys": {"ed25519": key},
                },
                "declared_role": {"entry": true, "exit_ipr": exit},
                "mixnet_websockets": {"ws_port": 9000, "wss_port": wss},
            }})
        };
        json!({
            "pagination": {"total": total, "page": 0, "size": 2},
            "data": [
                node("EntryKey", json!("Entry.Example.net"), "192.0.2.10", json!(9001), false),
                node("ExitKey", json!(""), "192.0.2.20", json!(null), true),
            ],
        })
    }

    #[test]
    fn the_directory_is_kept_and_read_back_whole() {
        let directory = Directory::read(answer(2).to_string().as_bytes()).unwrap();
        assert_eq!(Directory::kept(&directory.keep()), directory);
        assert_eq!(directory.len(), 2);
        // A part of the list would make strangers of real nodes.
        assert_eq!(Directory::read(answer(3).to_string().as_bytes()), None);
        assert_eq!(Directory::read(b"<html>"), None);
    }

    #[test]
    fn a_node_is_known_by_its_address_together_with_its_port() {
        let directory = Directory::read(answer(2).to_string().as_bytes()).unwrap();
        let door = |to: &str| directory.door(to.parse().unwrap()).map(|node| &*node.key);
        assert_eq!(door("192.0.2.10:9001"), Some("EntryKey"));
        assert_eq!(door("192.0.2.10:443"), None);
        assert_eq!(door("192.0.2.20:9001"), None);
        assert_eq!(door("[2001:db8::7]:9000"), Some("EntryKey"));
        assert_eq!(
            directory.by_name("entry.example.net").unwrap().key,
            "EntryKey"
        );
        assert_eq!(directory.by_name(""), None);
        let exits = directory.exits_at("192.0.2.20".parse().unwrap());
        assert_eq!(exits.len(), 1);
        assert!(directory.exits_at("192.0.2.10".parse().unwrap()).is_empty());
    }
}
