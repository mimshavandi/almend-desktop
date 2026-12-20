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

use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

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
}

impl Job {
    /// A new job limited to `limit` bytes of committed memory, with process `pid` in it. What
    /// `pid` starts afterwards joins the job too.
    #[allow(unsafe_code)]
    pub(crate) fn around(pid: u32, limit: u64) -> io::Result<Job> {
        // SAFETY: both arguments are null (no security attributes, no name); the call returns
        // a new handle or null, and null is checked before use.
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // From here the handle is closed by `Drop`, on every path out.
        let job = Job {
            handle: raw as usize,
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY;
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
        // SAFETY: the process handle returned is checked for null, used for the one assign
        // call below and closed right after; `job.raw()` is the open job handle.
        let assigned = unsafe {
            let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if process.is_null() {
                Err(io::Error::last_os_error())
            } else {
                let done = AssignProcessToJobObject(job.raw(), process);
                let err = io::Error::last_os_error();
                CloseHandle(process);
                if done == 0 { Err(err) } else { Ok(()) }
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
        // SAFETY: `self.handle` is a job handle this value owns and closes only here.
        unsafe {
            CloseHandle(self.raw());
        }
    }
}
