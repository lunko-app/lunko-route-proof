//! The Nym part: a tunnel through an exit with an IP packet router, checked before it is used, and the
//! requests through it. Names are looked up inside the tunnel. When no exit works within the tries and
//! the time of `policy::OPEN`, the request stops: there is no direct path.
//!
//! Outside the tunnel the Nym client itself talks to its directory and to its entry gateway; nothing of a
//! request, and no recipient's name, goes there.

use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use lunko_nym::passport;
use nym_sdk::ipr_wrapper::IpMixStream;
use nym_sdk::mixnet::Recipient;
use nym_smolmix::Tunnel;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

use crate::https::{self, Left};
use crate::names::{self, Found};
use crate::policy::{self, Exit, Fate, OPEN};
use crate::protocol::{Answer, Fetch, Nodes, Sent, Why};
use crate::serve::{phase, Boxed, Net, Up};
use crate::target::Target;

/// The name the check looks up inside a fresh tunnel: reserved for examples, always there.
const CHECK_NAME: &str = "example.com";
/// One name lookup inside the tunnel, per resolver.
const LOOKUP: Duration = Duration::from_secs(12);
/// A connection to the recipient through the tunnel, and its TLS handshake, each.
const CONNECT: Duration = Duration::from_secs(30);
/// How long a looked-up address is kept, while the tunnel lasts.
const NAME_LIFE: Duration = Duration::from_secs(300);
/// Fetches through the tunnel at once; more wait.
const AT_ONCE: usize = 4;
/// How long the directory may take to list the exits.
const DIRECTORY: Duration = Duration::from_secs(30);

/// The Nym path.
#[derive(Clone)]
pub struct Nym(Arc<Inner>);

/// A checked tunnel: its number, and its two ends as the directory names them.
#[derive(Clone)]
struct Held {
    number: u64,
    tunnel: Tunnel,
    nodes: Nodes,
}

struct Inner {
    /// The checked tunnel; the lock is held while one is brought up, so only one is.
    tunnel: tokio::sync::Mutex<Option<Held>>,
    numbered: std::sync::atomic::AtomicU64,
    names: std::sync::Mutex<HashMap<String, (Ipv4Addr, Instant)>>,
    at_once: tokio::sync::Semaphore,
    tls: tokio_rustls::TlsConnector,
}

impl Default for Nym {
    fn default() -> Self {
        Nym(Arc::new(Inner {
            tunnel: tokio::sync::Mutex::new(None),
            numbered: std::sync::atomic::AtomicU64::new(0),
            names: std::sync::Mutex::new(HashMap::new()),
            at_once: tokio::sync::Semaphore::new(AT_ONCE),
            tls: https::tls(),
        }))
    }
}

/// Why a lookup gave no address.
enum Lookup {
    NoSuchName,
    /// No resolver answered through the tunnel.
    Silent,
}

impl Nym {
    /// The checked tunnel: the one held, or a new one; the time it took and the exits tried.
    async fn tunnel(&self) -> Result<(Held, u64, u32), (Why, u32)> {
        let mut slot = self.0.tunnel.lock().await;
        if let Some(held) = slot.as_ref() {
            return Ok((held.clone(), 0, 0));
        }
        let started = Instant::now();
        let Some(exits) = exits().await else {
            phase("-", "directory silent", started.elapsed().as_millis());
            return Err((Why::NymUnreachable, 0));
        };
        let listed: Vec<Exit> = exits.iter().map(|(exit, _)| exit.clone()).collect();
        let mut tried = BTreeSet::new();
        let mut tries = 0;
        while OPEN.may_try(tries, started.elapsed()) {
            let Some(i) = policy::next_exit(&listed, &tried, policy::draw()) else {
                break;
            };
            tried.insert(listed[i].id.clone());
            tries += 1;
            let left = OPEN.total.saturating_sub(started.elapsed());
            let at = Instant::now();
            let (tunnel, nodes) = match timeout(OPEN.build.min(left), build(exits[i].1)).await {
                Ok(Some(built)) => built,
                _ => {
                    phase(
                        "-",
                        &format!("exit {tries} not up"),
                        at.elapsed().as_millis(),
                    );
                    continue;
                }
            };
            phase("-", &format!("exit {tries} up"), at.elapsed().as_millis());
            let at = Instant::now();
            if self.check(&tunnel).await {
                phase(
                    "-",
                    &format!("exit {tries} checked"),
                    at.elapsed().as_millis(),
                );
                let number = self
                    .0
                    .numbered
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    + 1;
                let held = Held {
                    number,
                    tunnel,
                    nodes,
                };
                *slot = Some(held.clone());
                let ms = started.elapsed().as_millis() as u64;
                return Ok((held, ms, tries));
            }
            phase(
                "-",
                &format!("exit {tries} silent"),
                at.elapsed().as_millis(),
            );
            let _ = timeout(Duration::from_secs(10), tunnel.shutdown()).await;
        }
        phase("-", "no exit worked", started.elapsed().as_millis());
        Err((Why::NymUnreachable, tries))
    }

