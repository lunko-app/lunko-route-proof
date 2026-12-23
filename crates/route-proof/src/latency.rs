//! The numbers of a measurement, made from the lines of its journal and from nothing else.
//!
//! A question without an answer is not left out: it counts as slower than every answer. So one in twenty
//! moves the 95th place, and eleven take the median away.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::rules::text;

/// The questions that are measured, by the word of `lunko-check` for each.
pub const FLOWS: [(&str, &str); 3] = [
    ("paid", "Did this payment arrive?"),
    ("holds", "How much does this address hold?"),
    ("agent", "Which wallet does this agent have?"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Road {
    Nym,
    Straight,
}

impl Road {
    pub fn name(self) -> &'static str {
        match self {
            Road::Nym => "nym",
            Road::Straight => "straight",
        }
    }
}

/// Times in order, in milliseconds; what got no answer stands at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Times(Vec<Option<u64>>);

impl Times {
    pub fn of(times: impl Iterator<Item = Option<u64>>) -> Times {
        let mut times: Vec<Option<u64>> = times.collect();
        times.sort_by_key(|time| time.unwrap_or(u64::MAX));
        Times(times)
    }

    pub fn asked(&self) -> usize {
        self.0.len()
    }

    pub fn answered(&self) -> usize {
        self.0.iter().flatten().count()
    }

    /// The time at `place`, counted from one.
    fn place(&self, place: usize) -> Option<u64> {
        *self.0.get(place.checked_sub(1)?)?
    }

    pub fn median(&self) -> Option<u64> {
        let half = self.0.len() / 2;
        match self.0.len() % 2 {
            0 => Some((self.place(half)? + self.place(half + 1)?).div_ceil(2)),
            _ => self.place(half + 1),
        }
    }

    /// The time within which 95 of 100 questions are answered: of twenty, the nineteenth.
    pub fn p95(&self) -> Option<u64> {
        self.place((self.0.len() * 95).div_ceil(100))
    }

    /// The two places between which the median of all such questions lies with 95 chances of 100, whatever
    /// the times look like: of twenty, the sixth and the fifteenth.
    pub fn around_median(&self) -> Option<(u64, u64)> {
        let place = sure_place(self.0.len())?;
        Some((self.place(place)?, self.place(self.0.len() + 1 - place)?))
    }
}

/// The largest place whose side holds no more than 2.5 chances of 100 when a coin is thrown `all` times.
fn sure_place(all: usize) -> Option<usize> {
    let (mut chance, mut sum, mut place) = (0.5f64.powi(all as i32), 0.0, 0);
    loop {
        sum += chance;
        if sum > 0.025 {
            return (place > 0).then_some(place);
        }
        place += 1;
        chance *= (all + 1 - place) as f64 / place as f64;
    }
}

/// What a whole measurement gives.
pub struct Latency {
    pub rounds: u64,
    pub utc: String,
    /// How busy the processor was with everybody's work in the median round, in percent.
    pub busy: u64,
    /// How many questions both roads answered, and in how many of them they gave the same verdict.
    pub pairs: usize,
    pub same: usize,
    pub tunnel: Times,
    pub flows: BTreeMap<(&'static str, Road), Times>,
}

impl Latency {
    /// The numbers of these lines; nothing when they were not played to the end.
    pub fn of(lines: &[Value]) -> Option<Latency> {
        let first = |what: &str| lines.iter().find(|line| text(line, "what") == what);
        let began = first("began")?;
        first("done")?;
        let rounds = began["rounds"].as_u64()?;
        let ms = |line: &Value| line["ms"].as_u64();
        let of = |what: &'static str| lines.iter().filter(move |line| text(line, "what") == what);
        let whole = |times: Times| (times.asked() as u64 == rounds).then_some(times);
        let mut flows = BTreeMap::new();
        let (mut pairs, mut same) = (0, 0);
        for (flow, _) in FLOWS {
            let said = |line: &&Value, road: Road| {
                text(line, "flow") == flow
                    && text(line, "road") == road.name()
                    && line["state"].is_string()
            };
            for nym in of("flow").filter(|line| said(line, Road::Nym)) {
                let mut others = of("flow").filter(|line| said(line, Road::Straight));
                if let Some(other) = others.find(|other| other["run"] == nym["run"]) {
                    pairs += 1;
                    same += usize::from(other["state"] == nym["state"]);
                }
            }
            for road in [Road::Nym, Road::Straight] {
                let its = of("flow")
                    .filter(|line| text(line, "flow") == flow && text(line, "road") == road.name());
                flows.insert((flow, road), whole(Times::of(its.map(ms)))?);
            }
        }
        Some(Latency {
            rounds,
            utc: text(began, "utc").into(),
            pairs,
            same,
            busy: whole(Times::of(of("round").map(|line| line["busy"].as_u64())))?.median()?,
            tunnel: whole(Times::of(of("tunnel").map(ms)))?,
            flows,
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_question_without_an_answer_is_slower_than_every_answer() {
        let twenty = Times::of((1..=20).rev().map(|n| Some(n * 100)));
        assert_eq!(twenty.median(), Some(1_050));
        assert_eq!(twenty.p95(), Some(1_900));
        assert_eq!(twenty.around_median(), Some((600, 1_500)));
        assert_eq!((twenty.asked(), twenty.answered()), (20, 20));
        let lost = |lost: u64| Times::of((1..=20).map(|n| (n > lost).then_some(n * 100)));
        // One without an answer: the nineteenth is now the slowest that came.
        assert_eq!(lost(1).p95(), Some(2_000));
        assert_eq!(lost(2).p95(), None);
        assert_eq!(lost(9).median(), Some(1_950));
        assert_eq!(lost(10).median(), None);
        assert_eq!(lost(10).answered(), 10);
    }

    #[test]
    fn the_places_around_the_median_are_those_of_the_tables() {
        for (all, place) in [
            (5, None),
            (6, Some(1)),
            (10, Some(2)),
            (20, Some(6)),
            (30, Some(10)),
        ] {
            assert_eq!(sure_place(all), place, "{all}");
        }
    }

    fn line(round: u64, what: &str, more: Value) -> Value {
        let mut line = json!({"run": format!("round-{round:02}"), "by": "measure", "what": what});
        line.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        line
    }

    /// A made-up measurement of twenty rounds.
    pub fn made() -> Vec<Value> {
        let mut lines = vec![line(
            0,
            "began",
            json!({"rounds": 20, "utc": "2026-12-23 06:00 UTC"}),
        )];
        for round in 1..=20 {
            lines.push(line(round, "round", json!({"busy": 80 + round / 2})));
            lines.push(line(round, "tunnel", json!({"ms": 10_000 + round})));
            for (flow, _) in FLOWS {
                for (road, ms) in [(Road::Nym, 2_000 + round), (Road::Straight, 200 + round)] {
                    let more =
                        json!({"flow": flow, "road": road.name(), "ms": ms, "state": "held"});
                    lines.push(line(round, "flow", more));
                }
            }
        }
        lines.push(line(0, "done", json!({})));
        lines
    }

    #[test]
    fn a_measurement_counts_only_when_it_is_whole() {
        let whole = Latency::of(&made()).unwrap();
        assert_eq!(
            (whole.rounds, whole.tunnel.asked(), whole.busy),
            (20, 20, 85)
        );
        assert_eq!(whole.flows[&("agent", Road::Nym)].median(), Some(2_011));
        assert_eq!(whole.flows[&("paid", Road::Straight)].p95(), Some(219));
        assert_eq!((whole.pairs, whole.same), (60, 60));
        let mut lines = made();
        let other = lines.iter_mut().find(|line| line["road"] == "straight");
        other.unwrap()["state"] = json!("sources_differ");
        let other = Latency::of(&lines).unwrap();
        assert_eq!((other.pairs, other.same), (60, 59));
        let mut lines = made();
        lines.pop();
        assert!(Latency::of(&lines).is_none(), "without its end");
        let mut lines = made();
        lines.remove(5);
        assert!(Latency::of(&lines).is_none(), "with a line missing");
        assert!(Latency::of(&[]).is_none());
    }
}
