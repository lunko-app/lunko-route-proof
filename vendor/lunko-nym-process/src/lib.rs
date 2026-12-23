//! The Nym path as a process of its own. The program that starts it gives it no port and no environment
//! variables and talks over its pipes (`protocol`, from `lunko-nym`, which that program reads too). A
//! request goes only to a host of its permit (`target`), only through a tunnel that passed its check
//! (`tunnel`), and never by a direct fallback: when the tunnel cannot be brought up, the request stops.

pub mod https;
pub mod names;
pub mod policy;
pub use lunko_nym::protocol;
pub mod serve;
pub mod target;
pub mod tunnel;
