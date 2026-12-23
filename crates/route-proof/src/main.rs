//! `route-proof`: which ways to the network does a program of Windows take, it and everything it starts?
//!
//! ```text
//! route-proof run                              plays the whole proof on lunko-check and writes the report
//! route-proof measure <folder>                 asks twenty times on both roads and adds the times to it
//! route-proof report <folder>                  makes the report again from the journals in that folder
//! route-proof watch -- <program> <arguments>   writes down every way out, one line of JSON each
//! ```

#[cfg(all(windows, target_arch = "x86_64"))]
mod bait;
#[cfg(all(windows, target_arch = "x86_64"))]
mod directory;
#[cfg(all(windows, target_arch = "x86_64"))]
mod doors;
#[cfg(all(windows, target_arch = "x86_64"))]
mod journal;
#[cfg(all(windows, target_arch = "x86_64"))]
mod latency;
#[cfg(all(windows, target_arch = "x86_64"))]
mod measure;
#[cfg(all(windows, target_arch = "x86_64"))]
mod page;
#[cfg(all(windows, target_arch = "x86_64"))]
mod report;
#[cfg(all(windows, target_arch = "x86_64"))]
mod rules;
#[cfg(all(windows, target_arch = "x86_64"))]
mod said;
#[cfg(all(windows, target_arch = "x86_64"))]
mod scene;
#[cfg(all(windows, target_arch = "x86_64"))]
mod table;
#[cfg(all(windows, target_arch = "x86_64"))]
mod windows;

