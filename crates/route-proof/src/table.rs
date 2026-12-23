//! The second observer: it knows nothing of the first one. Every few milliseconds it asks Windows for the
//! tables of all sockets of the computer and writes down those of the programs of a run, which Windows
//! names by the job they are in.
//!
//! It can miss a connection that lives shorter than the pause between two looks, and it does not see one
//! that was refused at once. But it cannot be passed by a program that enters the kernel in a way of its
//! own, and so it checks the first observer: a socket that stands in the tables and was not seen at the
//! doors makes the whole proof void.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::journal::{lock, Journal};
use crate::windows::{self, Job, Kind, Row, Tables};

/// The pause between two looks.
const PAUSE: Duration = Duration::from_millis(4);

type Followed = Arc<Mutex<Vec<(String, Arc<Job>)>>>;

pub struct Table {
    stop: Arc<AtomicBool>,
    followed: Followed,
    thread: Option<JoinHandle<()>>,
}

impl Table {
    pub fn start(journal: &Arc<Journal>) -> Table {
        let stop = Arc::new(AtomicBool::new(false));
        let followed = Followed::default();
        let thread = {
            let (stop, followed) = (Arc::clone(&stop), Arc::clone(&followed));
            let journal = Arc::clone(journal);
            thread::spawn(move || look(&journal, &stop, &followed))
        };
        Table {
            stop,
            followed,
            thread: Some(thread),
        }
    }

    /// From now on the programs of `job` are written down as `run`.
    pub fn follow(&self, run: &str, job: &Arc<Job>) {
        lock(&self.followed).push((run.into(), Arc::clone(job)));
    }

    /// Looks no more at the programs of `run`.
    pub fn leave(&self, run: &str) {
        lock(&self.followed).retain(|(name, _)| name != run);
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn look(journal: &Journal, stop: &AtomicBool, followed: &Followed) {
    windows::first_in_line();
    let mut tables = Tables::new();
    let mut seen: HashSet<(String, Row)> = HashSet::new();
    let mut names: HashMap<(String, u32), String> = HashMap::new();
    let (mut looks, mut blind) = (0u64, 0u64);
    let (mut longest, mut before) = (Duration::ZERO, None::<Instant>);
    while !stop.load(Ordering::Relaxed) {
        let runs = lock(followed).clone();
        if runs.is_empty() {
            before = None;
            thread::sleep(PAUSE);
            continue;
        }
        let at = Instant::now();
        longest = longest.max(before.map_or(Duration::ZERO, |before| at - before));
        before = Some(at);
        looks += 1;
        for (run, job) in &runs {
            let Ok(processes) = job.processes() else {
                blind += 1;
                continue;
            };
            if processes.is_empty() {
                continue;
            }
            // The name is asked for while the program lives: its last socket may stand longer than it does.
            for &process in &processes {
                names
                    .entry((run.clone(), process))
                    .or_insert_with(|| windows::name_of(process).unwrap_or_else(|| "?".into()));
            }
            for row in tables.of(&processes) {
                if !seen.insert((run.clone(), row.clone())) {
                    continue;
                }
                let name = names.get(&(run.clone(), row.process));
                let mut more = json!({"process": row.process, "program": name});
                let what = match row.kind {
                    Kind::Connection(to) => {
                        more["to"] = json!(to.to_string());
                        "connection"
                    }
                    Kind::Ear(only_here) => {
                        more["only_here"] = json!(only_here);
                        "ear"
                    }
                    Kind::Datagrams(port) => {
                        more["port"] = json!(port);
                        "datagrams"
                    }
                };
                journal.write(run, "table", what, more);
            }
        }
        thread::sleep(PAUSE);
    }
    let longest = (longest.as_secs_f64() * 1_000.0).round();
    let more = json!({
        "times": looks,
        "in_vain": blind + tables.refused,
        "longest_pause_ms": longest,
    });
    journal.write("-", "table", "looked", more);
}
