//! The channel between the shell and the Nym process: one JSON object per line, asks on the process's
//! standard input, answers on its standard output. There is no port and no environment: the shell starts
//! the process and talks over its pipes. Every line carries `"v": 1`.
//!
//! The shell sends a fetch only after the person's yes, with the recipients of that permit; the process
//! refuses every other host. Answers name no host and no content beyond the response itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The version of the channel.
pub const VERSION: u64 = 1;
/// The longest ask line the process reads; a longer one is refused unread.
pub const MAX_ASK_LINE: usize = 1 << 20;
/// The largest body a fetch may send, after base64.
pub const MAX_SEND_BODY: usize = 512 * 1024;
/// The largest response body the process hands back; a longer response is cut off and refused.
pub const MAX_RESPONSE_BODY: usize = 2 * 1024 * 1024;
/// How many recipients one fetch may name.
pub const MAX_RECIPIENTS: usize = 8;
/// How many headers one fetch may send.
pub const MAX_HEADERS: usize = 32;
/// The shortest and longest deadline of one fetch.
pub const DEADLINE_MS: (u64, u64) = (1_000, 300_000);

/// Headers the process sets itself; an ask that names one is refused.
const OWN_HEADERS: [&str; 7] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "proxy-authorization",
];

/// What the shell asks.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    /// Bring the tunnel up and check it, unless it is up and checked.
    Open,
    /// One HTTPS request to one of the permit's recipients.
    Fetch(Fetch),
    /// Stop a fetch now, wherever it is.
    Cancel { id: String },
    /// Close the tunnel and end the process.
    Close,
}

/// One HTTPS request.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fetch {
    /// The shell's name for this fetch: 1–64 of `A-Z a-z 0-9 . _ -`.
    pub id: String,
    /// The hosts the person agreed to: the request goes to one of these or nowhere.
    pub recipients: Vec<String>,
    /// `GET` or `POST`.
    pub method: String,
    /// `https://host/path?query`, port 443 only.
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// The body, base64.
    #[serde(default)]
    pub body: Option<String>,
    /// The person pays for this request: once its fate is unknown, it is never sent again by itself.
    pub paid: bool,
    pub deadline_ms: u64,
}

/// Why something did not happen. Each has a code for the shell and a short human sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The ask is not one the process takes.
    BadAsk,
    /// The tunnel could not be brought up and checked within its tries and time.
    NymUnreachable,
    /// The host is not one of the permit's recipients, or the address is not a plain host name.
    RecipientRefused,
    /// Only `https://` on port 443.
    NotHttps,
    /// The server's certificate did not check out.
    CertificateInvalid,
    /// The name of the host was not found through the tunnel.
    NameNotFound,
    /// The connection broke before any of the request left.
    CutBeforeSend,
    /// The connection broke after the request had begun to leave: its fate is unknown.
    CutAfterSend,
    /// Stopped on the shell's cancel.
    Cancelled,
    /// The fetch's deadline passed.
    TimedOut,
    /// The response was larger than the process hands back.
    TooLarge,
    /// A fetch with this id is already under way.
    Busy,
}

impl Why {
    /// What the person reads. No technical words.
    pub fn say_en(self) -> &'static str {
        match self {
            Why::BadAsk => "Something went wrong inside LUNKO. Please try again.",
            Why::NymUnreachable => {
                "The private route is not reachable right now. Nothing was sent. Try again in a minute."
            }
            Why::RecipientRefused => "This request would go somewhere you did not agree to, so it was not sent.",
            Why::NotHttps => "This address is not a secure one, so nothing was sent.",
            Why::CertificateInvalid => {
                "The other side could not prove who it is, so nothing was sent."
            }
            Why::NameNotFound => "This address could not be found. Nothing was sent.",
            Why::CutBeforeSend => "The connection broke before anything was sent. Try again.",
            Why::CutAfterSend => {
                "The connection broke while sending. We cannot tell whether it arrived."
            }
            Why::Cancelled => "Stopped.",
            Why::TimedOut => "This took too long and was stopped.",
            Why::TooLarge => "The answer is too large to show.",
            Why::Busy => "This request is already under way.",
        }
    }

    /// What the person reads, in Ukrainian. No technical words.
    pub fn say_uk(self) -> &'static str {
        match self {
            Why::BadAsk => "Щось пішло не так усередині LUNKO. Спробуйте ще раз.",
            Why::NymUnreachable => {
                "Приватний шлях зараз недоступний. Нічого не надіслано. Спробуйте за хвилину."
            }
            Why::RecipientRefused => {
                "Запит пішов би не туди, куди ви погодилися, тому його не надіслано."
            }
            Why::NotHttps => "Ця адреса не захищена, тому нічого не надіслано.",
            Why::CertificateInvalid => {
                "Інша сторона не змогла довести, хто вона, тому нічого не надіслано."
            }
            Why::NameNotFound => "Цю адресу не знайдено. Нічого не надіслано.",
            Why::CutBeforeSend => "З'єднання обірвалося до надсилання. Спробуйте ще раз.",
            Why::CutAfterSend => {
                "З'єднання обірвалося під час надсилання. Невідомо, чи запит дійшов."
            }
            Why::Cancelled => "Зупинено.",
            Why::TimedOut => "Це тривало задовго, і його зупинено.",
            Why::TooLarge => "Відповідь завелика, щоб її показати.",
            Why::Busy => "Цей запит уже виконується.",
        }
    }
}

