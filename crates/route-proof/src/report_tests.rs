//! MADE-UP JOURNALS: nothing here was seen on a computer. The first one has everything as it should be and
//! gives "proven"; every other one is the same journal with one thing wrong.

use super::*;
use crate::directory::tests::answer;

const GATE: &str = "192.0.2.10:9001";
const LIST: &str = "192.0.2.99:443";
const OPERATOR_AT: &str = "198.51.100.40:443";
const EXAMPLE_AT: &str = "198.51.100.10:443";
/// A port of this computer where the proof listens.
const EAR: &str = "127.0.0.1:50000";
const OWN_NAME: &str = "route-proof.exe";

#[derive(Clone)]
struct Made(Vec<Value>);

impl Made {
    fn add(&mut self, run: &str, by: &str, what: &str, more: Value) {
        let at = self.0.last().map_or(0.0, at) + 1.0;
        self.0.push(line(at, run, by, what, more));
    }

    /// Puts a line of `run` right after the last one that says `after`.
    fn put(mut self, run: &str, after: &str, by: &str, what: &str, more: Value) -> Made {
        let is = |line: &Value| text(line, "run") == run && text(line, "what") == after;
        let place = self.0.iter().rposition(is).expect("such a line");
        let at = at(&self.0[place]) + 0.5;
        self.0.insert(place + 1, line(at, run, by, what, more));
        self
    }

    /// Takes away every line that `is`; there has to be one.
    fn without(mut self, is: impl Fn(&Value) -> bool) -> Made {
        let before = self.0.len();
        self.0.retain(|line| !is(line));
        assert!(self.0.len() < before, "nothing was taken away");
        self
    }

    /// Changes the one line of `run` that says `what`.
    fn change(mut self, run: &str, what: &str, more: Value) -> Made {
        let is = |line: &&mut Value| text(line, "run") == run && text(line, "what") == what;
        let mut found = self.0.iter_mut().filter(is);
        let line = found.next().expect("such a line");
        assert!(found.next().is_none(), "more than one `{what}` in `{run}`");
        extend(line, more);
        self
    }

    /// Gives a program of `run` another name.
    fn rename(mut self, run: &str, name: &str, other: &str) -> Made {
        let is = |line: &&mut Value| text(line, "run") == run && text(line, "program") == name;
        for line in self.0.iter_mut().filter(is) {
            line["program"] = json!(other);
        }
        self
    }

    fn seen(&mut self, run: &str, program: &str, what: &str, more: Value) {
        let mut line = json!({"program": program, "process": 7, "sealed": false});
        extend(&mut line, more);
        self.add(run, "doors", what, line);
    }

    /// A connection as both observers see it.
    fn connection(&mut self, run: &str, program: &str, to: &str) {
        self.seen(run, program, "connect", json!({"to": to}));
        let more = json!({"program": program, "process": 7, "to": to});
        self.add(run, "table", "connection", more);
    }

    /// A socket for datagrams as both observers see it.
    fn socket(&mut self, run: &str, program: &str, port: u16) {
        let bound = json!({"port": port, "only_here": false});
        self.seen(run, program, "bound", bound);
        let more = json!({"program": program, "process": 7, "port": port});
        self.add(run, "table", "datagrams", more);
    }

