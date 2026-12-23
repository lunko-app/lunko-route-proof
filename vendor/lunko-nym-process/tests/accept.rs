//! The acceptance run over the real Nym network: the process started the way the program that uses it
//! starts it, and talked to over its pipes. It needs the network, so it is ignored in the checks and run by
//! hand:
//!
//! `cargo test -p lunko-nym-process --test accept -- --ignored --nocapture --test-threads 1`
//!
//! `LUNKO_ACCEPT_LOG` names a file for the log. The log names the public hosts asked, never a body. Which
//! ways out the process takes meanwhile is seen from outside: `route-proof` watches this very program.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Requests without a key to well-known services, one after another: any HTTP status means the request went
/// there and came back.
const SERIES: [(&str, &str, &str); 8] = [
    ("s1", "openrouter.ai", "/api/v1/key"),
    (
        "s2",
        "openrouter.ai",
        "/api/v1/models/openai/gpt-oss-20b/endpoints",
    ),
    ("s3", "api.openai.com", "/v1/models"),
    ("s4", "api.anthropic.com", "/v1/models"),
    ("s5", "generativelanguage.googleapis.com", "/v1beta/models"),
    ("s6", "api.mistral.ai", "/v1/models"),
    ("s7", "api.x.ai", "/v1/models"),
    ("s8", "api.anthropic.com", "/v1/messages"),
];

/// Servers whose certificates do not check out, each in its own way.
const BAD_CERTIFICATES: [(&str, &str); 4] = [
    ("c1", "expired.badssl.com"),
    ("c2", "wrong.host.badssl.com"),
    ("c3", "self-signed.badssl.com"),
    ("c4", "untrusted-root.badssl.com"),
];

const TRACE: &str = "cloudflare.com";
const DOWNLOAD: &str = "speed.cloudflare.com";
const NO_SUCH: &str = "no-such-name-lunko.invalid";

struct Run {
    child: Child,
    input: Option<ChildStdin>,
    answers: Receiver<Value>,
    errors: Arc<Mutex<Vec<String>>>,
    started: Instant,
    log: Vec<String>,
    failures: Vec<String>,
}

fn recipients() -> Vec<String> {
    let mut all: Vec<String> = SERIES.iter().map(|(_, host, _)| host.to_string()).collect();
    all.extend(BAD_CERTIFICATES.iter().map(|(_, host)| host.to_string()));
    all.extend([TRACE, DOWNLOAD, NO_SUCH].map(String::from));
    all.sort();
    all.dedup();
    all
}

