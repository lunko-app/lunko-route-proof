//! A program in a container of Windows (an AppContainer) that was given no right at all. Windows itself then
//! refuses it every connection, every lookup of a name, this very computer included, every file of the
//! person's and the start of any other program. What it still has are the pipes it was born with.
//!
//! No administrator is needed. The container has a name and an empty folder of its own while the program
//! runs; both are removed when it ends.
//!
//! The declarations below are the few functions of Windows this takes, written out by hand: no library is
//! added for them. On other systems this library is empty.
#![cfg(windows)]

use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Duration;

/// How many times a start is tried, and the pause between two.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_millis(100);

#[repr(C)]
struct SecurityCapabilities {
    sid: *mut c_void,
    capabilities: *const c_void,
    count: u32,
    reserved: u32,
}

#[repr(C)]
struct StartupInfo {
    size: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_chars: u32,
    y_chars: u32,
    fill: u32,
    flags: u32,
    show: u16,
    reserved_size: u16,
    reserved_bytes: *mut u8,
    input: RawHandle,
    output: RawHandle,
    errors: RawHandle,
    attributes: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    process: RawHandle,
    thread: RawHandle,
    process_id: u32,
    thread_id: u32,
}

#[repr(C)]
#[derive(Default)]
struct JobLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
    io_counters: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn InitializeProcThreadAttributeList(
        list: *mut c_void,
        count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        returned: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(
        application: *const u16,
        line: *mut u16,
        process_attributes: *const c_void,
        thread_attributes: *const c_void,
        inherit: i32,
        flags: u32,
        environment: *const c_void,
        folder: *const u16,
        startup: *const StartupInfo,
        made: *mut ProcessInformation,
    ) -> i32;
    fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> RawHandle;
    fn SetInformationJobObject(job: RawHandle, class: u32, info: *const c_void, size: u32) -> i32;
    fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
    fn ResumeThread(thread: RawHandle) -> u32;
    fn TerminateProcess(process: RawHandle, code: u32) -> i32;
    fn WaitForSingleObject(handle: RawHandle, ms: u32) -> u32;
    fn GetExitCodeProcess(process: RawHandle, code: *mut u32) -> i32;
    fn GetCurrentProcess() -> RawHandle;
}

#[link(name = "userenv")]
extern "system" {
    fn CreateAppContainerProfile(
        name: *const u16,
        display: *const u16,
        description: *const u16,
        capabilities: *const c_void,
        count: u32,
        sid: *mut *mut c_void,
    ) -> i32;
    fn DeriveAppContainerSidFromAppContainerName(name: *const u16, sid: *mut *mut c_void) -> i32;
    fn DeleteAppContainerProfile(name: *const u16) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn FreeSid(sid: *mut c_void) -> *mut c_void;
    fn OpenProcessToken(process: RawHandle, access: u32, token: *mut RawHandle) -> i32;
    fn GetTokenInformation(
        token: RawHandle,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
}

const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_SUSPENDED: u32 = 0x0000_0004;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const HANDLE_FLAG_INHERIT: u32 = 1;
const ATTRIBUTE_SECURITY_CAPABILITIES: usize = 0x0002_0009;
const ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
const ATTRIBUTE_CHILD_PROCESS_POLICY: usize = 0x0002_000E;
const CHILD_PROCESS_RESTRICTED: u32 = 1;
const JOB_EXTENDED_LIMITS: u32 = 9;
const JOB_KILL_ON_CLOSE: u32 = 0x2000;
const TOKEN_QUERY: u32 = 8;
const TOKEN_CAPABILITIES: u32 = 30;
const TOKEN_IS_APP_CONTAINER: u32 = 29;

/// What Windows says about a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Here {
    pub container: bool,
    /// How many rights the container was given; none is what [`Sealed::start`] asks for.
    pub rights: u32,
}

/// What Windows says about this very process, not our own memory of how it was started.
pub fn here() -> io::Result<Here> {
    // SAFETY: the handle that stands for this process needs no closing and is open as long as we are.
    of(unsafe { BorrowedHandle::borrow_raw(GetCurrentProcess()) })
}

/// What Windows says about another process.
pub fn of(process: BorrowedHandle<'_>) -> io::Result<Here> {
    // SAFETY: the token is closed by its owner; both answers are read from a buffer large enough and
    // aligned for them, and only after Windows says it wrote them.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut words = [0u64; 512];
        let size = size_of_val(&words) as u32;
        let mut first = |class: u32| {
            let mut got = 0;
            let info = words.as_mut_ptr().cast::<c_void>();
            if GetTokenInformation(token.as_raw_handle(), class, info, size, &mut got) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(info.cast::<u32>().read())
        };
        Ok(Here {
            container: first(TOKEN_IS_APP_CONTAINER)? != 0,
            rights: first(TOKEN_CAPABILITIES)?,
        })
    }
}

