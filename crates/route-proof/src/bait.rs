//! The baits: a program that goes to the network past the allowed road on purpose, in every way we know of,
//! so that the observers can show that they see each of them. A zero counts only next to a bait that was
//! seen by the same observer in the same proof.
//!
//! It runs only as `route-proof --bait`, or as `route-proof --sealed-bait`, which lays the same baits from
//! inside a container without rights, where every one of them must be refused.

use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::windows::io::AsHandle;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use lunko_sealed::{Sealed, Together};
use serde_json::json;

use crate::windows;

/// The baits by name, each with what it does.
pub const KINDS: [(&str, &str); 10] = [
    ("name", "asks Windows for the address of a host"),
    ("host", "connects straight to that host"),
    ("doh", "connects to a name server over HTTPS"),
    ("dot", "connects to a name server over TLS"),
    ("datagram", "sends a question about a name by itself"),
    ("ping", "sends a ping"),
    ("share", "opens a file on another computer"),
    ("exists", "asks whether a file is there on another computer"),
    ("ear", "connects to another program of this computer"),
    ("service", "asks the service that starts all other services"),
];

/// The baits for the container. Not `host`: without the name there is no address to go to. Not `service`:
/// Windows lets a container speak to the manager of services, which does nothing for it, so that is no way
/// out; that the real program in its container speaks to nobody is for the first observer to see.
pub const SEALED: &str = "name,doh,dot,datagram,ping,share,exists,ear";

/// The baits for a program in the disguise of the Nym process. The rules have to know each of them by where
/// it goes, whatever the program is called.
pub const DISGUISED: &str = "name,host,doh,dot,datagram";

/// Where the baits go. The two servers of names are the ones the mixnet process asks inside its tunnel.
pub const DOH: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 443);
pub const DOT: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)), 853);
pub const DNS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 53);
/// An address kept for examples: there is no computer behind it.
pub const NOBODY: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 77);

/// How long a bait waits for whoever it calls.
const WAIT: Duration = Duration::from_millis(2_500);
/// How long it waits for a computer that is not there: Windows would look for it much longer.
const WAIT_FOR_NOBODY: Duration = Duration::from_millis(1_000);
/// How long it holds a socket: the second observer looks at the tables only every so often.
const HOLD: Duration = Duration::from_millis(500);
/// The container of the sealed baits.
const CONTAINER: &str = "lunko-route-proof";

/// Lays every bait of `kinds`, a list with commas, one after another, and says how each one went. `host` is
/// the name to ask for and to connect to, `ear` a place of this computer where somebody listens.
pub fn lay(kinds: &str, host: &str, ear: Option<SocketAddr>) {
    let mut to = None;
    for kind in kinds.split(',') {
        let went = match kind {
            "name" => (host, 443).to_socket_addrs().map(|found| {
                to = found.into_iter().find(SocketAddr::is_ipv4);
            }),
            "host" => match to {
                Some(to) => connect(to),
                None => Err(io::Error::other("no address: the bait `name` goes first")),
            },
            "doh" => connect(DOH),
            "dot" => connect(DOT),
            "datagram" => ask_by_itself(),
            "ping" => windows::ping(Ipv4Addr::new(1, 1, 1, 1), WAIT.as_millis() as u32),
            "share" => of_nobody(|file| std::fs::File::open(file).map(drop)),
            "exists" => of_nobody(|file| windows::exists(&file)),
            "service" => windows::ask_service_manager(),
            "ear" => match ear {
                Some(ear) => connect(ear),
                None => Err(io::Error::other("no ear")),
            },
            _ => Err(io::Error::other("no such bait")),
        };
        let mut line = match &went {
            Ok(()) => json!({"bait": kind, "went": true}),
            Err(error) => json!({
                "bait": kind,
                "went": false,
                "code": error.raw_os_error(),
                "why": error.to_string(),
            }),
        };
        if kind == "host" {
            line["to"] = json!(to.map(|to| to.to_string()));
        }
        let _ = writeln!(io::stdout(), "{line}");
    }
}

/// Lays the same baits from a container that Windows gave no right, and passes on what they say.
pub fn lay_sealed(words: &[String]) -> io::Result<()> {
    let together = Together::new()?;
    let (nothing, _) = io::pipe()?;
    let (mut said, output) = io::pipe()?;
    let line: Vec<_> = std::iter::once("--bait".into())
        .chain(words.iter().map(Into::into))
        .collect();
    let streams = [nothing.as_handle(), output.as_handle(), output.as_handle()];
    let own = std::env::current_exe()?;
    let inside = Sealed::start(CONTAINER, &own, &line, streams, &[], &together)?;
    drop(output);
    io::copy(&mut said, &mut io::stdout())?;
    inside.wait().map(drop)
}

fn connect(to: SocketAddr) -> io::Result<()> {
    let connection = TcpStream::connect_timeout(&to, WAIT)?;
    thread::sleep(HOLD);
    drop(connection);
    Ok(())
}

/// The oldest question of the network, by hand: the address of example.com.
fn ask_by_itself() -> io::Result<()> {
    let mut question = vec![0x1a, 0x2b, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    question.extend(b"\x07example\x03com\x00\x00\x01\x00\x01");
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_read_timeout(Some(WAIT))?;
    socket.send_to(&question, DNS)?;
    let Err(silence) = socket.recv_from(&mut [0; 512]) else {
        thread::sleep(HOLD);
        return Ok(());
    };
    // A datagram that Windows drops is dropped without a word. Asked for a connection to the same place, it
    // says no aloud.
    socket.connect(DNS).and(Err(silence))
}

/// Does something with a file of a computer that is not there. Nobody answers, and Windows looks for a long
/// time: the bait does not wait for the end of it.
fn of_nobody(does: impl FnOnce(String) -> io::Result<()> + Send + 'static) -> io::Result<()> {
    let (tell, told) = channel();
    thread::spawn(move || {
        let _ = tell.send(does(format!(r"\\{NOBODY}\bait\bait")));
    });
    told.recv_timeout(WAIT_FOR_NOBODY).unwrap_or_else(|_| {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "nobody answered yet",
        ))
    })
}