impl Run {
    fn start() -> Run {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lunko-nym"));
        command.env_clear();
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the process starts");
        let (send, answers) = channel();
        let output = child.stdout.take().expect("its output");
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    let _ = send.send(value);
                }
            }
        });
        let errors: Arc<Mutex<Vec<String>>> = Arc::default();
        let errors_kept = errors.clone();
        let error_output = child.stderr.take().expect("its error output");
        std::thread::spawn(move || {
            for line in BufReader::new(error_output).lines().map_while(Result::ok) {
                if let Ok(mut kept) = errors_kept.lock() {
                    kept.push(line);
                }
            }
        });
        let input = child.stdin.take();
        Run {
            child,
            input,
            answers,
            errors,
            started: Instant::now(),
            log: Vec::new(),
            failures: Vec::new(),
        }
    }

    fn note(&mut self, line: String) {
        let line = format!("+{:>6.1}s {line}", self.started.elapsed().as_secs_f64());
        println!("{line}");
        self.log.push(line);
    }

    fn check(&mut self, ok: bool, what: &str) {
        self.note(format!("{} {what}", if ok { "PASS" } else { "FAIL" }));
        if !ok {
            self.failures.push(what.to_string());
        }
    }

    fn ask(&mut self, ask: Value) {
        let mut line = ask.to_string();
        line.push('\n');
        if let Some(input) = self.input.as_mut() {
            let _ = input.write_all(line.as_bytes());
            let _ = input.flush();
        }
    }

    /// The next answer about `id` (or, for `None`, the next answer without one), within `wait`.
    fn answer(&mut self, id: Option<&str>, wait: Duration) -> Option<Value> {
        let until = Instant::now() + wait;
        loop {
            let left = until.checked_duration_since(Instant::now())?;
            let answer = self.answers.recv_timeout(left).ok()?;
            let matches = match id {
                Some(id) => answer["id"] == id,
                None => answer.get("id").is_none_or(Value::is_null),
            };
            if matches {
                return Some(answer);
            }
            self.note(format!("an answer out of turn: {}", short(&answer)));
        }
    }

    fn fetch(
        &mut self,
        id: &str,
        host: &str,
        path: &str,
        method: &str,
        paid: bool,
        deadline_ms: u64,
    ) {
        let mut ask = json!({
            "v": 1, "op": "fetch", "id": id, "recipients": [host, TRACE], "method": method,
            "url": format!("https://{host}{path}"), "paid": paid, "deadline_ms": deadline_ms,
        });
        if method == "POST" {
            ask["headers"] = json!([["content-type", "application/json"]]);
            // {"model":"x","max_tokens":1,"messages":[]}
            ask["body"] = json!("eyJtb2RlbCI6IngiLCJtYXhfdG9rZW5zIjoxLCJtZXNzYWdlcyI6W119");
        }
        self.ask(ask);
    }

    fn saw_phase(&self, needle: &str) -> bool {
        self.errors
            .lock()
            .map(|lines| lines.iter().any(|line| line.contains(needle)))
            .unwrap_or(false)
    }

    /// The process's rows in the system's connection table, seen from outside.
    fn sockets(&self) -> (usize, usize, usize) {
        let pid = self.child.id().to_string();
        let table = Command::new("netstat")
            .arg("-ano")
            .output()
            .expect("netstat runs");
        let rows: Vec<String> = String::from_utf8_lossy(&table.stdout)
            .lines()
            .filter(|line| line.split_whitespace().last() == Some(pid.as_str()))
            .map(String::from)
            .collect();
        let listening = rows.iter().filter(|row| row.contains("LISTENING")).count();
        let udp = rows
            .iter()
            .filter(|row| row.trim_start().starts_with("UDP"))
            .count();
        (rows.len(), listening, udp)
    }

    /// Closes and waits for the end.
    fn close(&mut self) {
        self.ask(json!({"v": 1, "op": "close"}));
        let closed = self.answer(None, Duration::from_secs(60));
        self.check(
            closed.as_ref().is_some_and(|a| a["op"] == "closed"),
            "close: the tunnel closes and the process says so",
        );
        drop(self.input.take());
        let mut ended = None;
        let until = Instant::now() + Duration::from_secs(90);
        while Instant::now() < until {
            if let Ok(Some(status)) = self.child.try_wait() {
                ended = Some(status);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if ended.is_none() {
            let _ = self.child.kill();
        }
        self.check(
            ended.is_some_and(|status| status.success()),
            "close: the process ends by itself, exit 0",
        );
        std::thread::sleep(Duration::from_millis(300));
        let errors = self
            .errors
            .lock()
            .map(|lines| lines.clone())
            .unwrap_or_default();
        for line in &errors {
            self.log.push(format!("        stderr {line}"));
        }
    }

    fn finish(self, label: &str) {
        if let Some(path) = std::env::var_os("LUNKO_ACCEPT_LOG") {
            let mut text = self.log.join("\n");
            text.push('\n');
            let _ = std::fs::write(path, text);
        }
        assert!(self.failures.is_empty(), "{label}: {:?}", self.failures);
    }
}

fn short(answer: &Value) -> String {
    let mut shown = answer.clone();
    if let Some(body) = shown.get_mut("body") {
        *body = json!(format!(
            "<{} base64 chars>",
            body.as_str().map_or(0, str::len)
        ));
    }
    if let Some(headers) = shown.get_mut("headers") {
        *headers = json!(headers.as_array().map_or(0, Vec::len));
    }
    shown.to_string()
}

#[test]
#[ignore = "needs the Nym network"]
fn acceptance() {
    let mut run = Run::start();
    run.note(format!(
        "start: lunko-nym, {} recipients, environment SystemRoot only",
        recipients().len()
    ));

    // Cold: nothing on the network before the first ask.
    std::thread::sleep(Duration::from_secs(3));
    let (rows, _, _) = run.sockets();
    run.check(
        rows == 0,
        &format!("cold: {rows} socket(s) before the first ask"),
    );

    // Open: the tunnel up and checked; a second open finds it up.
    let at = Instant::now();
    run.ask(json!({"v": 1, "op": "open"}));
    let opened = run.answer(None, Duration::from_secs(150));
    run.note(format!(
        "open: {} in {} ms",
        opened.as_ref().map_or("no answer".into(), short),
        at.elapsed().as_millis()
    ));
    run.check(
        opened.as_ref().is_some_and(|a| a["op"] == "opened"),
        "open: the tunnel is up and passed its check",
    );
    run.ask(json!({"v": 1, "op": "open"}));
    let warm = run.answer(None, Duration::from_secs(10));
    run.check(
        warm.as_ref()
            .is_some_and(|a| a["op"] == "opened" && a["tries"] == 0),
        "warm: a second open finds the checked tunnel at once",
    );
    let (rows, listening, udp) = run.sockets();
    run.check(
        listening == 0 && udp == 0,
        &format!("tunnel up: {rows} socket(s), {listening} listening, {udp} UDP"),
    );

    // The first request and the series.
    run.fetch("t1", TRACE, "/cdn-cgi/trace", "GET", false, 110_000);
    let answer = run.answer(Some("t1"), Duration::from_secs(120));
    run.note(format!(
        "t1 {TRACE}: {}",
        answer.as_ref().map_or("no answer".into(), short)
    ));
    run.check(
        answer.as_ref().is_some_and(|a| a["status"] == 200),
        "first request: a response",
    );
    let mut reached = 0;
    for (id, host, path) in SERIES {
        let method = if id == "s8" { "POST" } else { "GET" };
        run.fetch(id, host, path, method, false, 110_000);
        let answer = run.answer(Some(id), Duration::from_secs(120));
        if answer.as_ref().is_some_and(|a| a["op"] == "response") {
            reached += 1;
        }
        run.note(format!(
            "{id} {method} {host}{path}: {}",
            answer.as_ref().map_or("no answer".into(), short)
        ));
    }
    run.check(
        reached == SERIES.len(),
        &format!("series: {reached} of {} answered", SERIES.len()),
    );

    // Certificates that do not check out: refused before anything is sent.
    for (id, host) in BAD_CERTIFICATES {
        run.fetch(id, host, "/", "GET", true, 110_000);
        let answer = run.answer(Some(id), Duration::from_secs(120));
        run.note(format!(
            "{id} {host}: {}",
            answer.as_ref().map_or("no answer".into(), short)
        ));
        run.check(
            answer
                .as_ref()
                .is_some_and(|a| a["why"] == "certificate_invalid" && a["sent"] == "no"),
            &format!("{host}: certificate refused, nothing sent"),
        );
    }

    // A host the person did not agree to; a name that does not exist.
    run.ask(json!({
        "v": 1, "op": "fetch", "id": "f1", "recipients": [TRACE], "method": "GET",
        "url": "https://example.org/", "paid": true, "deadline_ms": 30_000,
    }));
    let answer = run.answer(Some("f1"), Duration::from_secs(10));
    run.note(format!(
        "f1 example.org with only {TRACE} agreed: {}",
        answer.as_ref().map_or("no answer".into(), short)
    ));
    run.check(
        answer
            .as_ref()
            .is_some_and(|a| a["why"] == "recipient_refused" && a["sent"] == "no"),
        "a host not agreed to: refused, nothing sent",
    );
    run.fetch("n1", NO_SUCH, "/", "GET", true, 60_000);
    let answer = run.answer(Some("n1"), Duration::from_secs(70));
    run.note(format!(
        "n1 {NO_SUCH}: {}",
        answer.as_ref().map_or("no answer".into(), short)
    ));
    run.check(
        answer
            .as_ref()
            .is_some_and(|a| a["why"] == "name_not_found" && a["sent"] == "no"),
        "a name that does not exist: said so, nothing sent",
    );

    // Cancel before anything left, cancel after the request left, a deadline before anything left.
    run.fetch("k1", TRACE, "/cdn-cgi/trace", "GET", true, 110_000);
    run.ask(json!({"v": 1, "op": "cancel", "id": "k1"}));
    let answer = run.answer(Some("k1"), Duration::from_secs(10));
    run.note(format!(
        "k1 cancelled at once: {}",
        answer.as_ref().map_or("no answer".into(), short)
    ));
    run.check(
        answer
            .as_ref()
            .is_some_and(|a| a["why"] == "cancelled" && a["sent"] == "no"),
        "cancel before sending: stopped, nothing sent",
    );
    run.fetch(
        "k2",
        DOWNLOAD,
        "/__down?bytes=1500000",
        "GET",
        true,
        200_000,
    );
    let until = Instant::now() + Duration::from_secs(120);
    while !run.saw_phase("k2 secured") && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1500));
    run.ask(json!({"v": 1, "op": "cancel", "id": "k2"}));
    let answer = run.answer(Some("k2"), Duration::from_secs(10));
    run.note(format!(
        "k2 cancelled 1.5 s after TLS: {}",
        answer.as_ref().map_or("no answer".into(), short)
    ));
    run.check(
        answer
            .as_ref()
            .is_some_and(|a| a["why"] == "cancelled" && a["sent"] == "unknown"),
        "cancel after sending: stopped, fate unknown",
    );
    run.fetch("d1", "api.mistral.ai", "/v1/models?d1", "GET", true, 1_000);
    let answer = run.answer(Some("d1"), Duration::from_secs(10));
    run.note(format!(
        "d1 deadline 1 s: {}",
        answer.as_ref().map_or("no answer".into(), short)
    ));
    run.check(
        answer.as_ref().is_some_and(|a| a["why"] == "timed_out"),
        "a deadline: stopped and said so",
    );

    // Phases and times only on the standard error.
    let hosts: Vec<String> = recipients();
    run.close();
    let named = run
        .errors
        .lock()
        .map(|lines| {
            lines
                .iter()
                .filter(|line| {
                    hosts.iter().any(|host| line.contains(host.as_str()))
                        || line.contains("example.org")
                })
                .count()
        })
        .unwrap_or(0);
    run.check(named == 0, &format!("logs: {named} line(s) name a host"));
    run.finish("acceptance");
}

