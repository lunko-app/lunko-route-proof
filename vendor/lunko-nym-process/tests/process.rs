//! The process from outside, with no network: started the way the shell starts it, talked to over its
//! pipes. Nothing here needs the Nym network, so it runs in every check.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

fn process() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lunko-nym"));
    command.env_clear();
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Sends `asks`, closes the input, and returns the answer lines and the exit code.
fn talk(mut command: Command, asks: &[&str]) -> (Vec<serde_json::Value>, Option<i32>) {
    let mut child = command.spawn().expect("the process starts");
    let mut input = child.stdin.take().expect("its input");
    for ask in asks {
        // The process may already have ended (a refused start): a broken pipe is the answer then.
        let _ = writeln!(input, "{ask}");
    }
    drop(input);
    let output = child.stdout.take().expect("its output");
    let answers = BufReader::new(output)
        .lines()
        .map_while(Result::ok)
        .map(|line| serde_json::from_str(&line).expect("each answer is JSON"))
        .collect();
    let status = child.wait().expect("the process ends");
    (answers, status.code())
}

/// The process's lines in the system's connection table (`netstat -ano`), while it runs.
#[cfg(windows)]
fn connections(pid: u32) -> Vec<String> {
    let table = Command::new("netstat")
        .arg("-ano")
        .output()
        .expect("netstat runs");
    String::from_utf8_lossy(&table.stdout)
        .lines()
        .filter(|line| line.split_whitespace().last() == Some(pid.to_string().as_str()))
        .map(String::from)
        .collect()
}

#[test]
fn an_argument_and_it_does_not_start() {
    let mut command = process();
    command.arg("--port").arg("9000");
    let (answers, code) = talk(command, &[r#"{"v":1,"op":"open"}"#]);
    assert_eq!(code, Some(2), "the process started with an argument");
    assert!(answers.is_empty(), "the process answered: {answers:?}");
}

#[test]
fn a_foreign_variable_in_its_environment_and_it_does_not_start() {
    for name in ["HTTPS_PROXY", "all_proxy", "RUST_LOG", "SSL_CERT_FILE"] {
        let mut command = process();
        command.env(name, "http://127.0.0.1:1");
        let (answers, code) = talk(command, &[r#"{"v":1,"op":"open"}"#]);
        assert_eq!(code, Some(2), "the process started with {name}");
        assert!(
            answers.is_empty(),
            "the process answered with {name}: {answers:?}"
        );
    }
}

#[test]
fn refusals_come_back_and_close_ends_it() {
    let (answers, code) = talk(
        process(),
        &[
            r#"{"v":1,"op":"fetch","id":"a1","recipients":["api.example.com"],"method":"GET","url":"https://other.example.net/","paid":true,"deadline_ms":30000}"#,
            r#"{"v":1,"op":"fetch","id":"a2","recipients":["api.example.com"],"method":"GET","url":"http://api.example.com/","paid":false,"deadline_ms":30000}"#,
            r#"{"v":1,"op":"listen","port":9000}"#,
            r#"{"v":1,"op":"close"}"#,
        ],
    );
    assert_eq!(code, Some(0));
    assert_eq!(answers.len(), 4, "{answers:?}");
    assert_eq!(answers[0]["why"], "recipient_refused");
    assert_eq!(answers[0]["sent"], "no");
    assert_eq!(answers[1]["why"], "not_https");
    assert_eq!(answers[2]["op"], "refused");
    assert_eq!(answers[3]["op"], "closed");
}

#[test]
fn the_end_of_its_input_ends_it() {
    let (answers, code) = talk(process(), &[]);
    assert_eq!(code, Some(0));
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["op"], "closed");
}

/// Before the first ask the process has no connection and no port at all: the path opens only after yes.
#[cfg(windows)]
#[test]
fn before_the_first_ask_it_holds_no_connection_and_no_port() {
    let mut child = process().spawn().expect("the process starts");
    std::thread::sleep(Duration::from_secs(3));
    let held = connections(child.id());
    let mut input = child.stdin.take().expect("its input");
    let _ = writeln!(input, r#"{{"v":1,"op":"close"}}"#);
    drop(input);
    let _ = child.wait();
    assert!(
        held.is_empty(),
        "the process held {} socket(s) before any ask",
        held.len()
    );
}