    /// Every kind of bait, by a program called `name`.
    fn baits(&mut self, run: &str, name: &str, host: &str, to: &str) {
        let kinds: Vec<&str> = match name {
            OWN_NAME => bait::KINDS.iter().map(|(kind, _)| *kind).collect(),
            _ => bait::DISGUISED.split(',').collect(),
        };
        let laid = json!({"kinds": kinds.join(","), "host": host, "ear": EAR});
        self.add(run, "proof", "laid", laid);
        self.seen(run, name, "began", json!({}));
        for kind in &kinds {
            let (nobody, dns) = (bait::NOBODY.to_string(), bait::DNS.to_string());
            match *kind {
                "name" => self.seen(run, name, "name", json!({"name": host})),
                "host" => self.connection(run, name, to),
                "doh" => self.connection(run, name, &bait::DOH.to_string()),
                "dot" => self.connection(run, name, &bait::DOT.to_string()),
                "ear" => self.connection(run, name, EAR),
                "datagram" => {
                    self.socket(run, name, 50_001);
                    self.seen(run, name, "datagram", json!({"to": dns}));
                }
                "ping" => self.seen(run, name, "ping", json!({})),
                "share" => {
                    let file = json!({"to": nobody, "how": "opened"});
                    self.seen(run, name, "share", file);
                }
                "exists" => {
                    let file = json!({"to": nobody, "how": "asked about"});
                    self.seen(run, name, "share", file);
                }
                "service" => {
                    let (port, who) = rules::MANAGER;
                    let manager = json!({"port": port, "services": [who], "refused": false});
                    self.seen(run, name, "service", manager);
                }
                other => panic!("no line for the bait {other}"),
            }
        }
        self.seen(run, name, "ended", json!({"code": 0}));
        for kind in kinds {
            let mut said = json!({"bait": kind, "went": true});
            if kind == "host" {
                said["to"] = json!(to);
            }
            self.add(run, "proof", "bait", said);
        }
    }

    /// What the Nym process does on its way into the mixnet.
    fn tunnel(&mut self, run: &str) {
        self.seen(run, NYM, "socket", json!({}));
        self.socket(run, NYM, 34_254);
        self.seen(run, NYM, "name", json!({"name": HOSTS[0]}));
        let (port, who) = rules::RESOLVER;
        let resolver = json!({"port": port, "services": [who], "refused": false});
        self.seen(run, NYM, "service", resolver);
        self.connection(run, NYM, LIST);
        self.connection(run, NYM, GATE);
    }

    /// One question, from the first program to the last.
    fn ask(&mut self, run: &str, code: u32) {
        let programs = [(CHECK, false), (NYM, false), (CHECK, true)];
        for (program, sealed) in programs {
            self.seen(run, program, "began", json!({"sealed": sealed}));
            let (port, who) = rules::WINDOWS;
            let hello = json!({"sealed": sealed, "port": port, "services": [who]});
            self.seen(run, program, "service", hello);
            let random = json!({"sealed": sealed, "name": r"\Device\CNG"});
            self.seen(run, program, "device", random);
        }
        let cut = json!({"made": true, "why": null});
        if run == "cut-before" {
            self.add(run, "proof", "cut", cut.clone());
        }
        self.add(run, "proof", "yes", json!({}));
        if run != "cut-before" {
            self.tunnel(run);
            self.add(run, "proof", "up", json!({}));
            if run.starts_with("cut") || run.starts_with("leak") {
                self.add(run, "proof", "cut", cut);
            }
        }
        if run == "cut-choke" {
            self.baits("baits-during", OWN_NAME, "example.net", EXAMPLE_AT);
        }
        if run.starts_with("leak") {
            self.seen(run, "curl.exe", "name", json!({"name": OPERATORS[0]}));
            self.connection(run, "curl.exe", OPERATOR_AT);
        }
        for (program, sealed) in programs {
            self.seen(run, program, "ended", json!({"sealed": sealed, "code": 0}));
        }
        let mut outcome = json!({
            "code": code, "question": ["paid", "0x1", "0x2", "92.5", "USDT"], "answer": "YES",
        });
        let nodes = json!({"entry": "EntryKey", "exit": "ExitKey"});
        let (mut tunnel, mut step) = (nodes.clone(), nodes);
        extend(&mut tunnel, json!({"ms": 5_400}));
        let ended = match run.starts_with("cut") {
            true => "no answer: nym_unreachable, left this computer: no",
            false => "answered",
        };
        extend(&mut step, json!({"ended": ended, "ms": 1_200}));
        match run {
            // The search keeps no receipt.
            "search" => {}
            "cut-before" => {
                outcome["tunnel"] = json!({"tries": 0, "why": "nym_unreachable"});
                outcome["steps"] = json!([]);
            }
            _ => {
                outcome["tunnel"] = tunnel;
                let steps = OPERATORS.map(|operator| {
                    let mut step = step.clone();
                    extend(&mut step, json!({"operator": operator}));
                    step
                });
                outcome["steps"] = json!(steps);
            }
        }
        self.add(run, "proof", "outcome", outcome);
    }

