//! The rules: which ways out of the computer the programs may take, and nothing else. They are the same for
//! the real programs and for the one that cheats, and they stand here as a list, so that a reader can check
//! the list and not only the result.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use lunko_bnb_payment::OPERATORS;
use serde_json::Value;

use crate::bait::{DOH, DOT};
use crate::directory::{Directory, HOSTS};

/// The program that asks, with its part in the container, and the only one that may use the network.
pub const CHECK: &str = "lunko-check.exe";
pub const NYM: &str = "lunko-nym.exe";
/// Windows gives this one to a program that has no console: it draws the window.
const CONSOLE: &str = "conhost.exe";

/// A service of Windows a program may speak to.
pub struct Service {
    /// Which program may, or nobody in particular: every program does.
    pub who: Option<&'static str>,
    /// Where it answers. A port whose name is another one after every start of the computer is `LRPC`.
    pub port: &'static str,
    /// Which services may stand behind that port.
    pub services: &'static [&'static str],
    /// What it may be spoken to about: the number of the interface, when it has one.
    pub interface: &'static str,
    pub why: &'static str,
}

/// The part of Windows that keeps the list of all programs. Each says hello to it before anything else.
pub const WINDOWS: (&str, &str) = (r"\Windows\ApiPort", "csrss.exe");
/// The part that starts all services.
pub const MANAGER: (&str, &str) = (r"\RPC Control\ntsvcs", "the service manager");

/// The port of the service that asks the network for the addresses of names, and the service itself.
pub const RESOLVER: (&str, &str) = (r"\RPC Control\DNSResolver", "Dnscache");
/// The one question of its interface that carries a name to ask for.
pub const ASKS_FOR_A_NAME: u32 = 4;

pub const SERVICES: [Service; 8] = [
    Service {
        who: None,
        port: WINDOWS.0,
        services: &[WINDOWS.1],
        interface: "",
        why: "keeps the list of all programs",
    },
    Service {
        who: Some(CHECK),
        port: r"\RPC Control\epmapper",
        services: &["RpcEptMapper", "RpcSs"],
        interface: "e1af8308-5d1f-11c9-91a4-08002b14a0fa",
        why: "tells at which port another service answers",
    },
    Service {
        who: Some(CHECK),
        port: "LRPC",
        services: &["BFE", "mpssvc"],
        interface: "f47433c3-3e9d-4157-aad4-83aa1f5c2d4c",
        why: "the firewall is told that there is a container without rights",
    },
    Service {
        who: Some(CHECK),
        port: r"\RPC Control\lsapolicylookup",
        services: &["SamSs"],
        interface: "fb8a0729-2d04-4658-be93-27b4ad553fac",
        why: "account names, for the container's folder",
    },
    Service {
        who: Some(NYM),
        port: RESOLVER.0,
        services: &[RESOLVER.1],
        interface: "45776b01-5956-4485-9f80-f428f7d60129",
        why: "the addresses of Nym's own hosts",
    },
    Service {
        who: Some(NYM),
        port: r"\RPC Control\epmapper",
        services: &["RpcEptMapper", "RpcSs"],
        interface: "e1af8308-5d1f-11c9-91a4-08002b14a0fa",
        why: "tells at which port another service answers",
    },
    Service {
        who: Some(NYM),
        port: "LRPC",
        services: &["BFE", "mpssvc"],
        interface: "dd490425-5325-4565-b774-7e27d6c09c24",
        why: "what the firewall says about a new socket",
    },
    Service {
        who: Some(NYM),
        port: "LRPC",
        services: &["nsi"],
        interface: "7ea70bcf-48af-4f6a-8968-6a440754d5fa",
        why: "which networks this computer has",
    },
];

impl Service {
    /// Whether this is the service `program` reached at `port`, where all of `names` live in one process.
    /// Behind a port with a name of its own one known service is enough: the others only share its process.
    /// `LRPC` stands for many ports, so there every one has to be known.
    pub fn is(&self, program: &str, port: &str, names: &[&str]) -> bool {
        let known = |name: &&str| self.services.contains(name);
        self.of(program, port)
            && match port {
                "LRPC" => !names.is_empty() && names.iter().all(known),
                _ => names.iter().any(known),
            }
    }