    /// A fresh tunnel works when a name is found through it: a TCP connection, TLS and DNS inside.
    async fn check(&self, tunnel: &Tunnel) -> bool {
        let query = names::query(CHECK_NAME, query_id());
        let reply = timeout(
            OPEN.check,
            doh(tunnel, &self.0.tls, names::RESOLVERS[0], &query),
        )
        .await;
        matches!(
            reply.ok().flatten().and_then(|reply| names::answer(&reply, &query)),
            Some(Found::Address(address)) if names::public(address)
        )
    }

    /// Forgets the tunnel numbered `number`, if it is still the one held, and the names found through it.
    async fn forget(&self, number: u64) {
        let gone = {
            let mut slot = self.0.tunnel.lock().await;
            match slot.as_ref() {
                Some(held) if held.number == number => slot.take(),
                _ => None,
            }
        };
        if let Ok(mut names) = self.0.names.lock() {
            names.clear();
        }
        if let Some(held) = gone {
            let _ = timeout(Duration::from_secs(10), held.tunnel.shutdown()).await;
        }
    }

    /// The address of `host`, looked up inside the tunnel: over HTTPS first, then over TLS elsewhere.
    async fn resolve(&self, tunnel: &Tunnel, host: &str) -> Result<Ipv4Addr, Lookup> {
        let kept = self.0.names.lock().ok().and_then(|names| {
            names
                .get(host)
                .filter(|(_, at)| at.elapsed() < NAME_LIFE)
                .map(|(address, _)| *address)
        });
        if let Some(address) = kept {
            return Ok(address);
        }
        let query = names::query(host, query_id());
        let first = timeout(
            LOOKUP,
            doh(tunnel, &self.0.tls, names::RESOLVERS[0], &query),
        )
        .await;
        let mut found = first
            .ok()
            .flatten()
            .and_then(|reply| names::answer(&reply, &query));
        if found.is_none() {
            let second = timeout(
                LOOKUP,
                dot(tunnel, &self.0.tls, names::RESOLVERS[1], &query),
            )
            .await;
            found = second
                .ok()
                .flatten()
                .and_then(|reply| names::answer(&reply, &query));
        }
        match found {
            Some(Found::Address(address)) if names::public(address) => {
                if let Ok(mut names) = self.0.names.lock() {
                    names.insert(host.to_string(), (address, Instant::now()));
                }
                Ok(address)
            }
            Some(_) => Err(Lookup::NoSuchName),
            None => Err(Lookup::Silent),
        }
    }

