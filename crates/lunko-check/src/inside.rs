//! The conversation itself: the text before the yes, the yes, the tunnel, both operators, the verdict and
//! the receipt. On Windows these lines run in a container that has no right to the network (`lunko-sealed`);
//! what is outside of it only carries their text back and forth.

use std::fs::File;
use std::io::{self, Write};
use std::thread;
use std::time::{Duration, Instant};

use lunko_bnb_payment::read::{self, Ask};
use lunko_bnb_payment::{url, OPERATORS};
use lunko_nym::client::{Client, Ended, Opening, Request};
use lunko_nym::protocol::Nodes;
use serde_json::{json, Value};

use crate::question::Question;
use crate::receipt::{self, Around, Step};
use crate::{find, words};

/// How long one request may take.
const DEADLINE_MS: u64 = 60_000;
/// How long the tunnel may take to come up: the process gives up on its own well before.
const OPEN: Duration = Duration::from_secs(180);
/// How long the process may take to let its tunnel go.
const CLOSE: Duration = Duration::from_secs(10);

/// The program ends with these when there is no verdict.
pub const NOT_A_QUESTION: u8 = 2;
pub const NO_CONSENT: u8 = 5;
pub const NO_ROAD: u8 = 6;

/// One question, from the text before the yes to the receipt.
pub struct Talk {
    pub client: Client,
    pub question: Question,
    /// The person said yes in advance.
    pub yes: bool,
    /// The receipt goes to the standard output, and every word to the standard error.
    pub json: bool,
    pub receipt: Option<File>,
    /// Whether Windows itself says that these lines have no right to the network.
    pub sealed: bool,
}

impl Talk {
    fn say(&self, text: &str) {
        // A screen that is gone takes nothing away from the answer.
        if self.json {
            let _ = io::stderr().write_all(text.as_bytes());
            let _ = io::stderr().flush();
        } else {
            let _ = io::stdout().write_all(text.as_bytes());
            let _ = io::stdout().flush();
        }
    }

    /// The person's yes: how it was said and when.
    fn consent(&self) -> Option<Value> {
        if self.yes {
            self.say("\nYou said yes in advance (--yes).\n");
            return Some(json!({"how": "in advance", "at": receipt::now()}));
        }
        self.say("\nSend it? [y/N] ");
        let mut line = String::new();
        io::stdin().read_line(&mut line).ok()?;
        let yes = matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes");
        yes.then(|| json!({"how": "typed", "at": receipt::now()}))
    }

    /// The whole conversation; the code the program ends with.
    pub fn run(mut self) -> u8 {
        let shown = words::before(&self.question);
        self.say(&shown);
        let Some(consent) = self.consent() else {
            self.say("Nothing was sent.\n");
            self.client.close(CLOSE);
            return NO_CONSENT;
        };
        self.say("Bringing the tunnel up...\n");
        let opening = self.client.open(OPEN);
        let mut around = Around {
            shown: &shown,
            consent,
            sealed: json!(self.sealed),
            tunnel: Value::Null,
            answer: "NO ROAD",
        };
        let code = match opening {
            Opening::Opened { ms, tries } => {
                let nodes = self.client.nodes();
                around.tunnel = json!({
                    "ms": ms,
                    "tries": tries,
                    "entry": nodes.as_ref().map(|nodes| &nodes.entry),
                    "exit": nodes.as_ref().map(|nodes| &nodes.exit),
                });
                self.say(&format!(
                    "It is up in {}{}.\n\n",
                    seconds(ms),
                    nodes.as_ref().map(by).unwrap_or_default()
                ));
                match self.question.clone() {
                    Question::Find { blocks } => {
                        find::find(&self.client, blocks, &|text: &str| self.say(text))
                    }
                    question => self.answer(&question, around),
                }
            }
            Opening::NotOpened { why, tries } => {
                self.say(&format!(
                    "The tunnel did not come up ({why}, exits tried: {tries}). Nothing was asked: there is no \
                     other road.\n"
                ));
                around.tunnel = json!({"why": why, "tries": tries});
                self.no_road(&around)
            }
            Opening::Lost => {
                self.say("The Nym process ended. Nothing was asked: there is no other road.\n");
                around.tunnel = json!({"why": "lost"});
                self.no_road(&around)
            }
        };
        self.client.close(CLOSE);
        code
    }

