//! The first observer: it stands at the doors of the kernel.
//!
//! Whatever library a program of Windows uses, it reaches the network by one of a few calls of ntdll.dll,
//! the last thing before the kernel: to open a device or a file or to ask about one, to give a device an
//! order, to connect to a service of Windows and to speak to it, and to start another program. They are all
//! in the list `DOORS`. The program is started the way a debugger starts one, and in its own copy of
//! ntdll.dll the first byte of each of these calls becomes a stop. At a stop the arguments are read, what
//! matters is written to the journal, and the program goes on as if nothing had happened. The same is done
//! to every program it starts.
//!
//! This is not a sample taken every so often: a connection that lives for a microsecond, or that Windows
//! refuses, is seen as well as any other. It needs no administrator, because a person may debug their own
//! programs. What it does not see is a program that carries instructions of its own to enter the kernel past
//! ntdll.dll; the second observer (`table.rs`) knows nothing of this one and would show its sockets.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::CStr;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::windows::io::{AsHandle, BorrowedHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::journal::Journal;
use crate::rules;
use crate::windows::{self, Context, DebugEvent, Job, Memory};

/// What a call is for, and so what is read when a program stops at it.
#[derive(Clone, Copy)]
enum Door {
    /// It gives a device an order. Everything done with a socket goes this way.
    Order,
    /// It opens a file or a device, or makes one.
    Open,
    Make,
    /// It only asks about a file, by its name.
    AskAboutFile,
    /// It connects to a service of Windows, by the name of its port or by a description with the name in it.
    Connect,
    ConnectBy,
    /// It says something to a service; what, is where this register points.
    Say(usize),
    /// It starts a program.
    Start,
    StartTheOldWay,
}

const DOORS: [(&CStr, Door); 19] = [
    (c"NtDeviceIoControlFile", Door::Order),
    (c"NtOpenFile", Door::Open),
    (c"NtCreateNamedPipeFile", Door::Open),
    (c"NtCreateMailslotFile", Door::Open),
    (c"NtCreateFile", Door::Make),
    (c"NtDeleteFile", Door::AskAboutFile),
    (c"NtQueryAttributesFile", Door::AskAboutFile),
    (c"NtQueryFullAttributesFile", Door::AskAboutFile),
    (c"NtQueryInformationByName", Door::AskAboutFile),
    (c"NtAlpcConnectPort", Door::Connect),
    (c"NtAlpcConnectPortEx", Door::ConnectBy),
    (c"NtConnectPort", Door::Connect),
    (c"NtSecureConnectPort", Door::Connect),
    (c"NtAlpcSendWaitReceivePort", Door::Say(Context::R8)),
    (c"NtRequestPort", Door::Say(Context::RDX)),
    (c"NtRequestWaitReplyPort", Door::Say(Context::RDX)),
    (c"NtCreateUserProcess", Door::Start),
    (c"NtCreateProcess", Door::StartTheOldWay),
    (c"NtCreateProcessEx", Door::StartTheOldWay),
];

/// How each of these calls begins: `mov r10, rcx`, then `mov eax,` and its number. The stop takes the
/// place of the first byte, and what it covers is done for the program by hand.
const BEGINS: [u8; 4] = [0x4c, 0x8b, 0xd1, 0xb8];
const STOP: [u8; 1] = [0xcc];
const COVERED: u64 = 3;

/// The orders a socket takes, from the public headers of the drivers' kit and the projects that read
/// sockets by them. These carry an address to go to:
const TO_CONNECT: u32 = 0x12007;
const TO_CONNECT_EX: u32 = 0x120c7;
const TO_SEND_DATAGRAM: u32 = 0x12023;
const TO_SEND_MESSAGE: u32 = 0x120d3;
const TO_JOIN: u32 = 0x120b7;
/// This one gives a socket an address of this computer, and the answer to it says which port.
const TO_BIND: u32 = 0x12003;
/// These do not: to listen, accept, receive, send on a connection made before, wait, close, ask or set a
/// property. Any other order of a socket is written down as one we cannot read.
const KNOWN: [u32; 35] = [
    0x1200b, 0x1200c, 0x12010, 0x12017, 0x1201b, 0x1201f, 0x12024, 0x1202b, 0x1202f, 0x12033,
    0x12037, 0x1203b, 0x1203f, 0x12043, 0x12047, 0x1207b, 0x1207f, 0x12083, 0x12087, 0x1208b,
    0x1208f, 0x12090, 0x12093, 0x12097, 0x1209b, 0x1209f, 0x120a7, 0x120ab, 0x120af, 0x120b3,
    0x120bb, 0x120bf, 0x120c3, 0x120cb, 0x120cf,
];
/// The order that sends a ping, given to the network's own store.
const TO_PING: u32 = 0x120013;
/// The orders of sockets, all of one device.
const OF_SOCKETS: std::ops::RangeInclusive<u32> = 0x12000..=0x12fff;

/// A run that is being watched.
pub struct Run {
    pub input: Option<ChildStdin>,
    pub output: Option<ChildStdout>,
    pub errors: Option<ChildStderr>,
    pub job: Arc<Job>,
    ended: Receiver<Option<u32>>,
}

