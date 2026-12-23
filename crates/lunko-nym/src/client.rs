//! The shell's side of the channel. It starts the process with no argument and an empty environment —
//! only `SYSTEMROOT`, which Windows needs to start any program — writes asks to its standard input and
//! reads its answers from its standard output, one line each. Several fetches may be under way at once:
//! each waits for the answer that names its id. A fetch whose caller stops is cancelled at the process,
//! and the process still says whether any of it left.
//!
//! A program that may not start another one, because it runs in a container of the system without any right
//! to the network, speaks the same lines over pipes someone else has laid ([`Client::over`]).
//!
//! The lines are built here by hand, and the tests read them back with [`crate::protocol::ask`] and
//! build the answers with [`crate::protocol::line`], so the two sides cannot drift apart.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::protocol::{Nodes, VERSION};

/// One HTTPS request through the tunnel, to one of the recipients the person agreed to.
#[derive(Clone)]
pub struct Request<'a> {
    /// 1–64 of `A-Z a-z 0-9 . _ -`, unique among the fetches under way.
    pub id: &'a str,
    pub recipients: &'a [&'a str],
    /// `GET` or `POST`.
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a [u8]>,
    /// A paid request whose fate is unknown is never sent again by itself.
    pub paid: bool,
    pub deadline_ms: u64,
}

/// A header may carry the person's key and the body their words: neither is ever written out.
impl fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| *name).collect();
        f.debug_struct("Request")
            .field("id", &self.id)
            .field("recipients", &self.recipients)
            .field("method", &self.method)
            .field("headers", &names)
            .field("body_bytes", &self.body.map(<[u8]>::len))
            .field("paid", &self.paid)
            .field("deadline_ms", &self.deadline_ms)
            .finish_non_exhaustive()
    }
}

/// How a fetch ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        ms: u64,
    },
    /// No response: the code of the process's reason, and `no` or `unknown` for whether any of it left.
    Failed { why: String, sent: String },
    /// The process did not take the ask: nothing of it left.
    Refused { why: String },
    /// The process ended, or answered what cannot be read: whether anything left is not known.
    Lost,
}

/// How bringing the tunnel up ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    Opened { ms: u64, tries: u32 },
    NotOpened { why: String, tries: u32 },
    Lost,
}

/// The end of a fetch and the ends of the tunnel its response came by, when the process named them.
type Told = (Ended, Option<Nodes>);

#[derive(Default)]
struct Waiting {
    fetches: HashMap<String, Sender<Told>>,
    opens: Vec<Sender<Opening>>,
    nodes: Option<Nodes>,
    gone: bool,
}

/// The process and its pipes.
pub struct Client {
    /// The process, when this client started it.
    child: Option<Child>,
    input: Mutex<Option<Box<dyn Write + Send>>>,
    waiting: Arc<Mutex<Waiting>>,
    reader: Option<JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How the process is started: with no argument and nothing of the environment but where Windows is, so no
/// setting of the computer can send it another way.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    if let Some(root) = std::env::var_os("SYSTEMROOT") {
        command.env("SYSTEMROOT", root);
    }
    command
}

impl Client {
    /// Starts the process. Its standard error (phases and times only) goes to `errors`.
    pub fn start(program: &Path, errors: Stdio) -> io::Result<Client> {
        let mut child = command(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(errors)
            .spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(io::Error::other("the process has no pipes"));
        };
        Ok(Client::with(Some(child), Box::new(input), output))
    }

    /// Speaks to a process that is already there: `input` is where it reads its asks, `output` where it
    /// writes its answers. Its end is not this client's to bring about.
    pub fn over(input: impl Write + Send + 'static, output: impl Read + Send + 'static) -> Client {
        Client::with(None, Box::new(input), output)
    }