/// The program ends with these; 0 is a proof.
pub const NOT_PROVEN: u8 = 1;
pub const WRONG_WORDS: u8 = 2;
pub const NOT_MEASURED: u8 = 3;

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() -> std::process::ExitCode {
    eprintln!(
        "route-proof stands at the doors of 64-bit Windows; there is nothing for it to do here."
    );
    std::process::ExitCode::from(NOT_MEASURED)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(commands::run(std::env::args_os().skip(1).collect()))
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod commands {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;

    use crate::report::{self, Report, State};
    use crate::{bait, doors, journal, measure, scene, table, windows};
    use crate::{NOT_MEASURED, NOT_PROVEN, WRONG_WORDS};

    const USAGE: &str = "\
usage:
  route-proof run [options] [-- <question>]     play the whole proof and write the report
      --check <program>   lunko-check, when it is not next to this program
      --nym <program>     lunko-nym, when it is not next to this program
      --out <folder>      a new folder for the report and the journal
      <question>          the words of lunko-check, for instance: paid <operation> <to> <amount> <coin>;
                          without them it looks for a fresh payment itself
  route-proof measure [options] <folder>        ask twenty times through Nym and straight, and add the
                                                times to the report of the proof in that folder
      --nym <program>     lunko-nym, when it is not next to this program
      --rounds <number>   another number of rounds, to try it out
  route-proof report <folder>                   make the report again from the journals in that folder
  route-proof watch -- <program> <arguments>    write down every way out a program takes";

    pub fn run(args: Vec<OsString>) -> u8 {
        let words: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        match words.first().map(String::as_str) {
            Some("--bait") if words.len() >= 3 => {
                let ear = words.get(3).and_then(|ear| ear.parse().ok());
                bait::lay(&words[1], &words[2], ear);
                0
            }
            Some("--sealed-bait") if words.len() >= 3 => match bait::lay_sealed(&words[1..]) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("Windows did not give the container: {error}");
                    NOT_MEASURED
                }
            },
            Some(command @ ("run" | "measure")) => {
                let does = match command {
                    "run" => play,
                    _ => take_times,
                };
                does(&args[1..], &words[1..]).unwrap_or_else(|(code, why)| {
                    eprintln!("{why}");
                    code
                })
            }
            Some("report") if words.len() == 2 => again(Path::new(&args[1])),
            Some("watch") if words.get(1).is_some_and(|word| word == "--") && words.len() > 2 => {
                watch(&args[2..])
            }
            _ => {
                eprintln!("{USAGE}");
                WRONG_WORDS
            }
        }
    }

    /// The whole proof.
    fn play(args: &[OsString], words: &[String]) -> Result<u8, (u8, String)> {
        let wrong = |why: String| (WRONG_WORDS, why);
        let own = std::env::current_exe().map_err(|error| wrong(error.to_string()))?;
        let next_to = |name: &str| own.with_file_name(name);
        let (mut check, mut nym) = (next_to("lunko-check.exe"), next_to("lunko-nym.exe"));
        let mut out = PathBuf::from(format!("route-proof-{}", windows::now().replace(':', "")));
        let mut question = None;
        let mut n = 0;
        while let Some(word) = words.get(n) {
            let place = match word.as_str() {
                "--" => {
                    question = Some(words[n + 1..].to_vec()).filter(|words| !words.is_empty());
                    break;
                }
                "--check" => &mut check,
                "--nym" => &mut nym,
                "--out" => &mut out,
                _ => return Err(wrong(USAGE.into())),
            };
            *place = args
                .get(n + 1)
                .map(PathBuf::from)
                .ok_or(wrong(USAGE.into()))?;
            n += 2;
        }
        let programs = scene::Programs {
            check: whole(check)?,
            nym: whole(nym)?,
            leaky: whole(next_to("leaky-nym.exe"))?,
        };
        std::fs::create_dir(&out)
            .map_err(|error| wrong(format!("{} cannot be made: {error}", out.display())))?;
        let out = std::path::absolute(&out).map_err(|error| wrong(error.to_string()))?;
        println!(
            "Four to seven minutes. The programs run for real. The question goes to its operators through \
             Nym and in no other way. The controls go straight to public servers, with questions of their \
             own. Everything seen stays in {}.\n",
            out.display()
        );
        let lines = scene::play(&programs, &out, question, &|text| println!("{text}"))
            .map_err(|why| (NOT_MEASURED, format!("NOT MEASURED: {why}")))?;
        let report = report::make(&lines, &[]);
        write(&out, &report)?;
        Ok(end(&report))
    }

    /// The program at this place, by its whole path.
    fn whole(file: PathBuf) -> Result<PathBuf, (u8, String)> {
        match file.is_file() {
            true => std::path::absolute(&file).map_err(|error| (WRONG_WORDS, error.to_string())),
            false => Err((
                WRONG_WORDS,
                format!("There is no program at {}.", file.display()),
            )),
        }
    }

    fn write(folder: &Path, report: &Report) -> Result<(), (u8, String)> {
        for (name, text) in files(report) {
            std::fs::write(folder.join(name), text)
                .map_err(|error| (NOT_MEASURED, format!("{name} cannot be written: {error}")))?;
        }
        Ok(())
    }

    /// The times, next to a proof that is there already.
    fn take_times(args: &[OsString], words: &[String]) -> Result<u8, (u8, String)> {
        let wrong = |why: String| (WRONG_WORDS, why);
        let own = std::env::current_exe().map_err(|error| wrong(error.to_string()))?;
        let mut nym = own.with_file_name("lunko-nym.exe");
        let (mut rounds, mut folder) = (measure::ROUNDS, None);
        let mut n = 0;
        while let Some(word) = words.get(n) {
            let next = words.get(n + 1);
            match word.as_str() {
                "--nym" => nym = args.get(n + 1).map(PathBuf::from).unwrap_or_default(),
                "--rounds" => {
                    let number = next.and_then(|number| number.parse().ok());
                    rounds = number
                        .filter(|number| (1..=100).contains(number))
                        .ok_or(wrong(USAGE.into()))?;
                }
                _ if folder.is_none() && !word.starts_with("--") => {
                    folder = Some(PathBuf::from(&args[n]));
                    n += 1;
                    continue;
                }
                _ => return Err(wrong(USAGE.into())),
            }
            n += 2;
        }
        let folder = folder.ok_or(wrong(USAGE.into()))?;
        let lines = journal_in(&folder, "journal.jsonl").map_err(wrong)?;
        println!(
            "{rounds} rounds, less than a minute each. The questions name nothing of yours; they go through \
             Nym and then, to compare, straight to the same two operators.\n"
        );
        measure::play(&folder, &whole(nym)?, rounds, &|text| println!("{text}"))
            .map_err(|why| (NOT_MEASURED, format!("NOT MEASURED: {why}")))?;
        let latency = journal_in(&folder, "latency.jsonl").map_err(wrong)?;
        let report = report::make(&lines, &latency);
        write(&folder, &report)?;
        println!(
            "\nThe times are in Part 4 of {}.",
            folder.join("ROUTING-REPORT.md").display()
        );
        Ok(0)
    }

    /// The lines of a journal in this folder, or why there are none.
    fn journal_in(folder: &Path, name: &str) -> Result<Vec<serde_json::Value>, String> {
        let text = std::fs::read_to_string(folder.join(name))
            .map_err(|error| format!("{name} cannot be read: {error}"))?;
        journal::read(&text).ok_or(format!("{name} cannot be read: a line of it is broken."))
    }

    fn files(report: &Report) -> [(&'static str, &str); 3] {
        [
            ("ROUTING-REPORT.md", &report.markdown),
            ("report.html", &report.html),
            ("report.json", &report.json),
        ]
    }

    /// Says how every check ended, and the code for it.
    fn end(report: &Report) -> u8 {
        println!();
        for check in &report.checks {
            let mark = match check.state {
                State::Passed => "ok  ",
                State::Failed => "FAIL",
                State::NotMeasured => "  ? ",
            };
            println!("{mark}  {}\n      {}", check.what, check.says);
        }
        println!("\n{}", report.state.word());
        match report.state {
            State::Passed => 0,
            State::Failed => NOT_PROVEN,
            State::NotMeasured => NOT_MEASURED,
        }
    }

    /// The report once more, from the journal of a proof.
    fn again(folder: &Path) -> u8 {
        let latency = match folder.join("latency.jsonl").exists() {
            true => journal_in(folder, "latency.jsonl"),
            false => Ok(Vec::new()),
        };
        let both = journal_in(folder, "journal.jsonl").and_then(|lines| Ok((lines, latency?)));
        let (lines, latency) = match both {
            Ok(both) => both,
            Err(why) => {
                eprintln!("{why}");
                return WRONG_WORDS;
            }
        };
        let report = report::make(&lines, &latency);
        let code = end(&report);
        for (name, text) in files(&report) {
            let file = folder.join(name);
            let same = match std::fs::read_to_string(&file) {
                Ok(there) => there.replace("\r\n", "\n") == text,
                Err(_) => {
                    let written = std::fs::write(&file, text).is_ok();
                    println!(
                        "{name}: {}",
                        if written {
                            "written"
                        } else {
                            "cannot be written"
                        }
                    );
                    continue;
                }
            };
            println!(
                "{name}: {}",
                if same {
                    "the same"
                } else {
                    "NOT what this journal gives"
                }
            );
            if !same {
                return NOT_PROVEN;
            }
        }
        code
    }

    /// Any program, watched by both observers.
    fn watch(line: &[OsString]) -> u8 {
        let journal = Arc::new(journal::Journal::aloud());
        let table = table::Table::start(&journal);
        let mut command = Command::new(&line[0]);
        command.args(&line[1..]);
        let run = match doors::watch(&journal, "watch", command) {
            Ok(run) => run,
            Err(error) => {
                eprintln!("The program did not start: {error}");
                return NOT_MEASURED;
            }
        };
        table.follow("watch", &run.job);
        let code = run.wait(Duration::MAX);
        table.leave("watch");
        code.and_then(|code| u8::try_from(code).ok()).unwrap_or(1)
    }
}