/// A job of its own: whatever way this program ends, everything put into it ends with it.
pub struct Together(OwnedHandle);

impl Together {
    pub fn new() -> io::Result<Together> {
        // SAFETY: plain calls; the handle is owned as soon as it is known to be one.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = OwnedHandle::from_raw_handle(job);
            let limits = JobLimits {
                flags: JOB_KILL_ON_CLOSE,
                ..JobLimits::default()
            };
            let size = size_of::<JobLimits>() as u32;
            let info = (&raw const limits).cast();
            if SetInformationJobObject(job.as_raw_handle(), JOB_EXTENDED_LIMITS, info, size) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Together(job))
        }
    }

    pub fn add(&self, process: BorrowedHandle<'_>) -> io::Result<()> {
        // SAFETY: both handles are open for as long as they are borrowed.
        let added =
            unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) };
        if added == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// The container itself, for as long as the program inside it runs.
struct Container {
    name: Vec<u16>,
    sid: *mut c_void,
}

impl Container {
    fn new(name: &str) -> io::Result<Container> {
        let name = wide(OsStr::new(name));
        let mut sid = null_mut();
        // SAFETY: the texts end with a zero; the identifier is freed once, when the container is dropped.
        let made = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        // Left by a run that was cut short, or in use by another one: the same container.
        let made = if made < 0 {
            // SAFETY: as above.
            unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) }
        } else {
            made
        };
        if made < 0 || sid.is_null() {
            return Err(io::Error::from_raw_os_error(made & 0xffff));
        }
        Ok(Container { name, sid })
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: the identifier was given to us by Windows and is freed here only.
        unsafe {
            FreeSid(self.sid);
            DeleteAppContainerProfile(self.name.as_ptr());
        }
    }
}

/// A program that runs in the container.
pub struct Sealed {
    process: OwnedHandle,
    _container: Container,
}

