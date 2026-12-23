//! The rules of the Nym path that need no network: how many tries a tunnel gets and for how long, which
//! exit to try next, and whether a request that broke may go again by itself.

use std::collections::BTreeSet;
use std::time::Duration;

/// How long and how often the process tries to bring a working tunnel up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    /// Exits tried at most, one after another.
    pub tries: u32,
    /// One try: the tunnel up through the chosen exit.
    pub build: Duration,
    /// The check inside the tunnel: a name looked up and a connection made through it.
    pub check: Duration,
    /// All tries together.
    pub total: Duration,
}

/// The tries of 16.12: tunnels came up in 2.3–18 s, a silent exit answered nothing for minutes, and one
/// working exit answered the check in 11.96 s.
pub const OPEN: Open = Open {
    tries: 3,
    build: Duration::from_secs(40),
    check: Duration::from_secs(15),
    total: Duration::from_secs(120),
};

impl Open {
    /// Whether another try may start: tries left, and time left for at least the check.
    pub fn may_try(&self, done: u32, spent: Duration) -> bool {
        done < self.tries && spent + self.check < self.total
    }
}

/// What is known about a request that ended without a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// None of it left the device.
    NotSent,
    /// Some of it may have left.
    Unknown,
}

/// Whether a request that broke goes again by itself. Nothing that left may be sent twice when the person
/// pays for it; a free request whose fate is unknown goes again once; one that never left goes again
/// while it has time.
pub fn again(fate: Fate, paid: bool, sent_again_so_far: u32) -> bool {
    match fate {
        Fate::NotSent => sent_again_so_far < 2,
        Fate::Unknown => !paid && sent_again_so_far < 1,
    }
}

/// One exit of the directory: who it is and how well the directory says it does (0–100).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exit {
    pub id: String,
    pub performance: u8,
}

/// The exit to try next: weighted by performance, never one tried before, never one at 0. `draw` is a
/// number in `[0, 1)`. `None` when every exit was tried.
pub fn next_exit(exits: &[Exit], tried: &BTreeSet<String>, draw: f64) -> Option<usize> {
    let open: Vec<usize> = (0..exits.len())
        .filter(|&i| exits[i].performance > 0 && !tried.contains(&exits[i].id))
        .collect();
    let total: f64 = open.iter().map(|&i| f64::from(exits[i].performance)).sum();
    if open.is_empty() || total <= 0.0 {
        return None;
    }
    let mut point = draw.clamp(0.0, 1.0 - f64::EPSILON) * total;
    for &i in &open {
        let weight = f64::from(exits[i].performance);
        if point < weight {
            return Some(i);
        }
        point -= weight;
    }
    open.last().copied()
}

/// A number in `[0, 1)` that differs from run to run, from the standard library's random hash keys.
pub fn draw() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(0);
    (hasher.finish() >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exits() -> Vec<Exit> {
        [("a", 90), ("b", 10), ("c", 0), ("d", 50)]
            .into_iter()
            .map(|(id, performance)| Exit {
                id: id.into(),
                performance,
            })
            .collect()
    }

    #[test]
    fn a_silent_exit_is_never_tried_twice() {
        let exits = exits();
        let mut tried = BTreeSet::new();
        let mut order = Vec::new();
        for _ in 0..10 {
            let Some(i) = next_exit(&exits, &tried, 0.0) else {
                break;
            };
            order.push(exits[i].id.clone());
            tried.insert(exits[i].id.clone());
        }
        assert_eq!(
            order,
            ["a", "b", "d"],
            "an exit came twice or one at 0 came at all"
        );
    }

    #[test]
    fn the_pick_follows_performance() {
        let exits = exits();
        let none = BTreeSet::new();
        // a takes [0, 90), b [90, 100), d [100, 150) of 150.
        let pick = |draw: f64| {
            exits[next_exit(&exits, &none, draw).expect("an exit")]
                .id
                .clone()
        };
        assert_eq!(pick(0.0), "a");
        assert_eq!(pick(0.59), "a");
        assert_eq!(pick(0.61), "b");
        assert_eq!(pick(0.67), "d");
        assert_eq!(pick(0.9999), "d");
        assert_eq!(pick(1.0), "d");
    }

    #[test]
    fn draws_land_in_the_unit_range() {
        for _ in 0..1000 {
            let d = draw();
            assert!((0.0..1.0).contains(&d), "{d}");
        }
    }

    #[test]
    fn the_check_has_fifteen_seconds_and_all_tries_two_minutes() {
        // A working exit answered the check in 11.96 s: the bound keeps three seconds above that.
        assert_eq!(
            OPEN.check,
            Duration::from_secs(15),
            "the check has its own bound"
        );
        assert_eq!(OPEN.total, Duration::from_secs(120), "all tries together");
        assert!(Duration::from_millis(11_960) + Duration::from_secs(3) <= OPEN.check);
        // A try starts only while its whole check still fits in the two minutes.
        assert!(OPEN.may_try(1, Duration::from_millis(104_999)));
        assert!(!OPEN.may_try(1, Duration::from_secs(105)));
    }

    #[test]
    fn tries_stop_at_their_count_and_their_time() {
        assert!(OPEN.may_try(0, Duration::ZERO));
        assert!(OPEN.may_try(2, Duration::from_secs(100)));
        assert!(!OPEN.may_try(3, Duration::ZERO), "a fourth exit was tried");
        assert!(
            !OPEN.may_try(1, Duration::from_secs(110)),
            "a try started with no time left for its check"
        );
    }

    #[test]
    fn a_paid_request_whose_fate_is_unknown_never_goes_again() {
        assert!(!again(Fate::Unknown, true, 0), "a paid request went twice");
        assert!(again(Fate::Unknown, false, 0));
        assert!(
            !again(Fate::Unknown, false, 1),
            "a free request went three times"
        );
        assert!(again(Fate::NotSent, true, 0));
        assert!(again(Fate::NotSent, true, 1));
        assert!(
            !again(Fate::NotSent, true, 2),
            "a request was tried endlessly"
        );
    }
}
