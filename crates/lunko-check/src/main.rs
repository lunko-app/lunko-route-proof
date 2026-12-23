//! `lunko-check`: did this payment on BNB Smart Chain arrive? It asks two independent operators, only
//! through the Nym mixnet, compares their answers on this computer and says what they give. No wallet, no
//! key, no signature.
//!
//! Three processes do it, and each can do only its part:
//!
//! ```text
//! lunko-check            what you started: it opens the files and starts the other two
//!   lunko-check --inside asks, reads the answers and decides; on Windows in a container that Windows
//!                        gives no right to the network, to files or to other programs
//!   lunko-nym            the only one that touches the network, and only through the mixnet
//! ```
//!
//! The middle one speaks to `lunko-nym` over a pair of pipes and has no other way out. When the tunnel does
//! not come up, nothing is asked: there is no other road in any of the three.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};

use lunko_nym::client::Client;

use inside::{Talk, NOT_A_QUESTION, NO_ROAD};
use question::{Question, USAGE};

mod find;
mod inside;
mod question;
mod receipt;
mod words;

/// The part that runs in the container is this same program, started with this word first.
#[cfg(windows)]
const INSIDE: &str = "--inside";
/// The container's name.
#[cfg(windows)]
const CONTAINER: &str = "lunko-check";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    if args.first().is_some_and(|first| first == INSIDE) {
        return ExitCode::from(run_inside(&args[1..]));
    }
    ExitCode::from(run(args))
}

#[derive(Default)]
struct Options {
    words: Vec<String>,
    yes: bool,
    json: bool,
    unsealed: bool,
    nym: Option<PathBuf>,
    receipt: Option<PathBuf>,
    phases: Option<PathBuf>,
}

impl Options {
    fn parse(args: Vec<OsString>) -> Result<Options, String> {
        let mut options = Options::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let arg = arg.into_string().map_err(|_| USAGE.to_string())?;
            let mut file = || args.next().map(PathBuf::from).ok_or(USAGE.to_string());
            match arg.as_str() {
                "--yes" => options.yes = true,
                "--json" => options.json = true,
                "--unsealed" => options.unsealed = true,
                "--nym" => options.nym = Some(file()?),
                "--receipt" => options.receipt = Some(file()?),
                "--phases" => options.phases = Some(file()?),
                _ if arg.starts_with("--") => return Err(USAGE.into()),
                _ => options.words.push(arg),
            }
        }
        Ok(options)
    }

    /// The Nym process: the one named, or the one next to this program.
    fn nym(&self) -> Result<PathBuf, String> {
        let nym = match &self.nym {
            Some(nym) => nym.clone(),
            None => std::env::current_exe()
                .map_err(|error| format!("This program cannot find itself: {error}"))?
                .with_file_name(format!("lunko-nym{}", std::env::consts::EXE_SUFFIX)),
        };
        if !nym.is_file() {
            return Err(format!(
                "There is no Nym process at {}. Build it, or name it with --nym.",
                nym.display()
            ));
        }
        Ok(nym)
    }
}

/// A file that was not there before: nothing of the person's is written over.
fn new_file(path: &PathBuf) -> Result<File, String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("{} cannot be made: {error}", path.display()))
}

fn run(args: Vec<OsString>) -> u8 {
    let options = match Options::parse(args) {
        Ok(options) => options,
        Err(usage) => return refuse(&usage),
    };
    match options
        .words
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["parties"] => {
            print!("{}", words::parties());
            return 0;
        }
        ["reread", file] => return reread(file),
        _ => {}
    }
    let question = match Question::parse(&options.words) {
        Ok(question) => question,
        Err(wrong) => return refuse(&wrong),
    };
    if options.receipt.is_some() && question.ask().is_none() {
        return refuse("A search keeps no receipt: ask about one of the operations it finds.");
    }
    let ready = options.nym().and_then(|nym| {
        let receipt = options.receipt.as_ref().map(new_file).transpose()?;
        let phases = options.phases.as_ref().map(new_file).transpose()?;
        Ok((nym, receipt, phases.map_or_else(Stdio::null, Stdio::from)))
    });
    let (nym, receipt, phases) = match ready {
        Ok(ready) => ready,
        Err(wrong) => return refuse(&wrong),
    };
    #[cfg(windows)]
    if !options.unsealed {
        return match outside(&options, &nym, receipt, phases) {
            Ok(code) => code,
            Err(error) => {
                eprintln!(
                    "Windows did not give the container: {error}. Nothing was sent. With --unsealed the \
                     question is asked without it."
                );
                NO_ROAD
            }
        };
    }
    match Client::start(&nym, phases) {
        Ok(client) => Talk {
            client,
            question,
            yes: options.yes,
            json: options.json,
            receipt,
            sealed: false,
        }
        .run(),
        Err(error) => {
            eprintln!("The Nym process did not start: {error}. Nothing was sent.");
            NO_ROAD
        }
    }
}

fn refuse(why: &str) -> u8 {
    eprintln!("{why}");
    NOT_A_QUESTION
}

