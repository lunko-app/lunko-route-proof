//! How long a question takes: through Nym, and the very same bytes straight. Twenty rounds. Each brings up a
//! tunnel of its own, asks every question once through it, then asks them all once more straight, with the
//! command-line program that comes with Windows. The order of the questions changes from round to round.
//!
//! Only this proof ever asks straight, and only about public things chosen here. Everything goes to a
//! journal of its own, `latency.jsonl`, next to the one of the proof; `latency.rs` makes the numbers of it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use lunko_bnb_payment::chain::TxHash;
use lunko_bnb_payment::read::{self, Ask, Facts};
use lunko_bnb_payment::verdict::verdict;
use lunko_bnb_payment::{coins, url, OPERATORS};
use lunko_nym::client::{self, Client, Ended, Opening, Request};
use serde_json::{json, Value};

use crate::journal::Journal;
use crate::latency::{Road, FLOWS};
use crate::rules::text;
use crate::scene::{AGENT, HOLDER};
use crate::windows;

/// How many times each question is asked on each road.
pub const ROUNDS: usize = 20;
/// How long one request may take: as long as in `lunko-check`.
const DEADLINE: Duration = Duration::from_secs(60);
/// How long a tunnel may take.
const TUNNEL: Duration = Duration::from_secs(180);
/// Every order of three questions.
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [1, 2, 0],
    [2, 0, 1],
    [0, 2, 1],
    [2, 1, 0],
    [1, 0, 2],
];

/// How one request ended.
struct Sent {
    ms: u64,
    ended: String,
    body: Option<Vec<u8>>,
}

fn nothing(why: &str) -> Sent {
    Sent {
        ms: 0,
        ended: why.into(),
        body: None,
    }
}

/// Sends one body to one operator. The first argument tells the requests of a round apart.
type Sender<'a> = &'a (dyn Fn(&str, &str, &[u8]) -> Sent + Sync);

struct Measure<'a> {
    journal: Journal,
    nym: &'a Path,
    curl: PathBuf,
}

/// Plays `rounds` rounds and leaves their journal in `folder`.
pub fn play(folder: &Path, nym: &Path, rounds: usize, say: &dyn Fn(&str)) -> Result<(), String> {
    let root = std::env::var_os("SYSTEMROOT").ok_or("Windows does not say where it is")?;
    let file = folder.join("latency.jsonl");
    let measure = Measure {
        journal: Journal::new(&file)
            .map_err(|error| format!("{} cannot be made: {error}", file.display()))?,
        nym,
        curl: Path::new(&root).join("System32").join("curl.exe"),
    };
    let payment = measure.fresh_payment()?;
    let asks = [
        Ask::Check { tx: payment },
        balance().ok_or("no address")?,
        agent().ok_or("no agent")?,
    ];
    let program = std::fs::read(nym).map_err(|error| error.to_string())?;
    measure.tell(
        "-",
        "began",
        json!({
            "tool": concat!("route-proof ", env!("CARGO_PKG_VERSION")),
            "utc": windows::now(),
            "windows": windows::version(),
            "nym": {"bytes": program.len(), "sha256": windows::sha256(&program)},
            "rounds": rounds,
            "payment": payment.to_string(),
            "address": HOLDER,
            "agent": AGENT.0,
        }),
    );
    for round in 1..=rounds {
        say(&format!("Round {round} of {rounds}."));
        measure.round(&format!("round-{round:02}"), &asks, ORDERS[(round - 1) % 6]);
    }
    measure.tell("-", "done", json!({"utc": windows::now()}));
    Ok(())
}

fn balance() -> Option<Ask> {
    let args = json!({"address": HOLDER[2..]});
    Ask::parse(lunko_bnb_payment::BALANCE, args.as_object()?).ok()
}

fn agent() -> Option<Ask> {
    let args = json!({"agent": AGENT.0});
    Ask::parse(lunko_bnb_payment::AGENT, args.as_object()?).ok()
}

