//! The program as a person starts it, with a stand-in for the Nym process: the yes and the no, the verdict
//! and its code, the receipt, and, on Windows, the container around the part that asks and reads.
//!
//! MADE-UP ANSWERS: nothing here comes from a network. What the real operators answer through the real
//! mixnet is what the program is run for.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use serde_json::Value;

const TX: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
const TO: &str = "0x2222222222222222222222222222222222222222";
const OTHER: &str = "0x9999999999999999999999999999999999999999";
const USDT: &str = "0x55d398326f99059ff775485246999027b3197955";

/// An empty folder of one test, gone when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("a folder");
        Folder(path)
    }

    fn file(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    /// The stand-in, under the name that tells it how to behave.
    fn stand_in(&self, name: &str) -> String {
        let program = Path::new(env!("CARGO_BIN_EXE_lunko-check"));
        let suffix = std::env::consts::EXE_SUFFIX;
        let built = program
            .with_file_name("examples")
            .join(format!("stand-in{suffix}"));
        let copy = self.0.join(format!("{name}{suffix}"));
        // Windows does not let a program be written over while it runs.
        if !copy.exists() {
            fs::copy(built, &copy).expect("the stand-in is built with the tests");
        }
        copy.to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check(words: &str, more: &[&str], typed: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lunko-check"))
        .args(words.split(' '))
        .args(more)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the program starts");
    let mut input = child.stdin.take().expect("its input");
    let _ = input.write_all(typed.as_bytes());
    drop(input);
    child.wait_with_output().expect("the program ends")
}

fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn code(output: &Output) -> Option<i32> {
    output.status.code()
}

#[test]
fn a_payment_that_arrived_is_a_yes_with_a_receipt_that_says_it_again() {
    let folder = Folder::new("arrived");
    let nym = folder.stand_in("stand-in");
    let (receipt, phases) = (folder.file("receipt.json"), folder.file("phases.txt"));
    let output = check(
        &format!("paid {TX} {TO} 1 BNB"),
        &["--nym", &nym, "--receipt", &receipt, "--phases", &phases],
        "y\n",
    );
    let text = said(&output);
    assert_eq!(
        code(&output),
        Some(0),
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains(&format!("YES. 1 BNB arrived at {TO}.")),
        "{text}"
    );
    assert!(text.contains("exit ExitOfTh.."), "{text}");
    // Nothing is asked before the yes, and the text shown before it is the text that goes out.
    let (before, after) = text.split_once("Send it? [y/N]").expect("the question");
    assert!(!before.contains("tunnel up") && after.contains("Bringing the tunnel up"));
    let kept: Value =
        serde_json::from_str(&fs::read_to_string(&receipt).expect("kept")).expect("JSON");
    for step in kept["steps"].as_array().expect("steps") {
        assert!(before.contains(step["sent"].as_str().expect("text")));
    }
    assert_eq!(kept["consent"]["how"], "typed");
    assert_eq!(kept["sealed"], cfg!(windows));
    assert_eq!(
        fs::read_to_string(&phases)
            .expect("phases")
            .replace("\r\n", "\n")
            .lines()
            .next(),
        Some("asked: open")
    );
    // The same verdict from the receipt alone.
    let again = check("reread", &[&receipt], "");
    assert_eq!(code(&again), Some(0));
    assert!(said(&again).contains(&format!("YES. 1 BNB arrived at {TO}.")));
    // And a receipt is never written over.
    let twice = check(
        &format!("look {TX}"),
        &["--yes", "--nym", &nym, "--receipt", &receipt],
        "",
    );
    assert_eq!(code(&twice), Some(2));
}

/// The question itself is on the screen while the program waits, not only once it goes on.
#[test]
fn the_question_is_seen_before_it_is_answered() {
    let folder = Folder::new("seen");
    let nym = folder.stand_in("stand-in");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lunko-check"))
        .args(["look", TX, "--nym", &nym])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the program starts");
    let mut output = child.stdout.take().expect("its output");
    let (tell, told) = channel();
    let reader = thread::spawn(move || {
        let (mut text, mut piece) = (Vec::new(), [0; 4096]);
        while let Ok(size @ 1..) = output.read(&mut piece) {
            text.extend(&piece[..size]);
            if text.ends_with(b"Send it? [y/N] ") {
                let _ = tell.send(());
            }
        }
        String::from_utf8_lossy(&text).into_owned()
    });
    let seen = told.recv_timeout(Duration::from_secs(30)).is_ok();
    let mut input = child.stdin.take().expect("its input");
    let _ = input.write_all(b"y\n");
    let code = child.wait().expect("the program ends").code();
    let text = reader.join().expect("read");
    assert!(seen, "{text}");
    assert_eq!(code, Some(0), "{text}");
}

#[test]
fn without_a_yes_the_nym_process_is_not_asked_for_anything() {
    let folder = Folder::new("no");
    let nym = folder.stand_in("stand-in");
    for (n, typed) in ["n\n", "", "\n", "yep\n"].into_iter().enumerate() {
        let phases = folder.file(&format!("phases-{n}.txt"));
        let output = check(
            &format!("look {TX}"),
            &["--nym", &nym, "--phases", &phases],
            typed,
        );
        assert_eq!(code(&output), Some(5), "typed {typed:?}: {}", said(&output));
        assert!(said(&output).contains("Nothing was sent."));
        let asked = fs::read_to_string(&phases).expect("phases");
        assert!(
            !asked.contains("open") && !asked.contains("http"),
            "{asked}"
        );
    }
}

#[test]
fn every_other_end_has_its_own_code_and_words() {
    let folder = Folder::new("ends");
    let paid = |amount: &str| format!("paid {TX} {TO} {amount} BNB");
    for (stand_in, words, code_, part) in [
        ("stand-in", paid("2"), 1, "A different amount arrived"),
        ("stand-in", paid("1"), 0, "YES."),
        ("stand-in", format!("holds {TO}"), 0, "1 BNB"),
        ("stand-in", format!("coin {USDT}"), 0, "This is USDT"),
        (
            "stand-in",
            format!("coin {OTHER}"),
            1,
            "It calls itself USDT, and it is not",
        ),
        ("stand-in", "agent 5000".into(), 0, "its wallet is 0x2222"),
        (
            "stand-in",
            format!("agent 5000 {TO}"),
            0,
            "is the wallet of agent 5000",
        ),
        (
            "stand-in",
            format!("agent 5000 {OTHER}"),
            1,
            "the registry has another one",
        ),
        (
            "stand-in",
            format!("agent 404 {TO}"),
            1,
            "There is no agent 404",
        ),
        ("stand-in-differs", paid("1"), 4, "say different things"),
        ("stand-in-silent", paid("1"), 4, "one alone is not enough"),
        ("stand-in-lost", paid("1"), 4, "Neither operator answered."),
        (
            "stand-in-lost",
            format!("agent 5000 {TO}"),
            4,
            "Neither operator answered.",
        ),
        (
            "stand-in-down",
            paid("1"),
            6,
            "Nothing was asked: there is no other road.",
        ),
        (
            "stand-in-dies",
            paid("1"),
            6,
            "Nothing was asked: there is no other road.",
        ),
    ] {
        let nym = folder.stand_in(stand_in);
        let output = check(&words, &["--yes", "--nym", &nym], "");
        assert_eq!(code(&output), Some(code_), "{stand_in}: {}", said(&output));
        assert!(
            said(&output).contains(part),
            "{stand_in}: {}",
            said(&output)
        );
    }
    let missing = check(&paid("1"), &["--yes", "--nym", &folder.file("nobody")], "");
    assert_eq!(code(&missing), Some(2));
}

#[test]
fn a_script_gets_the_receipt_on_the_output_and_the_words_apart() {
    let folder = Folder::new("json");
    let nym = folder.stand_in("stand-in");
    let output = check(
        &format!("paid {TX} {TO} 1 BNB"),
        &["--yes", "--json", "--unsealed", "--nym", &nym],
        "",
    );
    assert_eq!(code(&output), Some(0));
    let receipt: Value = serde_json::from_slice(&output.stdout).expect("one JSON value");
    assert_eq!(receipt["verdict"]["match"], "arrived");
    assert_eq!(receipt["sealed"], false);
    assert_eq!(receipt["consent"]["how"], "in advance");
    let words = String::from_utf8_lossy(&output.stderr);
    assert!(
        words.contains("word for word") && words.contains("YES."),
        "{words}"
    );
}

/// A question of two steps asks its second one about a block that only the first one names, and its receipt
/// gives the same verdict all the same.
#[test]
fn a_question_about_an_agent_has_a_receipt_that_says_it_again() {
    let folder = Folder::new("agent");
    let nym = folder.stand_in("stand-in");
    let receipt = folder.file("receipt.json");
    let words = format!("agent 5000 {OTHER}");
    let output = check(&words, &["--yes", "--nym", &nym, "--receipt", &receipt], "");
    assert_eq!(code(&output), Some(1), "{}", said(&output));
    let kept = fs::read_to_string(&receipt).expect("kept");
    let kept: Value = serde_json::from_str(&kept).expect("JSON");
    let steps = kept["steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 4);
    // The operators never hear which wallet was expected.
    for step in steps {
        assert!(!step["sent"].as_str().expect("text").contains(&OTHER[2..]));
    }
    let again = check("reread", &[&receipt], "");
    assert_eq!(code(&again), Some(1));
    assert!(said(&again).contains("the registry has another one"));
}

/// Runs share one container of Windows, and any of them may be the one that takes it away.
#[test]
fn several_runs_at_once_do_not_disturb_each_other() {
    let folder = Folder::new("together");
    let nym = folder.stand_in("stand-in");
    let nym = &nym;
    thread::scope(|scope| {
        let runs: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(move || check(&format!("look {TX}"), &["--yes", "--nym", nym], ""))
            })
            .collect();
        for run in runs {
            let output = run.join().expect("run");
            assert_eq!(
                code(&output),
                Some(0),
                "{}{}",
                said(&output),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    });
}

/// The part for the container does nothing outside of it.
#[cfg(windows)]
#[test]
fn the_inner_part_does_not_begin_outside_the_container() {
    let output = check(&format!("--inside 1,2 --yes look {TX}"), &[], "");
    assert_eq!(code(&output), Some(6));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("Nothing was sent"), "{error}");
}
