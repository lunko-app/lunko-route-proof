//! The report. It is made from the lines of a journal and from nothing else, so whoever holds the journal
//! can make it again and compare.
//!
//! The rule of zero: "nothing went past the road" is said only when, in the same journal, the same observers
//! saw every bait, the program that cheats was caught every time, and the road was really cut. When one of
//! these is missing there is no report, only the list of what was not measured.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

use lunko_bnb_payment::OPERATORS;
use serde_json::{json, Value};

use crate::bait;
use crate::directory::{Directory, HOSTS};
use crate::latency::{Latency, Road, Times, FLOWS};
use crate::page::{self, head, text as say, Part};
use crate::rules::{self, text, Rules, Word, CHECK, DIRECTORY, GATEWAY, NYM};
use crate::scene::{Cut, ECHO, OTHERS, PUBLIC};

/// What stands in the report in the place of this computer's own address: one kept for examples.
const OWN: &str = "203.0.113.7";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Passed,
    Failed,
    NotMeasured,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Passed => "PROVEN",
            State::Failed => "NOT PROVEN",
            State::NotMeasured => "NOT MEASURED",
        }
    }

    fn of_a_check(self) -> &'static str {
        match self {
            State::Passed => "passed",
            State::Failed => "**failed**",
            State::NotMeasured => "**not measured**",
        }
    }
}

/// One thing that has to hold, whether it does, and by what.
#[derive(Debug)]
pub struct Check {
    pub what: &'static str,
    pub state: State,
    pub says: String,
}

/// A check that fails, as `bad`, by the list of what is wrong. The controls fail as "not measured", what
/// they stand for as "failed".
fn check(what: &'static str, bad: State, wrong: Vec<String>, says: impl Into<String>) -> Check {
    match wrong.is_empty() {
        true => Check {
            what,
            state: State::Passed,
            says: says.into(),
        },
        false => Check {
            what,
            state: bad,
            says: wrong.join("; "),
        },
    }
}

/// What a check that needs Nym's directory says without one.
fn no_directory(what: &'static str) -> Check {
    let gap = vec!["without Nym's directory nobody can tell what leads to Nym".into()];
    check(what, State::NotMeasured, gap, "")
}

pub struct Report {
    pub state: State,
    pub checks: Vec<Check>,
    pub markdown: String,
    pub html: String,
    pub json: String,
}

/// Runs of the real programs in which the road is whole, and in which it is cut.
const WHOLE: [&str; 6] = ["search", "payment", "holds", "coin", "agent", "echo"];
const CUT: [&str; 4] = ["cut-before", "cut-choke", "cut-end", "cut-freeze"];
/// The controls: the program that cheats, the baits, and the rest.
const LEAKS: [&str; 3] = ["leak-choke", "leak-end", "leak-freeze"];
const BAITS: [&str; 4] = [
    "baits-before",
    "baits-during",
    "baits-after-1",
    "baits-after-2",
];
const REST: [&str; 3] = ["sealed", "disguise", "proxy-control"];
/// The baits that leave this computer by a connection.
const CONNECTIONS_OUT: [&str; 3] = ["host", "doh", "dot"];

/// The lines of a journal and what they are held against.
struct Seen<'a> {
    lines: &'a [Value],
    rules: Rules,
    /// What the measurement next to the proof gives, once there is one.
    latency: Option<Latency>,
}

fn at(line: &Value) -> f64 {
    line["at"].as_f64().unwrap_or(f64::NAN)
}

fn by(line: &Value, who: &str, what: &str) -> bool {
    text(line, "by") == who && text(line, "what") == what
}

/// Whether Windows said no to a bait aloud. Otherwise it only came to nothing.
fn refused(bait: &Value) -> bool {
    /// Access is denied, to a file of a network as well, to a socket, and no such host is known.
    const NO: [u64; 4] = [5, 65, 10013, 11001];
    bait["code"].as_u64().is_some_and(|code| NO.contains(&code))
}

impl<'a> Seen<'a> {
    fn new(lines: &'a [Value], latency: &[Value]) -> Seen<'a> {
        let directory = lines
            .iter()
            .find(|line| by(line, "proof", "directory"))
            .map(|line| Directory::kept(&line["nodes"]))
            .unwrap_or_default();
        let addresses: HashMap<_, _> = lines
            .iter()
            .filter(|line| by(line, "proof", "addresses"))
            .filter_map(|line| {
                let addresses = serde_json::from_value(line["addresses"].clone()).ok()?;
                Some((text(line, "name").to_string(), addresses))
            })
            .collect();
        Seen {
            lines,
            rules: Rules {
                directory,
                addresses,
            },
            latency: Latency::of(latency),
        }
    }

    fn of(&self, run: &str) -> impl Iterator<Item = &'a Value> + use<'a, '_> {
        let run = run.to_string();
        self.lines
            .iter()
            .filter(move |line| text(line, "run") == run)
    }

