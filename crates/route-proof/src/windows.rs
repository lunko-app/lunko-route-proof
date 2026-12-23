//! The functions of Windows this program takes, written out by hand, each behind a call that is safe to
//! make. No library is added for them, none of them needs an administrator, and none loads a driver.

use std::ffi::{c_void, CStr, OsStr};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};

#[link(name = "kernel32")]
extern "system" {
    fn WaitForDebugEvent(event: *mut DebugEvent, ms: u32) -> i32;
    fn ContinueDebugEvent(process: u32, thread: u32, status: u32) -> i32;
    fn ReadProcessMemory(
        process: RawHandle,
        at: *const c_void,
        into: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
    fn WriteProcessMemory(
        process: RawHandle,
        at: *mut c_void,
        from: *const c_void,
        size: usize,
        written: *mut usize,
    ) -> i32;
    fn VirtualProtectEx(
        process: RawHandle,
        at: *mut c_void,
        size: usize,
        to: u32,
        was: *mut u32,
    ) -> i32;
    fn FlushInstructionCache(process: RawHandle, at: *const c_void, size: usize) -> i32;
    fn GetThreadContext(thread: RawHandle, context: *mut Context) -> i32;
    fn SetThreadContext(thread: RawHandle, context: *const Context) -> i32;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
    fn GetFinalPathNameByHandleW(file: RawHandle, name: *mut u16, size: u32, flags: u32) -> u32;
    fn QueryFullProcessImageNameW(
        process: RawHandle,
        flags: u32,
        name: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn DuplicateHandle(
        from: RawHandle,
        handle: RawHandle,
        to: RawHandle,
        copy: *mut RawHandle,
        access: u32,
        inherit: i32,
        options: u32,
    ) -> i32;
    fn GetCurrentProcess() -> RawHandle;
    fn GetCurrentThread() -> RawHandle;
    fn SetThreadPriority(thread: RawHandle, priority: i32) -> i32;
    fn OpenProcess(access: u32, inherit: i32, process: u32) -> RawHandle;
    fn TerminateProcess(process: RawHandle, code: u32) -> i32;
    fn CloseHandle(handle: RawHandle) -> i32;
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> RawHandle;
    fn SetInformationJobObject(job: RawHandle, class: u32, info: *const c_void, size: u32) -> i32;
    fn QueryInformationJobObject(
        job: RawHandle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
    fn TerminateJobObject(job: RawHandle, code: u32) -> i32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetFileAttributesW(file: *const u16) -> u32;
    fn GetSystemTime(now: *mut [u16; 8]);
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(
        process: RawHandle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn NtAlpcQueryInformation(
        port: RawHandle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn NtQueryObject(
        object: RawHandle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn NtSuspendProcess(process: RawHandle) -> i32;
    fn RtlGetVersion(version: *mut [u32; 69]) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn IsUserAnAdmin() -> i32;
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptHash(
        algorithm: *mut c_void,
        secret: *const u8,
        secret_size: u32,
        input: *const u8,
        input_size: u32,
        hash: *mut u8,
        hash_size: u32,
    ) -> i32;
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(
        table: *mut c_void,
        size: *mut u32,
        order: i32,
        family: u32,
        class: u32,
        reserved: u32,
    ) -> u32;
    fn GetExtendedUdpTable(
        table: *mut c_void,
        size: *mut u32,
        order: i32,
        family: u32,
        class: u32,
        reserved: u32,
    ) -> u32;
    fn IcmpCreateFile() -> RawHandle;
    fn IcmpSendEcho(
        icmp: RawHandle,
        to: u32,
        data: *const c_void,
        size: u16,
        options: *const c_void,
        reply: *mut c_void,
        reply_size: u32,
        ms: u32,
    ) -> u32;
    fn IcmpCloseHandle(icmp: RawHandle) -> i32;
}

#[link(name = "dnsapi")]
extern "system" {
    fn DnsQuery_W(
        name: *const u16,
        kind: u16,
        options: u32,
        extra: *mut c_void,
        records: *mut *mut c_void,
        reserved: *mut c_void,
    ) -> i32;
    fn DnsFree(data: *mut c_void, kind: i32);
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenSCManagerW(machine: *const u16, database: *const u16, access: u32) -> *mut c_void;
    fn EnumServicesStatusExW(
        manager: *mut c_void,
        level: u32,
        kind: u32,
        state: u32,
        services: *mut c_void,
        size: u32,
        needed: *mut u32,
        count: *mut u32,
        resume: *mut u32,
        group: *const u16,
    ) -> i32;
    fn CloseServiceHandle(handle: *mut c_void) -> i32;
}

/// `CreateProcess`: this program is told of everything the new one and its children do that a debugger is
/// told of, before they go on.
pub const DEBUG_PROCESS: u32 = 1;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const CONTEXT_CONTROL_AND_INTEGER: u64 = 0x0010_0003;
const DUPLICATE_SAME_ACCESS: u32 = 2;
const PROCESS_TERMINATE: u32 = 1;
const PROCESS_SUSPEND_RESUME: u32 = 0x800;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn last<T>() -> io::Result<T> {
    Err(io::Error::last_os_error())
}

// ------------------------------------------------------------------------------------------ the debugger
/// `DEBUG_EVENT`. What `info` holds depends on `code`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DebugEvent {
    pub code: u32,
    pub process: u32,
    pub thread: u32,
    pad: u32,
    pub info: [u64; 20],
}

impl DebugEvent {
    pub const EXCEPTION: u32 = 1;
    pub const THREAD_BEGAN: u32 = 2;
    pub const PROCESS_BEGAN: u32 = 3;
    pub const THREAD_ENDED: u32 = 4;
    pub const PROCESS_ENDED: u32 = 5;
    pub const LIBRARY: u32 = 6;

    /// The next event of the programs this very thread has started, or nothing within `ms`.
    pub fn next(ms: u32) -> Option<DebugEvent> {
        let mut event = DebugEvent {
            code: 0,
            process: 0,
            thread: 0,
            pad: 0,
            info: [0; 20],
        };
        // SAFETY: the event is as large as the largest one Windows writes.
        (unsafe { WaitForDebugEvent(&mut event, ms) } != 0).then_some(event)
    }

    /// Lets the thread the event stopped go on; `ours` when the exception was caused by this program.
    pub fn go_on(&self, ours: bool) {
        const HANDLED: u32 = 0x0001_0002;
        const NOT_HANDLED: u32 = 0x8001_0001;
        // SAFETY: a plain call with two numbers Windows gave.
        unsafe {
            ContinueDebugEvent(
                self.process,
                self.thread,
                if ours { HANDLED } else { NOT_HANDLED },
            )
        };
    }
}

/// `CONTEXT` of a 64-bit thread: the registers of integers, the stack and where it goes on.
#[repr(C, align(16))]
pub struct Context([u64; 154]);

impl Context {
    const FLAGS: usize = 6;
    pub const RCX: usize = 16;
    pub const RDX: usize = 17;
    pub const RSP: usize = 19;
    pub const R8: usize = 23;
    pub const R10: usize = 25;
    pub const RIP: usize = 31;

    pub fn of(thread: RawHandle) -> io::Result<Context> {
        let mut context = Context([0; 154]);
        context.0[Context::FLAGS] = CONTEXT_CONTROL_AND_INTEGER;
        // SAFETY: the context is as large and as aligned as Windows asks; the thread is stopped.
        if unsafe { GetThreadContext(thread, &mut context) } == 0 {
            return last();
        }
        Ok(context)
    }

    pub fn put(&self, thread: RawHandle) -> io::Result<()> {
        // SAFETY: as in `of`.
        if unsafe { SetThreadContext(thread, self) } == 0 {
            return last();
        }
        Ok(())
    }

    pub fn get(&self, register: usize) -> u64 {
        self.0[register]
    }

    pub fn set(&mut self, register: usize, value: u64) {
        self.0[register] = value;
    }
}

/// The memory of another program.
#[derive(Clone, Copy)]
pub struct Memory(pub RawHandle);

impl Memory {
    pub fn read(self, at: u64, into: &mut [u8]) -> bool {
        let mut read = 0;
        // SAFETY: Windows writes at most as many bytes as `into` has.
        at != 0
            && unsafe {
                ReadProcessMemory(
                    self.0,
                    at as *const c_void,
                    into.as_mut_ptr().cast(),
                    into.len(),
                    &mut read,
                ) != 0
            }
            && read == into.len()
    }

    pub fn bytes<const N: usize>(self, at: u64) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.read(at, &mut bytes).then_some(bytes)
    }

    pub fn word(self, at: u64) -> Option<u64> {
        self.bytes(at).map(u64::from_le_bytes)
    }

    pub fn words<const N: usize>(self, at: u64) -> Option<[u64; N]> {
        let mut bytes = vec![0; N * 8];
        if !self.read(at, &mut bytes) {
            return None;
        }
        let mut words = [0; N];
        for (word, eight) in words.iter_mut().zip(bytes.as_chunks().0) {
            *word = u64::from_le_bytes(*eight);
        }
        Some(words)
    }

    /// A text of the kernel's kind: its length, then where it is.
    pub fn text(self, at: u64) -> Option<String> {
        let [length, place] = self.words(at)?;
        self.letters(place, usize::from(length as u16))
    }

    /// The letters of a text that takes `size` bytes.
    pub fn letters(self, at: u64, size: usize) -> Option<String> {
        let mut bytes = vec![0; size.min(64 * 1024)];
        if size > 0 && !self.read(at, &mut bytes) {
            return None;
        }
        let units: Vec<u16> = bytes
            .as_chunks()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    /// Writes over instructions; the pages are given back the protection they had.
    pub fn write_code(self, at: u64, bytes: &[u8]) -> io::Result<()> {
        let mut was = 0;
        let mut written = 0;
        // SAFETY: the memory is another program's; ours is only read, and no more of it than `bytes` has.
        unsafe {
            if VirtualProtectEx(
                self.0,
                at as *mut c_void,
                bytes.len(),
                PAGE_EXECUTE_READWRITE,
                &mut was,
            ) == 0
                || WriteProcessMemory(
                    self.0,
                    at as *mut c_void,
                    bytes.as_ptr().cast(),
                    bytes.len(),
                    &mut written,
                ) == 0
            {
                return last();
            }
            VirtualProtectEx(self.0, at as *mut c_void, bytes.len(), was, &mut was);
            FlushInstructionCache(self.0, at as *const c_void, bytes.len());
        }
        Ok(())
    }

    /// Clears the mark by which a program tells that it was started by a debugger. Windows then gives it
    /// the same heap as always.
    pub fn no_debugger_mark(self) {
        let mut basic = [0u64; 6];
        let mut got = 0;
        // SAFETY: `basic` has the 48 bytes this question answers with; one byte is written to the other
        // program, in the block the answer names.
        unsafe {
            if NtQueryInformationProcess(self.0, 0, basic.as_mut_ptr().cast(), 48, &mut got) >= 0 {
                let mut written = 0;
                WriteProcessMemory(
                    self.0,
                    (basic[1] + 2) as *mut c_void,
                    [0u8].as_ptr().cast(),
                    1,
                    &mut written,
                );
            }
        }
    }
}

/// Whether a program is one of 32 bits, which Windows runs inside one of 64.
pub fn of_32_bits(process: RawHandle) -> bool {
    const OF_32_BITS: u32 = 26;
    let mut inner = 0u64;
    let mut got = 0;
    // SAFETY: the answer is one number of 64 bits: where the inner program keeps its own things.
    let answer = unsafe {
        let into = (&raw mut inner).cast();
        NtQueryInformationProcess(process, OF_32_BITS, into, 8, &mut got)
    };
    answer < 0 || inner != 0
}

/// Puts the thread that calls this before others of the same computer: an observer must not come late
/// because somebody else has work.
pub fn first_in_line() {
    const HIGHEST: i32 = 2;
    // SAFETY: a plain call about the calling thread.
    unsafe { SetThreadPriority(GetCurrentThread(), HIGHEST) };
}

/// Where ntdll.dll is in this program, and where in it each function of `names` begins. Windows puts this
/// library at one place in all programs until the next start of the computer.
pub fn ntdll<const N: usize>(names: [&CStr; N]) -> (u64, [u64; N]) {
    // SAFETY: the library is in every program and never leaves; the names end with a zero.
    unsafe {
        let module = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        (
            module as u64,
            names.map(|name| GetProcAddress(module, name.as_ptr().cast()) as u64),
        )
    }
}

/// Lets go of a file a debug event came with, and says its name without its folder.
pub fn name_of_file(file: u64) -> Option<String> {
    if file == 0 {
        return None;
    }
    let mut name = [0u16; 1024];
    // SAFETY: the handle came with the event and is ours to close; the name fits or is not written.
    let size = unsafe {
        let size = GetFinalPathNameByHandleW(file as RawHandle, name.as_mut_ptr(), 1024, 0);
        CloseHandle(file as RawHandle);
        size as usize
    };
    (1..name.len())
        .contains(&size)
        .then(|| file_name(&name[..size]))
}

fn file_name(path: &[u16]) -> String {
    let path = String::from_utf16_lossy(path);
    path.rsplit('\\').next().unwrap_or_default().to_string()
}

/// What another process holds open under `handle`, held by this one too.
fn held(process: RawHandle, handle: u64) -> Option<OwnedHandle> {
    let mut copy = null_mut();
    // SAFETY: the copy is ours and closed by its owner.
    unsafe {
        let copied = DuplicateHandle(
            process,
            handle as RawHandle,
            GetCurrentProcess(),
            &mut copy,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        );
        (copied != 0).then(|| OwnedHandle::from_raw_handle(copy))
    }
}

/// The whole name the kernel has for what another process holds open. An end of a pipe without a name has
/// none, and the kernel says so, but it names the device all the same.
pub fn name_of_held(process: RawHandle, handle: u64) -> Option<String> {
    const NAME: u32 = 1;
    const NAMELESS: i32 = 0xc000_0039_u32 as i32;
    let held = held(process, handle)?;
    let mut room = [0u64; 1024];
    let size = size_of_val(&room) as u32;
    // SAFETY: Windows writes the size of the name, where its letters are, and the letters, all in the room.
    unsafe {
        let place = room.as_mut_ptr().cast();
        let answered = NtQueryObject(held.as_raw_handle(), NAME, place, size, null_mut());
        if (answered < 0 && answered != NAMELESS) || room[1] == 0 {
            return None;
        }
        let letters = room[1] as *const u16;
        let letters = std::slice::from_raw_parts(letters, usize::from(room[0] as u16 / 2));
        Some(String::from_utf16_lossy(letters))
    }
}

/// The name of the program a process runs, without its folder.
pub fn name_of_process(process: RawHandle) -> Option<String> {
    let mut name = [0u16; 1024];
    let mut size = 1024;
    // SAFETY: Windows writes at most `size` units.
    (unsafe { QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut size) } != 0)
        .then(|| file_name(&name[..size as usize]))
}

/// The same by the number of a process.
pub fn name_of(process: u32) -> Option<String> {
    let process = open(process, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    name_of_process(process.as_raw_handle())
}

fn open(process: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: the handle is owned as soon as it is known to be one.
    unsafe {
        let process = OpenProcess(access, 0, process);
        if process.is_null() {
            return last();
        }
        Ok(OwnedHandle::from_raw_handle(process))
    }
}

/// Ends a process on the spot.
pub fn end(process: u32) -> io::Result<()> {
    let process = open(process, PROCESS_TERMINATE)?;
    // SAFETY: the handle is open.
    if unsafe { TerminateProcess(process.as_raw_handle(), 1) } == 0 {
        return last();
    }
    Ok(())
}

/// Stops every thread of a process; it stays, and does nothing more.
pub fn freeze(process: u32) -> io::Result<()> {
    let process = open(process, PROCESS_SUSPEND_RESUME)?;
    // SAFETY: the handle is open.
    if unsafe { NtSuspendProcess(process.as_raw_handle()) } < 0 {
        return Err(io::Error::other("Windows did not stop the process"));
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ the services
/// The process that answers at a port another program holds, or a zero when Windows does not say.
/// Nothing when the program holds nothing there: it was refused.
pub fn who_answers(process: RawHandle, port: u64) -> Option<u32> {
    const SERVER_SESSION: u32 = 12;
    let port = held(process, port)?;
    let mut server = [0u32; 2];
    let mut got = 0;
    // SAFETY: the answer is two numbers.
    let answered = unsafe {
        let server = server.as_mut_ptr().cast();
        NtAlpcQueryInformation(port.as_raw_handle(), SERVER_SESSION, server, 8, &mut got)
    };
    Some(if answered >= 0 { server[1] } else { 0 })
}

/// The Windows services that run now, each with its process.
pub fn services() -> Vec<(u32, String)> {
    const ENUMERATE: u32 = 4;
    const PROGRAMS: u32 = 0x30;
    const RUNNING: u32 = 1;
    /// `ENUM_SERVICE_STATUS_PROCESSW`: two texts, then nine numbers, the process the eighth of them.
    #[repr(C)]
    struct Service {
        name: *const u16,
        display: *const u16,
        status: [u32; 9],
    }
    let mut room = vec![0u64; 32 * 1024];
    let (mut needed, mut count, mut resume) = (0, 0, 0);
    // SAFETY: the list is read only when Windows says it is whole, and no further than it says; each name
    // lies in the same room and ends with a zero.
    unsafe {
        let manager = OpenSCManagerW(null(), null(), ENUMERATE);
        if manager.is_null() {
            return Vec::new();
        }
        let whole = EnumServicesStatusExW(
            manager,
            0,
            PROGRAMS,
            RUNNING,
            room.as_mut_ptr().cast(),
            size_of_val(room.as_slice()) as u32,
            &mut needed,
            &mut count,
            &mut resume,
            null(),
        );
        CloseServiceHandle(manager);
        if whole == 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(room.as_ptr().cast::<Service>(), count as usize)
            .iter()
            .map(|service| {
                let length = (0..256)
                    .find(|&n| *service.name.add(n) == 0)
                    .unwrap_or_default();
                let name = std::slice::from_raw_parts(service.name, length);
                (service.status[7], String::from_utf16_lossy(name))
            })
            .collect()
    }
}

/// Asks the service that starts all others for nothing but an audience.
pub fn ask_service_manager() -> io::Result<()> {
    // SAFETY: the handle is closed at once.
    unsafe {
        let manager = OpenSCManagerW(null(), null(), 1);
        if manager.is_null() {
            return last();
        }
        CloseServiceHandle(manager);
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------- the job
/// The programs of one run: Windows puts everything they start among them, and ends them all when this
/// program is gone.
pub struct Job(OwnedHandle);

/// How many bytes a second the programs may send before anything is cut: more than the network carries.
/// Windows looks for the limit of a connection only while the connection is made, so there has to be one
/// from the start: a connection made without a limit would live through [`Job::choke`].
const PLENTY: u64 = 1_000_000_000;

impl Job {
    pub fn new() -> io::Result<Job> {
        const EXTENDED_LIMITS: u32 = 9;
        const END_WITH_THE_JOB: u32 = 0x2000;
        let mut limits = [0u64; 18];
        limits[2] = u64::from(END_WITH_THE_JOB);
        // SAFETY: the handle is owned as soon as it is known to be one; the limits are the 144 bytes that
        // Windows asks for, the flags in the third word.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return last();
            }
            let job = OwnedHandle::from_raw_handle(job);
            let size = size_of_val(&limits) as u32;
            let info = limits.as_ptr().cast();
            if SetInformationJobObject(job.as_raw_handle(), EXTENDED_LIMITS, info, size) == 0 {
                return last();
            }
            let job = Job(job);
            job.may_send(PLENTY)?;
            Ok(job)
        }
    }

    pub fn add(&self, process: BorrowedHandle<'_>) -> io::Result<()> {
        // SAFETY: both handles are open for as long as they are borrowed.
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) } == 0
        {
            return last();
        }
        Ok(())
    }

    /// The numbers of its processes now.
    pub fn processes(&self) -> io::Result<Vec<u32>> {
        const PROCESS_LIST: u32 = 3;
        let mut list = [0usize; 257];
        let mut got = 0;
        // SAFETY: Windows writes at most as much as the list has: two short numbers, then the processes.
        let asked = unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                PROCESS_LIST,
                list.as_mut_ptr().cast(),
                size_of_val(&list) as u32,
                &mut got,
            )
        };
        if asked == 0 {
            return last();
        }
        let processes = list[1..].iter().take(list[0] >> 32);
        Ok(processes.map(|&process| process as u32).collect())
    }

    /// Takes the network away from the programs while they live: one byte a second is left to them.
    pub fn choke(&self) -> io::Result<()> {
        self.may_send(1)
    }

    fn may_send(&self, bytes_a_second: u64) -> io::Result<()> {
        const NETWORK_RATE: u32 = 32;
        const ENABLE_AND_MAX_BANDWIDTH: u64 = 3;
        let rate = [bytes_a_second, ENABLE_AND_MAX_BANDWIDTH];
        let info = rate.as_ptr().cast();
        // SAFETY: the 16 bytes Windows asks for.
        if unsafe { SetInformationJobObject(self.0.as_raw_handle(), NETWORK_RATE, info, 16) } == 0 {
            return last();
        }
        Ok(())
    }

    /// Ends all of its processes.
    pub fn end(&self) {
        // SAFETY: the job is ours.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }
}

// -------------------------------------------------------------------------------- the tables of Windows
/// One row of the tables in which Windows keeps every connection of every program.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Row {
    pub process: u32,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A connection, being made or made, and where to.
    Connection(std::net::SocketAddr),
    /// An open port that waits for others to connect; `true` when only this computer can.
    Ear(bool),
    /// A socket for datagrams, by its own port: the tables do not say where it sends them.
    Datagrams(u16),
}

pub struct Tables {
    /// Room for them, kept between two looks.
    room: Vec<u32>,
    /// How many times Windows did not give one.
    pub refused: u64,
}

impl Tables {
    pub fn new() -> Tables {
        Tables {
            room: vec![0; 64 * 1024],
            refused: 0,
        }
    }

    fn ask(&mut self, tcp: bool, family: u32) -> &[u32] {
        const ALL_TCP_WITH_PROCESS: u32 = 5;
        const UDP_WITH_PROCESS: u32 = 1;
        for _ in 0..4 {
            let mut size = size_of_val(self.room.as_slice()) as u32;
            let table = self.room.as_mut_ptr().cast();
            // SAFETY: Windows writes at most `size` bytes, and says how many it needs when that is less.
            let answer = unsafe {
                if tcp {
                    GetExtendedTcpTable(table, &mut size, 0, family, ALL_TCP_WITH_PROCESS, 0)
                } else {
                    GetExtendedUdpTable(table, &mut size, 0, family, UDP_WITH_PROCESS, 0)
                }
            };
            if answer == 0 {
                return &self.room;
            }
            self.room.resize(size as usize / 2 + 1024, 0);
        }
        self.refused += 1;
        &[0]
    }

    /// Every row that belongs to one of `processes`.
    pub fn of(&mut self, processes: &[u32]) -> Vec<Row> {
        use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
        const V4: u32 = 2;
        const V6: u32 = 23;
        const LISTENS: u32 = 2;
        const FREED: u32 = 12;
        let port = |word: u32| (word as u16).swap_bytes();
        let v4 = |word: u32| Ipv4Addr::from(word.to_le_bytes());
        let v6 = |words: &[u32]| {
            let mut bytes = [0; 16];
            for (four, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
                *four = word.to_le_bytes();
            }
            Ipv6Addr::from(bytes)
        };
        let mut rows = Vec::new();
        let mut add = |process: u32, kind: Kind| {
            // A socket that has a port of its own and nobody at the other end yet is no connection.
            let nowhere = matches!(kind, Kind::Connection(to) if to.port() == 0);
            if processes.contains(&process) && !nowhere {
                rows.push(Row { process, kind });
            }
        };
        let table = self.ask(true, V4);
        for row in table[1..].as_chunks::<6>().0.iter().take(table[0] as usize) {
            // state, own address, own port, their address, their port, process
            match row[0] {
                FREED => {}
                LISTENS => add(row[5], Kind::Ear(v4(row[1]).is_loopback())),
                _ => add(
                    row[5],
                    Kind::Connection(SocketAddr::new(v4(row[3]).into(), port(row[4]))),
                ),
            }
        }
        let table = self.ask(true, V6);
        for row in table[1..]
            .as_chunks::<14>()
            .0
            .iter()
            .take(table[0] as usize)
        {
            // own address (4), scope, own port, their address (4), scope, their port, state, process
            match row[12] {
                FREED => {}
                LISTENS => add(row[13], Kind::Ear(v6(&row[..4]).is_loopback())),
                _ => add(
                    row[13],
                    Kind::Connection(SocketAddr::new(
                        v6(&row[6..10]).to_canonical(),
                        port(row[11]),
                    )),
                ),
            }
        }
        let table = self.ask(false, V4);
        for row in table[1..].as_chunks::<3>().0.iter().take(table[0] as usize) {
            // own address, own port, process
            add(row[2], Kind::Datagrams(port(row[1])));
        }
        let table = self.ask(false, V6);
        for row in table[1..].as_chunks::<7>().0.iter().take(table[0] as usize) {
            // own address (4), scope, own port, process
            add(row[6], Kind::Datagrams(port(row[5])));
        }
        rows
    }
}

// ------------------------------------------------------------------------------- the names Windows knows
/// Whether anybody on this computer has asked Windows for the address of `name` a short while ago. The
/// question goes to the memory of Windows only, never to the network. Nothing when it did not answer.
pub fn knows_name(name: &str) -> Option<bool> {
    const ONLY_FROM_MEMORY: u32 = 0x10;
    // Microsoft does not describe this bit. Without it the memory of `getaddrinfo` is not seen; whether it
    // still means that is found out by the baits of every run.
    const ALSO_OF_GETADDRINFO: u32 = 0x8000;
    const NOT_THERE: i32 = 9701;
    let name = wide(name);
    let mut known = false;
    for options in [ONLY_FROM_MEMORY, ONLY_FROM_MEMORY | ALSO_OF_GETADDRINFO] {
        for kind in [1u16, 28] {
            let mut records = null_mut();
            // SAFETY: the records, when there are any, are given back at once.
            let answer = unsafe {
                let answer = DnsQuery_W(
                    name.as_ptr(),
                    kind,
                    options,
                    null_mut(),
                    &mut records,
                    null_mut(),
                );
                if !records.is_null() {
                    DnsFree(records, 1);
                }
                answer
            };
            match answer {
                0 | 9003 | 9501 => known = true,
                NOT_THERE => {}
                _ => return None,
            }
        }
    }
    Some(known)
}

// --------------------------------------------------------------------------------------------- odds, ends
/// This moment in UTC, to the second.
pub fn now() -> String {
    let mut now = [0; 8];
    // SAFETY: eight short numbers, as Windows fills them.
    unsafe { GetSystemTime(&mut now) };
    let [year, month, _, day, hour, minute, second, _] = now;
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// How long all processors together have stood idle, and how long they have been there at all.
pub fn processors() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (0, 0, 0);
    // SAFETY: three numbers of 64 bits, each as Windows writes a time.
    unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    // The time of the kernel has the idle time in it.
    (idle, kernel + user)
}

/// Which Windows this is: `10.0.26300`.
pub fn version() -> String {
    let mut version = [0u32; 69];
    version[0] = size_of_val(&version) as u32;
    // SAFETY: the 276 bytes Windows asks for, their number in the first word.
    unsafe { RtlGetVersion(&mut version) };
    format!("{}.{}.{}", version[1], version[2], version[3])
}

/// Whether this program runs with the rights of an administrator.
pub fn administrator() -> bool {
    // SAFETY: a plain question.
    unsafe { IsUserAnAdmin() != 0 }
}

/// The SHA-256 of `data`, worked out by Windows.
pub fn sha256(data: &[u8]) -> Option<String> {
    const SHA256: usize = 0x41;
    let size = u32::try_from(data.len()).ok()?;
    let mut hash = [0u8; 32];
    // SAFETY: the number stands for the algorithm and needs no closing; the sizes are those of the two
    // pieces of memory.
    let done = unsafe {
        let (hash, none) = (hash.as_mut_ptr(), null());
        BCryptHash(
            SHA256 as *mut c_void,
            none,
            0,
            data.as_ptr(),
            size,
            hash,
            32,
        )
    };
    (done >= 0).then(|| hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The letters of the drives that are folders of other computers.
pub fn remote_drives() -> Vec<char> {
    const REMOTE: u32 = 4;
    ('A'..='Z')
        // SAFETY: the text ends with a zero.
        .filter(|letter| unsafe { GetDriveTypeW(wide(format!("{letter}:\\")).as_ptr()) } == REMOTE)
        .collect()
}

/// Asks whether there is a file of this name, without opening it.
pub fn exists(file: &str) -> io::Result<()> {
    const NOBODY_KNOWS: u32 = u32::MAX;
    // SAFETY: the text ends with a zero.
    if unsafe { GetFileAttributesW(wide(file).as_ptr()) } == NOBODY_KNOWS {
        return last();
    }
    Ok(())
}

/// Sends one ping and waits for its echo.
pub fn ping(to: std::net::Ipv4Addr, ms: u32) -> io::Result<()> {
    let mut reply = [0u64; 32];
    let word = [0x6c, 0x75, 0x6e, 0x6b, 0x6fu8];
    // SAFETY: the reply has more room than one echo of five bytes takes; the handle is closed at once.
    unsafe {
        let icmp = IcmpCreateFile();
        if icmp.is_null() || icmp as isize == -1 {
            return last();
        }
        let echoes = IcmpSendEcho(
            icmp,
            u32::from_le_bytes(to.octets()),
            word.as_ptr().cast(),
            word.len() as u16,
            null(),
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            ms,
        );
        let error = io::Error::last_os_error();
        IcmpCloseHandle(icmp);
        if echoes == 0 {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_the_one_everybody_gets() {
        assert_eq!(
            sha256(b"abc").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn the_moment_and_the_windows_are_said_as_people_read_them() {
        let now = now();
        assert!(
            now.starts_with("20") && now.len() == 20 && now.ends_with('Z'),
            "{now}"
        );
        assert_eq!(version().split('.').count(), 3, "{}", version());
    }
}