    /// One try of a request: the response and the ends of the tunnel it came by, or why it ended without
    /// one and whether another try may help.
    async fn attempt(
        &self,
        id: &str,
        target: &Target,
        request: &https::Request,
        left: &Left,
    ) -> Result<(https::Response, Nodes), (Why, bool)> {
        let (held, ms, tries) = self.tunnel().await.map_err(|(why, _)| (why, false))?;
        let Held {
            number,
            tunnel,
            nodes,
        } = held;
        if tries > 0 {
            phase(id, &format!("tunnel after {tries} exit(s)"), u128::from(ms));
        }
        let at = Instant::now();
        let address = match self.resolve(&tunnel, &target.host).await {
            Ok(address) => address,
            Err(Lookup::NoSuchName) => return Err((Why::NameNotFound, false)),
            Err(Lookup::Silent) => {
                phase(id, "name: no resolver answered", at.elapsed().as_millis());
                self.forget(number).await;
                return Err((Why::CutBeforeSend, true));
            }
        };
        phase(id, "name", at.elapsed().as_millis());
        let at = Instant::now();
        let tcp = match timeout(
            CONNECT,
            tunnel.tcp_connect(SocketAddr::from((address, 443))),
        )
        .await
        {
            Ok(Ok(tcp)) => tcp,
            Ok(Err(_)) => {
                phase(id, "connection refused", at.elapsed().as_millis());
                return Err((Why::CutBeforeSend, true));
            }
            Err(_) => {
                phase(id, "connection: no answer", at.elapsed().as_millis());
                self.forget(number).await;
                return Err((Why::CutBeforeSend, true));
            }
        };
        phase(id, "connected", at.elapsed().as_millis());
        let at = Instant::now();
        let secured = match timeout(CONNECT, https::secure(tcp, &target.host, &self.0.tls)).await {
            Ok(Ok(secured)) => secured,
            Ok(Err(Why::CertificateInvalid)) => {
                phase(id, "certificate refused", at.elapsed().as_millis());
                return Err((Why::CertificateInvalid, false));
            }
            Ok(Err(why)) => return Err((why, why == Why::CutBeforeSend)),
            Err(_) => return Err((Why::CutBeforeSend, true)),
        };
        phase(id, "secured", at.elapsed().as_millis());
        let at = Instant::now();
        let exchanged = https::exchange(secured, request, left).await;
        phase(id, "exchanged", at.elapsed().as_millis());
        exchanged
            .map(|response| (response, nodes))
            .map_err(|broke| {
                let again = matches!(broke.why, Why::CutBeforeSend | Why::CutAfterSend);
                (broke.why, again)
            })
    }

    async fn run(&self, fetch: Fetch, target: Target, left: Left) -> Answer {
        let started = Instant::now();
        let id = fetch.id.clone();
        let failed = |why: Why, left: &Left| {
            let fate = left.fate();
            // Once any try had begun to leave, a later break is one after sending too.
            let why = match (why, fate) {
                (Why::CutBeforeSend, Fate::Unknown) => Why::CutAfterSend,
                (why, _) => why,
            };
            Answer::Failed {
                id: id.clone(),
                why,
                sent: match fate {
                    Fate::NotSent => Sent::No,
                    Fate::Unknown => Sent::Unknown,
                },
            }
        };
        let body = match fetch
            .body
            .as_deref()
            .map(|body| base64::engine::general_purpose::STANDARD.decode(body))
        {
            None => Vec::new(),
            Some(Ok(body)) => body,
            Some(Err(_)) => return failed(Why::BadAsk, &left),
        };
        let request = https::Request {
            method: fetch.method.clone(),
            host: target.host.clone(),
            path: target.path.clone(),
            headers: fetch.headers.clone(),
            body,
        };
        let work = async {
            let _turn = self.0.at_once.acquire().await.ok();
            with_tries(
                fetch.paid,
                &left,
                || self.attempt(&id, &target, &request, &left),
                || phase(&id, "again", started.elapsed().as_millis()),
            )
            .await
        };
        match timeout(Duration::from_millis(fetch.deadline_ms), work).await {
            Ok(Ok((response, nodes))) => {
                let ms = started.elapsed().as_millis() as u64;
                phase(&id, "answered", u128::from(ms));
                Answer::Response {
                    id: id.clone(),
                    status: response.status,
                    headers: response.headers.clone(),
                    body: response.body_base64(),
                    ms,
                    nodes: Some(nodes),
                }
            }
            Ok(Err(why)) => failed(why, &left),
            Err(_) => {
                phase(&id, "deadline", started.elapsed().as_millis());
                failed(Why::TimedOut, &left)
            }
        }
    }
}