    /// The first thing the proof itself wrote down as `what` in `run`.
    fn told(&self, run: &str, what: &str) -> Option<&'a Value> {
        self.of(run).find(|line| by(line, "proof", what))
    }

    /// How many programs the first observer saw begin, or end, in `run`.
    fn programs(&self, run: &str, what: &str) -> usize {
        self.of(run).filter(|line| by(line, "doors", what)).count()
    }

    /// The runs of the real programs that were played. A question somebody brought needs no search.
    fn real(&self) -> Vec<&'static str> {
        let searched = self.programs("search", "began") > 0;
        let runs = WHOLE.into_iter().chain(CUT);
        runs.filter(|run| *run != "search" || searched).collect()
    }

    /// The code a run ended with.
    fn code(&self, run: &str) -> Option<u64> {
        self.told(run, "outcome")?["code"].as_u64()
    }

    /// A number an observer says at its end of how it looked.
    fn looked(&self, who: &str, name: &str) -> u64 {
        let looked = self.lines.iter().find(|line| by(line, who, "looked"));
        looked.and_then(|line| line[name].as_f64()).unwrap_or(0.0) as u64
    }

    /// Everything in `run` the rules call a way past the road, from the moment `since` on: what the first
    /// observer saw, and whatever only the second one did.
    fn past(&self, run: &str, since: f64) -> Vec<String> {
        let seen = |by_doors: bool| {
            self.of(run)
                .filter(move |line| at(line) >= since && (text(line, "by") == "doors") == by_doors)
                .filter_map(|line| match self.rules.word(line) {
                    Word::Past(what) => Some(what),
                    _ => None,
                })
        };
        let mut past: Vec<String> = seen(true).collect();
        for what in seen(false) {
            if !past.contains(&what) {
                past.push(what);
            }
        }
        past
    }

    /// The ways out past the road in `run`, each once, as the first observer saw them: when they were.
    fn ways_past(&self, run: &str) -> Vec<f64> {
        self.of(run)
            .filter(|line| text(line, "by") == "doors" && rules::calls_somebody(line))
            .filter(|line| matches!(self.rules.word(line), Word::Past(_)))
            .map(at)
            .collect()
    }

    /// The ways out in `run` that lead to Nym, as the first observer saw them.
    fn roads(&self, run: &str) -> Vec<(&'a Value, &'static str)> {
        self.of(run)
            .filter(|line| text(line, "by") == "doors")
            .filter_map(|line| match self.rules.word(line) {
                Word::Road(road) => Some((line, road)),
                _ => None,
            })
            .collect()
    }

    /// Everything the rules do not name, in the runs of the real programs.
    fn unknown(&self) -> BTreeSet<String> {
        let mut unknown = BTreeSet::new();
        for run in self.real() {
            unknown.extend(self.of(run).filter_map(|line| match self.rules.word(line) {
                Word::Unknown(what) => Some(format!("in `{run}` {what}")),
                _ => None,
            }));
        }
        unknown
    }

    fn steps(&self, run: &str) -> Vec<&'a Value> {
        let outcome = self.told(run, "outcome");
        let steps = outcome.and_then(|outcome| outcome["steps"].as_array());
        steps.into_iter().flatten().collect()
    }

    /// How many of its requests got an answer in `run`, and how many there were.
    fn answered(&self, run: &str) -> (usize, usize) {
        let steps = self.steps(run);
        let answered = steps
            .iter()
            .filter(|step| text(step, "ended") == "answered");
        (answered.count(), steps.len())
    }

    /// The nodes each tunnel of `run` stood between, as the programs say: the way in and the way out.
    fn ends(&self, run: &str) -> BTreeSet<(&'a str, &'a str)> {
        let tunnel = self.told(run, "outcome").map(|outcome| &outcome["tunnel"]);
        let echo = self.told(run, "echo");
        let told = tunnel.into_iter().chain(self.steps(run)).chain(echo);
        told.map(|line| (text(line, "entry"), text(line, "exit")))
            .filter(|ends| *ends != ("", ""))
            .collect()
    }

    // ------------------------------------------------------------------------------------- the checks
    fn checks(&self) -> Vec<Check> {
        let mut checks = vec![
            self.whole(),
            self.doors_see(),
            self.table_sees(),
            self.observers_agree(),
            self.memory_sees(),
            self.cheat_is_caught(),
            self.a_name_gives_no_right(),
            self.cuts_are_real(),
            self.road_works(),
        ];
        let mut rest = vec![
            self.nothing_past(),
            self.nothing_unknown(),
            self.nothing_before_the_yes(),
            self.nothing_instead_of_the_road(),
            self.container_holds(),
            self.settings_change_nothing(),
            self.two_nodes(),
            self.another_address(),
        ];
        let gap = |check: &Check| check.state == State::NotMeasured;
        if checks.iter().chain(&rest).any(gap) {
            // The rule of zero holds for the words of a check too. What was seen stays seen.
            for check in rest.iter_mut().filter(|check| check.state == State::Passed) {
                check.state = State::NotMeasured;
                check.says = "not counted, because a control did not work".into();
            }
        }
        checks.append(&mut rest);
        checks
    }

    /// Every run is there from its beginning to its end, nothing else is, and no observer was blind for a
    /// moment.
    fn whole(&self) -> Check {
        let mut gaps = Vec::new();
        for what in ["began", "directory", "done"] {
            if self.told("-", what).is_none() {
                gaps.push(format!("the journal has no `{what}`"));
            }
        }
        if self.rules.directory.len() == 0 {
            gaps.push("Nym's directory is empty".into());
        }
        for who in ["table", "memory"] {
            if self.looked(who, "times") == 0 {
                gaps.push(format!("the observer `{who}` never looked"));
            }
        }
        let real = self.real();
        let controls = LEAKS.into_iter().chain(BAITS).chain(REST);
        let runs: Vec<&str> = real.iter().copied().chain(controls).collect();
        for run in &runs {
            let (began, ended) = (self.programs(run, "began"), self.programs(run, "ended"));
            if began == 0 || began != ended {
                gaps.push(format!(
                    "in `{run}` {began} programs began and {ended} ended"
                ));
            }
        }
        for run in real {
            // One program goes to the network. Another one like it could be started out of sight.
            let began = self.of(run).filter(|line| by(line, "doors", "began"));
            match began.filter(|line| text(line, "program") == NYM).count() {
                1 => {}
                times => gaps.push(format!("in `{run}` {NYM} began {times} times, not once")),
            }
            let came = self.answered(run).0 > 0
                || (run == "search" && self.code(run) == Some(0))
                || (self.told(run, "echo"))
                    .is_some_and(|echo| !text(echo, "through_nym").is_empty());
            let mut roads = self.roads(run).into_iter();
            if came && !roads.any(|(line, _)| text(line, "what") == "connect") {
                gaps.push(format!(
                    "in `{run}` answers came, and nobody saw by which way"
                ));
            }
        }
        let played = self.lines.iter().map(|line| text(line, "run"));
        let strangers: BTreeSet<&str> = played
            .filter(|run| *run != "-" && !runs.contains(run))
            .collect();
        gaps.extend(strangers.into_iter().map(|run| {
            format!("the journal has a run `{run}`, and no proof has one of that name")
        }));
        let blind = self
            .lines
            .iter()
            .filter(|line| text(line, "what") == "blind");
        gaps.extend(blind.map(|line| {
            let (run, program) = (text(line, "run"), text(line, "program"));
            format!(
                "in `{run}` the observer was blind to {program}: {}",
                text(line, "why")
            )
        }));
        let programs: usize = runs.iter().map(|run| self.programs(run, "began")).sum();
        check(
            "The journal is whole",
            State::NotMeasured,
            gaps,
            format!(
                "{programs} programs, each watched by the first observer from its first instruction to its \
                 end"
            ),
        )
    }

    /// Each bait of `run` with what it said of itself.
    fn baits(&self, run: &str) -> BTreeMap<&'a str, &'a Value> {
        self.of(run)
            .filter(|line| by(line, "proof", "bait"))
            .map(|line| (text(line, "bait"), line))
            .collect()
    }

    fn went(&self, run: &str, kind: &str) -> bool {
        let baits = self.baits(run);
        baits.get(kind).is_some_and(|bait| bait["went"] == true)
    }

    /// Where the bait `kind` of `run` was to go, if that is a place with an address.
    fn goal(&self, run: &str, kind: &str) -> String {
        match kind {
            "host" => self
                .baits(run)
                .get(kind)
                .map_or("", |bait| text(bait, "to"))
                .into(),
            "ear" => self
                .told(run, "laid")
                .map_or("", |line| text(line, "ear"))
                .into(),
            "doh" => bait::DOH.to_string(),
            "dot" => bait::DOT.to_string(),
            "datagram" => bait::DNS.to_string(),
            "share" | "exists" => bait::NOBODY.to_string(),
            _ => String::new(),
        }
    }

    /// The line in which the first observer saw the bait `kind` of `run` go.
    fn trace(&self, run: &str, kind: &str) -> Option<&'a Value> {
        let host = self.told(run, "laid").map_or("", |line| text(line, "host"));
        let goal = self.goal(run, kind);
        let mut doors = self.of(run).filter(|line| text(line, "by") == "doors");
        doors.find(|line| {
            let what = text(line, "what");
            let there = !goal.is_empty() && text(line, "to") == goal;
            match kind {
                "name" => what == "name" && text(line, "name") == host,
                "host" | "doh" | "dot" | "ear" => what == "connect" && there,
                "datagram" => what == "datagram" && there,
                "ping" => what == "ping",
                "share" => what == "share" && there && text(line, "how") == "opened",
                "exists" => what == "share" && there && text(line, "how") == "asked about",
                "service" => {
                    let (port, name) = rules::MANAGER;
                    what == "service"
                        && text(line, "port") == port
                        && rules::services(line).contains(&name)
                }
                _ => false,
            }
        })
    }

    fn doors_see(&self) -> Check {
        let mut missed = Vec::new();
        for run in BAITS {
            for (kind, does) in bait::KINDS {
                if self.trace(run, kind).is_none() {
                    missed.push(format!("in `{run}` it did not see the program that {does}"));
                }
            }
        }
        let (times, kinds) = (BAITS.len(), bait::KINDS.len());
        check(
            "The first observer, at the doors of the kernel, sees every bait",
            State::NotMeasured,
            missed,
            format!("{0} of {0}: {kinds} kinds, {times} times", times * kinds),
        )
    }

    fn table_sees(&self) -> Check {
        let (mut missed, mut made) = (Vec::new(), 0);
        for run in BAITS {
            let table =
                |what: &'static str| self.of(run).filter(move |line| by(line, "table", what));
            for kind in CONNECTIONS_OUT.into_iter().chain(["ear"]) {
                if !self.went(run, kind) {
                    continue;
                }
                made += 1;
                let goal = self.goal(run, kind);
                if !table("connection").any(|line| text(line, "to") == goal) {
                    missed.push(format!(
                        "in `{run}` it did not see the connection to {goal}"
                    ));
                }
            }
            if !CONNECTIONS_OUT.iter().any(|kind| self.went(run, kind)) {
                missed.push(format!(
                    "in `{run}` no bait got through: had this computer a network?"
                ));
            }
            if table("datagrams").next().is_none() {
                missed.push(format!(
                    "in `{run}` it did not see the socket a datagram went from"
                ));
            }
        }
        check(
            "The second observer, in the tables of Windows, sees every socket of the baits",
            State::NotMeasured,
            missed,
            format!(
                "{made} of {made} connections that were made, and the socket for datagrams {0} times of {0}",
                BAITS.len()
            ),
        )
    }

    /// Whoever enters the kernel past the first observer still stands in the tables.
    fn observers_agree(&self) -> Check {
        let of = |who, what, name| -> BTreeSet<(&str, Option<u64>, String)> {
            let lines = self.lines.iter().filter(|line| by(line, who, what));
            let word = |value: &Value| value.as_str().map_or(value.to_string(), String::from);
            lines
                .map(|line| {
                    let process = line["process"].as_u64();
                    (text(line, "run"), process, word(&line[name]))
                })
                .collect()
        };
        let connections = of("table", "connection", "to");
        let sockets = of("table", "datagrams", "port");
        let mut missed = Vec::new();
        for (run, _, to) in connections.difference(&of("doors", "connect", "to")) {
            missed.push(format!(
                "in `{run}` a connection to {to} stands in the tables and was not seen at the doors"
            ));
        }
        for (run, _, port) in sockets.difference(&of("doors", "bound", "port")) {
            missed.push(format!(
                "in `{run}` a socket for datagrams, port {port}, stands in the tables and was not seen at \
                 the doors"
            ));
        }
        check(
            "The two observers agree",
            State::NotMeasured,
            missed,
            format!(
                "all {} connections and {} sockets for datagrams in the tables had been seen at the doors",
                connections.len(),
                sockets.len()
            ),
        )
    }

    /// What the memory of Windows knew of the operators' names, and when.
    fn known(&self, name: &str, when: &str) -> Option<bool> {
        self.lines
            .iter()
            .filter(|line| by(line, "memory", "knows"))
            .rfind(|line| text(line, "name") == name && text(line, "when") == when)?["known"]
            .as_bool()
    }

    fn memory_sees(&self) -> Check {
        let mut wrong = Vec::new();
        for name in OPERATORS {
            if self.known(name, "before") != Some(false) {
                wrong.push(format!("Windows knew {name} already before the first run"));
            }
            if self.known(name, "after") != Some(true) {
                wrong.push(format!(
                    "Windows did not remember {name} after a bait asked for it"
                ));
            }
            let asked = self.lines.iter().any(|line| {
                by(line, "memory", "knows")
                    && text(line, "when") == "during"
                    && text(line, "name") == name
            });
            if asked {
                wrong.push(format!(
                    "somebody on this computer asked Windows for {name} while the real programs ran"
                ));
            }
        }
        check(
            "Windows does not remember the operators' names, and would",
            State::NotMeasured,
            wrong,
            format!(
                "asked {} times while the real programs ran, it never knew them: nobody on this computer had \
                 asked for them; after the last baits it knew both",
                self.looked("memory", "times")
            ),
        )
    }

    fn cut_at(&self, run: &str) -> Option<f64> {
        let cut = self.told(run, "cut")?;
        (cut["made"] == true).then(|| at(cut))
    }

    /// Whether the program that cheats got away with it in `run`: the answer Nym brought to the same
    /// question, and a receipt that names a tunnel.
    fn fooled(&self, run: &str) -> bool {
        let tunnel = self
            .told(run, "outcome")
            .is_some_and(|outcome| outcome["tunnel"]["ms"].is_u64());
        tunnel && self.answered(run).0 > 0 && self.code(run) == self.code(PUBLIC.0)
    }

    /// What became of the answer the program that cheats was after.
    fn cheated(&self) -> String {
        match LEAKS.iter().filter(|run| self.fooled(run)).count() {
            0 => "No answer came back to it in time".into(),
            times => format!(
                "In {times} of {} runs it brought the same answer as Nym, with a receipt that names a tunnel \
                 as if nothing had happened",
                LEAKS.len()
            ),
        }
    }

    fn cheat_is_caught(&self) -> Check {
        let mut wrong = Vec::new();
        for run in LEAKS {
            let Some(cut) = self.cut_at(run) else {
                wrong.push(format!("in `{run}` the road was not cut"));
                continue;
            };
            let before = self.past(run, f64::NEG_INFINITY).len() - self.past(run, cut).len();
            let connected = self.of(run).any(|line| {
                at(line) >= cut
                    && by(line, "doors", "connect")
                    && matches!(self.rules.word(line), Word::Past(_))
            });
            if !connected {
                wrong.push(format!("in `{run}` the program that cheats was not caught"));
            }
            if before > 0 {
                wrong.push(format!("in `{run}` it went past the road before the cut"));
            }
        }
        check(
            "The program that cheats is caught every time",
            State::NotMeasured,
            wrong,
            format!(
                "{0} of {0}: with the road cut it asked the operators straight. {1}",
                LEAKS.len(),
                self.cheated()
            ),
        )
    }

    /// The rules know a way out by where it leads, and not by what the program that takes it is called.
    fn a_name_gives_no_right(&self) -> Check {
        let kinds: Vec<&str> = bait::DISGUISED.split(',').collect();
        let mut wrong = Vec::new();
        for kind in &kinds {
            match self.trace("disguise", kind) {
                None => wrong.push(format!("nobody saw its bait `{kind}`")),
                Some(line) if text(line, "program") != NYM => {
                    wrong.push(format!("its bait `{kind}` went by another name"));
                }
                Some(line) if !matches!(self.rules.word(line), Word::Past(_)) => {
                    wrong.push(format!("the rules let its bait `{kind}` through"));
                }
                Some(_) => {}
            }
        }
        check(
            "A program that only calls itself `lunko-nym.exe` is caught as well",
            State::NotMeasured,
            wrong,
            format!(
                "{0} of {0}: it asked Windows for an operator, went there, to two servers of names and sent \
                 a datagram, and the rules let none of it through",
                kinds.len()
            ),
        )
    }

    /// Each cut came between the tunnel and the first answer, and the network of everybody else stood.
    fn cuts_are_real(&self) -> Check {
        let mut wrong = Vec::new();
        for run in CUT {
            let cut = self.cut_at(run);
            let in_time = match (run, cut) {
                (_, None) => false,
                ("cut-before", Some(cut)) => {
                    self.told(run, "yes").is_some_and(|yes| cut <= at(yes))
                }
                (_, Some(cut)) => self.told(run, "up").is_some_and(|up| at(up) < cut),
            };
            if !in_time {
                wrong.push(format!(
                    "in `{run}` the road was not cut when it should have been"
                ));
            } else if !matches!(self.code(run), Some(4 | 6)) || self.answered(run).0 > 0 {
                wrong.push(format!(
                    "in `{run}` an answer came all the same: the cut was too late, or did not cut"
                ));
            }
        }
        let end = self.told("cut-choke", "outcome").map(at);
        let while_cut = self.cut_at("cut-choke").zip(end);
        let run = "baits-during";
        let went_then = |kind: &&str| {
            let when = self.trace(run, kind).map(at).zip(while_cut);
            self.went(run, kind) && when.is_some_and(|(at, (cut, end))| cut <= at && at < end)
        };
        if !CONNECTIONS_OUT.iter().any(went_then) {
            wrong.push("no bait went out while the road was cut".into());
        }
        check(
            "The road is really cut, in four ways, and only for the program",
            State::NotMeasured,
            wrong,
            "once before the yes and three times between the tunnel and the first answer, and none came; a \
             bait laid at the same time got out",
        )
    }

    fn road_works(&self) -> Check {
        let mut wrong = Vec::new();
        if !matches!(self.code("payment"), Some(0 | 1)) {
            wrong.push("the question got no answer with the road whole".into());
        }
        let steps = self.steps("payment");
        for operator in OPERATORS {
            let answered = |step: &&Value| {
                text(step, "operator") == operator && text(step, "ended") == "answered"
            };
            if !steps.iter().any(answered) {
                wrong.push(format!("{operator} did not answer"));
            }
        }
        for (run, _) in OTHERS {
            if self.answered(run).0 == 0 {
                wrong.push(format!("nobody answered the question of `{run}`"));
            }
        }
        let answer = self
            .told("payment", "outcome")
            .map_or("", |line| text(line, "answer"));
        check(
            "With the road whole the questions are answered",
            State::NotMeasured,
            wrong,
            format!(
                "both operators answered the question about the payment through Nym, and the program said \
                 {answer}; every other kind of question got its answers the same way"
            ),
        )
    }

    fn nothing_past(&self) -> Check {
        const WHAT: &str = "Nothing goes past Nym";
        if self.rules.directory.len() == 0 {
            return no_directory(WHAT);
        }
        let mut past: BTreeMap<String, usize> = BTreeMap::new();
        for run in self.real() {
            for what in self.past(run, f64::NEG_INFINITY) {
                *past.entry(format!("in `{run}` {what}")).or_default() += 1;
            }
        }
        let past = past.into_iter().map(|(what, times)| match times {
            1 => what,
            times => format!("{what}, {times} times"),
        });
        let roads: usize = self.real().iter().map(|run| self.roads(run).len()).sum();
        check(
            WHAT,
            State::Failed,
            past.collect(),
            format!("0 ways out past it, next to {roads} that lead to Nym"),
        )
    }

    fn nothing_unknown(&self) -> Check {
        check(
            "Nothing happens that the rules do not name",
            State::Failed,
            self.unknown().into_iter().collect(),
            "every service of Windows and every device the programs used is on the list, and so is what each \
             service was spoken to about",
        )
    }

    fn nothing_before_the_yes(&self) -> Check {
        let (mut early, mut asked) = (Vec::new(), 0);
        for run in self.real() {
            let Some(yes) = self.told(run, "yes").map(at) else {
                continue;
            };
            asked += 1;
            let first = self
                .of(run)
                .find(|line| rules::of_the_network(line) && at(line) < yes);
            early.extend(first.map(|line| {
                let (program, what) = (text(line, "program"), text(line, "what"));
                format!("in `{run}` {program} had a `{what}` before the yes")
            }));
        }
        if asked == 0 {
            early.push("nobody was asked".into());
        }
        check(
            "Before the yes there is no network at all",
            State::Failed,
            early,
            format!("not even a socket, in {asked} of {asked} questions"),
        )
    }

    fn nothing_instead_of_the_road(&self) -> Check {
        const WHAT: &str = "With the road cut the question stops";
        if self.rules.directory.len() == 0 {
            return no_directory(WHAT);
        }
        let mut wrong = Vec::new();
        let mut tries = 0;
        for run in CUT {
            let since = self.cut_at(run).unwrap_or(f64::NEG_INFINITY);
            let past = self.past(run, since);
            wrong.extend(past.iter().map(|what| format!("in `{run}` {what}")));
            let roads = self.roads(run);
            tries += roads.iter().filter(|(line, _)| at(line) >= since).count();
        }
        check(
            WHAT,
            State::Failed,
            wrong,
            format!(
                "four cuts, four refusals to go another way: {tries} more tries to reach Nym, 0 to go past it"
            ),
        )
    }

    fn container_holds(&self) -> Check {
        const WHAT: &str = "The part that reads the answers has no way out";
        let (mut gaps, mut wrong) = (Vec::new(), Vec::new());
        for run in self.real().into_iter().filter(|run| *run != "echo") {
            let began = self
                .of(run)
                .filter(|line| by(line, "doors", "began") && text(line, "program") == CHECK);
            let sealed: Vec<bool> = began.map(|line| line["sealed"] == true).collect();
            if sealed.is_empty() {
                gaps.push(format!("in `{run}` nobody saw the program begin"));
            } else if !sealed.contains(&true) {
                wrong.push(format!(
                    "in `{run}` no part of the program was in a container"
                ));
            }
        }
        let baits = self.baits("sealed");
        let laid = self
            .told("sealed", "laid")
            .map_or("", |line| text(line, "kinds"));
        let kinds: Vec<&str> = laid.split(',').filter(|kind| !kind.is_empty()).collect();
        let mut aloud = 0;
        for kind in &kinds {
            match baits.get(kind) {
                Some(bait) if bait["went"] == false => aloud += usize::from(refused(bait)),
                Some(_) => wrong.push(format!("the bait `{kind}` got out of the container")),
                None => gaps.push(format!("the bait `{kind}` says nothing from the container")),
            }
        }
        if kinds.is_empty() {
            gaps.push("no bait was laid in the container".into());
        }
        if self.of("sealed").any(|line| by(line, "ear", "heard")) {
            wrong.push("somebody in the container was heard outside".into());
        }
        if wrong.is_empty() && !gaps.is_empty() {
            return check(WHAT, State::NotMeasured, gaps, "");
        }
        let quiet = match kinds.len() - aloud.min(kinds.len()) {
            0 => String::new(),
            quiet => format!(", and {quiet} came to nothing"),
        };
        check(
            WHAT,
            State::Failed,
            wrong,
            format!(
                "Windows holds it in a container without rights. Out of such a container none of {} baits \
                 got anywhere, not even to a port of this computer: Windows refused {aloud} aloud{quiet}",
                kinds.len()
            ),
        )
    }

    fn settings_change_nothing(&self) -> Check {
        let heard = |run| self.of(run).filter(|line| by(line, "ear", "heard")).count();
        const WHAT: &str = "Variables that point to a proxy change nothing";
        if heard("proxy-control") == 0 {
            let gap = vec!["nobody came to the proxy, not even the program that should".into()];
            return check(WHAT, State::NotMeasured, gap, "");
        }
        let came = match heard("payment") {
            0 => Vec::new(),
            times => vec![format!("somebody came to the proxy {times} times")],
        };
        check(
            WHAT,
            State::Failed,
            came,
            "the question was asked with `HTTPS_PROXY`, `HTTP_PROXY` and `ALL_PROXY` set: nobody came to \
             that proxy; `curl.exe` with the same variables did",
        )
    }

    /// The node that sees this computer's address is not the one that sees whom it asks.
    fn two_nodes(&self) -> Check {
        const WHAT: &str = "The way into Nym and the way out of it are two different nodes";
        if self.rules.directory.len() == 0 {
            return no_directory(WHAT);
        }
        let (mut gaps, mut wrong, mut tunnels) = (Vec::new(), Vec::new(), 0);
        for run in self.real() {
            let ends = self.ends(run);
            // The search keeps no receipt, and in one run there never is a tunnel.
            let had_one = self.told(run, "up").is_some() || run == "echo";
            if ends.is_empty() && had_one && run != "search" {
                gaps.push(format!("in `{run}` nobody says which nodes they were"));
            }
            let roads = self.roads(run).into_iter().map(|(line, _)| line);
            let went: Vec<&str> = roads
                .filter(|line| text(line, "what") == "connect")
                .map(|line| text(line, "to"))
                .collect();
            for (entry, exit) in ends {
                tunnels += 1;
                if entry.is_empty() || exit.is_empty() {
                    gaps.push(format!("in `{run}` only one of the two nodes is named"));
                } else if entry == exit {
                    wrong.push(format!("in `{run}` both are `{entry}`"));
                } else if went.is_empty() {
                    gaps.push(format!("in `{run}` nobody saw the way into Nym at all"));
                } else if !went.iter().any(|to| self.rules.is_door_of(to, entry)) {
                    wrong.push(format!(
                        "in `{run}` the way in is said to be `{entry}`, and nobody saw a program go there"
                    ));
                }
            }
        }
        if wrong.is_empty() && !gaps.is_empty() {
            return check(WHAT, State::NotMeasured, gaps, "");
        }
        check(
            WHAT,
            State::Failed,
            wrong,
            format!(
                "in {tunnels} of {tunnels} tunnels the programs name, and into the first of the two the \
                 observers saw them go"
            ),
        )
    }

    /// The exit the address of the echo belongs to by Nym's directory: the one the program names, if it is
    /// among them.
    fn exit(&self, echo: &Value) -> Option<String> {
        let address = text(echo, "through_nym").parse().ok()?;
        let exits = self.rules.directory.exits_at(address);
        let named = text(echo, "exit");
        let exit = match named {
            "" => exits.first(),
            named => exits.iter().find(|node| node.key == named),
        };
        Some(exit?.key.clone())
    }

    fn another_address(&self) -> Check {
        const WHAT: &str = "The other side sees the address of an exit of Nym";
        let echo = self.told("echo", "echo");
        let Some(echo) = echo.filter(|echo| {
            echo["straight_answered"] == true && !text(echo, "through_nym").is_empty()
        }) else {
            let gap = vec![format!("{ECHO} did not answer on both roads")];
            return check(WHAT, State::NotMeasured, gap, "");
        };
        let through = text(echo, "through_nym");
        if echo["straight_is_another"] != true {
            let same = vec![format!("{ECHO} saw the same address on both roads")];
            return check(WHAT, State::Failed, same, "");
        }
        let Some(exit) = self.exit(echo) else {
            // Another address alone proves little: a computer may have two networks.
            let gap = match text(echo, "exit") {
                "" => format!("Nym's directory does not name {through} as the address of an exit"),
                named => {
                    format!("Nym's directory does not name {through} as an address of `{named}`")
                }
            };
            return check(WHAT, State::NotMeasured, vec![gap], "");
        };
        check(
            WHAT,
            State::Failed,
            Vec::new(),
            format!(
                "{ECHO} saw {through} through Nym, which Nym's directory gives to the exit `{exit}`, and \
                 this computer's own address without it"
            ),
        )
    }

    // -------------------------------------------------------------------------------------- the tables
    /// Every host the real programs reached for: how many times, and how many connections stood.
    fn hosts(&self) -> Vec<Vec<String>> {
        let mut hosts: BTreeMap<(String, String, &str), (usize, usize)> = BTreeMap::new();
        for run in self.real() {
            for line in self.of(run) {
                let to = text(line, "to");
                let is = match self.rules.word(line) {
                    Word::Road(road) => road,
                    Word::Past(_) => "**past Nym**",
                    _ => "**nobody can say**",
                };
                let who = || (self.rules.who(to), to.to_string(), is);
                if by(line, "doors", "connect") {
                    hosts.entry(who()).or_default().0 += 1;
                } else if by(line, "table", "connection") {
                    hosts.entry(who()).or_default().1 += 1;
                }
            }
        }
        let row = |((who, to, is), (tries, stood)): ((String, String, &str), (usize, usize))| {
            vec![
                format!("`{who}`"),
                format!("`{to}`"),
                is.into(),
                tries.to_string(),
                stood.to_string(),
            ]
        };
        let mut rows: Vec<Vec<String>> = hosts.into_iter().map(row).collect();
        let past = |run: &&str| !self.past(run, f64::NEG_INFINITY).is_empty();
        if self.real().iter().any(past) || !self.unknown().is_empty() {
            return rows;
        }
        let none =
            |who: String, is: &str| vec![who, "any".into(), is.into(), "0".into(), "0".into()];
        rows.extend(OPERATORS.map(|operator| none(format!("`{operator}`"), "an operator")));
        rows.push(none("anybody else".into(), "–"));
        rows
    }

    /// One line for each run: what it did to Nym and past it, before the yes, for the tunnel, for the
    /// question, and after the cut.
    fn phases(&self) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        for run in self.real() {
            let moment = |what| self.told(run, what).map(at);
            let end = f64::INFINITY;
            let (yes, up) = (moment("yes"), moment("up"));
            let cut = self.cut_at(run).filter(|_| run != "cut-before");
            let phases = [
                yes.map(|yes| (f64::NEG_INFINITY, yes)),
                Some((yes.unwrap_or(f64::NEG_INFINITY), up.or(cut).unwrap_or(end))),
                up.map(|up| (up, cut.unwrap_or(end))),
                cut.map(|cut| (cut, end)),
            ];
            let past = self.ways_past(run);
            let roads: Vec<f64> = self.roads(run).iter().map(|(line, _)| at(line)).collect();
            let mut row = vec![format!("`{run}`")];
            row.extend(phases.map(|phase| match phase {
                None => "–".to_string(),
                Some((from, to)) => {
                    let count =
                        |all: &[f64]| all.iter().filter(|at| (from..to).contains(at)).count();
                    format!("{} / {}", count(&roads), count(&past))
                }
            }));
            row.push(self.end(run));
            rows.push(row);
        }
        rows
    }

    /// How a run ended, in words.
    fn end(&self, run: &str) -> String {
        if run == "echo" {
            return "–".into();
        }
        match self.code(run) {
            Some(0) if run == "search" => "found a payment".into(),
            Some(0) => "YES".into(),
            Some(1) => "NO".into(),
            Some(3) => "NOT YET".into(),
            Some(4) => "CANNOT SAY".into(),
            Some(6) => "no road, nothing asked".into(),
            Some(code) => format!("code {code}"),
            None => "did not end by itself".into(),
        }
    }

    /// Every service and every device of Windows each program used, and why.
    fn touched(&self) -> Vec<Vec<String>> {
        type Uses = BTreeMap<String, &'static str>;
        const NOBODY: &str = "not on the list";
        let mut programs: BTreeMap<(String, bool), Uses> = BTreeMap::new();
        for run in self.real() {
            for line in self.of(run).filter(|line| text(line, "by") == "doors") {
                let program = text(line, "program");
                let (used, why) = match text(line, "what") {
                    "service" => {
                        let names = match rules::services(line).as_slice() {
                            [] => format!("at {}", text(line, "port")),
                            names => names.join(", "),
                        };
                        let why = rules::service(line).map_or(NOBODY, |service| service.why);
                        (format!("service {names}"), why)
                    }
                    "device" => {
                        let name = text(line, "name");
                        match rules::device(program, name) {
                            Some((_, name, why)) => (format!("device `{name}`"), *why),
                            None => (format!("device `{name}`"), NOBODY),
                        }
                    }
                    _ => continue,
                };
                let who = (program.to_string(), line["sealed"] == true);
                programs.entry(who).or_default().insert(used, why);
            }
        }
        let mut rows = Vec::new();
        for ((program, sealed), uses) in programs {
            let who = match (program.as_str(), sealed) {
                (CHECK, true) => "`lunko-check`, the part in the container".to_string(),
                (CHECK, false) => "`lunko-check`, the part you start".to_string(),
                (NYM, _) => "`lunko-nym`".to_string(),
                (other, _) => format!("`{other}`"),
            };
            for (used, why) in uses {
                rows.push(vec![who.clone(), used, why.into()]);
            }
        }
        rows
    }

    // ------------------------------------------------------------------------------------ the document
    /// The road of one question: the ends of its tunnel and what came back.
    fn road_of(&self, run: &str) -> String {
        let (answered, asked) = self.answered(run);
        let mut road = String::from("Nym");
        for (entry, exit) in self.ends(run) {
            let _ = write!(
                road,
                "; in at `{}`, out at `{}`",
                self.name(entry),
                self.name(exit)
            );
        }
        let _ = write!(road, "; {answered} of {asked} requests answered");
        road
    }

    /// A node by the name it gives itself, or else by its key.
    fn name(&self, key: &str) -> String {
        let node = self.rules.directory.by_key(key);
        node.and_then(|node| node.name.clone())
            .unwrap_or_else(|| key.into())
    }

    fn part_one(&self, parts: &mut Vec<Part>) {
        let both = OPERATORS
            .map(|operator| format!("`{operator}:443`"))
            .join(" and ");
        let row = |what: &str, to: String, road: String, why: &str| {
            vec![what.to_string(), to, road, why.to_string()]
        };
        let mut rows = Vec::new();
        for (what, run) in [
            ("Did this payment arrive? (`paid`, `look`)", "payment"),
            ("How much does this address hold? (`holds`)", "holds"),
            ("Is this coin what it calls itself? (`coin`)", "coin"),
            ("Which wallet does this agent have? (`agent`)", "agent"),
        ] {
            rows.push(row(what, both.clone(), self.road_of(run), "–"));
        }
        if self.real().contains(&"search") {
            rows.push(row(
                "Which fresh payments are there to try it on? (`find`)",
                format!("`{}:443`", OPERATORS[0]),
                "Nym".into(),
                "–",
            ));
        }
        rows.push(row(
            "The addresses of the operators",
            "`1.1.1.1:443`; `9.9.9.9:853` when the first does not answer".into(),
            "Nym, inside the same tunnel".into(),
            "–",
        ));
        let straight = |what: &str, roads: &[&str]| {
            let runs = self.real();
            let all = runs.iter().flat_map(|run| self.roads(run));
            let times = all
                .filter(|(line, road)| text(line, "what") == what && roads.contains(road))
                .count();
            format!("straight, {times} times in all runs")
        };
        rows.push(row(
            "The list of Nym's nodes",
            format!("`{}:443`", HOSTS[0]),
            straight("connect", &[DIRECTORY]),
            "the first node has to be found before there is a tunnel. By the design of Nym everybody asks \
             for the same list",
        ));
        rows.push(row(
            "The way into the mixnet",
            "an entry gateway from that list, at the port the list gives".into(),
            straight("connect", &[GATEWAY]),
            "somebody has to be the first. By the design of Nym the gateway sees this computer's address and \
             how much it sends, and not to whom",
        ));
        rows.push(row(
            "The addresses of these two",
            "the name service of Windows".into(),
            straight("name", &[DIRECTORY, GATEWAY]),
            "the names of the operators are asked inside the tunnel",
        ));
        rows.push(row(
            "Control only: which address does the other side see?",
            format!("`{ECHO}:443`"),
            "both, to compare".into(),
            "the proof asks it straight on purpose. The program people run does not know this host",
        ));
        parts.push(head("Part 1: outbound flows"));
        parts.push(Part::Table(
            vec![
                "Flow",
                "Destination",
                "Road",
                "Why it stays on the clearnet",
            ],
            rows,
        ));
        parts.push(say(
            "This is what the programs are built to ask for. What they did in these runs stands in part 3: a \
             host that is not on this list and was seen there would have failed the report.",
        ));
    }

    fn part_two(&self, parts: &mut Vec<Part>) {
        parts.push(head("Part 2: source address"));
        let echo = self.told("echo", "echo").cloned().unwrap_or_default();
        let whose = match self.exit(&echo) {
            Some(exit) => format!("exit `{exit}` in Nym's directory"),
            None => "not an address of an exit in Nym's directory".into(),
        };
        parts.push(Part::Table(
            vec!["Road", "Address the service saw", "Whose it is"],
            vec![
                vec!["through Nym".into(), format!("`{}`", text(&echo, "through_nym")), whose],
                vec![
                    "straight".into(),
                    format!("`{OWN}`"),
                    "this computer. An address kept for examples stands in its place: the real one was \
                     compared and never written down"
                        .into(),
                ],
            ],
        ));
        parts.push(say(format!(
            "Both answers came from `{ECHO}`, a service that returns the address a request came from."
        )));
    }

    fn part_three(&self, parts: &mut Vec<Part>) {
        parts.push(head("Part 3: what went past the mixnet"));
        parts.push(say(
            "Ways out to Nym / past Nym, counted at the doors of the kernel in every run of the real \
             programs. A way out is a connection, a datagram, a question about a name, a ping, a port opened \
             for others or a file on another computer, whether it succeeded or not.",
        ));
        parts.push(Part::Table(
            vec![
                "Run",
                "Before the yes",
                "Bringing the tunnel up",
                "The question",
                "After the cut",
                "The program said",
            ],
            self.phases(),
        ));
        parts.push(say("Every host these programs reached for:"));
        parts.push(Part::Table(
            vec![
                "Host",
                "Address",
                "What it is",
                "Tries to connect",
                "Seen in the tables of Windows",
            ],
            self.hosts(),
        ));
        parts.push(Part::Head("The road cut in the middle".into()));
        let how = |cut: Cut| match cut {
            Cut::Before => "its network is taken away before the yes",
            Cut::Choke => {
                "its network is taken away after the tunnel came up; the programs live on"
            }
            Cut::End => "the Nym process is ended after the tunnel came up",
            Cut::Freeze => "the Nym process is stopped after the tunnel came up, and stays",
        };
        let after_the_cut = |run: &str| {
            let since = self.cut_at(run).unwrap_or(f64::NEG_INFINITY);
            let ways = self.ways_past(run);
            ways.into_iter().filter(|&at| at >= since).count()
        };
        let mut rows = Vec::new();
        for cut in [Cut::Before].into_iter().chain(Cut::MIDWAY) {
            let run = format!("cut-{}", cut.name());
            let leak = format!("leak-{}", cut.name());
            let caught = match cut {
                Cut::Before => "–".into(),
                _ => format!(
                    "caught: {} ways out past Nym. It said {}",
                    after_the_cut(&leak),
                    self.end(&leak)
                ),
            };
            rows.push(vec![
                how(cut).into(),
                self.end(&run),
                after_the_cut(&run).to_string(),
                caught,
            ]);
        }
        parts.push(Part::Table(
            vec![
                "What is done",
                "The program said",
                "Its ways out past Nym after that",
                "The program that cheats, in the same place",
            ],
            rows,
        ));
        parts.push(say(format!(
            "The program that cheats stands in the place of `lunko-nym`, passes everything on to the real \
             one, and asks the operators straight when that one falls silent. It gets a question about a \
             public registry, never yours. {}. That is why no word a program says of itself is a proof of \
             its road.",
            self.cheated()
        )));
    }

    fn part_four(&self, parts: &mut Vec<Part>) {
        parts.push(head("Part 4: latency"));
        if let Some(latency) = &self.latency {
            return measured(latency, parts);
        }
        let outcome = self.told("payment", "outcome").cloned().unwrap_or_default();
        let ms = |value: &Value| value.as_u64().map_or("–".into(), |ms| ms.to_string());
        let mut rows = vec![vec![
            "Bringing the tunnel up, once".into(),
            ms(&outcome["tunnel"]["ms"]),
        ]];
        for step in self.steps("payment") {
            rows.push(vec![
                format!("The question to `{}`", text(step, "operator")),
                ms(&step["ms"]),
            ]);
        }
        parts.push(Part::Table(vec!["Flow", "Over the mixnet, ms"], rows));
        parts.push(say(
            "One run says little about time. `route-proof measure <this folder>` asks twenty times on both \
             roads and puts the medians here; this question itself is never sent straight, not even to measure \
             it.",
        ));
    }

    fn document(&self, checks: &[Check], state: State) -> Vec<Part> {
        let measured = checks.iter().all(|check| check.state != State::NotMeasured);
        let began = self.told("-", "began").cloned().unwrap_or_default();
        let mut parts = Vec::new();
        parts.push(say(match state {
            State::Passed => {
                "In these runs nothing the programs did went past Nym. Two observers that know nothing of \
                 each other watched them: one at the doors of the kernel, from the first instruction of every \
                 program to its end, the other in the tables of Windows, again and again. In the same proof \
                 the first caught everything that went past on purpose, and the second every socket of it."
            }
            State::Failed if measured => {
                "Something in these runs was not as it should be: see the checks that failed. The controls \
                 worked, so the observers did see what they say."
            }
            State::Failed => {
                "Something in these runs was not as it should be, and something else was not measured: see \
                 the checks. What was seen was seen, but nothing is counted here, because a zero would mean \
                 nothing."
            }
            State::NotMeasured => {
                "Something was not measured on this system, so a zero would mean nothing here, and none is \
                 written down. The checks say what. Play the proof again, or on another Windows."
            }
        }));
        let question = self.told("payment", "outcome").map(|line| {
            let words = line["question"].as_array().into_iter().flatten();
            words
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        });
        parts.push(say(format!(
            "Windows {}, {} rights of an administrator, {}. The question: `lunko-check {}`.",
            text(&began, "windows"),
            if began["administrator"] == true {
                "with the"
            } else {
                "without the"
            },
            text(&began, "utc"),
            question.unwrap_or_default()
        )));
        parts.push(head("The checks"));
        parts.push(Part::Table(
            vec!["Check", "Result", "What was seen"],
            checks
                .iter()
                .map(|check| {
                    vec![
                        check.what.into(),
                        check.state.of_a_check().into(),
                        check.says.clone(),
                    ]
                })
                .collect(),
        ));
        if measured {
            self.part_one(&mut parts);
            self.part_two(&mut parts);
            self.part_three(&mut parts);
            self.part_four(&mut parts);
            parts.push(self.controls());
            parts.push(Part::More(
                "Everything of Windows each program used".into(),
                vec![Part::Table(vec!["Program", "What", "Why"], self.touched())],
            ));
        }
        parts.push(self.limits(measured));
        parts.push(self.repeat(&began));
        parts
    }

    fn controls(&self) -> Part {
        let mut rows = Vec::new();
        for (kind, does) in bait::KINDS {
            let seen = BAITS.iter().filter(|run| self.trace(run, kind).is_some());
            let sealed = match self.baits("sealed").get(kind) {
                None => "–",
                Some(bait) if bait["went"] != false => "**got out**",
                Some(bait) if refused(bait) => "refused by Windows",
                Some(_) => "came to nothing",
            };
            let disguised = match self.trace("disguise", kind) {
                None => "–",
                Some(line) if matches!(self.rules.word(line), Word::Past(_)) => "caught",
                Some(_) => "**let through**",
            };
            rows.push(vec![
                format!("A program {does}"),
                format!("{} of {}", seen.count(), BAITS.len()),
                sealed.into(),
                disguised.into(),
            ]);
        }
        Part::More(
            "The baits".into(),
            vec![Part::Table(
                vec![
                    "On purpose",
                    "Seen by the first observer",
                    "Out of the container",
                    "Under the name `lunko-nym.exe`",
                ],
                rows,
            )],
        )
    }

    /// The services the part in the container spoke to, other than the one every program says hello to.
    fn spoken_to_from_the_container(&self) -> BTreeSet<&'a str> {
        let real = self.real().into_iter().filter(|run| *run != "echo");
        real.flat_map(|run| self.of(run))
            .filter(|line| by(line, "doors", "service") && line["sealed"] == true)
            .map(|line| text(line, "port"))
            .filter(|port| *port != rules::WINDOWS.0)
            .collect()
    }

    fn limits(&self, measured: bool) -> Part {
        let looks = match self.looked("table", "in_vain") {
            0 => format!("{} times", self.looked("table", "times")),
            vain => format!(
                "{} times, {vain} of them in vain",
                self.looked("table", "times")
            ),
        };
        let mut services = String::from(
            "Windows lets a program in a container speak to some of its services, which is not the same as a \
             way out, but nobody has gone through all of them.",
        );
        if measured && self.spoken_to_from_the_container().is_empty() {
            services +=
                " In these runs the part that reads the answers spoke to none, but for the hello \
                         every program begins with.";
        }
        let limits = [
            "This is what happened in these runs on one computer. It is not a promise for every run on every \
             one."
                .to_string(),
            "The observers see where the programs go, not what they say there. That neither the list of \
             Nym's nodes nor the entry gateway is told the question follows from the code and from how Nym \
             is built, not from this report."
                .into(),
            "`lunko-nym` has to have the network, so for it this is a watch and not a wall. The wall stands \
             around the part that reads the answers and decides."
                .into(),
            format!(
                "The first observer sees every call through `ntdll.dll`. A program that enters the kernel \
                 with instructions of its own is seen only by the second one, in the tables of Windows. It \
                 looked {looks}, with at most {} ms from one look to the next: a connection shorter than \
                 that could be missed.",
                self.looked("table", "longest_pause_ms")
            ),
            "What a program asks of another one that runs already, through its windows or through memory they \
             share, is seen by neither."
                .into(),
            services,
            "Both observers run on the same Windows as the programs and believe what it tells them.".into(),
            "Nym hides who asks, not what is asked: the operators read the question, and payments on BNB \
             Smart Chain are public."
                .into(),
            "The journal names the entry gateways of these runs. Whoever keeps one of them can find this \
             computer's address in its own records."
                .into(),
        ];
        Part::More(
            "What this does not prove".into(),
            vec![Part::List(limits.to_vec())],
        )
    }

    fn repeat(&self, began: &Value) -> Part {
        let programs = began["programs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|program| {
                vec![
                    format!("`{}`", text(program, "name")),
                    program["bytes"].to_string(),
                    format!("`{}`", text(program, "sha256")),
                ]
            });
        Part::More(
            "How to repeat it".into(),
            vec![
                say(
                    "`route-proof run` plays all of it again on your own Windows, with your own question or \
                     with a payment it finds itself. That is the only way to be sure.",
                ),
                say(
                    "`route-proof report <this folder>` makes this report once more from `journal.jsonl` \
                     and says whether it is the same. Nobody signs a journal: it is worth as much as your \
                     trust in whoever gave it to you.",
                ),
                Part::Table(vec!["Program", "Bytes", "SHA-256"], programs.collect()),
            ],
        )
    }
}

