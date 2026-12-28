//! A Windows Job Object that holds a local MCP server's whole process tree under a memory
//! limit (ADR-0021 Amendment C, #1243).
//!
//! This is the only `unsafe` in dn-sandbox's library (owner's decision, 2026-12-20):
//! `crates/xtask-unsafe` allows exactly this file, doc comments aside, and nothing else in
//! the crate beyond the launcher's two functions. Each `unsafe` block is one Win32 call (or
//! two that belong together) with its reasons written next to it.
//!
//! The job gets `JOB_OBJECT_LIMIT_JOB_MEMORY`: the committed memory of every process in it
//! together can't pass the limit, whoever started the process and however it got there. The
//! watch in `lib.rs` still measures the working set of the job's processes once a second and
//! stops them with a message; the job's limit is the second line.
//!
//! The job is also tied to an I/O completion port, so the OS itself says when a process hit
//! the job's memory limit (`JOB_OBJECT_MSG_JOB_MEMORY_LIMIT`, `JOB_OBJECT_MSG_PROCESS_MEMORY_LIMIT`).
//! A program that fails when the OS refuses its allocation ends without saying why; this message
//! is how the watch knows it was the limit.

use std::cell::Cell;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::IO::{
    CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_ASSOCIATE_COMPLETION_PORT,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectAssociateCompletionPortInformation,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE,
};

/// `JOB_OBJECT_MSG_PROCESS_MEMORY_LIMIT` and `JOB_OBJECT_MSG_JOB_MEMORY_LIMIT` from winnt.h
/// (windows-sys doesn't define them): a process, or the job as a whole, passed its memory limit.
const MSG_PROCESS_MEMORY_LIMIT: u32 = 9;
const MSG_JOB_MEMORY_LIMIT: u32 = 10;

/// The most processes one listing returns; a job with more is not measurable.
const LISTED: usize = 1024;

/// `JOBOBJECT_BASIC_PROCESS_ID_LIST` with room for [`LISTED`] ids.
#[repr(C)]
struct IdList {
    assigned: u32,
    listed: u32,
    ids: [usize; LISTED],
}

/// A job holding a server's process tree. The handle is closed when this is dropped.
pub(crate) struct Job {
    handle: usize,
    /// The completion port the OS reports the job's events on.
    port: usize,
    /// A memory-limit message was seen on the port.
    limit_hit: Cell<bool>,
}

