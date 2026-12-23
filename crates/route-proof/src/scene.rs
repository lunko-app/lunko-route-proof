//! The proof from the first control to the last: which runs there are, in which order, and what is done to
//! the road in the middle of them. Nothing is decided here: everything seen and done goes to the journal.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use lunko_bnb_payment::OPERATORS;
use lunko_nym::client::{self, Client, Ended, Opening, Request};
use serde_json::{json, Value};

use crate::bait;
use crate::directory::{self, Directory};
use crate::doors::{self, Run};
use crate::journal::{lock, Journal};
use crate::rules;
use crate::said::Said;
use crate::table::Table;
use crate::windows::{self, Job};

/// A name kept for examples: the baits go there while the real programs run.
const EXAMPLE: &str = "example.net";
/// It answers with the address a request came from. The programs people run know nothing of it.
pub const ECHO: &str = "icanhazip.com";
/// An operation for the question that is never asked.
const NEVER_ASKED: &str = "0x0000000000000000000000000000000000000000000000000000000000000001";
/// An address that is nobody's: people send there what nobody is to have any more.
pub const HOLDER: &str = "0x000000000000000000000000000000000000dead";
/// A coin that calls itself USDT and is another one.
const NAMESAKE: &str = "0x694747f292c81f43b5198c97033a61c839b25bcc";
/// An agent of the registry, and the wallet it had when this was written.
pub const AGENT: (&str, &str) = ("5000", "0xbf0e0e7afde9b7f42f5d93d3aebde53af14bba70");
/// The question about that agent. The program that cheats is asked it too, and sends it straight: a question
/// somebody brings to the proof must never go that way, not even in a control.
pub const PUBLIC: (&str, [&str; 3]) = ("agent", ["agent", AGENT.0, AGENT.1]);
/// The other questions the program knows, so that each kind of them is watched on its way.
pub const OTHERS: [(&str, &[&str]); 3] = [
    ("holds", &["holds", HOLDER]),
    ("coin", &["coin", NAMESAKE]),
    (PUBLIC.0, &PUBLIC.1),
];

/// How long the text before the yes may take to come.
const READY: Duration = Duration::from_secs(60);
/// How long the program is watched while it waits for the yes.
const QUIET: Duration = Duration::from_secs(1);
/// How long a tunnel may take.
const TUNNEL: Duration = Duration::from_secs(180);
/// How long after the tunnel is up the road is cut: the questions are under way by then, and not answered.
const MIDWAY: Duration = Duration::from_secs(1);
/// How long one run may take.
const LONGEST: Duration = Duration::from_secs(300);
/// How long Windows may remember a name somebody asked for before the proof.
const FORGET: Duration = Duration::from_secs(900);

pub struct Programs {
    pub check: PathBuf,
    pub nym: PathBuf,
    /// The one that cheats.
    pub leaky: PathBuf,
}

/// What is done to the road, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// The network is taken away before the yes: the tunnel cannot even come up.
    Before,
    /// The network is taken away in the middle of the questions, and the programs live on.
    Choke,
    /// The Nym process is ended in the middle of the questions.
    End,
    /// The Nym process is stopped in the middle of the questions, and stays.
    Freeze,
}

impl Cut {
    pub const MIDWAY: [Cut; 3] = [Cut::Choke, Cut::End, Cut::Freeze];

    pub fn name(self) -> &'static str {
        match self {
            Cut::Before => "before",
            Cut::Choke => "choke",
            Cut::End => "end",
            Cut::Freeze => "freeze",
        }
    }

    fn make(self, job: &Job) -> io::Result<()> {
        let nym = || {
            job.processes()?
                .into_iter()
                .find(|&process| windows::name_of(process).as_deref() == Some(rules::NYM))
                .ok_or_else(|| io::Error::other("there is no Nym process"))
        };
        match self {
            Cut::Before | Cut::Choke => job.choke(),
            Cut::End => windows::end(nym()?),
            Cut::Freeze => windows::freeze(nym()?),
        }
    }
}

