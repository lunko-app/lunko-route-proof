//! The channel loop: asks in, answers out, one line each. Every ask is checked here, and a fetch to a host
//! the permit does not name is refused here, before the network part (`Net`) hears of it. Each fetch gets
//! exactly one answer, whether it ends, fails or is cancelled.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::https::Left;
use crate::policy::Fate;
use crate::protocol::{self, Answer, Ask, Fetch, Nodes, Sent, Why};
use crate::target::{self, Target};

pub type Boxed<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// A tunnel that is up and passed its check: how long that took, how many exits were tried, its two ends.
#[derive(Debug, Clone)]
pub struct Up {
    pub ms: u64,
    pub tries: u32,
    pub nodes: Option<Nodes>,
}

/// The network part: the tunnel and the requests through it.
pub trait Net: Send + Sync + 'static {
    /// Bring the tunnel up and check it, or say why not and how many exits were tried.
    fn open(&self) -> Boxed<Result<Up, (Why, u32)>>;
    /// One request to a checked target; `left` is set once any of it leaves.
    fn fetch(&self, fetch: Fetch, target: Target, left: Left) -> Boxed<Answer>;
    /// Close the tunnel.
    fn close(&self) -> Boxed<()>;
}

/// A fetch under way: how to stop it, what left, and whether it was answered.
struct Running {
    stop: tokio::task::AbortHandle,
    left: Left,
    answered: Arc<AtomicBool>,
}

fn sent(fate: Fate) -> Sent {
    match fate {
        Fate::NotSent => Sent::No,
        Fate::Unknown => Sent::Unknown,
    }
}

/// When the process started, for the phase lines.
fn clock() -> &'static Instant {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now)
}

/// A phase line on the standard error: time since start, the fetch's id or `-`, the phase, its time.
/// Never a host, an address, a header or a body.
pub fn phase(id: &str, what: &str, ms: u128) {
    eprintln!("+{}ms {id} {what} {ms}ms", clock().elapsed().as_millis());
}

/// Reads asks from `input` until `close` or its end, writes answers to `output`.
pub async fn serve<R, W>(input: R, mut output: W, net: Arc<dyn Net>)
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    clock();
    let (say, mut said) = mpsc::unbounded_channel::<Answer>();
    let writer = tokio::spawn(async move {
        while let Some(answer) = said.recv().await {
            let mut text = protocol::line(&answer);
            text.push('\n');
            if output.write_all(text.as_bytes()).await.is_err() || output.flush().await.is_err() {
                break;
            }
            if answer == Answer::Closed {
                break;
            }
        }
    });
    let running: Arc<Mutex<HashMap<String, Running>>> = Arc::default();
    // Opens under way, each with its own answered mark: close stops them rather than wait.
    let mut opening: Vec<(tokio::task::AbortHandle, Arc<AtomicBool>)> = Vec::new();
    let mut lines = input.lines();
    loop {
        let line = match lines.next_line().await {
            Ok(Some(line)) => line,
            // The shell is gone or the pipe broke: close as on `close`.
            _ => break,
        };
        let ask = match protocol::ask(&line) {
            Ok(ask) => ask,
            Err(refusal) => {
                let _ = say.send(refusal);
                continue;
            }
        };
        match ask {
            Ask::Open => {
                let net = net.clone();
                let say = say.clone();
                let answered = Arc::new(AtomicBool::new(false));
                let mark = answered.clone();
                let task = tokio::spawn(async move {
                    let answer = match net.open().await {
                        Ok(Up { ms, tries, nodes }) => Answer::Opened { ms, tries, nodes },
                        Err((why, tries)) => Answer::NotOpened { why, tries },
                    };
                    if !mark.swap(true, Ordering::SeqCst) {
                        let _ = say.send(answer);
                    }
                });
                opening.retain(|(task, _)| !task.is_finished());
                opening.push((task.abort_handle(), answered));
            }
            Ask::Fetch(fetch) => start(fetch, &net, &say, &running),
            Ask::Cancel { id } => {
                let found = running.lock().ok().and_then(|mut map| map.remove(&id));
                if let Some(run) = found {
                    run.stop.abort();
                    if !run.answered.swap(true, Ordering::SeqCst) {
                        phase(&id, "cancelled", 0);
                        let _ = say.send(Answer::Failed {
                            id,
                            why: Why::Cancelled,
                            sent: sent(run.left.fate()),
                        });
                    }
                }
            }
            Ask::Close => break,
        }
    }
    let stopped: Vec<(String, Running)> = running
        .lock()
        .map(|mut map| map.drain().collect())
        .unwrap_or_default();
    for (task, answered) in opening {
        task.abort();
        if !answered.swap(true, Ordering::SeqCst) {
            let _ = say.send(Answer::NotOpened {
                why: Why::Cancelled,
                tries: 0,
            });
        }
    }
    for (id, run) in stopped {
        run.stop.abort();
        if !run.answered.swap(true, Ordering::SeqCst) {
            let _ = say.send(Answer::Failed {
                id,
                why: Why::Cancelled,
                sent: sent(run.left.fate()),
            });
        }
    }
    net.close().await;
    let _ = say.send(Answer::Closed);
    drop(say);
    let _ = writer.await;
}