impl Run {
    /// Waits up to `wait` until every program of the run has ended; the code the first one ended with.
    pub fn wait(&self, wait: Duration) -> Option<u32> {
        self.ended.recv_timeout(wait).ok().flatten()
    }
}

/// Starts `command` as `run` and watches it and everything it starts until all of it has ended.
pub fn watch(journal: &Arc<Journal>, run: &str, mut command: Command) -> io::Result<Run> {
    let journal = Arc::clone(journal);
    let run = run.to_string();
    let (tell_started, started) = channel();
    let (tell_ended, ended) = channel();
    thread::spawn(move || {
        windows::first_in_line();
        // The thread that starts a program this way is the only one that is told what it does.
        let begun = Job::new().and_then(|job| {
            let mut child = command.creation_flags(windows::DEBUG_PROCESS).spawn()?;
            // It has not run a single instruction yet, and does not until its first event is answered.
            job.add(child.as_handle())?;
            let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
            Ok((Arc::new(job), pipes, child))
        });
        let (first, _child) = match begun {
            Ok((job, (input, output, errors), child)) => {
                let _ = tell_started.send(Ok((job, input, output, errors)));
                (child.id(), child)
            }
            Err(error) => {
                let _ = tell_started.send(Err(error));
                return;
            }
        };
        let mut watch = Watch::new(&journal, &run, first);
        while watch.living() {
            if let Some(event) = DebugEvent::next(1_000) {
                watch.see(&event);
            }
        }
        let _ = tell_ended.send(watch.code);
    });
    let (job, input, output, errors) = started
        .recv()
        .map_err(|_| io::Error::other("the observer ended"))??;
    Ok(Run {
        input,
        output,
        errors,
        job,
        ended,
    })
}

/// One program of the run.
struct Process {
    handle: RawHandle,
    name: String,
    sealed: bool,
    threads: HashMap<u32, RawHandle>,
    stands: bool,
    stops: u64,
    orders: BTreeMap<u32, u64>,
    libraries: BTreeSet<String>,
    /// The ports it holds.
    services: HashMap<u64, Service>,
    /// What a thread has asked for at its last stop, when the answer says more than the question.
    asked: HashMap<u32, Asked>,
    /// What was written down already.
    told: HashSet<String>,
}

/// A port of a program, and which services of Windows live in the process that answers there.
#[derive(Clone, Default)]
struct Service {
    port: String,
    names: Vec<String>,
}

/// Where Windows puts the answer to a call.
enum Asked {
    /// A connection to the service of this port: here will be its handle.
    Service { place: u64, port: String },
    /// An address for a socket: here will be the one it was given.
    Address { place: u64, size: usize },
}

struct Watch<'a> {
    journal: &'a Journal,
    run: &'a str,
    first: u32,
    code: Option<u32>,
    begun: bool,
    ntdll: u64,
    at: [u64; DOORS.len()],
    remote_drives: Vec<char>,
    services: Vec<(u32, String)>,
    processes: HashMap<u32, Process>,
}