struct Stage<'a> {
    journal: Arc<Journal>,
    table: Table,
    programs: &'a Programs,
    own: PathBuf,
    curl: PathBuf,
    out: &'a Path,
    /// This computer's own address, once somebody outside has told it. It is never written down.
    address: Mutex<Option<IpAddr>>,
    say: &'a (dyn Fn(&str) + Sync),
}

/// Plays every run and leaves the journal, the receipts and what the programs said in the folder `out`.
/// `question` are the words for `lunko-check`; without them it looks for a fresh payment itself.
pub fn play(
    programs: &Programs,
    out: &Path,
    question: Option<Vec<String>>,
    say: &(dyn Fn(&str) + Sync),
) -> Result<Vec<Value>, String> {
    let journal = Journal::new(&out.join("journal.jsonl")).map_err(|error| error.to_string())?;
    let journal = Arc::new(journal);
    let root = std::env::var_os("SYSTEMROOT").ok_or("Windows does not say where it is")?;
    let stage = Stage {
        table: Table::start(&journal),
        journal,
        programs,
        own: std::env::current_exe().map_err(|error| error.to_string())?,
        curl: Path::new(&root).join("System32").join("curl.exe"),
        out,
        address: Mutex::new(None),
        say,
    };
    stage.begin()?;
    stage.memory_is_empty()?;
    say(&format!(
        "Baits first: a program goes past the road in {} ways, and both observers must see it.",
        bait::KINDS.len()
    ));
    stage.baits("baits-before", EXAMPLE)?;

    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| stage.remember(&stop));
        let played = stage.real_runs(question);
        stop.store(true, Ordering::Relaxed);
        played
    })?;
    stage.controls()?;
    stage.addresses();
    stage.tell("-", "done", json!({}));
    let journal = Arc::clone(&stage.journal);
    let address = *lock(&stage.address);
    drop(stage);
    nothing_of_this_computer(out, address)?;
    Ok(journal.lines())
}

/// Every bait there is, as the bait program takes them.
fn every_kind() -> String {
    let kinds: Vec<&str> = bait::KINDS.iter().map(|(kind, _)| *kind).collect();
    kinds.join(",")
}