    fn with(
        child: Option<Child>,
        input: Box<dyn Write + Send>,
        output: impl Read + Send + 'static,
    ) -> Client {
        let waiting = Arc::new(Mutex::new(Waiting::default()));
        let reader = {
            let waiting = Arc::clone(&waiting);
            thread::spawn(move || read_answers(output, &waiting))
        };
        Client {
            child,
            input: Mutex::new(Some(input)),
            waiting,
            reader: Some(reader),
        }
    }

    fn send(&self, line: &str) -> io::Result<()> {
        let mut input = lock(&self.input);
        let pipe = input
            .as_mut()
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
        pipe.write_all(line.as_bytes())?;
        pipe.write_all(b"\n")?;
        pipe.flush()
    }

    /// Brings the tunnel up, unless it is up, and waits up to `wait` for the answer.
    pub fn open(&self, wait: Duration) -> Opening {
        let (tell, told) = channel();
        {
            let mut waiting = lock(&self.waiting);
            if waiting.gone {
                return Opening::Lost;
            }
            waiting.opens.push(tell);
        }
        if self
            .send(&json!({"v": VERSION, "op": "open"}).to_string())
            .is_err()
        {
            return Opening::Lost;
        }
        told.recv_timeout(wait).unwrap_or(Opening::Lost)
    }

    /// The ends of the tunnel the process last named, when it names them.
    pub fn nodes(&self) -> Option<Nodes> {
        lock(&self.waiting).nodes.clone()
    }

    /// Sends one request and waits for its end. Once `stop` says so, the fetch is cancelled at the
    /// process, which still answers how it ended.
    pub fn fetch(&self, request: &Request<'_>, stop: &dyn Fn() -> bool) -> Ended {
        self.fetch_by(request, stop).0
    }

    /// The same, with the ends of the tunnel this very response came by, when the process names them.
    pub fn fetch_by(&self, request: &Request<'_>, stop: &dyn Fn() -> bool) -> Told {
        let (tell, told) = channel();
        {
            let mut waiting = lock(&self.waiting);
            if waiting.gone {
                return (Ended::Lost, None);
            }
            if waiting.fetches.contains_key(request.id) {
                return (Ended::Refused { why: "busy".into() }, None);
            }
            waiting.fetches.insert(request.id.to_string(), tell);
        }
        if self.send(&fetch_line(request)).is_err() {
            // The line did not reach the process: nothing of the request left.
            lock(&self.waiting).fetches.remove(request.id);
            let failed = Ended::Failed {
                why: "cut_before_send".into(),
                sent: "no".into(),
            };
            return (failed, None);
        }
        // The process ends every fetch by its deadline; this waits a little longer, and no more.
        let until =
            Instant::now() + Duration::from_millis(request.deadline_ms) + Duration::from_secs(15);
        let mut cancelled = false;
        loop {
            match told.recv_timeout(Duration::from_millis(50)) {
                Ok(ended) => return ended,
                Err(RecvTimeoutError::Disconnected) => return (Ended::Lost, None),
                Err(RecvTimeoutError::Timeout) if Instant::now() > until => {
                    lock(&self.waiting).fetches.remove(request.id);
                    return (Ended::Lost, None);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !cancelled && stop() {
                        cancelled = true;
                        let cancel = json!({"v": VERSION, "op": "cancel", "id": request.id});
                        let _ = self.send(&cancel.to_string());
                    }
                }
            }
        }
    }

    /// Closes the tunnel, waits up to `wait` for the process to end, and ends it if it has not. A process
    /// this client did not start is only waited for, until it has said its last line.
    pub fn close(mut self, wait: Duration) {
        let _ = self.send(&json!({"v": VERSION, "op": "close"}).to_string());
        // Without its input the process ends even if it missed the line.
        lock(&self.input).take();
        let until = Instant::now() + wait;
        while Instant::now() < until {
            let ended = match self.child.as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(Some(_))),
                None => self.reader.as_ref().is_none_or(JoinHandle::is_finished),
            };
            if ended {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        self.end();
        let reader = self.reader.take();
        // The reader of a process that lives on may wait for a line forever: it is left to itself.
        if let Some(reader) = reader.filter(|r| self.child.is_some() || r.is_finished()) {
            let _ = reader.join();
        }
    }