impl Measure<'_> {
    fn tell(&self, run: &str, what: &str, more: Value) {
        self.journal.write(run, "measure", what, more);
    }

    /// A payment in a coin of the list from the last final block: an operator shows how an operation ended
    /// to everyone only for about an hour.
    fn fresh_payment(&self) -> Result<TxHash, String> {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "eth_getBlockByNumber", "params": ["finalized", true],
        });
        for operator in OPERATORS {
            let answer = self.straight(operator, body.to_string().as_bytes()).body;
            let answer = answer.and_then(|body| serde_json::from_slice::<Value>(&body).ok());
            let block = answer.unwrap_or_default();
            let all = block["result"]["transactions"].as_array().into_iter();
            let found = all.flatten().find(|tx| {
                let text = |name: &str| tx[name].as_str().unwrap_or_default().to_lowercase();
                let listed = |coin: &coins::Coin| {
                    let contract = coin.contract.map(|contract| contract.to_string());
                    contract == Some(text("to"))
                };
                text("input").starts_with("0xa9059cbb") && coins::tokens().iter().any(listed)
            });
            if let Some(tx) = found.and_then(|tx| TxHash::parse(tx["hash"].as_str()?)) {
                return Ok(tx);
            }
        }
        Err("The last final block shows no payment in a coin of the list. Try once more.".into())
    }

    fn round(&self, run: &str, asks: &[Ask; 3], order: [usize; 3]) {
        let before = windows::processors();
        match Client::start(self.nym, Stdio::null()) {
            Ok(client) => {
                self.through_nym(run, &client, asks, order);
                client.close(Duration::from_secs(10));
            }
            Err(error) => {
                self.no_tunnel(run, &format!("the process did not start: {error}"), order)
            }
        }
        let send = |_: &str, operator: &str, body: &[u8]| self.straight(operator, body);
        self.flows(run, Road::Straight, &send, asks, order);
        let after = windows::processors();
        let (idle, all) = (after.0 - before.0, (after.1 - before.1).max(1));
        self.tell(
            run,
            "round",
            json!({"busy": 100 - (idle * 100 / all).min(100)}),
        );
    }

    fn through_nym(&self, run: &str, client: &Client, asks: &[Ask; 3], order: [usize; 3]) {
        match client.open(TUNNEL) {
            Opening::Opened { ms, tries } => {
                let nodes = client.nodes();
                self.tell(
                    run,
                    "tunnel",
                    json!({
                        "ms": ms, "tries": tries,
                        "entry": nodes.as_ref().map(|nodes| &nodes.entry),
                        "exit": nodes.as_ref().map(|nodes| &nodes.exit),
                    }),
                );
                let send =
                    |id: &str, operator: &str, body: &[u8]| by_nym(client, id, operator, body);
                self.flows(run, Road::Nym, &send, asks, order);
            }
            Opening::NotOpened { why, tries } => {
                self.no_tunnel(run, &format!("{why}, exits tried: {tries}"), order);
            }
            Opening::Lost => self.no_tunnel(run, "the process ended", order),
        }
    }

    /// Without a tunnel nobody would get an answer: every question of the round is one without.
    fn no_tunnel(&self, run: &str, why: &str, order: [usize; 3]) {
        self.tell(run, "tunnel", json!({"ms": null, "why": why}));
        for flow in order {
            let more = json!({"flow": FLOWS[flow].0, "road": Road::Nym.name(), "ms": null, "why": "no tunnel"});
            self.tell(run, "flow", more);
        }
    }

    fn flows(&self, run: &str, road: Road, send: Sender<'_>, asks: &[Ask; 3], order: [usize; 3]) {
        for flow in order {
            let name = FLOWS[flow].0;
            let ended = self.flow(run, name, road, send, &asks[flow]);
            let more = match ended {
                Ok((ms, state)) => {
                    json!({"flow": name, "road": road.name(), "ms": ms, "state": state})
                }
                Err(why) => json!({"flow": name, "road": road.name(), "ms": null, "why": why}),
            };
            self.tell(run, "flow", more);
        }
    }

    /// One question the way `lunko-check` asks it: every step to both operators at once, and the next step
    /// when both have answered. Its time is that of the slower operator in each step. It is answered when
    /// the answers are enough for a verdict; which one is written down too.
    fn flow(
        &self,
        run: &str,
        name: &str,
        road: Road,
        send: Sender<'_>,
        ask: &Ask,
    ) -> Result<(u64, String), String> {
        let mut sources = OPERATORS.map(|operator| (operator, Vec::<Facts>::new()));
        let mut whole = 0;
        for step in 0..ask.network_steps() {
            let last = |(_, facts): &(_, Vec<Facts>)| facts.last().cloned();
            let earlier: Vec<Facts> = sources.iter().filter_map(last).collect();
            let calls = read::calls(ask, step, &earlier).ok_or("the next step cannot be asked")?;
            let body = &read::body(&calls);
            let answers: Vec<Sent> = thread::scope(|scope| {
                let one = |operator: &'static str| {
                    let id = format!("{name}-{step}-{}", operator.len());
                    scope.spawn(move || send(&id, operator, body))
                };
                let asked = OPERATORS.map(one);
                let ended = asked.map(|run| run.join().unwrap_or_else(|_| nothing("a run fell")));
                ended.into()
            });
            let mut gap = None;
            for ((operator, facts), sent) in sources.iter_mut().zip(&answers) {
                let read = sent
                    .body
                    .as_ref()
                    .and_then(|body| read::read(ask, step, &calls, body).ok());
                let ended = match (&read, &sent.body) {
                    (None, Some(_)) => "answered what cannot be read",
                    _ => sent.ended.as_str(),
                };
                self.tell(
                    run,
                    "request",
                    json!({
                        "flow": name, "road": road.name(), "step": step, "operator": operator,
                        "ms": sent.ms, "ended": ended, "bytes": sent.body.as_ref().map(Vec::len),
                    }),
                );
                match read {
                    Some(read) => facts.push(read),
                    None => gap = Some(format!("{operator}: {ended}")),
                }
            }
            if let Some(gap) = gap {
                return Err(gap);
            }
            whole += answers.iter().map(|sent| sent.ms).max().unwrap_or_default();
        }
        let said = verdict(ask, &sources);
        match text(&said, "state") {
            "no_data" => Err(format!("no verdict: {}", text(&said, "why"))),
            state => Ok((whole, state.into())),
        }
    }

    /// The same bytes with no mixnet: one new connection for each, as over there. The time is the one
    /// `curl.exe` measures itself, from the question about the name to the last byte.
    fn straight(&self, operator: &str, body: &[u8]) -> Sent {
        let limit = DEADLINE.as_secs().to_string();
        let child = Command::new(&self.curl)
            .args(["-q", "-sS", "--http1.1", "--noproxy", "*"])
            .args(["--max-time", &limit])
            .args([
                "-H",
                "content-type: application/json",
                "--data-binary",
                "@-",
            ])
            .args(["-w", "\n%{http_code} %{time_total}", &url(operator)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return nothing("curl.exe did not start");
        };
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(body);
        }
        let Ok(output) = child.wait_with_output() else {
            return nothing("curl.exe fell");
        };
        told_by_curl(&output.stdout).unwrap_or_else(|| nothing("no answer"))
    }
}

