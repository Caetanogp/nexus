//! A Windows Job Object that holds one agent run's process tree.
//!
//! Every process an agent starts joins its job, whatever it does to leave the agent's console or window. The job is
//! made with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: when its last handle closes, Windows ends every process still in it.
//! This process holds that handle. So a stop ([`Job::end`]), a dropped [`Job`], and this process's own end, a crash
//! included, all end the run's tree. Unlike `taskkill /T`, the job never reaches a process outside it, even when a pid
//! was reused.

#![allow(unsafe_code)]

use std::io;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

/// The exit code each process in a job gets when [`Job::end`] ends it.
const ENDED: u32 = 1;

/// One run's Job Object. Dropping it ends every process still in it.
#[derive(Debug)]
pub struct Job(HANDLE);

// A job handle is a kernel handle: any thread may use it or close it.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    /// A new, unnamed job that ends its processes when its last handle closes.
    pub fn new() -> io::Result<Job> {
        // SAFETY: no security attributes and no name are valid arguments.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Job(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(std::mem::size_of_val(&limits)).map_err(io::Error::other)?;
        // SAFETY: `limits` is the struct this information class names, and `size` is its size.
        let set = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Puts the process `pid` in this job. Processes it starts from then on join the job too.
    pub fn assign(&self, pid: u32) -> io::Result<()> {
        // SAFETY: OpenProcess takes any pid and returns null when it cannot open it.
        let process = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both handles are open, and the process handle is closed once, here.
        let assigned = unsafe { AssignProcessToJobObject(self.0, process) };
        let error = (assigned == 0).then(io::Error::last_os_error);
        // SAFETY: `process` is open and owned here.
        unsafe { CloseHandle(process) };
        error.map_or(Ok(()), Err)
    }

    /// Ends every process in this job now.
    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the job handle is open for as long as `self` lives.
        if unsafe { TerminateJobObject(self.0, ENDED) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is open and owned by this job; closing the last one ends what is left in it.
        unsafe { CloseHandle(self.0) };
    }
}
