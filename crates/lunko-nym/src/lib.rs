//! Requests through the Nym mixnet, from a process of its own: no local port, no lookup of a server's name
//! outside the tunnel, and when Nym is down the request stops: there is no direct way around it.
//!
//! Three words are used all over. The shell is the program that starts that process. A permit is what a
//! person said yes to: the exact request and the hosts that may get it. The passport is the list of who the
//! process itself talks to besides those hosts, and what each of them sees.
//!
//! This part holds the channel between the shell and the process (`protocol`): what the shell may ask, what
//! the process answers, and the limits of both; the passport (`passport`); and the shell's side of the
//! channel (`client`), which starts the process and speaks those lines. The process itself is
//! `vendor/lunko-nym-process`, next to the copies of Nym it is built on; it takes the channel from here, so
//! both sides read the same lines. This part takes only serde and serde_json.

pub mod client;
pub mod passport;
pub mod protocol;
