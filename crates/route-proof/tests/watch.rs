//! The observers at work on a program whose ways out are known beforehand, without leaving this computer: it
//! goes to a port of this very computer and to the service that starts all others.
#![cfg(all(windows, target_arch = "x86_64"))]

use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use serde_json::Value;

const PROOF: &str = env!("CARGO_BIN_EXE_route-proof");

/// A port that counts whoever comes.
fn ear() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let here = listener.local_addr().expect("its number").to_string();
    let came = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&came);
    thread::spawn(move || {
        for _visitor in listener.incoming().flatten() {
            count.fetch_add(1, Ordering::Relaxed);
        }
    });
    (here, came)
}

/// Every line said while the baits ran: the observers' and the baits' own.
fn watched(args: &[&str]) -> Vec<Value> {
    let output = Command::new(PROOF)
        .args(["watch", "--", PROOF])
        .args(args)
        .output()
        .expect("the program starts");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("a line of JSON"))
        .collect()
}

fn is(line: &Value, by: &str, what: &str) -> bool {
    line["by"] == by && line["what"] == what
}

fn whole(lines: &[Value], programs: usize) {
    let count = |what: &str| lines.iter().filter(|line| is(line, "doors", what)).count();
    assert_eq!((count("began"), count("ended")), (programs, programs));
    assert_eq!(count("blind"), 0);
}

#[test]
fn both_observers_see_a_program_go_out() {
    let (to, came) = ear();
    let lines = watched(&["--bait", "ear,service", "example.net", &to]);
    whole(&lines, 1);
    let connected = |by, what| {
        lines
            .iter()
            .any(|line| is(line, by, what) && line["to"] == to)
    };
    assert!(connected("doors", "connect"), "{lines:#?}");
    assert!(connected("table", "connection"), "{lines:#?}");
    let manager =
        |line: &Value| is(line, "doors", "service") && line["services"][0] == "the service manager";
    assert!(lines.iter().any(manager), "{lines:#?}");
    let went = lines.iter().filter(|line| line["went"] == true).count();
    assert_eq!((went, came.load(Ordering::Relaxed)), (2, 1));
    // Every device is told by its whole name. Windows opens the console by one that counts from another.
    let part = |line: &&Value| {
        let name = line["name"].as_str().unwrap_or_default();
        is(line, "doors", "device") && !name.starts_with(r"\Device\") && !name.starts_with(r"\??\")
    };
    assert_eq!(lines.iter().find(part), None);
}

#[test]
fn from_the_container_the_same_program_gets_nowhere_and_is_seen_trying() {
    let (to, came) = ear();
    let lines = watched(&["--sealed-bait", "ear", "example.net", &to]);
    whole(&lines, 2);
    let tried =
        |line: &Value| is(line, "doors", "connect") && line["to"] == to && line["sealed"] == true;
    assert!(lines.iter().any(tried), "{lines:#?}");
    let refused = lines.iter().filter(|line| line["went"] == false).count();
    let came = came.load(Ordering::Relaxed);
    assert_eq!((refused, came), (1, 0), "{lines:#?}");
}

#[test]
fn a_proof_does_not_begin_without_its_programs() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-proof");
    let output = Command::new(PROOF)
        .args(["run", "--nym", "nobody.exe", "--out"])
        .arg(&folder)
        .output()
        .expect("the program starts");
    assert_eq!(output.status.code(), Some(2));
    assert!(!folder.exists());
}