/// Cold opens one after another, each in a fresh process: how long the tunnel takes, how many exits
/// were tried and how many were silent; then a close sent during an open.
#[test]
#[ignore = "needs the Nym network"]
fn opens() {
    let rounds: usize = std::env::var("LUNKO_ACCEPT_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(10);
    let mut log = Vec::new();
    let mut failures = Vec::new();
    for round in 1..=rounds {
        let mut run = Run::start();
        run.ask(json!({"v": 1, "op": "open"}));
        let opened = run.answer(None, Duration::from_secs(150));
        let silent = run
            .errors
            .lock()
            .map(|lines| {
                lines
                    .iter()
                    .filter(|line| line.contains(" silent "))
                    .count()
            })
            .unwrap_or(0);
        let line = format!(
            "open {round}: {} · silent exits {silent}",
            opened.as_ref().map_or("no answer".into(), short)
        );
        println!("{line}");
        log.push(line);
        if !opened.as_ref().is_some_and(|a| a["op"] == "opened") {
            failures.push(format!("open {round}"));
        }
        run.close();
        for line in run
            .errors
            .lock()
            .map(|lines| lines.clone())
            .unwrap_or_default()
        {
            log.push(format!("        stderr {line}"));
        }
    }
    let mut run = Run::start();
    run.ask(json!({"v": 1, "op": "open"}));
    std::thread::sleep(Duration::from_millis(1500));
    let at = Instant::now();
    run.ask(json!({"v": 1, "op": "close"}));
    let first = run.answer(None, Duration::from_secs(20));
    let second = run.answer(None, Duration::from_secs(20));
    let line = format!(
        "close 1.5 s into an open: {} then {} in {} ms",
        first.as_ref().map_or("no answer".into(), short),
        second.as_ref().map_or("no answer".into(), short),
        at.elapsed().as_millis()
    );
    println!("{line}");
    log.push(line);
    let stopped = first
        .as_ref()
        .is_some_and(|a| a["op"] == "not_opened" && a["why"] == "cancelled")
        && second.as_ref().is_some_and(|a| a["op"] == "closed")
        && at.elapsed() < Duration::from_secs(15);
    if !stopped {
        failures.push("close during an open".into());
    }
    drop(run.input.take());
    let _ = run.child.wait();
    if let Some(path) = std::env::var_os("LUNKO_ACCEPT_LOG") {
        let _ = std::fs::write(path, log.join("\n") + "\n");
    }
    assert!(failures.is_empty(), "opens: {failures:?}");
}