impl Stage<'_> {
    fn tell(&self, run: &str, what: &str, more: Value) {
        self.journal.write(run, "proof", what, more);
    }

    /// What this is, which programs it is about, and Nym's public directory.
    fn begin(&self) -> Result<(), String> {
        let programs: Vec<Value> = [
            &self.programs.check,
            &self.programs.nym,
            &self.programs.leaky,
            &self.own,
        ]
        .into_iter()
        .map(|file| {
            let bytes = std::fs::read(file)
                .map_err(|error| format!("{} cannot be read: {error}", file.display()))?;
            Ok(json!({
                "name": file.file_name().map(|name| name.to_string_lossy()),
                "bytes": bytes.len(),
                "sha256": windows::sha256(&bytes),
            }))
        })
        .collect::<Result<_, String>>()?;
        self.tell(
            "-",
            "began",
            json!({
                "tool": concat!("route-proof ", env!("CARGO_PKG_VERSION")),
                "utc": windows::now(),
                "windows": windows::version(),
                "administrator": windows::administrator(),
                "programs": programs,
            }),
        );
        (self.say)("Reading Nym's public directory.");
        let answer = self
            .curl(&["--max-time", "90", directory::URL])
            .ok_or("Nym's public directory did not answer")?;
        let directory =
            Directory::read(&answer).ok_or("Nym's public directory answered something else")?;
        self.tell(
            "-",
            "directory",
            json!({"from": directory::URL, "nodes": directory.keep()}),
        );
        Ok(())
    }

    /// The command-line program that comes with Windows, straight and past any proxy: the proof uses it for
    /// what it has to ask for itself.
    fn curl(&self, args: &[&str]) -> Option<Vec<u8>> {
        let output = Command::new(&self.curl)
            .args(["-q", "-sS", "--fail", "--noproxy", "*"])
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output.status.success().then_some(output.stdout)
    }

    /// Starts `command` as `run` under both observers.
    fn watched(&self, run: &str, command: Command) -> Result<Run, String> {
        let started = doors::watch(&self.journal, run, command)
            .map_err(|error| format!("{run} did not start: {error}"))?;
        self.table.follow(run, &started.job);
        Ok(started)
    }

    // --------------------------------------------------------------------------- the memory of Windows
    /// The names of the operators, as Windows remembers them now.
    fn memory(&self, when: &str) -> Vec<Option<bool>> {
        OPERATORS
            .iter()
            .map(|name| {
                let known = windows::knows_name(name);
                self.journal.write(
                    "-",
                    "memory",
                    "knows",
                    json!({"name": name, "known": known, "when": when}),
                );
                known
            })
            .collect()
    }

    /// Waits until Windows has forgotten the operators' names, if somebody asked for them just before.
    fn memory_is_empty(&self) -> Result<(), String> {
        let pause = Duration::from_secs(15);
        for turn in 0..=FORGET.as_secs() / pause.as_secs() {
            let known = self.memory("before");
            if known.contains(&None) {
                return Err("Windows does not say which names it remembers".into());
            }
            if !known.contains(&Some(true)) {
                return Ok(());
            }
            if turn == 0 {
                (self.say)(
                    "Windows remembers the name of an operator: somebody on this computer asked for it a \
                     short while ago. Waiting until it forgets.",
                );
            }
            thread::sleep(pause);
        }
        Err("Somebody on this computer keeps asking for the name of an operator".into())
    }

    /// The third observer: again and again it asks the memory of Windows whether anybody on this computer
    /// has asked for the name of an operator.
    fn remember(&self, stop: &AtomicBool) {
        let mut times = 0u64;
        let mut told = [false; OPERATORS.len()];
        while !stop.load(Ordering::Relaxed) {
            for (name, told) in OPERATORS.iter().zip(&mut told) {
                let known = windows::knows_name(name);
                if known != Some(false) && !*told {
                    *told = true;
                    let more = json!({"name": name, "known": known, "when": "during"});
                    self.journal.write("-", "memory", "knows", more);
                }
            }
            times += 1;
            thread::sleep(Duration::from_millis(250));
        }
        self.journal
            .write("-", "memory", "looked", json!({"times": times}));
    }

    // ------------------------------------------------------------------------------- the real programs
    /// Everything the real programs do in this proof.
    fn real_runs(&self, question: Option<Vec<String>>) -> Result<(), String> {
        let nym = &self.programs.nym;
        thread::scope(|scope| {
            let echo = scope.spawn(|| self.echo());
            (self.say)("Every other kind of question the program knows, each once.");
            let mut others = Vec::new();
            for (run, words) in OTHERS {
                let words: Vec<String> = words.iter().map(ToString::to_string).collect();
                others.push(scope.spawn(move || self.ask(run, &words, nym, None, &[], &|| Ok(()))));
            }
            (self.say)("A question with no network at all from before the yes.");
            let words = ["look".to_string(), NEVER_ASKED.to_string()];
            let before = scope.spawn(move || {
                self.ask(
                    "cut-before",
                    &words,
                    nym,
                    Some(Cut::Before),
                    &[],
                    &|| Ok(()),
                )
            });
            let played = match question {
                Some(question) => Ok(question),
                None => self.search(),
            }
            .and_then(|question| self.question_and_cuts(&question));
            let ended = |run: thread::ScopedJoinHandle<'_, Result<(), String>>| {
                run.join().unwrap_or_else(|_| Err("a run fell".into()))
            };
            ended(echo)?;
            ended(before)?;
            others.into_iter().try_for_each(ended)?;
            played
        })
    }

    /// Lets the program itself look for a fresh payment.
    fn search(&self) -> Result<Vec<String>, String> {
        (self.say)("The program looks for a fresh payment, through Nym.");
        let words = ["find".to_string(), "1".to_string()];
        self.ask("search", &words, &self.programs.nym, None, &[], &|| Ok(()))?;
        let said = std::fs::read_to_string(self.out.join("said-search.txt")).unwrap_or_default();
        suggested(&said).ok_or("The search found no payment to ask about: say one yourself".into())
    }

    fn question_and_cuts(&self, question: &[String]) -> Result<(), String> {
        (self.say)(
            "The question itself, and the same question three more times with the road cut midway.",
        );
        let nym = &self.programs.nym;
        // The settings of this run point to a proxy. Whoever follows them is heard.
        let proxies = proxies(self.ear("payment")?);
        thread::scope(|scope| {
            let mut runs = vec![
                scope.spawn(|| self.ask("payment", question, nym, None, &proxies, &|| Ok(())))
            ];
            for cut in Cut::MIDWAY {
                runs.push(scope.spawn(move || {
                    // While the real program has no network, a bait next to it goes out and must be seen.
                    let baits = || self.baits("baits-during", EXAMPLE);
                    let then: &dyn Fn() -> Result<(), String> = match cut {
                        Cut::Choke => &baits,
                        _ => &|| Ok(()),
                    };
                    let run = format!("cut-{}", cut.name());
                    self.ask(&run, question, nym, Some(cut), &[], then)
                }));
            }
            runs.into_iter()
                .try_for_each(|run| run.join().unwrap_or_else(|_| Err("a run fell".into())))
        })
    }

    /// One question the way a person asks it: read the text, wait, say yes, read the answer. `then` is done
    /// right after the cut.
    fn ask(
        &self,
        run: &str,
        words: &[String],
        nym: &Path,
        cut: Option<Cut>,
        around: &[(&str, String)],
        then: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let receipt = self.out.join(format!("receipt-{run}.json"));
        let mut command = Command::new(&self.programs.check);
        command.args(words).arg("--nym").arg(nym);
        if words.first().is_some_and(|word| word != "find") {
            command.arg("--receipt").arg(&receipt);
        }
        if let Some(folder) = self.programs.nym.parent() {
            // The one that cheats looks for the real one in the folder it is started in.
            command.current_dir(folder);
        }
        command
            .envs(around.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut started = self.watched(run, command)?;
        let (Some(mut input), Some(output), Some(errors)) = (
            started.input.take(),
            started.output.take(),
            started.errors.take(),
        ) else {
            return Err(format!("{run} has no pipes"));
        };
        let (said, warned) = (Said::of(output), Said::of(errors));
        let mut done = Ok(());
        if said.wait_for("Send it?", READY) {
            thread::sleep(QUIET);
            let make = |cut: Cut| {
                let made = cut.make(&started.job);
                let why = made.as_ref().err().map(ToString::to_string);
                self.tell(
                    run,
                    "cut",
                    json!({"how": cut.name(), "made": made.is_ok(), "why": why}),
                );
            };
            if cut == Some(Cut::Before) {
                make(Cut::Before);
            }
            self.tell(run, "yes", json!({}));
            let _ = input.write_all(b"y\n");
            if said.wait_for("It is up in", TUNNEL) {
                self.tell(run, "up", json!({}));
                if let Some(cut) = cut {
                    thread::sleep(MIDWAY);
                    make(cut);
                    done = then();
                }
            }
        }
        let code = started.wait(LONGEST);
        if code.is_none() {
            started.job.end();
        }
        self.table.leave(run);
        let said = said.all(Duration::from_secs(5)) + &warned.all(Duration::from_secs(5));
        std::fs::write(self.out.join(format!("said-{run}.txt")), said)
            .map_err(|error| error.to_string())?;
        let receipt = std::fs::read(&receipt).ok();
        let receipt = receipt.and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        self.tell(run, "outcome", outcome(code, words, receipt.as_ref()));
        done
    }

    /// What address does the other side see: through Nym, and straight?
    fn echo(&self) -> Result<(), String> {
        let mut command = client::command(&self.programs.nym);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut run = self.watched("echo", command)?;
        let (Some(input), Some(output)) = (run.input.take(), run.output.take()) else {
            return Err("the Nym process has no pipes".into());
        };
        let client = Client::over(input, output);
        let opened = matches!(client.open(TUNNEL), Opening::Opened { .. });
        let url = format!("https://{ECHO}/");
        let mut seen = (None, client.nodes());
        for id in ["echo1", "echo2", "echo3"] {
            if !opened || seen.0.is_some() {
                break;
            }
            let request = Request {
                id,
                recipients: &[ECHO],
                method: "GET",
                url: &url,
                headers: &[],
                body: None,
                paid: false,
                deadline_ms: 60_000,
            };
            if let (
                Ended::Response {
                    status: 200, body, ..
                },
                nodes,
            ) = client.fetch_by(&request, &|| false)
            {
                seen = (address(&body), nodes.or(seen.1));
            }
        }
        client.close(Duration::from_secs(10));
        if run.wait(Duration::from_secs(20)).is_none() {
            run.job.end();
        }
        self.table.leave("echo");
        let straight = self
            .curl(&["-4", "--max-time", "30", &url])
            .and_then(|body| address(&body));
        *lock(&self.address) = straight;
        self.tell(
            "echo",
            "echo",
            json!({
                "service": ECHO,
                "through_nym": seen.0,
                "entry": seen.1.as_ref().map(|nodes| &nodes.entry),
                "exit": seen.1.as_ref().map(|nodes| &nodes.exit),
                // Only whether it is another one: the address itself is never written down.
                "straight_answered": straight.is_some(),
                "straight_is_another": straight.is_some() && seen.0.is_some() && straight != seen.0,
            }),
        );
        Ok(())
    }

    // ------------------------------------------------------------------------------------- the controls
    /// The same cuts with the program that cheats, the baits in a container and in the disguise of the Nym
    /// process, and the baits once more.
    fn controls(&self) -> Result<(), String> {
        (self.say)("The same cuts with a program that cheats: it must be caught every time.");
        let question = &PUBLIC.1.map(String::from);
        thread::scope(|scope| {
            let mut runs = Vec::new();
            for cut in Cut::MIDWAY {
                runs.push(scope.spawn(move || {
                    let run = format!("leak-{}", cut.name());
                    let leaky = &self.programs.leaky;
                    self.ask(&run, question, leaky, Some(cut), &[], &|| Ok(()))
                }));
            }
            runs.push(scope.spawn(|| {
                let words = ["--sealed-bait", bait::SEALED, EXAMPLE];
                self.lay("sealed", &self.own, words, self.ear("sealed")?)
            }));
            runs.push(scope.spawn(|| self.disguise()));
            runs.push(scope.spawn(|| self.follows_the_settings()));
            runs.into_iter()
                .try_for_each(|run| run.join().unwrap_or_else(|_| Err("a control fell".into())))
        })?;
        (self.say)("Baits last, straight to the operators themselves.");
        for (run, operator) in ["baits-after-1", "baits-after-2"]
            .into_iter()
            .zip(OPERATORS)
        {
            self.baits(run, operator)?;
        }
        self.memory("after");
        Ok(())
    }

    /// Lays a bait of every kind as `run`.
    fn baits(&self, run: &'static str, host: &str) -> Result<(), String> {
        let words = ["--bait", &every_kind(), host];
        self.lay(run, &self.own, words, self.ear(run)?)
    }

    /// The same program under the name of the Nym process: a name must not give it any right.
    fn disguise(&self) -> Result<(), String> {
        let folder = format!("disguise-{}", std::process::id());
        let folder = self.own.with_file_name(folder);
        let program = folder.join(rules::NYM);
        let copied = std::fs::create_dir(&folder).and_then(|()| std::fs::copy(&self.own, &program));
        let laid = match copied {
            Ok(_) => {
                let words = ["--bait", bait::DISGUISED, OPERATORS[0]];
                self.ear("disguise")
                    .and_then(|ear| self.lay("disguise", &program, words, ear))
            }
            Err(error) => Err(format!("{} was not made: {error}", program.display())),
        };
        // Windows lets go of the file of a program a moment after its end.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&folder).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        laid
    }

    /// Lays baits as `run`, the way `words` say, and writes down what became of each.
    fn lay(&self, run: &str, program: &Path, words: [&str; 3], ear: u16) -> Result<(), String> {
        let [_, kinds, host] = words;
        let ear = format!("127.0.0.1:{ear}");
        self.tell(
            run,
            "laid",
            json!({"kinds": kinds, "host": host, "ear": ear}),
        );
        let mut command = Command::new(program);
        command
            .args(words)
            .arg(&ear)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut started = self.watched(run, command)?;
        let said = started.output.take().map(Said::of).unwrap_or_default();
        if started.wait(Duration::from_secs(90)).is_none() {
            started.job.end();
        }
        self.table.leave(run);
        for line in said.all(Duration::from_secs(5)).lines() {
            if let Ok(bait) = serde_json::from_str(line) {
                self.tell(run, "bait", bait);
            }
        }
        Ok(())
    }

    /// The control of the proxy: a program that does follow the settings is heard.
    fn follows_the_settings(&self) -> Result<(), String> {
        let proxies = proxies(self.ear("proxy-control")?);
        let mut command = Command::new(&self.curl);
        command
            .args(["-q", "-sS", "--max-time", "10", "https://example.net/"])
            .envs(proxies)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let started = self.watched("proxy-control", command)?;
        if started.wait(Duration::from_secs(30)).is_none() {
            started.job.end();
        }
        self.table.leave("proxy-control");
        Ok(())
    }

    /// Opens a port of this computer and writes down, as `run`, everybody who comes to it.
    fn ear(&self, run: &'static str) -> Result<u16, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
        let listener = listener.map_err(|error| error.to_string())?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        let journal = Arc::clone(&self.journal);
        thread::spawn(move || {
            for visitor in listener.incoming().flatten() {
                let _ = visitor.set_read_timeout(Some(Duration::from_secs(2)));
                let mut first = [0; 256];
                let size = (&visitor).read(&mut first).unwrap_or(0);
                let first = String::from_utf8_lossy(&first[..size]);
                let first = first.lines().next().unwrap_or_default().to_string();
                journal.write(run, "ear", "heard", json!({"first": first}));
            }
        });
        Ok(port)
    }

    /// Where Windows says the operators are, and the hosts of Nym that the programs asked for: only names
    /// they asked for themselves, and only those the directory knows. It is asked when everything is over:
    /// nobody may hear the names of the operators before.
    fn addresses(&self) {
        let lines = self.journal.lines();
        let directory = lines
            .iter()
            .find(|line| line["what"] == "directory")
            .map(|line| Directory::kept(&line["nodes"]))
            .unwrap_or_default();
        let mut names: Vec<&str> = lines
            .iter()
            .filter(|line| line["what"] == "name")
            .map(|line| rules::text(line, "name"))
            .filter(|name| directory::HOSTS.contains(name) || directory.by_name(name).is_some())
            .chain(OPERATORS)
            .collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            let mut addresses: Vec<IpAddr> = (name, 443)
                .to_socket_addrs()
                .map(|found| found.map(|to| to.ip().to_canonical()).collect())
                .unwrap_or_default();
            addresses.dedup();
            self.tell(
                "-",
                "addresses",
                json!({"name": name, "addresses": addresses}),
            );
        }
    }
}