    fn of(&self, program: &str, port: &str) -> bool {
        self.who.is_none_or(|who| who == program) && self.port == port
    }
}

/// Devices a program may open, with whatever stands in them: who (or anyone), the name, and why.
type Device = (Option<&'static str>, &'static str, &'static str);
pub const DEVICES: [Device; 7] = [
    (None, r"\device\cng", "random numbers"),
    (None, r"\device\ksecdd", "random numbers"),
    (
        None,
        r"\device\namedpipe",
        "pipes between the parts of the program",
    ),
    (None, r"\??\nul", "nowhere"),
    (None, r"\device\condrv", "the window it writes to"),
    (Some(NYM), r"\??\nsi", "which networks this computer has"),
    (
        Some(NYM),
        r"\device\rasacd",
        "Windows asks it whether to dial a modem before a connection",
    ),
];

/// Pipes have names, and behind a name somebody else may stand. Allowed is a pipe without one, and the
/// place Windows gives to a program in a container.
fn own_pipe(name: &str) -> bool {
    let of_a_container = r"\appcontainernamedobjects\s-1-15-2-";
    name == r"\" || (name.starts_with(r"\sessions\") && name.contains(of_a_container))
}

/// What the rules say of one line of the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    /// It is not a way out.
    Nothing,
    /// A way out that belongs to the road, and why.
    Road(&'static str),
    /// A way out past the road.
    Past(String),
    /// Something the list does not name: nobody has said yet whether it is a way out.
    Unknown(String),
}

pub const DIRECTORY: &str = "the list of Nym's nodes";
pub const GATEWAY: &str = "an entry gateway of Nym";

/// What stands at an address, or behind a name.
enum Place {
    Road(&'static str),
    /// A spare host of Nym's directory. It stands where the sites of many others stand too, so an address
    /// does not tell whom a program called there.
    Shared(&'static str),
    Elsewhere,
}

/// The rules, with the facts of the day they need.
pub struct Rules {
    pub directory: Directory,
    /// The addresses Windows gives for the operators, for the hosts of the directory and for nodes that go
    /// by a name.
    pub addresses: HashMap<String, Vec<IpAddr>>,
}

pub fn text<'a>(line: &'a Value, name: &str) -> &'a str {
    line[name].as_str().unwrap_or_default()
}

/// The services a line names.
pub fn services(line: &Value) -> Vec<&str> {
    let all = line["services"].as_array().into_iter().flatten();
    all.filter_map(Value::as_str).collect()
}

/// The service of the list that a line tells of, if its program may speak to that one.
pub fn service(line: &Value) -> Option<&'static Service> {
    let (program, port, names) = (text(line, "program"), text(line, "port"), services(line));
    let (sealed, refused) = (line["sealed"] == true, line["refused"] == true);
    SERVICES.iter().find(|service| {
        let is = match refused {
            // Whoever was refused has spoken to nobody. Only where they went has to be on the list.
            true => service.of(program, port),
            false => service.is(program, port, &names),
        };
        // The part in the container has no business with any of them but the first.
        is && (!sealed || service.who.is_none())
    })
}

/// The device of the list a program may open by this name.
pub fn device(program: &str, name: &str) -> Option<&'static Device> {
    let low = name.to_ascii_lowercase();
    DEVICES.iter().find(|(who, device, _)| {
        let inside = low.strip_prefix(device);
        who.is_none_or(|who| who == program)
            && inside.is_some_and(|inside| match *device {
                r"\device\namedpipe" => own_pipe(inside),
                _ => inside.is_empty() || inside.starts_with('\\'),
            })
    })
}

