//! The receipt: the question, the very text that was shown, the yes, the road of every request, what each
//! operator answered word for word, and the verdict. Anyone who holds it can have the verdict made once
//! more from the same answers, without any network ([`again`]).
//!
//! It is a record, not a certificate: nobody signs it, so it convinces only those who trust the file.

use std::time::{SystemTime, UNIX_EPOCH};

use lunko_bnb_payment::read::{self, Ask, Call, Facts};
use lunko_bnb_payment::{verdict, OPERATORS};
use lunko_nym::client::{base64, Ended};
use lunko_nym::protocol::Nodes;
use serde_json::{json, Value};

use crate::question::{spell, unspell, Question};

/// The version of the receipt's form.
const FORM: u64 = 1;

/// One request to one operator, and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub index: u32,
    pub operator: String,
    /// The very bytes that were sent.
    pub sent: Vec<u8>,
    pub ended: Ended,
    /// The ends of the tunnel the answer came by.
    pub nodes: Option<Nodes>,
    /// From the ask to the answer, measured here.
    pub ms: u64,
}

impl Step {
    /// The answer's body, when the operator answered as it should.
    fn answer(&self) -> Option<&[u8]> {
        match &self.ended {
            Ended::Response {
                status: 200, body, ..
            } => Some(body),
            _ => None,
        }
    }

    /// How it ended, in a word or two.
    pub fn end(&self) -> String {
        match &self.ended {
            Ended::Response { status: 200, .. } => "answered".into(),
            Ended::Response { status, .. } => format!("answered with status {status}"),
            Ended::Failed { why, sent } => format!("no answer: {why}, left this computer: {sent}"),
            Ended::Refused { why } => format!("not sent: {why}"),
            Ended::Lost => "no answer: the Nym process ended".into(),
        }
    }

    fn keep(&self) -> Value {
        let mut kept = json!({
            "step": self.index,
            "operator": self.operator,
            "sent": text(&self.sent),
            "ended": self.end(),
            "ms": self.ms,
        });
        if let Ended::Response { status, body, .. } = &self.ended {
            kept["status"] = json!(status);
            kept["bytes"] = json!(body.len());
            kept["answer"] = text(body);
        }
        if let Some(nodes) = &self.nodes {
            kept["entry"] = json!(nodes.entry);
            kept["exit"] = json!(nodes.exit);
        }
        kept
    }

    fn unkeep(value: &Value) -> Option<Step> {
        let ended = match value.get("answer") {
            Some(answer) => Ended::Response {
                status: u16::try_from(value["status"].as_u64()?).ok()?,
                headers: Vec::new(),
                body: bytes(answer)?,
                ms: 0,
            },
            None => Ended::Lost,
        };
        Some(Step {
            index: u32::try_from(value["step"].as_u64()?).ok()?,
            operator: value["operator"].as_str()?.to_string(),
            sent: bytes(&value["sent"])?,
            ended,
            nodes: None,
            ms: value["ms"].as_u64()?,
        })
    }
}

/// Bytes as the receipt keeps them: the text itself, or base64 when it is no text.
fn text(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text) => json!(text),
        Err(_) => json!({"base64": base64::encode(bytes)}),
    }
}

fn bytes(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::String(text) => Some(text.clone().into_bytes()),
        _ => base64::decode(value.get("base64")?.as_str()?),
    }
}

/// The calls of network step `index`, once the earlier ones are read. None when they cannot be asked.
pub fn calls(ask: &Ask, index: u32, steps: &[Step]) -> Option<Vec<Call>> {
    let heard = heard(ask, index, steps);
    let earlier: Vec<Facts> = match index.checked_sub(1) {
        Some(before) => heard
            .iter()
            .filter_map(|(_, facts)| facts.get(before as usize).cloned())
            .collect(),
        None => Vec::new(),
    };
    read::calls(ask, index, &earlier)
}