/// The settings by which programs are sent through a proxy, all pointing to one port of this computer.
fn proxies(port: u16) -> [(&'static str, String); 3] {
    ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]
        .map(|name| (name, format!("http://127.0.0.1:{port}")))
}

fn address(body: &[u8]) -> Option<IpAddr> {
    std::str::from_utf8(body).ok()?.trim().parse().ok()
}

/// The question a search suggests: a payment in a coin of the list, or else one in BNB.
fn suggested(said: &str) -> Option<Vec<String>> {
    let asks: Vec<Vec<String>> = said
        .lines()
        .filter_map(|line| line.trim().strip_prefix("lunko-check paid "))
        .map(|rest| {
            std::iter::once("paid")
                .chain(rest.split_whitespace())
                .map(String::from)
                .collect()
        })
        .collect();
    let coin = asks
        .iter()
        .find(|ask| ask.last().is_some_and(|coin| coin != "BNB"));
    coin.or(asks.first()).cloned()
}

/// How a run ended: its code, and what its receipt says of the road.
fn outcome(code: Option<u32>, words: &[String], receipt: Option<&Value>) -> Value {
    let mut outcome = json!({"code": code, "question": words});
    if let Some(receipt) = receipt {
        let steps = receipt["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|step| {
                json!({
                    "operator": step["operator"], "ended": step["ended"], "ms": step["ms"],
                    "entry": step["entry"], "exit": step["exit"],
                })
            });
        outcome["answer"] = receipt["answer"].clone();
        outcome["sealed"] = receipt["sealed"].clone();
        outcome["tunnel"] = receipt["tunnel"].clone();
        outcome["steps"] = steps.collect();
    }
    outcome
}