    fn end(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.end();
    }
}

/// The ask line of one fetch.
pub fn fetch_line(request: &Request<'_>) -> String {
    let mut ask = Map::new();
    ask.insert("v".into(), json!(VERSION));
    ask.insert("op".into(), json!("fetch"));
    ask.insert("id".into(), json!(request.id));
    ask.insert("recipients".into(), json!(request.recipients));
    ask.insert("method".into(), json!(request.method));
    ask.insert("url".into(), json!(request.url));
    ask.insert("headers".into(), json!(request.headers));
    if let Some(body) = request.body {
        ask.insert("body".into(), json!(base64::encode(body)));
    }
    ask.insert("paid".into(), json!(request.paid));
    ask.insert("deadline_ms".into(), json!(request.deadline_ms));
    Value::Object(ask).to_string()
}

/// Hands each answer line to whoever waits for it; when the output ends, everyone still waiting
/// learns that the process is gone.
fn read_answers(output: impl Read, waiting: &Mutex<Waiting>) {
    for line in BufReader::new(output).lines() {
        let Ok(line) = line else {
            break;
        };
        match answer(&line) {
            Some(Answer::Opening(opening)) => {
                let mut waiting = lock(waiting);
                if let Some(nodes) = nodes(&line) {
                    waiting.nodes = Some(nodes);
                }
                if !waiting.opens.is_empty() {
                    let _ = waiting.opens.remove(0).send(opening);
                }
            }
            Some(Answer::Fetch(id, ended)) => {
                let nodes = nodes(&line);
                let mut waiting = lock(waiting);
                if nodes.is_some() {
                    waiting.nodes.clone_from(&nodes);
                }
                if let Some(tell) = waiting.fetches.remove(&id) {
                    let _ = tell.send((ended, nodes));
                }
            }
            Some(Answer::Closed) => break,
            None => {}
        }
    }
    let mut waiting = lock(waiting);
    waiting.gone = true;
    for (_, tell) in waiting.fetches.drain() {
        let _ = tell.send((Ended::Lost, None));
    }
    for tell in waiting.opens.drain(..) {
        let _ = tell.send(Opening::Lost);
    }
}

enum Answer {
    Opening(Opening),
    Fetch(String, Ended),
    Closed,
}

/// The ends of the tunnel a line names, if it names both. They never change how the answer itself is read:
/// a process that does not name them is as good as one that does.
fn nodes(line: &str) -> Option<Nodes> {
    let value: Value = serde_json::from_str(line).ok()?;
    let nodes = value.get("nodes")?;
    let key = |name: &str| {
        let key = nodes.get(name)?.as_str()?;
        let good = (1..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric());
        good.then(|| key.into())
    };
    Some(Nodes {
        entry: key("entry")?,
        exit: key("exit")?,
    })
}