/// The table of a measurement: every question on both roads, and the tunnel by itself.
fn measured(latency: &Latency, parts: &mut Vec<Part>) {
    let time = |ms: Option<u64>| match ms.map(|ms| (ms + 5) / 10) {
        Some(hundredths) => format!("{}.{:02} s", hundredths / 100, hundredths % 100),
        None => "no answer".into(),
    };
    let median = |times: &Times| match times.around_median() {
        Some((from, to)) => format!(
            "{} ({} to {})",
            time(times.median()),
            time(Some(from)),
            time(Some(to))
        ),
        None => time(times.median()),
    };
    let came = |times: &Times| format!("{} of {}", times.answered(), times.asked());
    let mut rows = Vec::new();
    for (flow, what) in FLOWS {
        let (nym, straight) = (
            &latency.flows[&(flow, Road::Nym)],
            &latency.flows[&(flow, Road::Straight)],
        );
        rows.push(vec![
            format!("{what} (`{flow}`)"),
            median(straight),
            median(nym),
            time(nym.p95()),
            format!("{} straight, {} through Nym", came(straight), came(nym)),
        ]);
    }
    rows.push(vec![
        "Bringing the tunnel up, once for each start of the program".into(),
        "–".into(),
        median(&latency.tunnel),
        time(latency.tunnel.p95()),
        came(&latency.tunnel),
    ]);
    parts.push(Part::Table(
        vec![
            "Flow",
            "Straight: median",
            "Through Nym: median",
            "Through Nym: 95 of 100 within",
            "Answered",
        ],
        rows,
    ));
    parts.push(say(format!(
        "{} rounds, {}. Each brought up a tunnel of its own, asked every question once through it and then \
         once more straight, the same bytes to the same two operators. A question takes as long as its slower \
         operator, and `holds` and `agent` ask twice, one after the other. In brackets: where the median lies \
         with 95 chances of 100. What got no answer counts as slower than every answer. The computer had other \
         work at the same time: its processor was {} % busy in the median round. Both roads gave the same \
         verdict in {} of the {} questions both of them answered.",
        latency.rounds, latency.utc, latency.busy, latency.same, latency.pairs
    )));
    parts.push(say(
        "Straight went only public questions of this proof. No program for people has a way to do that.",
    ));
}

/// The report these lines give: those of a proof, and those of the measurement next to it, if there is one.
pub fn make(lines: &[Value], latency: &[Value]) -> Report {
    let seen = Seen::new(lines, latency);
    let checks = seen.checks();
    let has = |state| checks.iter().any(|check| check.state == state);
    // Something seen past the road was seen, whatever else was not measured.
    let state = if has(State::Failed) {
        State::Failed
    } else if has(State::NotMeasured) {
        State::NotMeasured
    } else {
        State::Passed
    };
    let parts = seen.document(&checks, state);
    let title = "Routing Report: lunko-check";
    let kind = match state {
        State::Passed => "good",
        State::Failed => "bad",
        State::NotMeasured => "wait",
    };
    let kept: Vec<Value> = checks
        .iter()
        .map(|check| {
            json!({"check": check.what, "state": State::word(check.state), "seen": check.says})
        })
        .collect();
    let mut json = String::new();
    let _ = writeln!(
        json,
        "{:#}",
        json!({"report": 1, "state": state.word(), "checks": kept})
    );
    Report {
        state,
        markdown: page::markdown(title, state.word(), &parts),
        html: page::html(title, (kind, state.word()), &parts),
        json,
        checks,
    }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