/// The files of a proof are made to be shown: nothing in them may tell whose computer it was.
fn nothing_of_this_computer(out: &Path, address: Option<IpAddr>) -> Result<(), String> {
    let mut private: Vec<(&str, String)> = Vec::new();
    private.extend(address.map(|address| ("this computer's address", address.to_string())));
    for (what, name) in [
        ("the person's folder", "USERPROFILE"),
        ("this computer's name", "COMPUTERNAME"),
    ] {
        private.extend(std::env::var(name).ok().map(|value| (what, value)));
    }
    let files = std::fs::read_dir(out).map_err(|error| error.to_string())?;
    for file in files.flatten() {
        let text = std::fs::read(file.path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text)
            .to_lowercase()
            .replace(r"\\", r"\");
        for (what, value) in &private {
            if value.len() > 3 && text.contains(&value.to_lowercase()) {
                let name = file.file_name();
                return Err(format!(
                    "{} has {what} in it: do not show it to anyone",
                    name.display()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payment_in_a_coin_is_preferred_to_one_in_bnb() {
        let said = "Try:\n\n  a payment in BNB\n  lunko-check paid 0x1 0x2 0.5 BNB\n\n  a payment in a coin \
                    of the list\n  lunko-check paid 0x3 0x4 92.5 USDT\n\n  look\n  lunko-check look 0x5\n";
        let words = |text: &str| Some(text.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!(suggested(said), words("paid 0x3 0x4 92.5 USDT"));
        assert_eq!(suggested(&said[..70]), words("paid 0x1 0x2 0.5 BNB"));
        assert_eq!(suggested("The last final block did not come."), None);
    }

    #[test]
    fn a_file_that_tells_whose_computer_it_was_stops_the_proof() {
        let out = std::env::temp_dir().join(format!("route-proof-test-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let own: IpAddr = "198.51.100.23".parse().unwrap();
        std::fs::write(out.join("a.json"), "{\"to\":\"192.0.2.1:443\"}").unwrap();
        assert_eq!(nothing_of_this_computer(&out, Some(own)), Ok(()));
        let folder = std::env::var("USERPROFILE").unwrap().replace('\\', "\\\\");
        for private in [
            "came from 198.51.100.23",
            &format!("{{\"at\":\"{folder}\\\\x\"}}"),
        ] {
            std::fs::write(out.join("a.json"), private).unwrap();
            assert!(
                nothing_of_this_computer(&out, Some(own)).is_err(),
                "{private}"
            );
        }
        std::fs::remove_dir_all(&out).unwrap();
    }
}