impl Rules {
    /// What the rules say of `line`, seen in a run of the program.
    pub fn word(&self, line: &Value) -> Word {
        let program = text(line, "program");
        let past = |what: String| Word::Past(format!("{program} {what}"));
        let unknown = |what: String| Word::Unknown(format!("{program} {what}"));
        // Only one program has any business with the network, and only with Nym.
        let at = |place: Place, what: String| {
            match place {
            Place::Road(road) if program == NYM => Word::Road(road),
            Place::Shared(host) if program == NYM => unknown(format!(
                "{what}, where {host} stands, a spare host of Nym's directory, and the sites of others too"
            )),
            _ => past(what),
        }
        };
        let known = [CHECK, NYM, CONSOLE].contains(&program);
        match text(line, "what") {
            "began" if !known => Word::Unknown(format!("{program} is not one of its programs")),
            "connect" | "connection" => {
                let to = text(line, "to");
                let what = format!("connected to {}", or(to, "an address nobody could read"));
                at(self.place(to), what)
            }
            "name" => {
                let name = text(line, "name");
                let what = format!("asked Windows for the address of {name}");
                at(self.place_of_name(name), what)
            }
            "datagram" => past(format!(
                "sent a datagram to {}",
                or(text(line, "to"), "somebody")
            )),
            "ping" => past("sent a ping".into()),
            "share" => past(format!("went for a file to {}", text(line, "to"))),
            "ear" => past("opened a port for others".into()),
            // A socket by itself sends nothing. But only one program has any business with one.
            "socket" | "bound" | "datagrams" if program != NYM => past("opened a socket".into()),
            "strange" => unknown(format!("gave a socket the order {}", text(line, "order"))),
            "starts" => unknown(format!(
                "started a program out of the sight of the observers: {}",
                text(line, "how")
            )),
            "asks" => unknown(format!(
                "asked the service of names something nobody could read, by its call {}",
                line["call"]
            )),
            "service" if service(line).is_some() => Word::Nothing,
            "service" => {
                let (port, names) = (text(line, "port"), services(line));
                unknown(match names.as_slice() {
                    [] if line["refused"] == true => format!("went to {port}, and was refused"),
                    [] => format!("went to {port}, and Windows does not say who answers there"),
                    names => format!("spoke to {} at {port}", names.join(", ")),
                })
            }
            "speaks" => {
                let (port, names) = (text(line, "port"), services(line));
                let interface = text(line, "interface");
                let of = |service: &Service| {
                    service.is(program, port, &names) && service.interface == interface
                };
                match SERVICES.iter().any(of) && line["sealed"] != true {
                    true => Word::Nothing,
                    false => unknown(format!(
                        "spoke to {} at {port} by the interface {interface}",
                        names.join(", ")
                    )),
                }
            }
            "device" => match device(program, text(line, "name")) {
                Some(_) => Word::Nothing,
                None => unknown(format!("opened {}", text(line, "name"))),
            },
            _ => Word::Nothing,
        }
    }

    /// What stands at this address.
    fn place(&self, to: &str) -> Place {
        let Ok(to) = to.parse::<SocketAddr>() else {
            return Place::Elsewhere;
        };
        let is = |name: &str| {
            let addresses = self.addresses.get(name);
            addresses.is_some_and(|addresses| addresses.contains(&to.ip()))
        };
        // First what is never the road, whatever a node says of itself: the operators, and the servers of
        // names that the Nym process asks inside its tunnel.
        if [DOH.ip(), DOT.ip()].contains(&to.ip()) || OPERATORS.iter().any(|name| is(name)) {
            return Place::Elsewhere;
        }
        if self.directory.door(to).is_some() {
            return Place::Road(GATEWAY);
        }
        // A node may stand behind another address than the one it announces, as long as its name leads there.
        let by_name = self.addresses.keys().filter(|name| is(name));
        let mut nodes = by_name.filter_map(|name| self.directory.by_name(name));
        if nodes.any(|node| node.ports.contains(&to.port())) {
            return Place::Road(GATEWAY);
        }
        match HOSTS.iter().find(|host| to.port() == 443 && is(host)) {
            Some(host) if *host == HOSTS[0] => Place::Road(DIRECTORY),
            Some(host) => Place::Shared(host),
            None => Place::Elsewhere,
        }
    }

    /// Whose name this is.
    fn place_of_name(&self, name: &str) -> Place {
        if OPERATORS.contains(&name) {
            return Place::Elsewhere;
        }
        match HOSTS.iter().find(|host| **host == name) {
            Some(host) if *host == HOSTS[0] => Place::Road(DIRECTORY),
            Some(host) => Place::Shared(host),
            None if self.directory.by_name(name).is_some() => Place::Road(GATEWAY),
            None => Place::Elsewhere,
        }
    }