    fn no_road(&mut self, around: &Around<'_>) -> u8 {
        if let Some(ask) = self.question.ask().cloned() {
            self.keep(&receipt::make(&ask, &[], &Value::Null, around));
        }
        NO_ROAD
    }

    /// Asks both operators, says the verdict and keeps the receipt.
    fn answer(&mut self, question: &Question, mut around: Around<'_>) -> u8 {
        let Some(ask) = question.ask() else {
            return NOT_A_QUESTION;
        };
        let steps = steps(&self.client, ask);
        let verdict = receipt::conclude(ask, &steps);
        let (answer, mut text) = words::after(question, &verdict);
        text.push_str("\nThe road of each question:\n");
        for step in &steps {
            text.push_str(&format!(
                "  {:<26} {} in {}{}\n",
                step.operator,
                step.end(),
                seconds(step.ms),
                step.nodes.as_ref().map(by).unwrap_or_default()
            ));
        }
        text.push_str(if self.sealed {
            "Windows gave the part that asked and read no right to the network: its only way out was the pipe \
             to the Nym process.\n"
        } else {
            "The part that asked and read ran without the container of Windows.\n"
        });
        self.say(&text);
        around.answer = answer.word();
        self.keep(&receipt::make(ask, &steps, &verdict, &around));
        answer.code()
    }

    fn keep(&mut self, receipt: &Value) {
        if let Some(mut file) = self.receipt.take() {
            let kept = file
                .write_all(format!("{receipt:#}\n").as_bytes())
                .and_then(|()| file.flush());
            if let Err(error) = kept {
                self.say(&format!("The receipt was not kept: {error}\n"));
            }
        }
        if self.json {
            println!("{receipt}");
        }
    }
}

/// Every network step to both operators at once, one step after another.
fn steps(client: &Client, ask: &Ask) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for index in 0..ask.network_steps() {
        // An operator that did not answer the earlier step leaves nothing to ask at.
        let Some(calls) = receipt::calls(ask, index, &steps) else {
            break;
        };
        let body = read::body(&calls);
        let asked: Vec<Step> = thread::scope(|scope| {
            let runs: Vec<_> = OPERATORS
                .iter()
                .enumerate()
                .map(|(n, &operator)| {
                    let body = &body;
                    scope.spawn(move || {
                        let id = format!("s{index}-op{n}");
                        let ((ended, nodes), ms) = post(client, &id, operator, body, DEADLINE_MS);
                        Step {
                            index,
                            operator: operator.into(),
                            sent: body.clone(),
                            ended,
                            nodes,
                            ms,
                        }
                    })
                })
                .collect();
            runs.into_iter().filter_map(|run| run.join().ok()).collect()
        });
        steps.extend(asked);
    }
    steps
}

/// One POST of a batch of questions to one operator, and how long it took from here.
pub fn post(
    client: &Client,
    id: &str,
    operator: &str,
    body: &[u8],
    deadline_ms: u64,
) -> ((Ended, Option<Nodes>), u64) {
    let started = Instant::now();
    let url = url(operator);
    let request = Request {
        id,
        recipients: &[operator],
        method: "POST",
        url: &url,
        headers: &[("content-type", "application/json")],
        body: Some(body),
        paid: false,
        deadline_ms,
    };
    let told = client.fetch_by(&request, &|| false);
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    (told, ms)
}

fn seconds(ms: u64) -> String {
    format!("{}.{} s", ms / 1_000, ms % 1_000 / 100)
}

/// The two ends of the tunnel, short enough to read; the receipt has them whole.
fn by(nodes: &Nodes) -> String {
    let short = |key: &str| key.chars().take(8).collect::<String>();
    format!(
        ", entry gateway {}.., exit {}..",
        short(&nodes.entry),
        short(&nodes.exit)
    )
}