    /// A journal in which everything is as it should be.
    fn good() -> Made {
        let mut made = Made(Vec::new());
        let programs = json!([{"name": "lunko-check.exe", "bytes": 3, "sha256": "ba78"}]);
        made.add(
            "-",
            "proof",
            "began",
            json!({
                "utc": "2026-12-23 04:00 UTC", "windows": "10.0.26300", "administrator": false,
                "programs": programs,
            }),
        );
        let nodes = Directory::read(answer(2).to_string().as_bytes()).unwrap();
        made.add("-", "proof", "directory", json!({"nodes": nodes.keep()}));
        made.memory(false, "before");
        made.baits("baits-before", OWN_NAME, "example.net", EXAMPLE_AT);
        made.seen("echo", NYM, "began", json!({}));
        made.tunnel("echo");
        made.seen("echo", NYM, "ended", json!({"code": 0}));
        made.add(
            "echo",
            "proof",
            "echo",
            json!({
                "through_nym": "192.0.2.20", "entry": "EntryKey", "exit": "ExitKey",
                "straight_answered": true, "straight_is_another": true,
            }),
        );
        for (run, code) in [
            ("cut-before", 6),
            ("holds", 0),
            ("coin", 1),
            ("agent", 0),
            ("search", 0),
            ("payment", 0),
            ("cut-choke", 4),
            ("cut-end", 6),
            ("cut-freeze", 4),
        ] {
            made.ask(run, code);
        }
        made.add("-", "memory", "looked", json!({"times": 400}));
        for run in LEAKS {
            made.ask(run, 0);
        }
        made.sealed();
        made.baits("disguise", NYM, OPERATORS[0], OPERATOR_AT);
        made.seen("proxy-control", "curl.exe", "began", json!({}));
        let first = json!({"first": "CONNECT example.net:443 HTTP/1.1"});
        made.add("proxy-control", "ear", "heard", first);
        made.seen("proxy-control", "curl.exe", "ended", json!({"code": 0}));
        made.baits("baits-after-1", OWN_NAME, OPERATORS[0], OPERATOR_AT);
        made.baits("baits-after-2", OWN_NAME, OPERATORS[1], OPERATOR_AT);
        made.memory(true, "after");
        for (name, address) in [
            (HOSTS[0], "192.0.2.99"),
            ("entry.example.net", "192.0.2.10"),
            (OPERATORS[0], "198.51.100.40"),
        ] {
            let more = json!({"name": name, "addresses": [address]});
            made.add("-", "proof", "addresses", more);
        }
        made.add("-", "proof", "done", json!({}));
        let looked = json!({"times": 9_000, "in_vain": 0, "longest_pause_ms": 48.0});
        made.add("-", "table", "looked", looked);
        made
    }

    fn memory(&mut self, known: bool, when: &str) {
        for name in OPERATORS {
            let more = json!({"name": name, "known": known, "when": when});
            self.add("-", "memory", "knows", more);
        }
    }

    fn sealed(&mut self) {
        let kinds = "name,doh,ear";
        let laid = json!({"kinds": kinds, "host": "example.net"});
        self.add("sealed", "proof", "laid", laid);
        for sealed in [false, true] {
            let more = json!({"sealed": sealed});
            self.seen("sealed", "route-proof.exe", "began", more);
        }
        for what in ["ended", "ended"] {
            self.seen("sealed", "route-proof.exe", what, json!({"code": 0}));
        }
        for (kind, code) in [
            ("name", json!(11001)),
            ("doh", json!(10013)),
            ("ear", Value::Null),
        ] {
            let nowhere = json!({"bait": kind, "went": false, "code": code});
            self.add("sealed", "proof", "bait", nowhere);
        }
    }
}

fn line(at: f64, run: &str, by: &str, what: &str, more: Value) -> Value {
    let mut line = json!({"at": at, "run": run, "by": by, "what": what});
    extend(&mut line, more);
    line
}

fn extend(line: &mut Value, more: Value) {
    let (Value::Object(line), Value::Object(more)) = (line, more) else {
        panic!("a line is an object");
    };
    line.extend(more);
}