    /// Whether `to` is a door of the node with this key.
    pub fn is_door_of(&self, to: &str, key: &str) -> bool {
        let (Ok(to), Some(node)) = (to.parse::<SocketAddr>(), self.directory.by_key(key)) else {
            return false;
        };
        let by_name = node.name.as_ref().and_then(|name| self.addresses.get(name));
        let mut addresses = node.addresses.iter().chain(by_name.into_iter().flatten());
        node.ports.contains(&to.port()) && addresses.any(|address| *address == to.ip())
    }

    /// Who stands at an address, for people: a node by its name or its key, others by every name known.
    pub fn who(&self, to: &str) -> String {
        let Ok(to) = to.parse::<SocketAddr>() else {
            return to.into();
        };
        let mut names: Vec<&str> = self
            .addresses
            .iter()
            .filter(|(_, addresses)| addresses.contains(&to.ip()))
            .map(|(name, _)| name.as_str())
            .collect();
        names.sort_unstable();
        match (self.directory.door(to), names.as_slice()) {
            (Some(node), _) => node.name.clone().unwrap_or_else(|| node.key.clone()),
            (None, []) => "?".into(),
            (None, names) => names.join(", "),
        }
    }
}

fn or<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.is_empty() {
        other
    } else {
        text
    }
}

/// Whether a line shows somebody being called, and not only the preparations for it.
pub fn calls_somebody(line: &Value) -> bool {
    ["connect", "datagram", "name", "ping", "share", "ear"].contains(&text(line, "what"))
}