impl<'a> Watch<'a> {
    fn new(journal: &'a Journal, run: &'a str, first: u32) -> Watch<'a> {
        let (ntdll, at) = windows::ntdll(DOORS.map(|(name, _)| name));
        Watch {
            journal,
            run,
            first,
            code: None,
            begun: false,
            ntdll,
            at,
            remote_drives: windows::remote_drives(),
            services: windows::services(),
            processes: HashMap::new(),
        }
    }

    fn living(&self) -> bool {
        !self.begun || !self.processes.is_empty()
    }

    /// Writes down what one program did.
    fn tell(&self, id: u32, what: &str, mut more: Value) {
        if let Some(process) = self.processes.get(&id) {
            more["program"] = json!(process.name);
            more["sealed"] = json!(process.sealed);
        }
        more["process"] = json!(id);
        self.journal.write(self.run, "doors", what, more);
    }

    /// The same, but only the first time this program does it.
    fn tell_once(&mut self, id: u32, what: &str, key: &str, more: Value) {
        let new = self
            .processes
            .get_mut(&id)
            .is_some_and(|process| process.told.insert(format!("{what} {key}")));
        if new {
            self.tell(id, what, more);
        }
    }

    fn see(&mut self, event: &DebugEvent) {
        let id = event.process;
        let mut ours = true;
        match event.code {
            DebugEvent::PROCESS_BEGAN => self.process_began(id, event),
            DebugEvent::THREAD_BEGAN => {
                if let Some(process) = self.processes.get_mut(&id) {
                    process
                        .threads
                        .insert(event.thread, event.info[0] as RawHandle);
                }
            }
            DebugEvent::THREAD_ENDED => {
                self.answered(id, event.thread);
                if let Some(process) = self.processes.get_mut(&id) {
                    process.threads.remove(&event.thread);
                }
            }
            DebugEvent::LIBRARY => self.library(id, event),
            DebugEvent::PROCESS_ENDED => self.process_ended(id, event.info[0] as u32),
            DebugEvent::EXCEPTION => ours = self.exception(id, event),
            _ => {}
        }
        event.go_on(ours);
    }

    fn process_began(&mut self, id: u32, event: &DebugEvent) {
        self.begun = true;
        windows::name_of_file(event.info[0]);
        let handle = event.info[1] as RawHandle;
        // SAFETY: Windows keeps this handle open until the end of the process is answered.
        let sealed = lunko_sealed::of(unsafe { BorrowedHandle::borrow_raw(handle) });
        let mut process = Process {
            handle,
            name: windows::name_of_process(handle).unwrap_or_else(|| "?".into()),
            sealed: matches!(sealed, Ok(here) if here.container && here.rights == 0),
            threads: HashMap::new(),
            stands: false,
            stops: 0,
            orders: BTreeMap::new(),
            libraries: BTreeSet::new(),
            services: HashMap::new(),
            asked: HashMap::new(),
            told: HashSet::new(),
        };
        process
            .threads
            .insert(event.thread, event.info[2] as RawHandle);
        Memory(handle).no_debugger_mark();
        self.processes.insert(id, process);
        let more = match sealed {
            Ok(here) => json!({"container": here.container, "rights": here.rights}),
            Err(_) => json!({"container": null}),
        };
        self.tell(id, "began", more);
        if windows::of_32_bits(handle) {
            self.blind(id, "it is a program of 32 bits");
        }
    }

    /// Something was not seen, or could not be read. Whoever makes the report must know.
    fn blind(&self, id: u32, why: &str) {
        self.tell(id, "blind", json!({"why": why}));
    }

    fn library(&mut self, id: u32, event: &DebugEvent) {
        let name = windows::name_of_file(event.info[0]);
        let Some(process) = self.processes.get_mut(&id) else {
            return;
        };
        let name = name.unwrap_or_default().to_ascii_lowercase();
        if event.info[1] != self.ntdll {
            let second = name == "ntdll.dll";
            process.libraries.insert(name);
            if second {
                self.blind(id, "it has a second ntdll.dll, where nobody stands");
            }
            return;
        }
        process.libraries.insert(name);
        if process.stands {
            return;
        }
        // Its own copy of ntdll.dll has just come, and nothing has used it yet.
        process.stands = true;
        let memory = Memory(process.handle);
        for at in self.at {
            let stood =
                memory.bytes::<4>(at) == Some(BEGINS) && memory.write_code(at, &STOP).is_ok();
            if !stood {
                return self.blind(id, "a call of ntdll.dll does not begin as it should");
            }
        }
    }

    fn process_ended(&mut self, id: u32, code: u32) {
        let threads: Vec<u32> = self
            .processes
            .get(&id)
            .map(|process| process.asked.keys().copied().collect())
            .unwrap_or_default();
        for thread in threads {
            self.answered(id, thread);
        }
        if let Some(process) = self.processes.get(&id) {
            let memory = Memory(process.handle);
            let there = |&at: &u64| memory.bytes::<1>(at).is_none_or(|byte| byte == STOP);
            if !process.stands {
                self.blind(id, "ntdll.dll was not where it should be");
            } else if !self.at.iter().all(there) {
                self.blind(id, "somebody took a stop away");
            }
            let orders: BTreeMap<String, u64> = process
                .orders
                .iter()
                .map(|(order, times)| (format!("{order:x}"), *times))
                .collect();
            let more = json!({
                "code": code,
                "stops": process.stops,
                "libraries": process.libraries,
                "orders": orders,
            });
            self.tell(id, "ended", more);
        }
        self.processes.remove(&id);
        if id == self.first {
            self.code = Some(code);
        }
    }

    /// Whether the exception was one of our stops.
    fn exception(&mut self, id: u32, event: &DebugEvent) -> bool {
        const BREAKPOINT: u32 = 0x8000_0003;
        const BREAKPOINT_OF_32_BITS: u32 = 0x4000_001f;
        let kind = event.info[0] as u32;
        if kind != BREAKPOINT {
            return kind == BREAKPOINT_OF_32_BITS;
        }
        let address = event.info[2];
        let Some(door) = self.at.iter().position(|&at| at == address) else {
            // The one stop Windows itself makes in every program that is started this way.
            return true;
        };
        let Some(process) = self.processes.get_mut(&id) else {
            return true;
        };
        process.stops += 1;
        let Some(&thread) = process.threads.get(&event.thread) else {
            self.blind(id, "a stop in a thread nobody knows");
            return true;
        };
        let context = Context::of(thread).and_then(|mut context| {
            self.answered(id, event.thread);
            self.at_door(id, event.thread, DOORS[door].1, &context);
            context.set(Context::R10, context.get(Context::RCX));
            context.set(Context::RIP, address + COVERED);
            context.put(thread)
        });
        if context.is_err() {
            self.blind(id, "the registers of a thread were not given");
        }
        true
    }

    fn at_door(&mut self, id: u32, thread: u32, door: Door, context: &Context) {
        let Some(process) = self.processes.get_mut(&id) else {
            return;
        };
        let memory = Memory(process.handle);
        let (rcx, rdx) = (context.get(Context::RCX), context.get(Context::RDX));
        let (r8, stack) = (context.get(Context::R8), context.get(Context::RSP));
        // The fifth argument and those after it lie on the stack, behind the place to go back to.
        let args = |first: u64| memory.words::<5>(stack + 0x28 + (first - 5) * 8);
        match door {
            Door::Order => {
                // The order, what comes with it and how much, where its answer goes and how much of it.
                let Some([order, at, size, answer, room]) = args(6) else {
                    return self.blind(id, "an order could not be read");
                };
                let order = order as u32;
                *process.orders.entry(order).or_default() += 1;
                if order == TO_BIND {
                    let (place, size) = (answer, room as u32 as usize);
                    process.asked.insert(thread, Asked::Address { place, size });
                }
                self.order(id, memory, order, at, size as u32 as usize);
            }
            Door::Open => self.named(id, memory, r8, "opened", None),
            Door::Make => match args(10) {
                Some([at, size, ..]) => {
                    let more = Some((at, size as u32 as usize));
                    self.named(id, memory, r8, "opened", more);
                }
                None => self.blind(id, "what comes with a file could not be read"),
            },
            Door::AskAboutFile => self.named(id, memory, rcx, "asked about", None),
            Door::Connect | Door::ConnectBy => {
                let name = match door {
                    Door::Connect => Some(rdx),
                    _ => memory.word(rdx + 0x10),
                };
                let port = name.and_then(|at| memory.text(at));
                let (place, port) = (rcx, port.unwrap_or_else(|| "?".into()));
                process.asked.insert(thread, Asked::Service { place, port });
            }
            Door::Say(register) => self.words(id, memory, rcx, context.get(register)),
            Door::Start => match args(7) {
                Some([flags, _, _, _, list]) => self.starts(id, memory, flags as u32, list),
                None => self.blind(id, "the start of a program could not be read"),
            },
            Door::StartTheOldWay => self.tell(id, "starts", json!({"how": "by an old call"})),
        }
    }

    /// An order to a device. Only sockets and pings go to the network by one.
    fn order(&mut self, id: u32, memory: Memory, order: u32, at: u64, size: usize) {
        let to = |to: Option<SocketAddr>| json!({"to": to.map(|to| to.to_string())});
        match order {
            TO_CONNECT | TO_JOIN => {
                let address = socket_address(memory, at + 24, size.saturating_sub(24));
                self.tell(id, "connect", to(address));
            }
            TO_CONNECT_EX => {
                let address = socket_address(memory, at + 10, size.saturating_sub(10));
                self.tell(id, "connect", to(address));
            }
            TO_SEND_DATAGRAM => {
                let address = memory.words::<2>(at + 0x58).and_then(|[size, at]| {
                    // How long the address is, and where.
                    socket_address(memory, at, size as u32 as usize)
                });
                self.tell(id, "datagram", to(address));
            }
            TO_SEND_MESSAGE => self.tell(id, "datagram", to(None)),
            TO_PING => self.tell(id, "ping", json!({})),
            order if OF_SOCKETS.contains(&order) && order != TO_BIND && !KNOWN.contains(&order) => {
                let order = format!("{order:x}");
                self.tell_once(id, "strange", &order, json!({"order": order}));
            }
            _ => {}
        }
    }

    /// A file, a device or a pipe is opened or asked about, as the description at `at` says. `more` is what
    /// comes with the call that makes one: where it is, and how much.
    fn named(&mut self, id: u32, memory: Memory, at: u64, how: &str, more: Option<(u64, usize)>) {
        let name = match memory.word(at + 0x10) {
            Some(0) => Some(String::new()),
            Some(name) => memory.text(name),
            None => None,
        };
        let Some(name) = name else {
            return self.blind(id, "the name of a file could not be read");
        };
        // A name may count from something that is open already, and alone it says nothing then.
        let whole = match memory.word(at + 8) {
            Some(0) => Some(name),
            Some(from) => {
                windows::name_of_held(memory.0, from).map(|from| counted_from(&from, &name))
            }
            None => None,
        };
        match whole {
            Some(name) => self.file(id, memory, &name, how, more),
            None => self.blind(id, "what the name of a file counts from could not be read"),
        }
    }

    /// Files of this computer are not written down.
    fn file(&mut self, id: u32, memory: Memory, name: &str, how: &str, more: Option<(u64, usize)>) {
        match leads(name, &self.remote_drives) {
            Leads::Here => {}
            Leads::ToSocket => {
                // Which kind stands in what comes with the call. Without that it is a helper, not a socket.
                let Some((at, _)) = more.filter(|&(_, size)| size >= 44) else {
                    return;
                };
                let Some(kind) = memory.bytes::<12>(at + 32) else {
                    return self.blind(id, "the kind of a socket could not be read");
                };
                let word = |n: usize| {
                    i32::from_le_bytes(kind[n * 4..n * 4 + 4].try_into().unwrap_or_default())
                };
                let more = json!({"family": word(0), "type": word(1), "protocol": word(2)});
                self.tell(id, "socket", more);
            }
            // Whose computer, not which file.
            Leads::Away(host) => self.tell(id, "share", json!({"to": host, "how": how})),
            Leads::ToDevice(name) => {
                self.tell_once(id, "device", &name, json!({"name": name}));
            }
        }
    }

    /// What a thread asked for at its last stop is there by now, or was refused.
    fn answered(&mut self, id: u32, thread: u32) {
        let Some(process) = self.processes.get_mut(&id) else {
            return;
        };
        let memory = Memory(process.handle);
        match process.asked.remove(&thread) {
            None => {}
            Some(Asked::Service { place, port }) => {
                let handle = memory.word(place).unwrap_or_default();
                let server = match handle {
                    0 => None,
                    handle => windows::who_answers(process.handle, handle),
                };
                self.connected(id, handle, port, server);
            }
            Some(Asked::Address { place, size }) => {
                // The table of the second observer knows a socket for datagrams only by its port.
                let given = socket_address(memory, place, size);
                if let Some(given) = given.filter(|given| given.port() != 0) {
                    let more = json!({"port": given.port(), "only_here": given.ip().is_loopback()});
                    self.tell(id, "bound", more);
                }
            }
        }
    }

    /// A connection to a service is made, with `server` behind it, or was refused.
    fn connected(&mut self, id: u32, handle: u64, port: String, server: Option<u32>) {
        // The number in such a name is another one after every start of the computer, or for another person.
        let port = if port.contains("LRPC-") {
            "LRPC".to_string()
        } else if port.ends_with(rules::WINDOWS.0) {
            rules::WINDOWS.0.to_string()
        } else {
            without_ids(&port)
        };
        // These two are no services and say their names to no one. Both took their ports before anybody else
        // could.
        let known = [rules::WINDOWS, rules::MANAGER];
        let known = known.iter().find(|(place, _)| *place == port);
        let names: Vec<String> = match (server, known) {
            (None, _) => Vec::new(),
            (Some(_), Some((_, name))) => vec![(*name).into()],
            (Some(server), None) => self.who_lives_in(server),
        };
        let more = json!({"port": port, "services": names, "refused": server.is_none()});
        self.tell_once(id, "service", &format!("{port} {names:?}"), more);
        if let Some(process) = self.processes.get_mut(&id) {
            process.services.insert(handle, Service { port, names });
        }
    }

    /// The services in a process, or the name of its program when it is none.
    fn who_lives_in(&mut self, server: u32) -> Vec<String> {
        for look in 0..2 {
            if look == 1 {
                // Windows starts some services only when somebody asks for them.
                self.services = windows::services();
            }
            let hosted = self.services.iter().filter(|(host, _)| *host == server);
            let names: Vec<String> = hosted.map(|(_, name)| name.clone()).collect();
            if !names.is_empty() {
                return names;
            }
        }
        windows::name_of(server).into_iter().collect()
    }

    /// Something is said to a service of Windows. A message has a head of its own, and in what follows the
    /// first number tells what it is: an introduction, which names the interface the program wants to speak
    /// about, or a question, with the number of the call.
    fn words(&mut self, id: u32, memory: Memory, port: u64, at: u64) {
        const HEAD: usize = 0x28;
        const QUESTION: u32 = 0;
        const INTRODUCTION: u32 = 1;
        if at == 0 {
            // It only listens this time.
            return;
        }
        let size = memory.bytes::<4>(at);
        let size = size.map_or(0, |head| {
            usize::from(u16::from_le_bytes([head[2], head[3]]))
        });
        let mut message = vec![0; size];
        if size < HEAD || !memory.read(at, &mut message) {
            return self.blind(id, "what was said to a service could not be read");
        }
        let said = &message[HEAD..];
        let number = |at: usize| {
            let bytes = said.get(at..at + 4)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let service = self
            .processes
            .get(&id)
            .and_then(|process| process.services.get(&port).cloned())
            .unwrap_or_default();
        let (resolver, asks) = (rules::RESOLVER, number(0) == Some(QUESTION));
        let of_names =
            service.port == resolver.0 || service.names.iter().any(|name| name == resolver.1);
        if number(0) == Some(INTRODUCTION) {
            let interface = said.get(0x0c..0x1c).map(number_of_interface);
            let key = format!("{} {interface:?}", service.port);
            let more = json!({
                "port": service.port, "services": service.names, "interface": interface,
            });
            self.tell_once(id, "speaks", &key, more);
        }
        // This is how a program asks Windows for the address of a host. What the service of names is asked
        // has to be read to the letter; in what others are told every name of a host is looked for.
        let call = number(0x14).filter(|_| of_names && asks);
        let name = call
            .filter(|&call| call == rules::ASKS_FOR_A_NAME)
            .and_then(|_| name_asked_for(said));
        let names = name.map_or_else(|| host_names(said), |name| BTreeSet::from([name]));
        if let Some(call) = call.filter(|_| names.is_empty()) {
            self.tell(id, "asks", json!({"call": call}));
        }
        for name in names {
            let asked = Some(service.names.join("+")).filter(|names| !names.is_empty());
            self.tell(id, "name", json!({"name": name, "asked": asked}));
        }
    }

    /// A program is started. It is watched like the one that starts it, unless that one asks Windows to
    /// leave it out.
    fn starts(&mut self, id: u32, memory: Memory, flags: u32, list: u64) {
        const AWAY_FROM_THE_JOB: u32 = 1;
        const AWAY_FROM_THE_DEBUGGER: u32 = 2;
        const PARENT: u64 = 0x60000;
        const DEBUGGER: u64 = 0x60001;
        const FILE: u64 = 0x20005;
        /// More than Windows knows kinds of them.
        const MOST: u64 = 64 * 32;
        let mut how = Vec::new();
        if flags & AWAY_FROM_THE_JOB != 0 {
            how.push("outside of its job");
        }
        if flags & AWAY_FROM_THE_DEBUGGER != 0 {
            how.push("unseen by a debugger");
        }
        // How long the list is, then four words for each thing in it: what, how long, the thing or where it
        // is, and one more.
        let whole = if list == 0 {
            Some(8)
        } else {
            memory.word(list)
        };
        let Some(whole) = whole.filter(|whole| (8..=MOST).contains(whole)) else {
            return self.blind(id, "the start of a program could not be read");
        };
        for at in (list + 8..list + whole).step_by(32) {
            match memory.words::<3>(at) {
                Some([PARENT, ..]) => how.push("as the child of another program"),
                Some([DEBUGGER, ..]) => how.push("with a debugger of its own"),
                Some([FILE, size, place]) => match memory.letters(place, size as usize) {
                    Some(name) => self.file(id, memory, &name, "opened", None),
                    None => self.blind(id, "the name of a program could not be read"),
                },
                Some(_) => {}
                None => self.blind(id, "the start of a program could not be read"),
            }
        }
        if !how.is_empty() {
            self.tell(id, "starts", json!({"how": how.join(", ")}));
        }
    }
}