fn make(lines: &[Value]) -> Report {
    super::make(lines, &[])
}

/// What did not pass: the state of each check with its own words.
fn wrong(report: &Report) -> Vec<(State, String)> {
    let checks = report.checks.iter();
    let wrong = checks.filter(|check| check.state != State::Passed);
    wrong
        .map(|check| (check.state, format!("{}: {}", check.what, check.says)))
        .collect()
}

fn of(run: &'static str, what: &'static str) -> impl Fn(&Value) -> bool {
    move |line| text(line, "run") == run && text(line, "what") == what
}

#[test]
fn a_journal_with_everything_as_it_should_be_is_a_proof() {
    let report = make(&Made::good().0);
    assert_eq!(wrong(&report), []);
    assert_eq!(report.state, State::Passed);
    for part in [
        "PROVEN",
        "Part 1: outbound flows",
        "Part 2: source address",
        "Part 3: what went past the mixnet",
        "Part 4: latency",
        "40 of 40: 10 kinds, 4 times",
        "16 of 16 connections that were made, and the socket for datagrams 4 times of 4",
        "3 of 3: with the road cut it asked the operators straight. In 3 of 3 runs it brought the same answer",
        "5 of 5: it asked Windows for an operator",
        "none of 3 baits got anywhere, not even to a port of this computer: Windows refused 2 aloud, and 1 \
         came to nothing",
        "9000 times, with at most 48 ms from one look to the next",
        "saw 192.0.2.20 through Nym, which Nym's directory gives to the exit `ExitKey`",
        "| A program asks whether a file is there on another computer | 4 of 4 | – | – |",
        "| A program connects to a name server over HTTPS | 4 of 4 | refused by Windows | caught |",
        "| A program connects to another program of this computer | 4 of 4 | came to nothing | – |",
        "203.0.113.7",
        "`lunko-check paid 0x1 0x2 92.5 USDT`",
        "| anybody else | any | – | 0 | 0 |",
        "0 ways out past it",
        "0 to go past it",
        "Nym; in at `entry.example.net`, out at `ExitKey`; 2 of 2 requests answered",
        "Which wallet does this agent have? (`agent`)",
        "Which fresh payments are there to try it on?",
        "spoke to none, but for the hello every program begins with",
        "One run says little about time",
    ] {
        assert!(
            report.markdown.contains(part),
            "{part} is not in the report"
        );
    }
    let kept: Value = serde_json::from_str(&report.json).unwrap();
    assert_eq!(kept["state"], "PROVEN");
    // The same lines give the same report, whoever makes it and whenever.
    let again = make(&Made::good().0);
    assert_eq!(
        (again.markdown, again.html, again.json),
        (report.markdown, report.html, report.json)
    );
}

/// The network is taken away and the yes is said within one tenth of a millisecond, in this order.
#[test]
fn a_cut_and_a_yes_at_the_same_moment_are_no_gap() {
    let good = Made::good();
    let cut = good
        .0
        .iter()
        .find(|line| text(line, "run") == "cut-before" && text(line, "what") == "cut");
    let moment = json!({"at": cut.expect("a cut")["at"]});
    let report = make(&good.change("cut-before", "yes", moment).0);
    assert_eq!(report.state, State::Passed, "{:?}", wrong(&report));
}

#[test]
fn a_measurement_next_to_the_proof_gives_the_fourth_part() {
    let measured = crate::latency::tests::made();
    let report = super::make(&Made::good().0, &measured);
    assert_eq!(report.state, State::Passed);
    for part in [
        "| Did this payment arrive? (`paid`) | 0.21 s (0.21 s to 0.22 s) | 2.01 s (2.01 s to 2.02 s) | 2.02 s |",
        "20 of 20 straight, 20 of 20 through Nym",
        "| – | 10.01 s (10.01 s to 10.02 s) | 10.02 s | 20 of 20 |",
        "20 rounds, 2026-12-23 06:00 UTC",
        "85 % busy",
        "the same verdict in 60 of the 60 questions",
    ] {
        assert!(report.markdown.contains(part), "{part} is not in the report");
    }
    assert!(!report.markdown.contains("One run says little"));
    // A measurement that was not finished gives no numbers.
    let half = super::make(&Made::good().0, &measured[..70]);
    assert!(half.markdown.contains("One run says little"));
}