impl Net for Nym {
    fn open(&self) -> Boxed<Result<Up, (Why, u32)>> {
        let me = self.clone();
        Box::pin(async move {
            me.tunnel().await.map(|(held, ms, tries)| Up {
                ms,
                tries,
                nodes: Some(held.nodes),
            })
        })
    }

    fn fetch(&self, fetch: Fetch, target: Target, left: Left) -> Boxed<Answer> {
        let me = self.clone();
        Box::pin(async move { me.run(fetch, target, left).await })
    }

    fn close(&self) -> Boxed<()> {
        let me = self.clone();
        Box::pin(async move {
            let held = me.0.tunnel.lock().await.take();
            if let Some(held) = held {
                let at = Instant::now();
                let _ = timeout(Duration::from_secs(30), held.tunnel.shutdown()).await;
                phase("-", "tunnel closed", at.elapsed().as_millis());
            }
        })
    }
}

/// Tries `attempt` until it gives a response, or a reason another try cannot help, or `policy::again`
/// stops it: nothing that may have left goes again when the person pays for it.
pub async fn with_tries<R, F, Fut>(
    paid: bool,
    left: &Left,
    mut attempt: F,
    mut said_again: impl FnMut(),
) -> Result<R, Why>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<R, (Why, bool)>>,
{
    let mut sent_again = 0;
    loop {
        match attempt().await {
            Ok(response) => return Ok(response),
            Err((why, again)) => {
                if again && policy::again(left.fate(), paid, sent_again) {
                    sent_again += 1;
                    said_again();
                    continue;
                }
                return Err(why);
            }
        }
    }
}

/// A tunnel through this exit, with its two ends: the same steps as `Tunnel::new_with_ipr`, stopping in
/// between to read which entry gateway the client was given. The client draws it from all gateways, so once
/// in a while it is the exit itself. That one node would know both who asks and where it goes: no such
/// tunnel is used.
async fn build(exit: Recipient) -> Option<(Tunnel, Nodes)> {
    let stream = IpMixStream::new_with_ipr(exit).await.ok()?;
    let nodes = Nodes {
        entry: stream.nym_address().gateway().to_base58_string().into(),
        exit: exit.gateway().to_base58_string().into(),
    };
    if nodes.entry == nodes.exit {
        stream.disconnect().await;
        return None;
    }
    let tunnel = Tunnel::from_stream(stream).await.ok()?;
    Some((tunnel, nodes))
}

/// The exits with an IP packet router the directory lists, with their performance.
async fn exits() -> Option<Vec<(Exit, Recipient)>> {
    let urls = nym_sdk::NymNetworkDetails::new_mainnet().nym_api_urls();
    let client = nym_http_api_client::ClientBuilder::new_with_fronted_urls(urls)
        .and_then(|builder| builder.build())
        .ok()?;
    let listed = timeout(
        DIRECTORY,
        nym_sdk::ip_packet_client::discovery::retrieve_exit_nodes_with_performance(client),
    )
    .await
    .ok()?
    .ok()?;
    let exits: Vec<(Exit, Recipient)> = listed
        .into_iter()
        .map(|exit| {
            (
                Exit {
                    id: exit.address.to_string(),
                    performance: exit.performance,
                },
                exit.address,
            )
        })
        .collect();
    (!exits.is_empty()).then_some(exits)
}

/// A fresh DNS message id for each lookup.
fn query_id() -> u16 {
    (policy::draw() * 65536.0) as u16
}

/// TLS to a resolver by its address (its certificate names the address).
async fn resolver(
    tunnel: &Tunnel,
    tls: &tokio_rustls::TlsConnector,
    server: Ipv4Addr,
    port: u16,
) -> Option<tokio_rustls::client::TlsStream<nym_smolmix::TcpStream>> {
    let tcp = tunnel
        .tcp_connect(SocketAddr::from((server, port)))
        .await
        .ok()?;
    let name = ServerName::IpAddress(IpAddr::V4(server).into());
    tls.connect(name, tcp).await.ok()
}

