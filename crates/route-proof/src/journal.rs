//! The journal of a proof: one line of JSON for every thing seen, in the order it was seen. The report is
//! made from this file alone (`report.rs`), so whoever holds the file can make the same report again.
//!
//! What never goes in: this computer's own address, the names of its files and folders, and anything about
//! programs that are not part of a run.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use serde_json::{json, Map, Value};

pub struct Journal {
    began: Instant,
    /// Where the lines go, and the lines themselves: they are read again while the proof still runs.
    kept: Option<Mutex<(File, Vec<Value>)>>,
}

impl Journal {
    /// A journal in a new file: nothing that is there already is written over.
    pub fn new(file: &Path) -> io::Result<Journal> {
        let file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .open(file)?;
        Ok(Journal {
            began: Instant::now(),
            kept: Some(Mutex::new((file, Vec::new()))),
        })
    }

    /// A journal that is only read out.
    pub fn aloud() -> Journal {
        Journal {
            began: Instant::now(),
            kept: None,
        }
    }

    /// Writes one thing `by` one observer saw in `run`. `more` is an object with the rest of it.
    pub fn write(&self, run: &str, by: &str, what: &str, more: Value) {
        let mut line = Map::new();
        // Milliseconds since the journal began.
        let at = (self.began.elapsed().as_secs_f64() * 10_000.0).round() / 10.0;
        line.insert("at".into(), json!(at));
        line.insert("run".into(), json!(run));
        line.insert("by".into(), json!(by));
        line.insert("what".into(), json!(what));
        if let Value::Object(more) = more {
            line.extend(more);
        }
        let line = Value::Object(line);
        let text = format!("{line}\n");
        let Some(kept) = &self.kept else {
            let _ = io::stdout().write_all(text.as_bytes());
            return;
        };
        let mut kept = lock(kept);
        // A line that is not kept would make a zero out of something seen: better no journal at all.
        if let Err(error) = kept.0.write_all(text.as_bytes()) {
            eprintln!("The journal cannot be written: {error}");
            std::process::exit(crate::NOT_MEASURED.into());
        }
        kept.1.push(line);
    }

    /// Every line so far.
    pub fn lines(&self) -> Vec<Value> {
        self.kept
            .as_ref()
            .map(|kept| lock(kept).1.clone())
            .unwrap_or_default()
    }
}

/// The lines of a journal's text; nothing when one of them cannot be read.
pub fn read(text: &str) -> Option<Vec<Value>> {
    text.lines()
        .map(|line| serde_json::from_str(line).ok())
        .collect()
}

pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