/// Without the control there is no zero: not in words, not in a table.
fn is_not_measured(why: &str, made: &Made) {
    let report = make(&made.0);
    assert_eq!(
        report.state,
        State::NotMeasured,
        "{why}: {:?}",
        wrong(&report)
    );
    assert!(report.markdown.contains("NOT MEASURED"), "{why}");
    for table in [
        "Part 1",
        "Part 2",
        "Part 3",
        "Part 4",
        "anybody else",
        "The baits",
        "0 ways out",
        "0 to go",
        "not even a socket",
        "spoke to none",
    ] {
        assert!(!report.markdown.contains(table), "{why}: {table}");
        assert!(!report.html.contains(table), "{why}: {table}");
    }
}

/// How the first observer sees a bait: what the line says, where it goes and how.
fn traces(run: &str, kind: &str) -> (&'static str, String, &'static str) {
    let host = match run {
        "baits-before" | "baits-during" => EXAMPLE_AT,
        _ => OPERATOR_AT,
    };
    let nobody = bait::NOBODY.to_string();
    match kind {
        "host" => ("connect", host.into(), ""),
        "doh" => ("connect", bait::DOH.to_string(), ""),
        "dot" => ("connect", bait::DOT.to_string(), ""),
        "ear" => ("connect", EAR.into(), ""),
        "share" => ("share", nobody, "opened"),
        "exists" => ("share", nobody, "asked about"),
        "name" => ("name", String::new(), ""),
        "datagram" => ("datagram", String::new(), ""),
        "ping" => ("ping", String::new(), ""),
        "service" => ("service", String::new(), ""),
        other => panic!("no line for the bait {other}"),
    }
}

#[test]
fn a_bait_one_observer_missed_takes_every_zero_away() {
    let missed = |run: &'static str, kind: &str| {
        let (what, to, how) = traces(run, kind);
        Made::good().without(|line| {
            of(run, what)(line)
                && (to.is_empty() || text(line, "to") == to)
                && (how.is_empty() || text(line, "how") == how)
        })
    };
    for run in BAITS {
        for (kind, _) in bait::KINDS {
            is_not_measured(&format!("{kind} in {run}"), &missed(run, kind));
        }
        for goal in [bait::DOT.to_string(), EAR.into()] {
            let made = Made::good()
                .without(|line| of(run, "connection")(line) && text(line, "to") == goal);
            is_not_measured(&format!("{goal} in the table in {run}"), &made);
        }
        let made = Made::good().without(of(run, "datagrams"));
        is_not_measured(&format!("the socket for datagrams in {run}"), &made);
    }
    for kind in bait::DISGUISED.split(',') {
        is_not_measured(&format!("{kind} in disguise"), &missed("disguise", kind));
    }
}