/// Whether a request that did not end in a response left the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sent {
    /// None of it left.
    No,
    /// Some of it may have left; whether it arrived is not known.
    Unknown,
}

/// The two ends of a tunnel, by the keys the public directory of Nym lists its nodes under: the entry
/// gateway this computer is connected to, and the exit its requests leave from. Whoever holds them can
/// look both up in that directory and compare them with what a system outside the process sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Nodes {
    // Without the spare room of a `String`: an answer is also what `ask` gives back as its error.
    pub entry: Box<str>,
    pub exit: Box<str>,
}

/// What the process answers.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Answer {
    /// The tunnel is up and passed its check.
    Opened {
        ms: u64,
        tries: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        nodes: Option<Nodes>,
    },
    /// The tunnel could not be brought up; nothing was sent.
    NotOpened { why: Why, tries: u32 },
    /// The response of a fetch: status, headers and body (base64), and the ends of the tunnel it came by.
    Response {
        id: String,
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
        ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        nodes: Option<Nodes>,
    },
    /// A fetch that ended without a response.
    Failed { id: String, why: Why, sent: Sent },
    /// An ask the process does not take; `id` when the ask named one.
    Refused { id: Option<String>, why: Why },
    /// The tunnel is closed; the process ends after this line.
    Closed,
}

/// An answer as one line, with `"v": 1`.
pub fn line(answer: &Answer) -> String {
    let mut value = serde_json::to_value(answer).unwrap_or(Value::Null);
    let mut out = serde_json::Map::new();
    out.insert("v".into(), VERSION.into());
    if let Value::Object(fields) = value.take() {
        out.extend(fields);
    }
    Value::Object(out).to_string()
}

/// An ask from one line, checked; a refusal names the ask's id when it had one.
pub fn ask(line: &str) -> Result<Ask, Answer> {
    let refused = |id: Option<String>| Answer::Refused {
        id,
        why: Why::BadAsk,
    };
    if line.len() > MAX_ASK_LINE {
        return Err(refused(None));
    }
    let mut value: Value = serde_json::from_str(line).map_err(|_| refused(None))?;
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| good_id(id))
        .map(String::from);
    let Some(fields) = value.as_object_mut() else {
        return Err(refused(None));
    };
    if fields.remove("v") != Some(Value::from(VERSION)) {
        return Err(refused(id));
    }
    // serde takes extra fields on a variant without fields; the process does not.
    let bare = matches!(
        fields.get("op").and_then(Value::as_str),
        Some("open" | "close")
    );
    if bare && fields.len() != 1 {
        return Err(refused(id));
    }
    let ask: Ask = serde_json::from_value(value).map_err(|_| refused(id.clone()))?;
    match &ask {
        Ask::Fetch(fetch) if !good_fetch(fetch) => Err(refused(id)),
        Ask::Cancel { id: cancel } if !good_id(cancel) => Err(refused(None)),
        _ => Ok(ask),
    }
}

fn good_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// A header name: a token of RFC 9110.
fn good_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// A header value: visible ASCII and spaces, no line breaks.
fn good_value(value: &str) -> bool {
    value.len() <= 8 * 1024
        && value
            .bytes()
            .all(|b| b == b' ' || b == b'\t' || (0x21..=0x7e).contains(&b))
}