/// The body, the status and the time, as `curl.exe` writes them one after another.
fn told_by_curl(output: &[u8]) -> Option<Sent> {
    let end = output.iter().rposition(|&byte| byte == b'\n')?;
    let (status, seconds) = std::str::from_utf8(&output[end + 1..])
        .ok()?
        .split_once(' ')?;
    // Some systems write the dot as a comma.
    let seconds: f64 = seconds.trim().replace(',', ".").parse().ok()?;
    let ms = (seconds * 1_000.0).round() as u64;
    Some(match status {
        "200" => Sent {
            ms,
            ended: "answered".into(),
            body: Some(output[..end].to_vec()),
        },
        "000" => Sent {
            ms,
            ended: "no answer".into(),
            body: None,
        },
        status => Sent {
            ms,
            ended: format!("answered with status {status}"),
            body: None,
        },
    })
}

fn by_nym(client: &client::Client, id: &str, operator: &str, body: &[u8]) -> Sent {
    let started = std::time::Instant::now();
    let request = Request {
        id,
        recipients: &[operator],
        method: "POST",
        url: &url(operator),
        headers: &[("content-type", "application/json")],
        body: Some(body),
        paid: false,
        deadline_ms: DEADLINE.as_millis() as u64,
    };
    let ended = client.fetch(&request, &|| false);
    let ms = started.elapsed().as_millis() as u64;
    let (ended, body) = match ended {
        Ended::Response {
            status: 200, body, ..
        } => ("answered".into(), Some(body)),
        Ended::Response { status, .. } => (format!("answered with status {status}"), None),
        Ended::Failed { why, .. } => (format!("no answer: {why}"), None),
        Ended::Refused { why } => (format!("not sent: {why}"), None),
        Ended::Lost => ("no answer: the Nym process ended".into(), None),
    };
    Sent { ms, ended, body }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_curl_says_is_read_from_its_end() {
        let sent = told_by_curl(b"[{\"a\":\n1}]\n200 0.123456").unwrap();
        assert_eq!((sent.ms, sent.ended.as_str()), (123, "answered"));
        assert_eq!(sent.body.as_deref(), Some(&b"[{\"a\":\n1}]"[..]));
        let sent = told_by_curl(b"busy\n429 1,5").unwrap();
        assert_eq!((sent.ms, sent.body), (1_500, None));
        assert_eq!(told_by_curl(b"\n000 0.0").unwrap().ended, "no answer");
        assert!(told_by_curl(b"").is_none());
    }

    #[test]
    fn every_order_is_another_one_and_every_question_can_be_asked() {
        for (n, order) in ORDERS.iter().enumerate() {
            let mut sorted = *order;
            sorted.sort_unstable();
            assert_eq!(sorted, [0, 1, 2]);
            assert!(!ORDERS[..n].contains(order));
        }
        for ask in [balance().unwrap(), agent().unwrap()] {
            assert_eq!(ask.network_steps(), 2);
        }
    }
}