/// Where a name of the kernel leads.
#[derive(Debug, PartialEq, Eq)]
enum Leads {
    /// To a file of this computer. Or nowhere: the names of the kernel begin with a `\`.
    Here,
    ToSocket,
    /// To a file of another computer, and to which one.
    Away(String),
    /// To something else: a device or a pipe.
    ToDevice(String),
}

/// The whole of a name that counts from something open already.
fn counted_from(from: &str, name: &str) -> String {
    let (from, name) = (from.trim_end_matches('\\'), name.trim_start_matches('\\'));
    format!(r"{from}\{name}")
}

fn leads(name: &str, remote_drives: &[char]) -> Leads {
    /// What follows after a beginning, in large letters or in small ones.
    fn after<'a>(text: &'a str, beginning: &str) -> Option<&'a str> {
        let begins = text.get(..beginning.len())?;
        begins
            .eq_ignore_ascii_case(beginning)
            .then(|| &text[beginning.len()..])
    }
    // The drives and devices as programs know them stand under several names.
    let known = [r"\??\", r"\global??\", r"\dosdevices\"];
    let known = |name| known.iter().find_map(|beginning| after(name, beginning));
    let mut name = name;
    while let Some(rest) = known(name) {
        let rest = after(rest, r"global\").unwrap_or(rest);
        if let Some(whole) = after(rest, "globalroot") {
            // From here on it is a name of the kernel again.
            name = whole;
            continue;
        }
        let mut letters = rest.chars();
        return match (letters.next(), letters.next()) {
            (Some(drive), Some(':')) => match remote_drives.contains(&drive.to_ascii_uppercase()) {
                true => Leads::Away(format!("whoever has the drive {drive}:")),
                false => Leads::Here,
            },
            _ => match (after(rest, r"unc\"), after(rest, "volume{")) {
                (Some(path), _) => Leads::Away(host_of(path)),
                (None, Some(_)) => Leads::Here,
                (None, None) => Leads::ToDevice(format!(r"\??\{}", without_ids(rest))),
            },
        };
    }
    if after(name, r"\device\afd").is_some() {
        return Leads::ToSocket;
    }
    let of_this_computer = [r"\device\harddiskvolume", r"\systemroot\"];
    let here = |beginning: &&str| after(name, beginning).is_some();
    if !name.starts_with('\\') || of_this_computer.iter().any(here) {
        return Leads::Here;
    }
    let to_others = ["mup", "lanmanredirector", "webdavredirector"];
    let away = to_others
        .iter()
        .find_map(|kind| after(name, &format!(r"\device\{kind}")));
    match away {
        Some(path) => Leads::Away(host_of(path)),
        None => Leads::ToDevice(without_ids(name)),
    }
}

/// The computer in the name of a file on it. Parts that begin with `;` say which way Windows goes there.
fn host_of(path: &str) -> String {
    let mut parts = path.split('\\');
    let host = parts.find(|part| !part.is_empty() && !part.starts_with(';'));
    host.unwrap_or("?").to_string()
}

/// An address as programs give it to sockets, from another program's memory.
fn socket_address(memory: Memory, at: u64, size: usize) -> Option<SocketAddr> {
    let mut bytes = vec![0; size.min(28)];
    memory.read(at, &mut bytes).then(|| read_address(&bytes))?
}

fn read_address(bytes: &[u8]) -> Option<SocketAddr> {
    const V4: u16 = 2;
    const V6: u16 = 23;
    let port = u16::from_be_bytes([*bytes.get(2)?, *bytes.get(3)?]);
    let address: IpAddr = match u16::from_le_bytes([*bytes.first()?, *bytes.get(1)?]) {
        V4 => Ipv4Addr::from(<[u8; 4]>::try_from(bytes.get(4..8)?).ok()?).into(),
        V6 => Ipv6Addr::from(<[u8; 16]>::try_from(bytes.get(8..24)?).ok()?).into(),
        _ => return None,
    };
    Some(SocketAddr::new(address.to_canonical(), port))
}

/// Takes the long numbers in braces out of a name: they tell one computer from another.
fn without_ids(name: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for letter in name.chars() {
        match letter {
            '{' => {
                inside = true;
                out.push_str("{..}");
            }
            '}' => inside = false,
            _ if inside => {}
            letter => out.push(letter),
        }
    }
    out
}

/// The number of an interface, as people write it.
fn number_of_interface(bytes: &[u8]) -> String {
    let turned = |bytes: &[u8]| {
        bytes
            .iter()
            .rev()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let straight = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let parts: [String; 5] = [
        turned(&bytes[..4]),
        turned(&bytes[4..6]),
        turned(&bytes[6..8]),
        straight(&bytes[8..10]),
        straight(&bytes[10..]),
    ];
    parts.join("-")
}

/// The name in a question for the address of a host: how much room there is for it, where in that room it
/// begins, how many letters it has with the zero at its end, and the letters.
fn name_asked_for(said: &[u8]) -> Option<String> {
    const ROOM: usize = 0x48;
    let number = |at: usize| {
        let bytes = said.get(at..at + 8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    };
    let (room, begins, letters) = (number(ROOM)?, number(ROOM + 8)?, number(ROOM + 16)?);
    if begins != 0 || letters > room || !(2..=256).contains(&letters) {
        return None;
    }
    let bytes = said.get(ROOM + 24..ROOM + 24 + letters as usize * 2)?;
    let units: Vec<u16> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let (end, name) = units.split_last()?;
    let name = String::from_utf16_lossy(name).to_lowercase();
    let name = name.strip_suffix('.').unwrap_or(&name);
    (*end == 0 && !name.is_empty() && !name.contains('\0')).then(|| name.to_string())
}

/// The names of hosts in a message, in letters of one byte or of two, wherever in it they are.
fn host_names(message: &[u8]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let part = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_');
    let mut keep = |text: &mut String| {
        if is_host(text) {
            found.insert(text.to_ascii_lowercase());
        }
        text.clear();
    };
    let mut text = String::new();
    for shift in 0..2 {
        for &[letter, high] in message.get(shift..).unwrap_or_default().as_chunks().0 {
            if high == 0 && part(letter) {
                text.push(char::from(letter));
            } else {
                keep(&mut text);
            }
        }
        keep(&mut text);
    }
    for &byte in message {
        if part(byte) {
            text.push(char::from(byte));
        } else {
            // Letters of one byte come about by chance too: a short one is not taken for a name.
            if text.len() < 8 {
                text.clear();
            }
            keep(&mut text);
        }
    }
    keep(&mut text);
    found
}

fn is_host(text: &str) -> bool {
    let text = text.strip_suffix('.').unwrap_or(text);
    let labels: Vec<&str> = text.split('.').collect();
    (4..=253).contains(&text.len())
        && labels.len() >= 2
        && labels.iter().all(|label| (1..=63).contains(&label.len()))
        && labels.last().is_some_and(|last| {
            last.len() >= 2 && last.bytes().all(|byte| byte.is_ascii_alphabetic())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_read_as_sockets_have_it() {
        let v4 = [2, 0, 0x01, 0xbb, 192, 0, 2, 7, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(read_address(&v4), "192.0.2.7:443".parse().ok());
        // ConnectEx gives two bytes less at the end.
        assert_eq!(read_address(&v4[..14]), "192.0.2.7:443".parse().ok());
        let mut v6 = vec![23, 0, 0x03, 0x55, 0, 0, 0, 0, 0x20, 0x01, 0x0d, 0xb8];
        v6.extend([0; 11]);
        v6.extend([9, 0, 0, 0, 0]);
        assert_eq!(read_address(&v6), "[2001:db8::9]:853".parse().ok());
        // An old address in the new form is the same address.
        let mut old = vec![23, 0, 0x01, 0xbb, 0, 0, 0, 0];
        old.extend(Ipv4Addr::new(192, 0, 2, 7).to_ipv6_mapped().octets());
        assert_eq!(read_address(&old), "192.0.2.7:443".parse().ok());
        assert_eq!(read_address(&v4[..6]), None);
        assert_eq!(read_address(&[1, 0, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn a_name_is_found_wherever_it_stands_in_a_message() {
        let wide = |text: &str| {
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<u8>>()
        };
        for before in 0..3 {
            let mut message = vec![7; before];
            message.extend(wide("\u{1}bsc-rpc.publicnode.com\u{0}\u{2}"));
            let found = host_names(&message);
            assert!(
                found.contains("bsc-rpc.publicnode.com"),
                "{before}: {found:?}"
            );
        }
        let found = host_names(b"\x01\x02www.example.com\0\xff");
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["www.example.com"]);
        assert!(host_names(&wide("Security.Dynamic.7 1.2 v1.0 a.b ..")).is_empty());
        assert!(host_names(b"\0a.bc\0").is_empty());
    }

    /// The question for the address of a host, as Windows 11 sends it.
    fn question(letters: &str) -> Vec<u8> {
        let units: Vec<u16> = letters.encode_utf16().chain([0]).collect();
        let long = (units.len() as u64).to_le_bytes();
        let mut said = vec![0; 0x48];
        said[0x14] = rules::ASKS_FOR_A_NAME as u8;
        said.extend([long, [0; 8], long].concat());
        said.extend(units.into_iter().flat_map(u16::to_le_bytes));
        said.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        said
    }

    #[test]
    fn the_name_asked_for_is_read_to_the_letter() {
        for (asked, name) in [
            ("BSC-RPC.publicnode.com.", "bsc-rpc.publicnode.com"),
            // These two are names all the same, though they do not look like the name of a host.
            ("wpad", "wpad"),
            ("приклад.укр", "приклад.укр"),
        ] {
            assert_eq!(name_asked_for(&question(asked)).as_deref(), Some(name));
        }
        let whole = question("www.example.com");
        assert_eq!(name_asked_for(&whole[..whole.len() - 16]), None);
        assert_eq!(name_asked_for(&question("")), None);
        assert_eq!(name_asked_for(&[]), None);
    }

    #[test]
    fn an_interface_is_written_as_people_write_it() {
        let bytes = [
            0x08, 0x83, 0xaf, 0xe1, 0x1f, 0x5d, 0xc9, 0x11, 0x91, 0xa4, 0x08, 0x00, 0x2b, 0x14,
            0xa0, 0xfa,
        ];
        assert_eq!(
            number_of_interface(&bytes),
            "e1af8308-5d1f-11c9-91a4-08002b14a0fa"
        );
    }

    #[test]
    fn a_file_of_another_computer_is_known_by_every_name_it_goes_by() {
        let leads = |name: &str| leads(name, &['Z']);
        let on_drive = |drive: char| format!(r"\??\{drive}:\x");
        for name in [
            r"\??\UNC\192.0.2.77\bait\bait",
            r"\GLOBAL??\unc\192.0.2.77\bait",
            r"\DosDevices\Global\UNC\192.0.2.77\bait",
            r"\??\GLOBALROOT\Device\Mup\192.0.2.77\bait",
            r"\Device\Mup\;LanmanRedirector\;X:0000000000001234\192.0.2.77\bait",
            r"\Device\LanmanRedirector\192.0.2.77\bait",
        ] {
            assert_eq!(leads(name), Leads::Away("192.0.2.77".into()), "{name}");
        }
        assert_eq!(
            leads(&on_drive('z')),
            Leads::Away("whoever has the drive z:".into())
        );
        assert_eq!(leads(&on_drive('C')), Leads::Here);
        for name in [
            r"\Device\HarddiskVolume3\x",
            r"\SystemRoot\System32\x.dll",
            r"\??\Volume{6f0a3c1e-0000-0000-0000-100000000000}\x",
            r"x\y",
        ] {
            assert_eq!(leads(name), Leads::Here, "{name}");
        }
        assert_eq!(leads(r"\Device\Afd\Endpoint"), Leads::ToSocket);
        assert_eq!(leads(r"\??\GLOBALROOT\Device\Afd"), Leads::ToSocket);
        for name in [r"\??\Nsi", r"\Device\CNG", r"\??\pipe\x"] {
            assert_eq!(leads(name), Leads::ToDevice(name.into()));
        }
    }

    #[test]
    fn a_name_that_counts_from_something_open_leads_where_that_does() {
        let leads = |from, name| leads(&counted_from(from, name), &[]);
        let device = |name: &str| Leads::ToDevice(name.into());
        for (from, name, to) in [
            (
                r"\Device\ConDrv",
                r"\Connect",
                device(r"\Device\ConDrv\Connect"),
            ),
            (r"\Device\NamedPipe\", "", device(r"\Device\NamedPipe\")),
            (r"\Device\Afd", "", Leads::ToSocket),
            (r"\Device\Afd", "Endpoint", Leads::ToSocket),
            (
                r"\Device\Mup\192.0.2.77\bait",
                "x",
                Leads::Away("192.0.2.77".into()),
            ),
            (r"\Device\HarddiskVolume3\x", r"y\z", Leads::Here),
        ] {
            assert_eq!(leads(from, name), to, "{from} {name}");
        }
    }

    /// The report goes by this list, so a new kind of door has to be one the journal can tell of.
    #[test]
    fn every_door_is_a_call_of_this_windows() {
        let (_, at) = windows::ntdll(DOORS.map(|(name, _)| name));
        for ((name, _), at) in DOORS.iter().zip(at) {
            // SAFETY: the library is in this very program, and a call of it is longer than four bytes.
            let begins = unsafe { *(at as *const [u8; 4]) };
            assert_eq!(begins, BEGINS, "{name:?}");
        }
    }

    #[test]
    fn numbers_that_tell_one_computer_from_another_are_left_out() {
        assert_eq!(
            without_ids(r"\DEVICE\NETBT_TCPIP_{1D00CB0E-0CB1-4A47-B73B-46035CFDBE1E}\x"),
            r"\DEVICE\NETBT_TCPIP_{..}\x"
        );
    }
}