fn good_fetch(fetch: &Fetch) -> bool {
    good_id(&fetch.id)
        && (1..=MAX_RECIPIENTS).contains(&fetch.recipients.len())
        && (fetch.method == "GET" || fetch.method == "POST")
        && (fetch.method == "POST" || fetch.body.is_none())
        && fetch.headers.len() <= MAX_HEADERS
        && fetch.headers.iter().all(|(name, value)| {
            good_name(name)
                && good_value(value)
                && !OWN_HEADERS.contains(&name.to_ascii_lowercase().as_str())
        })
        && fetch
            .body
            .as_ref()
            .is_none_or(|body| body.len() <= MAX_SEND_BODY * 4 / 3 + 4)
        && (DEADLINE_MS.0..=DEADLINE_MS.1).contains(&fetch.deadline_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch_line(extra: &str) -> String {
        format!(
            r#"{{"v":1,"op":"fetch","id":"t1","recipients":["api.example.com"],"method":"GET","url":"https://api.example.com/x","paid":false,"deadline_ms":30000{extra}}}"#
        )
    }

    #[test]
    fn the_four_asks_read_back() {
        assert_eq!(ask(r#"{"v":1,"op":"open"}"#), Ok(Ask::Open));
        assert_eq!(ask(r#"{"v":1,"op":"close"}"#), Ok(Ask::Close));
        assert_eq!(
            ask(r#"{"v":1,"op":"cancel","id":"t1"}"#),
            Ok(Ask::Cancel { id: "t1".into() })
        );
        let Ok(Ask::Fetch(fetch)) = ask(&fetch_line("")) else {
            panic!("a good fetch was refused");
        };
        assert_eq!(fetch.recipients, ["api.example.com"]);
        assert!(!fetch.paid);
    }

    #[test]
    fn an_ask_out_of_shape_is_refused() {
        let bad = [
            r#"{"op":"open"}"#.to_string(),
            r#"{"v":2,"op":"open"}"#.into(),
            r#"{"v":1,"op":"listen"}"#.into(),
            r#"{"v":1,"op":"open","port":9000}"#.into(),
            r#"[1]"#.into(),
            r#"{"v":1,"op":"cancel","id":"a b"}"#.into(),
            fetch_line(r#","extra":1"#),
            fetch_line("").replace(r#""method":"GET""#, r#""method":"DELETE""#),
            fetch_line("").replace(r#""t1""#, r#""""#),
            fetch_line("").replace(r#""t1""#, &format!("\"{}\"", "x".repeat(65))),
            fetch_line("").replace(r#"["api.example.com"]"#, "[]"),
            fetch_line("").replace(
                r#"["api.example.com"]"#,
                &format!("[{}]", ["\"a.example.com\""; 9].join(",")),
            ),
            fetch_line(r#","headers":[["Host","evil.example"]]"#),
            fetch_line(r#","headers":[["X-A","line\r\nInjected: 1"]]"#),
            fetch_line(r#","headers":[["bad name","1"]]"#),
            fetch_line(r#","body":"aGk=""#),
            fetch_line("").replace("30000", "10"),
            fetch_line("").replace("30000", "300001"),
            format!(
                r#"{{"v":1,"op":"open","pad":"{}"}}"#,
                "x".repeat(MAX_ASK_LINE)
            ),
        ];
        for line in bad {
            assert!(
                matches!(
                    ask(&line),
                    Err(Answer::Refused {
                        why: Why::BadAsk,
                        ..
                    })
                ),
                "taken: {}",
                &line[..line.len().min(400)]
            );
        }
    }

    #[test]
    fn a_refused_fetch_names_its_id() {
        let line = fetch_line("").replace(r#""method":"GET""#, r#""method":"PUT""#);
        assert_eq!(
            ask(&line),
            Err(Answer::Refused {
                id: Some("t1".into()),
                why: Why::BadAsk
            })
        );
    }

    #[test]
    fn an_answer_is_one_line_with_its_version() {
        let text = line(&Answer::Failed {
            id: "t1".into(),
            why: Why::CutAfterSend,
            sent: Sent::Unknown,
        });
        let value: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(
            value,
            serde_json::json!({"v":1,"op":"failed","id":"t1","why":"cut_after_send","sent":"unknown"})
        );
        assert!(!text.contains('\n'));
    }

    #[test]
    fn the_ends_of_a_tunnel_are_named_only_when_they_are_known() {
        let opened = |nodes| {
            let text = line(&Answer::Opened {
                ms: 5,
                tries: 1,
                nodes,
            });
            serde_json::from_str::<Value>(&text).expect("JSON")
        };
        assert_eq!(
            opened(None),
            serde_json::json!({"v": 1, "op": "opened", "ms": 5, "tries": 1})
        );
        let named = opened(Some(Nodes {
            entry: "En".into(),
            exit: "Ex".into(),
        }));
        assert_eq!(
            named["nodes"],
            serde_json::json!({"entry": "En", "exit": "Ex"})
        );
    }

    #[test]
    fn every_reason_has_a_human_sentence_in_both_languages() {
        let all = [
            Why::BadAsk,
            Why::NymUnreachable,
            Why::RecipientRefused,
            Why::NotHttps,
            Why::CertificateInvalid,
            Why::NameNotFound,
            Why::CutBeforeSend,
            Why::CutAfterSend,
            Why::Cancelled,
            Why::TimedOut,
            Why::TooLarge,
            Why::Busy,
        ];
        for why in all {
            for text in [why.say_en(), why.say_uk()] {
                assert!(text.ends_with('.'), "{why:?}: {text}");
                for word in ["Nym", "TLS", "DNS", "HTTP", "error", "помилка"] {
                    assert!(!text.contains(word), "{why:?} says {word}: {text}");
                }
            }
        }
    }
}