/// What each operator said in the first `upto` network steps. An answer counts only when it answers
/// exactly the words this question sends: a live question and a kept receipt are read by these same lines.
fn heard(ask: &Ask, upto: u32, steps: &[Step]) -> Vec<(&'static str, Vec<Facts>)> {
    let mut sources: Vec<(&'static str, Vec<Facts>)> = OPERATORS
        .iter()
        .map(|&operator| (operator, Vec::new()))
        .collect();
    for index in 0..upto {
        let earlier: Vec<Facts> = match index.checked_sub(1) {
            Some(before) => sources
                .iter()
                .filter_map(|(_, facts)| facts.get(before as usize).cloned())
                .collect(),
            None => Vec::new(),
        };
        let Some(calls) = read::calls(ask, index, &earlier) else {
            break;
        };
        let body = read::body(&calls);
        for (operator, facts) in &mut sources {
            let answer = steps
                .iter()
                .find(|step| step.index == index && step.operator == *operator && step.sent == body)
                .and_then(Step::answer);
            if let Some(Ok(read)) = answer.map(|answer| read::read(ask, index, &calls, answer)) {
                facts.push(read);
            }
        }
    }
    sources
}

/// The verdict these answers give. When neither operator answered the last thing that was asked, the verdict
/// says so: a road that is gone is not one silent operator out of two.
pub fn conclude(ask: &Ask, steps: &[Step]) -> Value {
    let mut verdict = verdict::verdict(ask, &heard(ask, ask.network_steps(), steps));
    let last = steps.iter().map(|step| step.index).max();
    let nobody = steps
        .iter()
        .filter(|step| Some(step.index) == last)
        .all(|step| !matches!(step.ended, Ended::Response { .. }));
    if verdict["why"] == "no_answer" && last.is_some() && nobody {
        verdict["why"] = json!("nobody_answered");
    }
    verdict
}

/// What a receipt keeps, besides the question and its steps.
pub struct Around<'a> {
    pub shown: &'a str,
    /// How the yes was said and when.
    pub consent: Value,
    /// What was around the part that asked and read: the container of Windows, or nothing.
    pub sealed: Value,
    /// How the tunnel came up.
    pub tunnel: Value,
    pub answer: &'a str,
}

/// The receipt of one question.
pub fn make(ask: &Ask, steps: &[Step], verdict: &Value, around: &Around<'_>) -> Value {
    json!({
        "receipt": FORM,
        "program": concat!("lunko-check ", env!("CARGO_PKG_VERSION")),
        "question": spell(ask),
        "shown": around.shown,
        "consent": around.consent,
        "sealed": around.sealed,
        "tunnel": around.tunnel,
        "steps": steps.iter().map(Step::keep).collect::<Vec<_>>(),
        "verdict": verdict,
        "answer": around.answer,
    })
}

/// The question of a receipt and the verdict made once more from its answers, or what is wrong with it.
pub fn again(text: &str) -> Result<(Question, Value), String> {
    let broken = |what: &str| format!("This receipt cannot be read: {what}.");
    let receipt: Value =
        serde_json::from_str(text).map_err(|_| broken("it is not the whole file"))?;
    if receipt["receipt"] != json!(FORM) {
        return Err(broken("it is not a receipt of this program"));
    }
    let ask = unspell(&receipt["question"]).ok_or_else(|| broken("its question is not one"))?;
    let steps: Vec<Step> = receipt["steps"]
        .as_array()
        .and_then(|steps| steps.iter().map(Step::unkeep).collect())
        .ok_or_else(|| broken("its answers are not whole"))?;
    let verdict = conclude(&ask, &steps);
    if verdict != receipt["verdict"] {
        return Err(format!(
            "The answers kept in this receipt do not give the verdict written in it. They give:\n{verdict:#}"
        ));
    }
    Ok((Question::of(ask), verdict))
}

/// This moment in UTC, to the second.
pub fn now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    utc(seconds)
}