/// One answer line, read strictly; a line out of shape is passed over.
fn answer(line: &str) -> Option<Answer> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("v")? != &json!(VERSION) {
        return None;
    }
    let text = |name: &str| value.get(name)?.as_str().map(String::from);
    let number = |name: &str| value.get(name)?.as_u64();
    let tries = || number("tries").and_then(|tries| u32::try_from(tries).ok());
    match value.get("op")?.as_str()? {
        "opened" => Some(Answer::Opening(Opening::Opened {
            ms: number("ms")?,
            tries: tries()?,
        })),
        "not_opened" => Some(Answer::Opening(Opening::NotOpened {
            why: text("why")?,
            tries: tries()?,
        })),
        "response" => {
            let headers = value
                .get("headers")?
                .as_array()?
                .iter()
                .map(|pair| match pair.as_array()?.as_slice() {
                    [Value::String(name), Value::String(value)] => {
                        Some((name.clone(), value.clone()))
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            let ended = match base64::decode(&text("body")?) {
                Some(body) => Ended::Response {
                    status: u16::try_from(number("status")?).ok()?,
                    headers,
                    body,
                    ms: number("ms")?,
                },
                None => Ended::Lost,
            };
            Some(Answer::Fetch(text("id")?, ended))
        }
        "failed" => Some(Answer::Fetch(
            text("id")?,
            Ended::Failed {
                why: text("why")?,
                sent: text("sent")?,
            },
        )),
        "refused" => match value.get("id")? {
            Value::String(id) => Some(Answer::Fetch(
                id.clone(),
                Ended::Refused { why: text("why")? },
            )),
            // An open, a cancel or a close the process did not take.
            _ => Some(Answer::Opening(Opening::NotOpened {
                why: text("why")?,
                tries: 0,
            })),
        },
        "closed" => Some(Answer::Closed),
        _ => None,
    }
}

/// Base64 of RFC 4648 §4, the standard alphabet with padding, as the process writes and reads it. An
/// encoding, not cryptography: it carries the bytes an operator answered, nothing is hidden by it.
pub mod base64 {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    /// Not a digit: every byte outside the alphabet, padding, white space and the URL alphabet's `-`
    /// and `_` included.
    const NONE: u8 = 0xff;
    /// The value of each byte as a digit of the alphabet.
    const DIGITS: [u8; 256] = {
        let mut digits = [NONE; 256];
        let mut i = 0;
        while i < 64 {
            digits[ALPHABET[i] as usize] = i as u8;
            i += 1;
        }
        digits
    };

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    /// Only the canonical form, as RFC 4648 §3.5 lets a decoder insist: a length divisible by four,
    /// nothing outside the alphabet (no white space, no line break, no URL alphabet), padding only at
    /// the very end and only as much as the last group needs, and no bit set beyond the last byte.
    /// Whatever it takes, [`encode`] writes back exactly.
    pub fn decode(text: &str) -> Option<Vec<u8>> {
        let bytes = text.as_bytes();
        if !bytes.len().is_multiple_of(4) {
            return None;
        }
        let groups = bytes.len() / 4;
        let mut out = Vec::with_capacity(groups * 3);
        for (index, group) in bytes.chunks(4).enumerate() {
            let pad = group.iter().rev().take_while(|&&b| b == b'=').count();
            if pad > 2 || (pad > 0 && index + 1 != groups) {
                return None;
            }
            let mut n = 0u32;
            for (i, &b) in group[..4 - pad].iter().enumerate() {
                let digit = DIGITS[usize::from(b)];
                if digit == NONE {
                    return None;
                }
                n |= u32::from(digit) << (18 - 6 * i);
            }
            // The bits the padding stands for must be zero.
            if n & ((1 << (8 * pad)) - 1) != 0 {
                return None;
            }
            out.extend((0..3 - pad).map(|i| (n >> (16 - 8 * i)) as u8));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{self, Ask, Sent, Why};

    /// The alphabet of RFC 4648 §4, table 1, written out again apart from the code.
    const RFC_ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    /// xorshift64*: enough to spread the inputs of a test, nothing more.
    struct Spread(u64);

    impl Spread {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
    }

    /// A request may be written out by a careless line of a log: the key and the text are not in it.
    #[test]
    fn a_request_written_out_shows_no_header_value_and_no_body() {
        let request = Request {
            id: "ask.1",
            recipients: &["openrouter.ai"],
            method: "POST",
            url: "https://openrouter.ai/api/v1/chat/completions?code=SECRET-IN-URL",
            headers: &[("Authorization", "Bearer SECRET-IN-HEADER")],
            body: Some(b"SECRET-IN-BODY"),
            paid: true,
            deadline_ms: 1_000,
        };
        let shown = format!("{request:?} {request:#?}");
        assert!(!shown.contains("SECRET"), "{shown}");
        for part in [
            "ask.1",
            "openrouter.ai",
            "Authorization",
            "body_bytes",
            "14",
        ] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
    }

    #[test]
    fn base64_reads_back_the_test_vectors_of_rfc_4648() {
        // RFC 4648 §10.
        let vectors = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, coded) in vectors {
            assert_eq!(base64::encode(plain.as_bytes()), coded);
            assert_eq!(base64::decode(coded), Some(plain.as_bytes().to_vec()));
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(base64::decode(&base64::encode(&all)), Some(all));
    }

    #[test]
    fn base64_refuses_every_text_but_the_canonical_form() {
        let refused = [
            // A length not divisible by four: padding left out or added.
            "Z",
            "Zg",
            "Zg=",
            "Zm9vY",
            "Zg===",
            "Zm9vYg",
            // Padding where it may not stand, or more of it than the last group needs.
            "Z===",
            "====",
            "Zg==Zm9v",
            "Zm=v",
            "=Zm9",
            "Zm9v====",
            "Zm9v=Zm9",
            // Bytes outside the alphabet: the URL alphabet, a non-ASCII letter, a zero byte.
            "Zm-v",
            "Zm_v",
            "Zm\u{e9}",
            "Zm9\0",
            // White space and line breaks, anywhere.
            "Zm9 ",
            " Zm9",
            "Zm\r\n",
            "Zm9\t",
            "Zm9v    ",
            "Zm9v\r\nZg",
            // Bits set beyond the last byte.
            "Zh==",
            "Zm9=",
            "Zm+=",
            "AB==",
            "AAB=",
        ];
        for text in refused {
            assert_eq!(base64::decode(text), None, "{text:?}");
        }
    }

    #[test]
    fn base64_takes_back_only_what_it_writes() {
        // Every possible padded last group: taken exactly when no bit is set beyond the last byte,
        // and then written back the same.
        let digits: Vec<char> = RFC_ALPHABET.chars().collect();
        let mut taken = 0;
        for &first in &digits {
            for (b, &second) in digits.iter().enumerate() {
                let text = format!("{first}{second}==");
                let decoded = base64::decode(&text);
                assert_eq!(decoded.is_some(), b % 16 == 0, "{text}");
                if let Some(bytes) = decoded {
                    assert_eq!(base64::encode(&bytes), text);
                    taken += 1;
                }
                for &third in &digits {
                    let text = format!("{first}{second}{third}=");
                    let c = RFC_ALPHABET.find(third).unwrap();
                    let decoded = base64::decode(&text);
                    assert_eq!(decoded.is_some(), c % 4 == 0, "{text}");
                    if let Some(bytes) = decoded {
                        assert_eq!(base64::encode(&bytes), text);
                    }
                }
            }
        }
        assert_eq!(taken, 64 * 4);
        // Random text over the alphabet, padding, white space and the URL alphabet: whatever is
        // taken is the canonical form of what it gives.
        let pool: Vec<char> = format!("{RFC_ALPHABET}== \n-_").chars().collect();
        let mut spread = Spread(0x9e37_79b9_7f4a_7c15);
        let mut decoded = 0;
        for _ in 0..200_000 {
            let length = (spread.next() % 17) as usize;
            let text: String = (0..length)
                .map(|_| pool[(spread.next() % pool.len() as u64) as usize])
                .collect();
            if let Some(bytes) = base64::decode(&text) {
                assert_eq!(base64::encode(&bytes), text);
                decoded += usize::from(!text.is_empty());
            }
        }
        assert!(decoded > 10_000, "only {decoded} random texts were taken");
    }

    #[test]
    fn base64_carries_random_bytes_of_every_length_to_64_there_and_back() {
        let mut spread = Spread(0x2545_f491_4f6c_dd1d);
        for length in 0..=64usize {
            for _ in 0..200 {
                let bytes: Vec<u8> = (0..length).map(|_| spread.next() as u8).collect();
                let text = base64::encode(&bytes);
                assert_eq!(text.len(), length.div_ceil(3) * 4);
                let padding = (3 - length % 3) % 3;
                assert!(text.ends_with(&"=".repeat(padding)));
                assert!(text[..text.len() - padding]
                    .chars()
                    .all(|c| RFC_ALPHABET.contains(c)));
                assert_eq!(base64::decode(&text), Some(bytes));
            }
        }
    }

    #[test]
    fn the_process_takes_the_fetch_line_as_it_was_meant() {
        let body = br#"[{"jsonrpc":"2.0","id":1,"method":"eth_chainId","params":[]}]"#;
        let request = Request {
            id: "bnb-1.0.bsc-dataseed",
            recipients: &["bsc-dataseed.bnbchain.org"],
            method: "POST",
            url: "https://bsc-dataseed.bnbchain.org/",
            headers: &[("content-type", "application/json")],
            body: Some(body),
            paid: false,
            deadline_ms: 60_000,
        };
        let Ok(Ask::Fetch(fetch)) = protocol::ask(&fetch_line(&request)) else {
            panic!("the process refuses the line");
        };
        assert_eq!(fetch.id, request.id);
        assert_eq!(fetch.recipients, ["bsc-dataseed.bnbchain.org"]);
        assert_eq!(
            (fetch.method.as_str(), fetch.url.as_str()),
            ("POST", request.url)
        );
        assert_eq!(
            fetch.headers,
            [("content-type".to_string(), "application/json".to_string())]
        );
        assert_eq!(
            fetch.body.as_deref().and_then(base64::decode),
            Some(body.to_vec())
        );
        assert_eq!((fetch.paid, fetch.deadline_ms), (false, 60_000));
        let get = Request {
            method: "GET",
            body: None,
            ..request
        };
        assert!(
            matches!(protocol::ask(&fetch_line(&get)), Ok(Ask::Fetch(fetch)) if fetch.body.is_none())
        );
    }

    #[test]
    fn the_answers_the_process_writes_are_read_back() {
        let line = protocol::line(&protocol::Answer::Response {
            id: "f1".into(),
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            body: base64::encode(b"{\"ok\":true}"),
            ms: 812,
            nodes: Some(Nodes {
                entry: "EntryKey1".into(),
                exit: "ExitKey1".into(),
            }),
        });
        assert_eq!(
            nodes(&line).map(|nodes| (nodes.entry, nodes.exit)),
            Some(("EntryKey1".into(), "ExitKey1".into()))
        );
        // Half of them, or a key that is no key, is not a pair.
        assert!(nodes(&line.replace("EntryKey1", "")).is_none());
        assert!(nodes(&line.replace("EntryKey1", "a b")).is_none());
        assert!(nodes(&line.replace("\"exit\"", "\"other\"")).is_none());
        let Some(Answer::Fetch(
            id,
            Ended::Response {
                status,
                headers,
                body,
                ms,
            },
        )) = answer(&line)
        else {
            panic!("a response was not read");
        };
        assert_eq!((id.as_str(), status, ms), ("f1", 200, 812));
        assert_eq!(
            headers,
            [("content-type".to_string(), "application/json".to_string())]
        );
        assert_eq!(body, b"{\"ok\":true}");
        let line = protocol::line(&protocol::Answer::Failed {
            id: "f2".into(),
            why: Why::CutAfterSend,
            sent: Sent::Unknown,
        });
        assert!(matches!(
            answer(&line),
            Some(Answer::Fetch(id, Ended::Failed { why, sent })) if id == "f2" && why == "cut_after_send" && sent == "unknown"
        ));
        let line = protocol::line(&protocol::Answer::Opened {
            ms: 2300,
            tries: 1,
            nodes: None,
        });
        assert!(nodes(&line).is_none());
        assert!(matches!(
            answer(&line),
            Some(Answer::Opening(Opening::Opened { ms: 2300, tries: 1 }))
        ));
        let line = protocol::line(&protocol::Answer::NotOpened {
            why: Why::NymUnreachable,
            tries: 3,
        });
        assert!(matches!(
            answer(&line),
            Some(Answer::Opening(Opening::NotOpened { why, tries: 3 })) if why == "nym_unreachable"
        ));
        let line = protocol::line(&protocol::Answer::Refused {
            id: Some("f3".into()),
            why: Why::BadAsk,
        });
        assert!(
            matches!(answer(&line), Some(Answer::Fetch(id, Ended::Refused { why })) if id == "f3" && why == "bad_ask")
        );
        assert!(matches!(
            answer(&protocol::line(&protocol::Answer::Closed)),
            Some(Answer::Closed)
        ));
        // Out of shape: another version, a body that is not base64, no line at all.
        assert!(answer(&line.replace("\"v\":1", "\"v\":2")).is_none());
        let broken = protocol::line(&protocol::Answer::Response {
            id: "f4".into(),
            status: 200,
            headers: vec![],
            body: "not base64".into(),
            ms: 1,
            nodes: None,
        });
        assert!(matches!(
            answer(&broken),
            Some(Answer::Fetch(_, Ended::Lost))
        ));
        assert!(answer("").is_none());
    }

    /// A process that is only the other ends of two pipes: it reads asks and answers them as told.
    #[test]
    fn a_client_speaks_over_pipes_somebody_else_has_laid() {
        let (asks, ask_end) = io::pipe().expect("a pipe");
        let (answer_end, mut answers) = io::pipe().expect("a pipe");
        let process = thread::spawn(move || {
            let mut seen = Vec::new();
            for line in BufReader::new(asks).lines() {
                let ask = protocol::ask(&line.expect("a line")).expect("a good ask");
                let nodes = |exit: &str| {
                    Some(Nodes {
                        entry: "En".into(),
                        exit: exit.into(),
                    })
                };
                let answer = match &ask {
                    Ask::Open => protocol::Answer::Opened {
                        ms: 7,
                        tries: 1,
                        nodes: nodes("Ex1"),
                    },
                    Ask::Fetch(fetch) => protocol::Answer::Response {
                        id: fetch.id.clone(),
                        status: 200,
                        headers: vec![],
                        body: base64::encode(b"hi"),
                        ms: 1,
                        nodes: nodes("Ex2"),
                    },
                    _ => protocol::Answer::Closed,
                };
                writeln!(answers, "{}", protocol::line(&answer)).expect("written");
                let closed = ask == Ask::Close;
                seen.push(ask);
                if closed {
                    break;
                }
            }
            seen.len()
        });
        let client = Client::over(ask_end, answer_end);
        assert_eq!(client.nodes(), None);
        assert_eq!(
            client.open(Duration::from_secs(5)),
            Opening::Opened { ms: 7, tries: 1 }
        );
        assert_eq!(client.nodes().map(|n| n.exit), Some("Ex1".into()));
        let request = Request {
            id: "a",
            recipients: &["a.example"],
            method: "GET",
            url: "https://a.example/",
            headers: &[],
            body: None,
            paid: false,
            deadline_ms: 5_000,
        };
        let (ended, nodes) = client.fetch_by(&request, &|| false);
        assert!(matches!(ended, Ended::Response { status: 200, body, .. } if body == b"hi"));
        assert_eq!(nodes.map(|n| n.exit), Some("Ex2".into()));
        assert_eq!(client.nodes().map(|n| n.exit), Some("Ex2".into()));
        client.close(Duration::from_secs(5));
        assert_eq!(process.join().expect("the process ends"), 3);
    }

    #[test]
    fn a_client_whose_process_is_silent_does_not_wait_forever_when_closed() {
        let (_asks, ask_end) = io::pipe().expect("a pipe");
        let (answer_end, _answers) = io::pipe().expect("a pipe");
        let client = Client::over(ask_end, answer_end);
        let started = Instant::now();
        assert_eq!(client.open(Duration::from_millis(100)), Opening::Lost);
        client.close(Duration::from_millis(200));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