impl Sealed {
    /// Starts `program` with `line` in a container without any right. It gets the three streams, the
    /// handles of `pass` and nothing else that is open here; it belongs to `together`. The container is
    /// called `name`: two programs at once may share it, it holds nothing.
    pub fn start(
        name: &str,
        program: &Path,
        line: &[OsString],
        streams: [BorrowedHandle<'_>; 3],
        pass: &[BorrowedHandle<'_>],
        together: &Together,
    ) -> io::Result<Sealed> {
        // Another run that ends at this very moment may take the container away before it is used.
        let mut tries = 0;
        loop {
            tries += 1;
            match Sealed::start_once(name, program, line, streams, pass, together) {
                Err(_) if tries < TRIES => std::thread::sleep(PAUSE),
                done => return done,
            }
        }
    }

    fn start_once(
        name: &str,
        program: &Path,
        line: &[OsString],
        streams: [BorrowedHandle<'_>; 3],
        pass: &[BorrowedHandle<'_>],
        together: &Together,
    ) -> io::Result<Sealed> {
        let container = Container::new(name)?;
        let mut handles: Vec<RawHandle> = Vec::new();
        for handle in streams.iter().chain(pass) {
            let handle = handle.as_raw_handle();
            // The list may not name a handle twice.
            if !handles.contains(&handle) {
                handles.push(handle);
            }
        }
        for &handle in &handles {
            // SAFETY: the handle is borrowed, so it is open.
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let rights = SecurityCapabilities {
            sid: container.sid,
            capabilities: null(),
            count: 0,
            reserved: 0,
        };
        let alone = CHILD_PROCESS_RESTRICTED;
        let mut attributes = Attributes::new(3)?;
        attributes.set(
            ATTRIBUTE_SECURITY_CAPABILITIES,
            (&raw const rights).cast(),
            size_of::<SecurityCapabilities>(),
        )?;
        attributes.set(
            ATTRIBUTE_HANDLE_LIST,
            handles.as_ptr().cast(),
            size_of_val(handles.as_slice()),
        )?;
        attributes.set(
            ATTRIBUTE_CHILD_PROCESS_POLICY,
            (&raw const alone).cast(),
            size_of::<u32>(),
        )?;
        let startup = StartupInfo {
            size: size_of::<StartupInfo>() as u32,
            reserved: null_mut(),
            desktop: null_mut(),
            title: null_mut(),
            x: 0,
            y: 0,
            x_size: 0,
            y_size: 0,
            x_chars: 0,
            y_chars: 0,
            fill: 0,
            flags: STARTF_USESTDHANDLES,
            show: 0,
            reserved_size: 0,
            reserved_bytes: null_mut(),
            input: streams[0].as_raw_handle(),
            output: streams[1].as_raw_handle(),
            errors: streams[2].as_raw_handle(),
            attributes: attributes.list(),
        };
        let application = wide(program.as_os_str());
        let mut line = command_line(program.as_os_str(), line);
        let environment = environment();
        let mut made = ProcessInformation {
            process: null_mut(),
            thread: null_mut(),
            process_id: 0,
            thread_id: 0,
        };
        // SAFETY: every text ends with a zero, the environment with two; the attributes and what they
        // point at live until the call returns.
        let started = unsafe {
            CreateProcessW(
                application.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_UNICODE_ENVIRONMENT
                    | DETACHED_PROCESS
                    | CREATE_SUSPENDED,
                environment.as_ptr().cast(),
                null(),
                &startup,
                &mut made,
            )
        };
        if started == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both handles were given to us just now and are owned from here on.
        let (process, thread) = unsafe {
            (
                OwnedHandle::from_raw_handle(made.process),
                OwnedHandle::from_raw_handle(made.thread),
            )
        };
        let sealed = Sealed {
            process,
            _container: container,
        };
        // It has not run a single instruction yet: first it is tied to this program, then it is let go.
        if let Err(error) = together.add(borrow(&sealed.process)) {
            // SAFETY: the process is ours.
            unsafe { TerminateProcess(sealed.process.as_raw_handle(), 1) };
            return Err(error);
        }
        // SAFETY: the thread is ours.
        unsafe { ResumeThread(thread.as_raw_handle()) };
        Ok(sealed)
    }

    /// Waits for its end; the code it ended with.
    pub fn wait(self) -> io::Result<u32> {
        let mut code = 0;
        // SAFETY: the process handle is owned.
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), u32::MAX);
            if GetExitCodeProcess(self.process.as_raw_handle(), &mut code) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(code)
    }
}

fn borrow(handle: &OwnedHandle) -> BorrowedHandle<'_> {
    use std::os::windows::io::AsHandle;
    handle.as_handle()
}

/// The list of attributes a process is started with.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> io::Result<Attributes> {
        let mut size = 0;
        // SAFETY: the first call only says how much room is needed; the second gets that much.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
            let mut room = Attributes(vec![0; size.div_ceil(size_of::<usize>())]);
            if InitializeProcThreadAttributeList(room.list(), count, 0, &mut size) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(room)
        }
    }

    fn list(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }

    /// `value` has to live for as long as the list is used: the list keeps only where it is.
    fn set(&mut self, attribute: usize, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: the list was made for as many attributes as are set.
        let set = unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute,
                value,
                size,
                null_mut(),
                null_mut(),
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was made by `new` and is let go once.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// What the program inside knows of the environment: where Windows is, and the three folders Windows itself
/// insists on, which it turns into the container's own empty ones.
fn environment() -> Vec<u16> {
    let mut block = Vec::new();
    for name in ["APPDATA", "LOCALAPPDATA", "SYSTEMROOT", "USERPROFILE"] {
        if let Some(value) = std::env::var_os(name) {
            block.extend(name.encode_utf16());
            block.push(u16::from(b'='));
            block.extend(value.encode_wide());
            block.push(0);
        }
    }
    block.push(0);
    block
}

/// The command line as Windows programs take it apart again: every part in quotes, a quote and the
/// backslashes before it doubled up.
fn command_line(program: &OsStr, parts: &[OsString]) -> Vec<u16> {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let mut line = vec![QUOTE];
    line.extend(program.encode_wide());
    line.push(QUOTE);
    for part in parts {
        line.push(u16::from(b' '));
        line.push(QUOTE);
        let mut backslashes = 0;
        for unit in part.encode_wide() {
            if unit == BACKSLASH {
                backslashes += 1;
            } else {
                if unit == QUOTE {
                    line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
                }
                backslashes = 0;
            }
            line.push(unit);
        }
        line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
        line.push(QUOTE);
    }
    line.push(0);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_test_is_not_in_a_container_and_windows_says_so() {
        assert_eq!(
            here().expect("Windows answers"),
            Here {
                container: false,
                rights: 0
            }
        );
    }

    #[test]
    fn a_command_line_is_taken_apart_into_the_same_parts() {
        let line = command_line(
            OsStr::new(r"\a b\x.exe"),
            &[
                "plain".into(),
                "two words".into(),
                r#"a"b"#.into(),
                r"end\".into(),
                "".into(),
            ],
        );
        assert_eq!(
            String::from_utf16_lossy(&line),
            "\"\\a b\\x.exe\" \"plain\" \"two words\" \"a\\\"b\" \"end\\\\\" \"\"\0"
        );
    }

    #[test]
    fn the_environment_inside_is_four_names_at_most_and_ends_with_two_zeros() {
        let block = environment();
        assert!(block.ends_with(&[0, 0]));
        let text = String::from_utf16_lossy(&block);
        let names: Vec<&str> = text
            .split('\0')
            .filter_map(|entry| entry.split_once('=').map(|(name, _)| name))
            .collect();
        assert!(names.len() <= 4);
        assert!(names.contains(&"SYSTEMROOT"));
        assert!(!text.to_ascii_uppercase().contains("PROXY"));
    }
}