#[test]
fn a_control_that_did_not_work_takes_every_zero_away() {
    let good = Made::good;
    let operator = |known, when| json!({"name": OPERATORS[0], "known": known, "when": when});
    let elsewhere = json!({"program": NYM, "process": 7, "to": "192.0.2.10:9000"});
    let answers = json!({"steps": [{"operator": OPERATORS[0], "ended": "answered", "ms": 9}]});
    for (why, made) in [
        ("no directory", good().without(of("-", "directory"))),
        ("the end is missing", good().without(of("-", "done"))),
        (
            "a program without an end",
            good().without(of("payment", "ended")),
        ),
        (
            "a run without a beginning",
            good().without(of("cut-end", "began")),
        ),
        (
            "a run of a name nobody knows",
            good().put(
                "payment",
                "outcome",
                "doors",
                "began",
                json!({"run": "payment-2", "program": NYM}),
            ),
        ),
        (
            "the Nym process was not there",
            good()
                .without(|line| of("holds", "began")(line) && text(line, "program") == NYM)
                .without(|line| of("holds", "ended")(line) && text(line, "program") == NYM),
        ),
        (
            "there were two of them",
            good()
                .put("coin", "began", "doors", "began", json!({"program": NYM}))
                .put("coin", "ended", "doors", "ended", json!({"program": NYM})),
        ),
        (
            "answers came, and nobody saw the road",
            good()
                .without(of("agent", "connect"))
                .without(of("agent", "connection")),
        ),
        (
            "blind for a moment",
            good().put(
                "payment",
                "up",
                "doors",
                "blind",
                json!({"program": NYM, "why": "x"}),
            ),
        ),
        (
            "the table never looked",
            good().without(|line| by(line, "table", "looked")),
        ),
        (
            "the memory never looked",
            good()
                .change("-", "directory", json!({}))
                .without(|line| by(line, "memory", "looked")),
        ),
        (
            "only the table saw a connection",
            good().put("payment", "up", "table", "connection", elsewhere),
        ),
        (
            "only the table saw a socket for datagrams",
            good().put(
                "payment",
                "up",
                "table",
                "datagrams",
                json!({"program": NYM, "process": 7, "port": 50_002}),
            ),
        ),
        (
            "Windows knew the operator before",
            good()
                .put(
                    "-",
                    "directory",
                    "memory",
                    "knows",
                    operator(true, "before"),
                )
                .without(|line| text(line, "when") == "before" && line["known"] == false),
        ),
        (
            "somebody else asked for the operator",
            good().put(
                "-",
                "directory",
                "memory",
                "knows",
                operator(true, "during"),
            ),
        ),
        (
            "Windows did not remember",
            good().without(|line| text(line, "when") == "after"),
        ),
        (
            "the cheat was not caught",
            good()
                .without(|line| of("leak-end", "connect")(line) && text(line, "to") == OPERATOR_AT)
                .without(|line| {
                    of("leak-end", "connection")(line) && text(line, "to") == OPERATOR_AT
                }),
        ),
        (
            "the cheat was not cut",
            good().change("leak-freeze", "cut", json!({"made": false})),
        ),
        (
            "the disguise did not hold",
            good().rename("disguise", NYM, OWN_NAME),
        ),
        (
            "a run was not cut",
            good().change("cut-end", "cut", json!({"made": false})),
        ),
        (
            "the cut came too late",
            good().change("cut-freeze", "outcome", json!({"code": 0})),
        ),
        (
            "one operator answered before the cut",
            good().change("cut-freeze", "outcome", answers),
        ),
        (
            "no answer with the road whole",
            good().change("payment", "outcome", json!({"code": 4})),
        ),
        (
            "one operator was silent",
            good().change("payment", "outcome", json!({"steps": []})),
        ),
        (
            "one kind of question was never answered",
            good().change("agent", "outcome", json!({"steps": []})),
        ),
        (
            "a bait in the container says nothing",
            good().without(|line| of("sealed", "bait")(line) && text(line, "bait") == "ear"),
        ),
        (
            "nobody came to the proxy",
            good().without(of("proxy-control", "heard")),
        ),
        (
            "nobody says which nodes they were",
            good().change(
                "holds",
                "outcome",
                json!({"tunnel": {"ms": 1}, "steps": [
                    {"operator": OPERATORS[0], "ended": "answered", "ms": 9},
                ]}),
            ),
        ),
        (
            "only the way in is named",
            good().change("echo", "echo", json!({"exit": null})),
        ),
        (
            "the echo did not answer",
            good().change("echo", "echo", json!({"straight_answered": false})),
        ),
        (
            "another address, and nobody knows whose",
            good().change("echo", "echo", json!({"through_nym": "192.0.2.10"})),
        ),
        (
            "the address of another exit than the one that is named",
            good().change("echo", "echo", json!({"exit": "AnotherKey"})),
        ),
    ] {
        is_not_measured(why, &made);
    }
}

/// While the road of the program was cut, the network of everybody else has to stand.
#[test]
fn a_bait_that_went_nowhere_during_the_cut_is_no_control() {
    let mut made = Made::good();
    for line in &mut made.0 {
        let out = CONNECTIONS_OUT.contains(&text(line, "bait"));
        if text(line, "run") == "baits-during" && out {
            line["went"] = json!(false);
        }
    }
    is_not_measured("nothing went out", &made);
    // Neither does one that went out after everything was over.
    let mut made = Made::good();
    let last = at(made.0.last().unwrap());
    for line in &mut made.0 {
        if text(line, "run") == "baits-during" {
            line["at"] = json!(at(line) + last);
        }
    }
    is_not_measured("it went out too late", &made);
}