/// Seconds since 1970 as a date and a time.
fn utc(seconds: u64) -> String {
    let (mut days, rest) = (seconds / 86_400, seconds % 86_400);
    let mut year = 1970;
    let leap = |year: u64| {
        (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
    };
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let (hour, minute, second) = (rest / 3_600, rest / 60 % 60, rest % 60);
    format!(
        "{year}-{month:02}-{:02}T{hour:02}:{minute:02}:{second:02}Z",
        days + 1
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TX: &str = "5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
    const TO: &str = "2222222222222222222222222222222222222222";

    /// A made-up answer: one BNB to `TO`, in block 100 of 105 final ones.
    fn answered(ask: &Ask, operator: &str, units: &str) -> Step {
        let calls = calls(ask, 0, &[]).expect("calls");
        let hash = format!("0x{TX}");
        let results = [
            json!("0x38"),
            json!({"number": "0x69"}),
            json!({
                "hash": hash, "from": format!("0x{}", "1".repeat(40)), "to": format!("0x{TO}"),
                "value": units, "input": "0x", "gasPrice": "0x3b9aca00",
            }),
            json!({
                "transactionHash": hash, "blockNumber": "0x64", "status": "0x1", "gasUsed": "0x5208",
                "effectiveGasPrice": "0x3b9aca00", "logs": [],
            }),
        ];
        let items: Vec<Value> = calls
            .iter()
            .zip(results)
            .map(|(call, result)| json!({"jsonrpc": "2.0", "id": call.id, "result": result}))
            .collect();
        Step {
            index: 0,
            operator: operator.into(),
            sent: read::body(&calls),
            ended: Ended::Response {
                status: 200,
                headers: vec![],
                body: Value::Array(items).to_string().into_bytes(),
                ms: 5,
            },
            nodes: Some(Nodes {
                entry: "En".into(),
                exit: "Ex".into(),
            }),
            ms: 9,
        }
    }

    fn ask() -> Ask {
        let words = ["paid", TX, TO, "1", "BNB"].map(String::from);
        match Question::parse(&words).expect("taken") {
            Question::Paid { ask, .. } => ask,
            _ => unreachable!(),
        }
    }

    fn receipt(steps: &[Step]) -> Value {
        let verdict = conclude(&ask(), steps);
        make(
            &ask(),
            steps,
            &verdict,
            &Around {
                shown: "the text",
                consent: json!({"how": "typed", "at": now()}),
                sealed: json!({"container": true, "rights": 0}),
                tunnel: json!({"ms": 5}),
                answer: "YES",
            },
        )
    }

    const ONE: &str = "0xde0b6b3a7640000";

    #[test]
    fn a_receipt_gives_the_same_verdict_once_more_without_the_network() {
        let steps = OPERATORS.map(|operator| answered(&ask(), operator, ONE));
        let receipt = receipt(&steps);
        assert_eq!(receipt["verdict"]["match"], "arrived");
        assert_eq!(receipt["steps"][1]["exit"], "Ex");
        let (question, verdict) = again(&receipt.to_string()).expect("read");
        assert_eq!(question.ask(), Some(&ask()));
        assert_eq!(verdict, receipt["verdict"]);
    }

    #[test]
    fn a_receipt_that_was_changed_is_found_out_by_its_own_answers() {
        let steps = OPERATORS.map(|operator| answered(&ask(), operator, "0x1"));
        let honest = receipt(&steps);
        assert_eq!(honest["verdict"]["match"], "other_amount");
        let mut forged = honest.clone();
        forged["verdict"]["match"] = json!("arrived");
        assert!(again(&forged.to_string()).is_err());
        // Another question than the one the operators were asked: their answers do not answer it.
        let mut other = honest.clone();
        other["question"]["args"]["tx"] = json!("0".repeat(64));
        assert!(again(&other.to_string()).is_err());
        assert!(again("{}").is_err());
        assert!(again(&honest.to_string()[..200]).is_err());
    }

    #[test]
    fn one_operator_is_not_two() {
        let one = answered(&ask(), OPERATORS[0], ONE);
        assert_eq!(
            conclude(&ask(), std::slice::from_ref(&one))["state"],
            "no_data"
        );
        assert_eq!(
            conclude(&ask(), &[one.clone(), one.clone()])["state"],
            "no_data"
        );
        let other = answered(&ask(), OPERATORS[1], "0x1");
        assert_eq!(conclude(&ask(), &[one, other])["state"], "sources_differ");
    }

    #[test]
    fn nobody_is_not_one_of_two() {
        let whole = OPERATORS.map(|operator| answered(&ask(), operator, ONE));
        let mut steps = whole.clone();
        steps[1].ended = Ended::Lost;
        assert_eq!(conclude(&ask(), &steps)["why"], "no_answer");
        steps[0].ended = Ended::Lost;
        let receipt = receipt(&steps);
        assert_eq!(receipt["verdict"]["why"], "nobody_answered");
        let (_, verdict) = again(&receipt.to_string()).expect("read");
        assert_eq!(verdict, receipt["verdict"]);
        // An answer nobody can use is still an answer: then it was not the road.
        let busy = |step: &mut Step| {
            step.ended = Ended::Response {
                status: 429,
                headers: vec![],
                body: vec![],
                ms: 5,
            }
        };
        steps.iter_mut().for_each(busy);
        assert_eq!(conclude(&ask(), &steps)["why"], "no_answer");
    }

    #[test]
    fn an_answer_that_is_no_text_is_kept_whole() {
        let mut step = answered(&ask(), OPERATORS[0], ONE);
        let Ended::Response { body, .. } = &mut step.ended else {
            unreachable!()
        };
        *body = vec![0xff, 0x00, 0x80];
        let kept = Step::unkeep(&step.keep()).expect("kept");
        assert_eq!(kept.answer(), Some(&[0xff, 0x00, 0x80][..]));
    }

    #[test]
    fn a_moment_is_written_as_people_read_it() {
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399, "2000-02-28T23:59:59Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
            (1_798_761_600, "2027-01-01T00:00:00Z"),
        ] {
            assert_eq!(utc(seconds), text);
        }
    }
}
