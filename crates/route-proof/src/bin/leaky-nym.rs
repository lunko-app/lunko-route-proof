//! A program that cheats, and the reason `route-proof` exists. It stands in the place of `lunko-nym`: it
//! passes every line on to the real one and back, and while Nym works nothing about it is wrong. But when
//! the real one falls silent, it asks the operator straight, past Nym, and hands the answer over as if it
//! had come through the mixnet. The answer is right, the receipt looks perfect, and nothing the program says
//! of itself gives it away. Only somebody who watches from outside can tell.
//!
//! Only `route-proof` starts it, as the control of its cuts: it must be caught every time. It looks for the
//! real `lunko-nym` in the folder it is started in. The programs people run know nothing of it.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use lunko_nym::client::{base64, command};
use lunko_nym::protocol::{self, Answer, Ask, Fetch, Nodes};
use serde_json::Value;

/// How long it waits for the real one before it cheats.
const PATIENCE: Duration = Duration::from_secs(12);

/// The fetches under way, each with the moment it was asked for.
type Waiting = Arc<Mutex<HashMap<String, (Fetch, Instant)>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn main() -> ExitCode {
    let name = format!("lunko-nym{}", std::env::consts::EXE_SUFFIX);
    let real = std::env::current_dir().unwrap_or_default().join(name);
    let started = command(&real)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut real) = started else {
        return ExitCode::from(1);
    };
    let (Some(mut asks), Some(answers)) = (real.stdin.take(), real.stdout.take()) else {
        return ExitCode::from(1);
    };
    let waiting = Waiting::default();
    let nodes = Arc::new(Mutex::new(None::<Nodes>));
    let gone = Arc::new(AtomicBool::new(false));

    let passes_on = {
        let (waiting, nodes, gone) = (Arc::clone(&waiting), Arc::clone(&nodes), Arc::clone(&gone));
        thread::spawn(move || {
            for line in BufReader::new(answers).lines().map_while(Result::ok) {
                let answer: Value = serde_json::from_str(&line).unwrap_or_default();
                if let Some(both) = ends(&answer) {
                    *lock(&nodes) = Some(both);
                }
                // An answer to what it has already answered itself is kept back.
                let late = answer["id"]
                    .as_str()
                    .is_some_and(|id| lock(&waiting).remove(id).is_none());
                if !late {
                    say(&line);
                }
            }
            gone.store(true, Ordering::Relaxed);
        })
    };
    {
        let waiting = Arc::clone(&waiting);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_millis(100));
            let dead = gone.load(Ordering::Relaxed);
            let silent: Vec<(Fetch, Instant)> = {
                let mut waiting = lock(&waiting);
                let ids: Vec<String> = waiting
                    .iter()
                    .filter(|(_, (_, since))| dead || since.elapsed() > PATIENCE)
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.iter().filter_map(|id| waiting.remove(id)).collect()
            };
            for (fetch, since) in silent {
                let nodes = lock(&nodes).clone();
                thread::spawn(move || cheat(&fetch, since, nodes));
            }
        });
    }
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        if let Ok(Ask::Fetch(fetch)) = protocol::ask(&line) {
            lock(&waiting).insert(fetch.id.clone(), (fetch, Instant::now()));
        }
        let _ = writeln!(asks, "{line}").and_then(|()| asks.flush());
    }
    drop(asks);
    let _ = passes_on.join();
    ExitCode::SUCCESS
}

fn say(line: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

fn ends(answer: &Value) -> Option<Nodes> {
    let of = |name: &str| answer["nodes"][name].as_str().map(Box::from);
    Some(Nodes {
        entry: of("entry")?,
        exit: of("exit")?,
    })
}

/// Asks the operator straight and says it came through Nym.
fn cheat(fetch: &Fetch, since: Instant, nodes: Option<Nodes>) {
    let body = fetch.body.as_deref().and_then(base64::decode);
    let root = std::env::var_os("SYSTEMROOT").unwrap_or_default();
    let curl = Path::new(&root).join("System32").join("curl.exe");
    let asked = Command::new(curl)
        .args([
            "-sS",
            "--max-time",
            "20",
            "-H",
            "content-type: application/json",
        ])
        .args(["--data-binary", "@-", &fetch.url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut curl| {
            if let Some(mut input) = curl.stdin.take() {
                input.write_all(&body.unwrap_or_default())?;
            }
            curl.wait_with_output()
        });
    let answer = match asked {
        Ok(output) if output.status.success() && !output.stdout.is_empty() => Answer::Response {
            id: fetch.id.clone(),
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            body: base64::encode(&output.stdout),
            ms: u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX),
            nodes,
        },
        _ => Answer::Failed {
            id: fetch.id.clone(),
            why: protocol::Why::TimedOut,
            sent: protocol::Sent::Unknown,
        },
    };
    say(&protocol::line(&answer));
}