#[test]
fn one_way_out_past_nym_is_enough_for_a_no() {
    let good = Made::good;
    let does = |run: &str, after: &str, program: &str, what: &str, more: Value| {
        let mut line = json!({"program": program, "process": 7, "sealed": false});
        extend(&mut line, more);
        good().put(run, after, "doors", what, line)
    };
    let none = || json!({});
    for (why, words, made) in [
        (
            "a stranger",
            "in `payment` lunko-nym.exe connected to 198.51.100.40:443",
            does("payment", "up", NYM, "connect", json!({"to": OPERATOR_AT})),
        ),
        (
            "the name of an operator",
            "asked Windows for the address of bsc-dataseed.bnbchain.org",
            does("search", "up", NYM, "name", json!({"name": OPERATORS[0]})),
        ),
        (
            "a question about a name that nobody could read",
            "asked the service of names something nobody could read",
            does("search", "up", NYM, "asks", json!({"call": 4})),
        ),
        (
            "a datagram after the cut",
            "in `cut-choke` lunko-nym.exe sent a datagram to 1.1.1.1:53",
            does(
                "cut-choke",
                "cut",
                NYM,
                "datagram",
                json!({"to": "1.1.1.1:53"}),
            ),
        ),
        (
            "a ping",
            "sent a ping",
            does("cut-end", "cut", NYM, "ping", none()),
        ),
        (
            "a question about a file elsewhere",
            "went for a file to 192.0.2.77",
            does(
                "coin",
                "up",
                CHECK,
                "share",
                json!({"to": "192.0.2.77", "how": "asked about"}),
            ),
        ),
        (
            "the program that asks goes itself, even to Nym",
            "lunko-check.exe connected to 192.0.2.10:9001",
            does("payment", "up", CHECK, "connect", json!({"to": GATE})),
        ),
        (
            "a socket where nobody needs one",
            "lunko-check.exe opened a socket",
            does("payment", "up", CHECK, "socket", none()),
        ),
        (
            "a service nobody named",
            "spoke to",
            does(
                "payment",
                "up",
                NYM,
                "service",
                json!({"port": "LRPC", "services": ["BITS"]}),
            ),
        ),
        (
            "a service spoken to about something else",
            "by the interface 000001a0-0000-0000-c000-000000000046",
            does(
                "payment",
                "up",
                NYM,
                "speaks",
                json!({
                    "port": r"\RPC Control\epmapper", "services": ["RpcEptMapper", "RpcSs"],
                    "interface": "000001a0-0000-0000-c000-000000000046",
                }),
            ),
        ),
        (
            "a program started out of sight",
            "started a program out of the sight of the observers",
            does("payment", "up", CHECK, "starts", json!({"how": "x"})),
        ),
        (
            "a program nobody named",
            "curl.exe is not one of its programs",
            does("payment", "up", "curl.exe", "began", none()).put(
                "payment",
                "ended",
                "doors",
                "ended",
                json!({"program": "curl.exe"}),
            ),
        ),
        (
            "the network before the yes",
            "had a `socket` before the yes",
            does("payment", "began", NYM, "socket", none()),
        ),
        (
            "a bait got out of the container",
            "the bait `ear` got out of the container",
            good()
                .without(|line| of("sealed", "bait")(line) && text(line, "bait") == "ear")
                .put(
                    "sealed",
                    "bait",
                    "proof",
                    "bait",
                    json!({"bait": "ear", "went": true}),
                ),
        ),
        (
            "the program without its container",
            "no part of the program was in a container",
            good()
                .without(|line| of("payment", "began")(line) && line["sealed"] == true)
                .without(|line| of("payment", "ended")(line) && line["sealed"] == true),
        ),
        (
            "somebody followed the settings",
            "somebody came to the proxy 1 times",
            good().put("payment", "up", "ear", "heard", none()),
        ),
        (
            "one node at both ends",
            "in `echo` both are `EntryKey`",
            good().change("echo", "echo", json!({"exit": "EntryKey"})),
        ),
        (
            "a way in that nobody saw",
            "in `echo` the way in is said to be `ExitKey`, and nobody saw a program go there",
            good().change(
                "echo",
                "echo",
                json!({"entry": "ExitKey", "exit": "EntryKey"}),
            ),
        ),
        (
            "the same address on both roads",
            "saw the same address on both roads",
            good().change("echo", "echo", json!({"straight_is_another": false})),
        ),
    ] {
        let report = make(&made.0);
        let wrong = wrong(&report);
        assert_eq!(report.state, State::Failed, "{why}: {wrong:?}");
        let failed =
            |(state, says): &(State, String)| *state == State::Failed && says.contains(words);
        assert!(wrong.iter().any(failed), "{why}: {wrong:?}");
        assert!(report.markdown.contains("NOT PROVEN"), "{why}");
    }
}