/// DNS over HTTPS inside the tunnel (RFC 8484): one POST on a fresh connection.
async fn doh(
    tunnel: &Tunnel,
    tls: &tokio_rustls::TlsConnector,
    server: Ipv4Addr,
    query: &[u8],
) -> Option<Vec<u8>> {
    let stream = resolver(tunnel, tls, server, passport::RESOLVERS[0].port).await?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    let driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    let reply = async {
        let request = hyper::Request::builder()
            .method("POST")
            .uri("/dns-query")
            .header("host", server.to_string())
            .header("content-type", "application/dns-message")
            .header("accept", "application/dns-message")
            .header("connection", "close")
            .body(Full::new(Bytes::copy_from_slice(query)))
            .ok()?;
        let response = sender.send_request(request).await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body = Limited::new(response.into_body(), 64 * 1024)
            .collect()
            .await
            .ok()?;
        Some(body.to_bytes().to_vec())
    }
    .await;
    driver.abort();
    reply
}

/// DNS over TLS inside the tunnel (RFC 7858): the message with its two-byte length.
async fn dot(
    tunnel: &Tunnel,
    tls: &tokio_rustls::TlsConnector,
    server: Ipv4Addr,
    query: &[u8],
) -> Option<Vec<u8>> {
    let mut stream = resolver(tunnel, tls, server, passport::RESOLVERS[1].port).await?;
    let mut message = (query.len() as u16).to_be_bytes().to_vec();
    message.extend_from_slice(query);
    stream.write_all(&message).await.ok()?;
    stream.flush().await.ok()?;
    for _ in 0..4 {
        let mut length = [0u8; 2];
        stream.read_exact(&mut length).await.ok()?;
        let mut reply = vec![0u8; u16::from_be_bytes(length) as usize];
        stream.read_exact(&mut reply).await.ok()?;
        if reply.len() >= 2 && reply[0..2] == query[0..2] {
            return Some(reply);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Runs `with_tries` over an attempt that fails with `why` each time, marking the request as left
    /// when `leaves`; returns how many tries ran.
    async fn tries(paid: bool, why: Why, again: bool, leaves: bool) -> usize {
        let left = Left::default();
        let count = Cell::new(0);
        let result: Result<(), Why> = with_tries(
            paid,
            &left,
            || {
                count.set(count.get() + 1);
                if leaves {
                    left.mark();
                }
                async move { Err((why, again)) }
            },
            || {},
        )
        .await;
        assert_eq!(result, Err(why));
        count.get()
    }

    #[tokio::test]
    async fn a_paid_request_that_may_have_left_goes_once() {
        assert_eq!(
            tries(true, Why::CutAfterSend, true, true).await,
            1,
            "a paid request went twice"
        );
    }

    #[tokio::test]
    async fn a_free_request_that_may_have_left_goes_twice_at_most() {
        assert_eq!(tries(false, Why::CutAfterSend, true, true).await, 2);
    }

    #[tokio::test]
    async fn a_request_that_never_left_goes_three_times_at_most() {
        assert_eq!(tries(true, Why::CutBeforeSend, true, false).await, 3);
    }

    #[tokio::test]
    async fn a_reason_another_try_cannot_help_stops_at_once() {
        for why in [
            Why::CertificateInvalid,
            Why::NameNotFound,
            Why::NymUnreachable,
            Why::TooLarge,
        ] {
            assert_eq!(
                tries(false, why, false, false).await,
                1,
                "{why:?} was tried again"
            );
        }
    }

    #[tokio::test]
    async fn a_response_ends_the_tries() {
        let left = Left::default();
        let count = Cell::new(0);
        let result = with_tries(
            true,
            &left,
            || {
                count.set(count.get() + 1);
                let n = count.get();
                async move {
                    if n == 1 {
                        Err((Why::CutBeforeSend, true))
                    } else {
                        Ok(n)
                    }
                }
            },
            || {},
        )
        .await;
        assert_eq!(result, Ok(2));
    }
}