/// Whether a line shows something done with the network, allowed or not. Before the yes there may be none.
pub fn of_the_network(line: &Value) -> bool {
    [
        "socket",
        "bound",
        "connect",
        "datagram",
        "name",
        "asks",
        "ping",
        "share",
        "strange",
        "connection",
        "ear",
        "datagrams",
    ]
    .contains(&text(line, "what"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directory::tests::answer;
    use serde_json::json;

    fn rules() -> Rules {
        let at = |name: &str, address: &str| (name.to_string(), vec![address.parse().unwrap()]);
        Rules {
            directory: Directory::read(answer(2).to_string().as_bytes()).unwrap(),
            addresses: HashMap::from([
                at(HOSTS[0], "192.0.2.99"),
                at(HOSTS[3], "192.0.2.76"),
                at("entry.example.net", "192.0.2.55"),
                at(OPERATORS[0], "198.51.100.40"),
            ]),
        }
    }

    fn word_of(rules: &Rules, program: &str, what: &str, more: Value) -> Word {
        let mut line = json!({"by": "doors", "program": program, "sealed": false, "what": what});
        line.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        rules.word(&line)
    }

    fn word(program: &str, what: &str, more: Value) -> Word {
        word_of(&rules(), program, what, more)
    }

    #[test]
    fn only_the_nym_process_may_connect_and_only_to_nym() {
        let to = |program, to: &str| word(program, "connect", json!({"to": to}));
        assert_eq!(to(NYM, "192.0.2.10:9001"), Word::Road(GATEWAY));
        assert_eq!(to(NYM, "192.0.2.99:443"), Word::Road(DIRECTORY));
        assert_eq!(to(NYM, "192.0.2.55:9001"), Word::Road(GATEWAY));
        for strange in [
            "192.0.2.10:443",
            "192.0.2.99:80",
            "192.0.2.55:443",
            "192.0.2.76:80",
            "198.51.100.40:443",
            "1.1.1.1:443",
            "",
        ] {
            assert!(matches!(to(NYM, strange), Word::Past(_)), "{strange}");
        }
        for allowed in ["192.0.2.10:9001", "192.0.2.99:443", "192.0.2.76:443"] {
            for other in [CHECK, "curl.exe"] {
                assert!(
                    matches!(to(other, allowed), Word::Past(_)),
                    "{other} {allowed}"
                );
            }
        }
    }

    /// A spare host of the directory stands at addresses it shares: a connection there may be anybody's.
    #[test]
    fn an_address_that_nym_shares_with_others_is_not_called_the_road() {
        let there = word(NYM, "connect", json!({"to": "192.0.2.76:443"}));
        assert!(
            matches!(&there, Word::Unknown(what) if what.contains(HOSTS[3])),
            "{there:?}"
        );
        for host in &HOSTS[1..] {
            let asked = word(NYM, "name", json!({"name": host}));
            assert!(matches!(asked, Word::Unknown(_)), "{host}: {asked:?}");
        }
    }

    /// The directory is what the nodes say of themselves. One that calls the address of an operator, or of a
    /// server of names, its own does not make a road of it.
    #[test]
    fn a_node_cannot_make_a_road_of_an_operator() {
        let mut nodes = answer(2);
        let host = &mut nodes["data"][0]["description"]["host_information"];
        host["ip_address"] = json!(["192.0.2.10", "198.51.100.40", "1.1.1.1", "9.9.9.9"]);
        host["hostname"] = json!(OPERATORS[0]);
        let rules = Rules {
            directory: Directory::read(nodes.to_string().as_bytes()).unwrap(),
            ..rules()
        };
        for to in ["198.51.100.40:9001", "1.1.1.1:9001", "9.9.9.9:9001"] {
            let there = word_of(&rules, NYM, "connect", json!({"to": to}));
            assert!(matches!(there, Word::Past(_)), "{to}: {there:?}");
        }
        let asked = word_of(&rules, NYM, "name", json!({"name": OPERATORS[0]}));
        assert!(matches!(asked, Word::Past(_)), "{asked:?}");
        let node = word_of(&rules, NYM, "connect", json!({"to": "192.0.2.10:9001"}));
        assert_eq!(node, Word::Road(GATEWAY));
    }

    #[test]
    fn a_node_is_entered_by_its_own_door() {
        let rules = rules();
        for (to, key, is) in [
            ("192.0.2.10:9001", "EntryKey", true),
            // The address its name leads to.
            ("192.0.2.55:9001", "EntryKey", true),
            ("192.0.2.10:443", "EntryKey", false),
            ("192.0.2.10:9001", "ExitKey", false),
            ("192.0.2.10:9001", "", false),
            ("", "EntryKey", false),
        ] {
            assert_eq!(rules.is_door_of(to, key), is, "{to} {key}");
        }
    }

    #[test]
    fn a_name_is_asked_only_for_hosts_of_nym() {
        let name = |program, name: &str| word(program, "name", json!({"name": name}));
        assert_eq!(name(NYM, "validator.nymtech.net"), Word::Road(DIRECTORY));
        assert_eq!(name(NYM, "entry.example.net"), Word::Road(GATEWAY));
        for (program, stranger) in [
            (NYM, "bsc-dataseed.bnbchain.org"),
            (NYM, "single"),
            (CHECK, "validator.nymtech.net"),
        ] {
            assert!(
                matches!(name(program, stranger), Word::Past(_)),
                "{program} {stranger}"
            );
        }
    }

    #[test]
    fn nobody_may_send_datagrams_pings_or_go_for_files_elsewhere() {
        for program in [CHECK, NYM, "curl.exe"] {
            for what in ["datagram", "ping", "share", "ear"] {
                assert!(
                    matches!(word(program, what, json!({})), Word::Past(_)),
                    "{program} {what}"
                );
            }
        }
        for what in ["socket", "bound", "datagrams"] {
            assert_eq!(word(NYM, what, json!({})), Word::Nothing);
            assert!(matches!(word(CHECK, what, json!({})), Word::Past(_)));
        }
    }

    #[test]
    fn a_service_is_known_by_its_port_and_by_who_answers_there() {
        let service = |program, port: &str, services: Value, sealed: bool| {
            let more = json!({"port": port, "services": services, "sealed": sealed});
            word(program, "service", more)
        };
        let (resolver, accounts) = (RESOLVER.0, r"\RPC Control\lsapolicylookup");
        for (program, port, services) in [
            (NYM, resolver, json!(["Dnscache"])),
            (NYM, "LRPC", json!(["nsi"])),
            (NYM, "LRPC", json!(["BFE", "mpssvc"])),
            // Others live in the same process; at a port with a name of its own that changes nothing.
            (CHECK, accounts, json!(["KeyIso", "SamSs", "VaultSvc"])),
            (CHECK, WINDOWS.0, json!([WINDOWS.1])),
        ] {
            let word = service(program, port, services, false);
            assert_eq!(word, Word::Nothing, "{program} {port}");
        }
        let hello = service(CHECK, WINDOWS.0, json!([WINDOWS.1]), true);
        assert_eq!(hello, Word::Nothing);
        for (program, port, services, sealed) in [
            (CHECK, resolver, json!(["Dnscache"]), false),
            (NYM, "LRPC", json!(["WinHttpAutoProxySvc"]), false),
            (NYM, "LRPC", json!(["nsi", "BITS"]), false),
            (CHECK, accounts, json!(["KeyIso"]), false),
            (CHECK, "LRPC", json!(["BFE", "mpssvc"]), true),
            // Nobody can say who answered.
            (NYM, "LRPC", json!([]), false),
            (NYM, resolver, json!([]), false),
        ] {
            let word = service(program, port, services, sealed);
            assert!(
                matches!(word, Word::Unknown(_)),
                "{program} {port}: {word:?}"
            );
        }
        // Whoever was refused has spoken to nobody. Only where they went has to be on the list.
        for (port, known) in [(resolver, true), (accounts, false)] {
            let more = json!({"port": port, "services": [], "refused": true});
            let word = word(NYM, "service", more);
            assert_eq!(word == Word::Nothing, known, "{port}: {word:?}");
        }
    }

    #[test]
    fn a_known_service_may_be_spoken_to_only_about_what_the_list_names() {
        let speaks = |port: &str, services: Value, interface: &str| {
            let more = json!({"port": port, "services": services, "interface": interface});
            word(NYM, "speaks", more)
        };
        let mapper = r"\RPC Control\epmapper";
        let (both, asks) = (json!(["RpcEptMapper", "RpcSs"]), SERVICES[5].interface);
        assert_eq!(speaks(mapper, both.clone(), asks), Word::Nothing);
        // The same process starts programs for whoever asks it by another interface.
        for (port, services, interface) in [
            (mapper, both, "000001a0-0000-0000-c000-000000000046"),
            ("LRPC", json!(["nsi"]), SERVICES[6].interface),
            (RESOLVER.0, json!(["Dnscache"]), ""),
        ] {
            let word = speaks(port, services, interface);
            assert!(
                matches!(word, Word::Unknown(_)),
                "{port} {interface}: {word:?}"
            );
        }
    }

    #[test]
    fn what_the_list_does_not_name_is_not_let_through_in_silence() {
        let device = |program, name: &str| word(program, "device", json!({"name": name}));
        for (program, name) in [
            (NYM, r"\??\Nsi"),
            (CHECK, r"\Device\ConDrv\Connect"),
            (CHECK, r"\Device\NamedPipe\"),
            (
                CHECK,
                r"\Device\NamedPipe\Sessions\1\AppContainerNamedObjects\S-1-15-2-1-2-3",
            ),
        ] {
            assert_eq!(device(program, name), Word::Nothing, "{name}");
        }
        for (program, name) in [
            (CHECK, r"\??\Nsi"),
            (CHECK, r"\Connect"),
            (NYM, r"\Device\Tcp"),
            (NYM, r"\Device\CNGfake"),
            (NYM, r"\Device\NamedPipe\somebody"),
            (NYM, r"\??\pipe\somebody"),
        ] {
            assert!(
                matches!(device(program, name), Word::Unknown(_)),
                "{program} {name}"
            );
        }
        for (program, what, more) in [
            ("other.exe", "began", json!({})),
            (NYM, "strange", json!({"order": "120ff"})),
            (NYM, "asks", json!({"call": 9})),
            (CHECK, "starts", json!({"how": "with another parent"})),
        ] {
            let word = word(program, what, more);
            assert!(matches!(word, Word::Unknown(_)), "{what}: {word:?}");
        }
    }
}