#[test]
fn somebody_past_the_road_leaves_no_zero_behind_the_table_of_hosts() {
    let line = |more: Value| {
        let mut line = json!({"program": NYM, "process": 7});
        extend(&mut line, more);
        line
    };
    let to = line(json!({"to": OPERATOR_AT}));
    let connected = Made::good()
        .put("payment", "up", "doors", "connect", to.clone())
        .put("payment", "up", "table", "connection", to);
    let report = make(&connected.0);
    assert_eq!(report.state, State::Failed);
    assert!(report.markdown.contains("Part 3"));
    // Both observers saw it, and it is one way out all the same.
    let row = "| `bsc-dataseed.bnbchain.org` | `198.51.100.40:443` | **past Nym** | 1 | 1 |";
    assert!(report.markdown.contains(row), "{}", report.markdown);
    let says = wrong(&report)
        .into_iter()
        .map(|(_, says)| says)
        .collect::<String>();
    assert!(!says.contains("times"), "{says}");
    // What is not a connection stands in no row, and there is no zero next to it either.
    let name = line(json!({"name": OPERATORS[0]}));
    let port = line(json!({"port": "LRPC", "services": ["BITS"]}));
    for (what, more) in [("name", name), ("service", port)] {
        let made = Made::good().put("payment", "up", "doors", what, more);
        let report = make(&made.0);
        assert_eq!(report.state, State::Failed, "{what}");
        assert!(report.markdown.contains("Part 3"), "{what}");
        assert!(!report.markdown.contains("anybody else"), "{what}");
    }
    assert!(!report.markdown.contains("anybody else"));
}

#[test]
fn what_was_seen_was_seen_even_when_a_control_is_missing() {
    let to = json!({"program": NYM, "process": 7, "to": OPERATOR_AT});
    let made = Made::good()
        .put("payment", "up", "doors", "connect", to)
        .without(of("proxy-control", "heard"));
    let report = make(&made.0);
    assert_eq!(report.state, State::Failed);
    for table in ["Part 1", "Part 3", "anybody else", "0 to go"] {
        assert!(!report.markdown.contains(table), "{table}");
    }
}

/// Whoever brings a question of their own needs no search, and the report does not tell of one.
#[test]
fn a_question_somebody_brought_needs_no_search() {
    let report = make(&Made::good().without(|line| text(line, "run") == "search").0);
    assert_eq!(report.state, State::Passed, "{:?}", wrong(&report));
    assert!(!report.markdown.contains("(`find`)"));
}

/// The words about the program that cheats follow from what it did in this proof.
#[test]
fn a_cheat_without_an_answer_is_caught_and_not_said_to_have_one() {
    let none = json!({"code": 4, "steps": []});
    let mut made = Made::good();
    for run in LEAKS {
        made = made.change(run, "outcome", none.clone());
    }
    let report = make(&made.0);
    assert_eq!(report.state, State::Passed, "{:?}", wrong(&report));
    assert!(report
        .markdown
        .contains("No answer came back to it in time"));
    assert!(!report.markdown.contains("it brought the same answer"));
}
