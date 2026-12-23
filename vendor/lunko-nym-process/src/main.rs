//! `lunko-nym`: requests through the Nym mixnet as a process of its own. The shell starts it with no
//! arguments and no environment beyond what the system needs, and talks to it over its standard input and
//! output, one JSON line per ask and per answer (`protocol`). It opens no port. Its standard error carries
//! phases and times only.

use std::process::ExitCode;
use std::sync::Arc;

use lunko_nym_process::serve::{phase, serve};
use lunko_nym_process::tunnel::Nym;

/// The only variables the process accepts in its environment, whatever their case: Windows networking
/// needs to find its own system folder. Anything else, a proxy above all, and it does not start.
const SYSTEM: [&str; 1] = ["SYSTEMROOT"];

fn main() -> ExitCode {
    if std::env::args_os().len() > 1 {
        phase("-", "refused: arguments", 0);
        return ExitCode::from(2);
    }
    let foreign = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy().to_ascii_uppercase();
            !SYSTEM.contains(&name.as_str())
        })
        .count();
    if foreign > 0 {
        phase(
            "-",
            &format!("refused: {foreign} environment variable(s)"),
            0,
        );
        return ExitCode::from(2);
    }
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return ExitCode::from(1);
    };
    runtime.block_on(serve(
        tokio::io::BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
        Arc::new(Nym::default()),
    ));
    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
    ExitCode::SUCCESS
}