/// The verdict once more, from the answers a receipt keeps. No other program is started for it.
fn reread(file: &str) -> u8 {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => return refuse(&format!("{file} cannot be read: {error}")),
    };
    match receipt::again(&text) {
        Ok((question, verdict)) => {
            let (answer, text) = words::after(&question, &verdict);
            print!(
                "{}\n{text}\nThis is what the answers kept in the receipt give, worked out once more on this \
                 computer.\nNobody signs a receipt: it is worth as much as your trust in the file.\n",
                question.say()
            );
            answer.code()
        }
        Err(wrong) => refuse(&wrong),
    }
}

/// Passes every piece on as soon as it comes. The question before the yes has no end of a line after it, and
/// the output of a program keeps such a piece back until it is told not to.
#[cfg(windows)]
fn carry(from: &mut impl std::io::Read, to: &mut impl std::io::Write) {
    let mut piece = [0; 4096];
    while let Ok(size @ 1..) = from.read(&mut piece) {
        // A screen that is gone takes nothing away from the answer, and must not hold the other part up.
        let _ = to.write_all(&piece[..size]).and_then(|()| to.flush());
    }
}

/// Starts the Nym process and the part in the container, lays the pipes between them, and carries text
/// between that part and the person until it ends.
#[cfg(windows)]
fn outside(
    options: &Options,
    nym: &std::path::Path,
    receipt: Option<File>,
    phases: Stdio,
) -> std::io::Result<u8> {
    use std::io::{self, BufRead, Write};
    use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle};
    use std::thread;

    use lunko_sealed::{Sealed, Together};

    let together = Together::new()?;
    let (asks_end, asks) = io::pipe()?;
    let (answers, answers_end) = io::pipe()?;
    let nym = lunko_nym::client::command(nym)
        .stdin(asks_end)
        .stdout(answers_end)
        .stderr(phases)
        .spawn()
        .map_err(|error| io::Error::other(format!("the Nym process did not start, {error}")))?;
    together.add(nym.as_handle())?;

    let (input, mut typed) = io::pipe()?;
    let (mut said, output) = io::pipe()?;
    let (mut warned, errors) = io::pipe()?;
    let mut pass: Vec<BorrowedHandle<'_>> = vec![asks.as_handle(), answers.as_handle()];
    pass.extend(receipt.as_ref().map(AsHandle::as_handle));
    let numbers: Vec<String> = pass
        .iter()
        .map(|handle| (handle.as_raw_handle() as usize).to_string())
        .collect();
    let mut line: Vec<OsString> = vec![INSIDE.into(), numbers.join(",").into()];
    line.extend(options.yes.then(|| "--yes".into()));
    line.extend(options.json.then(|| "--json".into()));
    line.extend(options.words.iter().map(OsString::from));
    let inside = Sealed::start(
        CONTAINER,
        &std::env::current_exe()?,
        &line,
        [input.as_handle(), output.as_handle(), errors.as_handle()],
        &pass,
        &together,
    )?;
    // Only the two programs hold these ends now: when one of them is gone, the other hears it.
    drop((asks, answers, receipt, input, output, errors));

    let out = thread::spawn(move || carry(&mut said, &mut io::stdout()));
    let err = thread::spawn(move || carry(&mut warned, &mut io::stderr()));
    if options.yes {
        drop(typed);
    } else {
        // The one line that is the yes. This thread may wait for it longer than anyone else lives.
        thread::spawn(move || {
            let mut line = String::new();
            if io::stdin().lock().read_line(&mut line).is_ok() {
                let _ = typed.write_all(line.as_bytes());
            }
        });
    }
    let code = inside.wait()?;
    let _ = out.join();
    let _ = err.join();
    // Whatever is left of the Nym process ends with `together`.
    Ok(u8::try_from(code).unwrap_or(NO_ROAD))
}

/// The part in the container: its pipes to the Nym process and the receipt are open already, and it can
/// open nothing else. It does not begin unless Windows itself says that it has no right.
#[cfg(windows)]
fn run_inside(args: &[OsString]) -> u8 {
    use std::os::windows::io::{FromRawHandle, RawHandle};

    match lunko_sealed::here() {
        Ok(lunko_sealed::Here {
            container: true,
            rights: 0,
        }) => {}
        other => {
            eprintln!("Windows does not hold this part apart ({other:?}). Nothing was sent.");
            return NO_ROAD;
        }
    }
    let handles: Option<Vec<usize>> = args
        .first()
        .and_then(|numbers| numbers.to_str())
        .map(|numbers| numbers.split(',').map(str::parse).collect::<Result<_, _>>())
        .and_then(Result::ok);
    let options = Options::parse(args.get(1..).unwrap_or_default().to_vec());
    let (Some(handles), Ok(options)) = (handles, options) else {
        return refuse(USAGE);
    };
    let question = match Question::parse(&options.words) {
        Ok(question) => question,
        Err(wrong) => return refuse(&wrong),
    };
    // SAFETY: the numbers come from the program that started this one, which opened these handles for it and
    // for nobody else; each is taken once.
    let mut files = handles
        .into_iter()
        .map(|handle| unsafe { File::from_raw_handle(handle as RawHandle) });
    let (Some(asks), Some(answers)) = (files.next(), files.next()) else {
        return refuse(USAGE);
    };
    Talk {
        client: Client::over(asks, answers),
        question,
        yes: options.yes,
        json: options.json,
        receipt: files.next(),
        sealed: true,
    }
    .run()
}