/// Starts one fetch, or answers at once when it cannot start.
fn start(
    fetch: Fetch,
    net: &Arc<dyn Net>,
    say: &mpsc::UnboundedSender<Answer>,
    running: &Arc<Mutex<HashMap<String, Running>>>,
) {
    let id = fetch.id.clone();
    let target = match target::target(&fetch.url, &fetch.recipients) {
        Ok(target) => target,
        Err(why) => {
            phase(&id, "refused", 0);
            let _ = say.send(Answer::Failed {
                id,
                why,
                sent: Sent::No,
            });
            return;
        }
    };
    let Ok(mut map) = running.lock() else {
        return;
    };
    if map.contains_key(&id) {
        let _ = say.send(Answer::Refused {
            id: Some(id),
            why: Why::Busy,
        });
        return;
    }
    let left = Left::default();
    let answered = Arc::new(AtomicBool::new(false));
    let task = {
        let net = net.clone();
        let say = say.clone();
        let left = left.clone();
        let answered = answered.clone();
        let running = running.clone();
        let id = id.clone();
        tokio::spawn(async move {
            let answer = net.fetch(fetch, target, left).await;
            if let Ok(mut map) = running.lock() {
                map.remove(&id);
            }
            if !answered.swap(true, Ordering::SeqCst) {
                let _ = say.send(answer);
            }
        })
    };
    map.insert(
        id,
        Running {
            stop: task.abort_handle(),
            left,
            answered,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, BufReader};

    /// A network part that counts what reached it. Its fetch takes `takes` (an hour unless told
    /// otherwise, none when told to answer at once), marks the request as left when told to, and counts
    /// the fetches that ran to their end.
    #[derive(Default)]
    struct Fake {
        opened: AtomicUsize,
        fetched: AtomicUsize,
        finished: Arc<AtomicUsize>,
        closed: AtomicUsize,
        answer_at_once: bool,
        takes: Option<Duration>,
        open_takes: Option<Duration>,
        /// Held by an open while it runs and taken by close, as the real tunnel's lock is.
        tunnel: Arc<tokio::sync::Mutex<()>>,
        leave: bool,
    }

    impl Net for Fake {
        fn open(&self) -> Boxed<Result<Up, (Why, u32)>> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            let takes = self.open_takes.unwrap_or_default();
            let tunnel = self.tunnel.clone();
            Box::pin(async move {
                let _held = tunnel.lock().await;
                tokio::time::sleep(takes).await;
                Ok(Up {
                    ms: 5,
                    tries: 1,
                    nodes: None,
                })
            })
        }
        fn fetch(&self, fetch: Fetch, _: Target, left: Left) -> Boxed<Answer> {
            self.fetched.fetch_add(1, Ordering::SeqCst);
            let at_once = self.answer_at_once;
            let takes = self.takes.unwrap_or(Duration::from_secs(3600));
            let leave = self.leave;
            let finished = self.finished.clone();
            Box::pin(async move {
                if leave {
                    left.mark();
                }
                if !at_once {
                    tokio::time::sleep(takes).await;
                }
                finished.fetch_add(1, Ordering::SeqCst);
                Answer::Response {
                    id: fetch.id,
                    status: 200,
                    headers: vec![],
                    body: String::new(),
                    ms: 1,
                    nodes: None,
                }
            })
        }
        fn close(&self) -> Boxed<()> {
            self.closed.fetch_add(1, Ordering::SeqCst);
            let tunnel = self.tunnel.clone();
            Box::pin(async move {
                let _held = tunnel.lock().await;
            })
        }
    }

    fn fetch(id: &str, url: &str) -> String {
        format!(
            r#"{{"v":1,"op":"fetch","id":"{id}","recipients":["api.example.com"],"method":"GET","url":"{url}","paid":true,"deadline_ms":30000}}"#
        )
    }

    /// Runs the loop over `asks` (with pauses where a line is empty) and returns every answer line.
    async fn run(net: Arc<Fake>, asks: &[String]) -> Vec<serde_json::Value> {
        let (mut shell, process_in) = tokio::io::duplex(1 << 16);
        let (process_out, mut shell_in) = tokio::io::duplex(1 << 16);
        let served = tokio::spawn(serve(BufReader::new(process_in), process_out, net));
        for ask in asks {
            if ask.is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            shell
                .write_all(format!("{ask}\n").as_bytes())
                .await
                .unwrap();
        }
        // The shell's end of the pipe goes away, as when the shell itself ends.
        drop(shell);
        tokio::time::timeout(Duration::from_secs(10), served)
            .await
            .expect("the loop ended")
            .unwrap();
        let mut out = String::new();
        shell_in.read_to_string(&mut out).await.unwrap();
        out.lines()
            .map(|line| serde_json::from_str(line).expect("each answer is JSON"))
            .collect()
    }

    #[tokio::test]
    async fn a_host_the_person_did_not_agree_to_never_reaches_the_network() {
        let net = Arc::new(Fake::default());
        let answers = run(
            net.clone(),
            &[
                fetch("t1", "https://evil.example.net/steal"),
                fetch("t2", "http://api.example.com/"),
                // Time for a fetch that got through to reach the network part before close.
                String::new(),
                r#"{"v":1,"op":"close"}"#.into(),
            ],
        )
        .await;
        assert_eq!(
            net.fetched.load(Ordering::SeqCst),
            0,
            "a refused fetch reached the network"
        );
        assert_eq!(
            net.opened.load(Ordering::SeqCst),
            0,
            "a refused fetch opened the tunnel"
        );
        assert_eq!(answers[0]["why"], "recipient_refused");
        assert_eq!(answers[0]["sent"], "no");
        assert_eq!(answers[1]["why"], "not_https");
        assert_eq!(answers.last().unwrap()["op"], "closed");
    }

    #[tokio::test]
    async fn a_cancel_stops_the_fetch_and_answers_it_once() {
        let net = Arc::new(Fake {
            leave: true,
            takes: Some(Duration::from_millis(200)),
            ..Fake::default()
        });
        let mut asks = vec![
            fetch("t1", "https://api.example.com/x"),
            String::new(),
            r#"{"v":1,"op":"cancel","id":"t1"}"#.into(),
            r#"{"v":1,"op":"cancel","id":"t1"}"#.into(),
        ];
        // Long enough for the fetch to have ended, had it not been stopped.
        asks.extend(std::iter::repeat_n(String::new(), 8));
        asks.push(r#"{"v":1,"op":"close"}"#.into());
        let answers = run(net.clone(), &asks).await;
        assert_eq!(
            net.finished.load(Ordering::SeqCst),
            0,
            "a cancelled fetch ran on"
        );
        let about_t1: Vec<_> = answers.iter().filter(|a| a["id"] == "t1").collect();
        assert_eq!(
            about_t1.len(),
            1,
            "t1 was answered {} times: {answers:?}",
            about_t1.len()
        );
        assert_eq!(about_t1[0]["why"], "cancelled");
        assert_eq!(
            about_t1[0]["sent"], "unknown",
            "a request that left was reported as not sent"
        );
    }

    #[tokio::test]
    async fn a_cancel_before_anything_left_says_nothing_was_sent() {
        let answers = run(
            Arc::new(Fake::default()),
            &[
                fetch("t1", "https://api.example.com/x"),
                String::new(),
                r#"{"v":1,"op":"cancel","id":"t1"}"#.into(),
                r#"{"v":1,"op":"close"}"#.into(),
            ],
        )
        .await;
        assert_eq!(answers[0]["why"], "cancelled");
        assert_eq!(answers[0]["sent"], "no");
    }

    #[tokio::test]
    async fn the_same_id_twice_at_once_is_refused_and_close_stops_what_runs() {
        let net = Arc::new(Fake::default());
        let answers = run(
            net.clone(),
            &[
                fetch("t1", "https://api.example.com/x"),
                fetch("t1", "https://api.example.com/y"),
                String::new(),
                r#"{"v":1,"op":"close"}"#.into(),
            ],
        )
        .await;
        assert_eq!(net.fetched.load(Ordering::SeqCst), 1);
        assert_eq!(answers[0]["op"], "refused");
        assert_eq!(answers[0]["why"], "busy");
        assert_eq!(
            answers[1]["why"], "cancelled",
            "close left a fetch running: {answers:?}"
        );
        assert_eq!(answers[2]["op"], "closed");
        assert_eq!(net.closed.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn close_stops_an_open_under_way() {
        let net = Arc::new(Fake {
            open_takes: Some(Duration::from_secs(3600)),
            ..Fake::default()
        });
        let started = std::time::Instant::now();
        let answers = run(
            net.clone(),
            &[
                r#"{"v":1,"op":"open"}"#.into(),
                String::new(),
                r#"{"v":1,"op":"close"}"#.into(),
            ],
        )
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "close waited for the open"
        );
        assert_eq!(answers[0]["op"], "not_opened");
        assert_eq!(answers[0]["why"], "cancelled");
        assert_eq!(answers[1]["op"], "closed");
        assert_eq!(answers.len(), 2, "{answers:?}");
    }

    #[tokio::test]
    async fn an_answer_comes_back_and_the_end_of_input_closes() {
        let net = Arc::new(Fake {
            answer_at_once: true,
            ..Fake::default()
        });
        let answers = run(
            net.clone(),
            &[
                r#"{"v":1,"op":"open"}"#.into(),
                fetch("t1", "https://api.example.com/x"),
                String::new(),
                "not json".into(),
            ],
        )
        .await;
        let ops: Vec<&str> = answers.iter().filter_map(|a| a["op"].as_str()).collect();
        assert!(ops.contains(&"opened"), "{ops:?}");
        assert!(ops.contains(&"response"), "{ops:?}");
        assert!(ops.contains(&"refused"), "{ops:?}");
        assert_eq!(
            ops.last(),
            Some(&"closed"),
            "the end of input did not close"
        );
        assert!(answers.iter().all(|a| a["v"] == 1));
    }
}