impl Job {
    /// A new job limited to `limit` bytes of committed memory, with process `pid` in it, if
    /// that process started at `started` (seconds since 1970, to within two seconds): an id
    /// that now belongs to another program is refused. What `pid` starts afterwards joins the
    /// job too, and everything in it ends when the job's handle is closed.
    #[allow(unsafe_code)]
    pub(crate) fn around(pid: u32, limit: u64, started: u64) -> io::Result<Job> {
        // SAFETY: both arguments are null (no security attributes, no name); the call returns
        // a new handle or null, and null is checked before use.
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: an invalid file handle with no existing port asks for a new port; the call
        // returns the port's handle or null, and null is checked before use.
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1) };
        if port.is_null() {
            // SAFETY: `raw` is the job handle just made, closed only here.
            unsafe { CloseHandle(raw) };
            return Err(io::Error::last_os_error());
        }
        // From here both handles are closed by `Drop`, on every path out.
        let job = Job {
            handle: raw as usize,
            port: port as usize,
            limit_hit: Cell::new(false),
        };
        let association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
            CompletionKey: null_mut(),
            CompletionPort: job.port as HANDLE,
        };
        // SAFETY: `job.handle` is the open job handle; `association` is an initialised
        // struct of exactly the size passed, and it's the struct this information class takes.
        // It is set before any process is in the job, so no event is missed.
        let tied = unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectAssociateCompletionPortInformation,
                (&raw const association).cast(),
                size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
            )
        };
        if tied == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        info.JobMemoryLimit = usize::try_from(limit).unwrap_or(usize::MAX);
        // SAFETY: `job.handle` is the open job handle; `info` is an initialised struct of
        // exactly the size passed, and it's the struct this information class takes.
        let ok = unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the process handle returned is checked for null, used for the two calls
        // below (`times` is a writable FILETIME of the size the call takes, and the other
        // three out-pointers are FILETIMEs too) and closed right after; `job.raw()` is the
        // open job handle.
        let assigned = unsafe {
            let process = OpenProcess(
                PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            );
            if process.is_null() {
                Err(io::Error::last_os_error())
            } else {
                let mut created = FILETIME::default();
                let (mut exited, mut kernel, mut user) = (
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                );
                let timed =
                    GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
                let result = if timed == 0 {
                    Err(io::Error::last_os_error())
                } else {
                    // 100 ns ticks since 1601 to seconds since 1970.
                    let ticks = (u64::from(created.dwHighDateTime) << 32)
                        | u64::from(created.dwLowDateTime);
                    let began = (ticks / 10_000_000).saturating_sub(11_644_473_600);
                    if began.abs_diff(started) > 2 {
                        Err(io::Error::other("the id now belongs to another program"))
                    } else if AssignProcessToJobObject(job.raw(), process) == 0 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                };
                CloseHandle(process);
                result
            }
        };
        assigned.map(|()| job)
    }

    /// The ids of the processes in the job now. More than [`LISTED`] is an error, never a
    /// short list.
    #[allow(unsafe_code)]
    pub(crate) fn pids(&self) -> io::Result<Vec<u32>> {
        let mut list = IdList {
            assigned: 0,
            listed: 0,
            ids: [0; LISTED],
        };
        // SAFETY: `self.raw()` is the open job handle; `list` is an initialised, writable
        // struct laid out as JOBOBJECT_BASIC_PROCESS_ID_LIST with room for `LISTED` ids, of
        // exactly the size passed; the length pointer may be null.
        let ok = unsafe {
            QueryInformationJobObject(
                self.raw(),
                JobObjectBasicProcessIdList,
                (&raw mut list).cast(),
                size_of::<IdList>() as u32,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if list.assigned > list.listed {
            return Err(io::Error::other(
                "the job holds more processes than can be listed",
            ));
        }
        Ok(list.ids[..list.listed as usize]
            .iter()
            .map(|id| *id as u32)
            .collect())
    }

    /// The most committed memory the job has held, in bytes.
    #[cfg(test)]
    #[allow(unsafe_code)]
    pub(crate) fn peak(&self) -> io::Result<u64> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: `self.raw()` is the open job handle; `info` is an initialised, writable
        // struct of exactly the size passed, and it's the struct this information class
        // fills; the length pointer may be null.
        let ok = unsafe {
            QueryInformationJobObject(
                self.raw(),
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.PeakJobMemoryUsed as u64)
    }

    /// Whether the OS has said a process hit the job's memory limit: reads what is waiting on
    /// the port, and remembers it, so the answer stays true once seen.
    #[allow(unsafe_code)]
    pub(crate) fn limit_hit(&self) -> io::Result<bool> {
        loop {
            let (mut message, mut key, mut overlapped): (u32, usize, *mut OVERLAPPED) =
                (0, 0, null_mut());
            // SAFETY: `self.port` is the open completion port; the three out-pointers are
            // writable locals of the types the call takes; a zero wait never blocks.
            let got = unsafe {
                GetQueuedCompletionStatus(
                    self.port as HANDLE,
                    &mut message,
                    &mut key,
                    &mut overlapped,
                    0,
                )
            };
            if got == 0 {
                let error = io::Error::last_os_error();
                // Nothing waiting is a timeout; anything else is the port failing, which is
                // said, never taken for "no news".
                return if error.raw_os_error() == Some(WAIT_TIMEOUT as i32) {
                    Ok(self.limit_hit.get())
                } else {
                    Err(error)
                };
            }
            if message == MSG_JOB_MEMORY_LIMIT || message == MSG_PROCESS_MEMORY_LIMIT {
                self.limit_hit.set(true);
            }
        }
    }

    /// Ends every process in the job.
    #[allow(unsafe_code)]
    pub(crate) fn terminate(&self) {
        // SAFETY: `self.raw()` is the open job handle; the exit code is any number. A failure
        // leaves the processes to the caller's other way of stopping them.
        unsafe {
            TerminateJobObject(self.raw(), 1);
        }
    }

    fn raw(&self) -> HANDLE {
        self.handle as HANDLE
    }
}

impl Drop for Job {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: `self.handle` and `self.port` are handles this value owns and closes only
        // here.
        unsafe {
            CloseHandle(self.raw());
            CloseHandle(self.port as HANDLE);
        }
    }
}
