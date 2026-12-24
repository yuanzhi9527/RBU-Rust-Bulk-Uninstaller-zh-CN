//! RAII wrapper around a Windows Job Object.
//!
//! The job is created with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so a dropped
//! queue cannot leave an uninstaller tree running. Children spawned by a
//! bootstrapper remain in the job, so waiting for the active process count to
//! reach zero waits for the whole tree.
//!
//! The wait itself blocks on an I/O completion port associated with the job
//! instead of polling `QueryInformationJobObject` every 25 ms.

use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectAssociateCompletionPortInformation,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::SystemServices::JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO;
use windows::Win32::System::IO::{CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED};

use crate::error::Win32Error;

/// `HRESULT_FROM_WIN32(WAIT_TIMEOUT)` (258). `GetQueuedCompletionStatus`
/// reports an expired wait as `FALSE` with this last error, not as a packet.
const WAIT_TIMEOUT_HRESULT: u32 = 0x8007_0102;

/// Owned completion port used only to receive job notifications.
struct CompletionPort(HANDLE);

impl CompletionPort {
    fn new() -> Result<Self, Win32Error> {
        // SAFETY: `INVALID_HANDLE_VALUE` asks the API to create a fresh
        // completion port, and the returned handle is owned by this wrapper.
        let handle = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, None, 0, 1)? };
        Ok(Self(handle))
    }
}

impl Drop for CompletionPort {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this wrapper and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Owned Job Object handle.
pub(crate) struct Win32Job {
    handle: HANDLE,
    port: CompletionPort,
}

impl Win32Job {
    pub(crate) fn create() -> Result<Self, Win32Error> {
        // SAFETY: no security attributes are supplied and the name is null;
        // the returned handle is owned by the wrapper.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null())? };
        let job = Self {
            handle,
            port: CompletionPort::new()?,
        };

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` is a valid, fully initialized structure and the
        // length matches its size.
        unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
        }

        let mut association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
            CompletionKey: std::ptr::null_mut(),
            CompletionPort: job.port.0,
        };
        // SAFETY: `association` is a valid structure of the stated size and
        // the completion port outlives the job because both are owned here.
        unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectAssociateCompletionPortInformation,
                &mut association as *mut _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
            )?;
        }
        Ok(job)
    }

    pub(crate) fn assign(&self, process: HANDLE) -> Result<(), Win32Error> {
        // SAFETY: both handles are valid for the duration of the call.
        unsafe { AssignProcessToJobObject(self.handle, process)? };
        Ok(())
    }

    pub(crate) fn active_processes(&self) -> Result<u32, Win32Error> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: `info` is valid for writes of the stated size.
        unsafe {
            QueryInformationJobObject(
                Some(self.handle),
                JobObjectBasicAccountingInformation,
                &mut info as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )?;
        }
        Ok(info.ActiveProcesses)
    }

    /// Returns `true` when every process in the job has exited before the
    /// deadline, `false` when the timeout expired.
    pub(crate) fn wait_until_empty(&self, timeout: Duration) -> Result<bool, Win32Error> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.active_processes()? == 0 {
                return Ok(true);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            let millis = u32::try_from(remaining.as_millis()).unwrap_or(u32::MAX);
            let mut message = 0u32;
            let mut key = 0usize;
            let mut overlapped: *mut OVERLAPPED = std::ptr::null_mut();
            // SAFETY: `port` is a live completion port associated with this
            // job, and every out pointer is valid for the duration of the call.
            let result = unsafe {
                GetQueuedCompletionStatus(
                    self.port.0,
                    &mut message,
                    &mut key,
                    &mut overlapped,
                    millis,
                )
            };
            match result {
                Ok(()) => {
                    // A stale "empty" packet can be queued from before a
                    // process was assigned, so confirm with the accounting
                    // query before reporting completion.
                    if message == JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO
                        && self.active_processes()? == 0
                    {
                        return Ok(true);
                    }
                }
                Err(error) if error.code().0 as u32 == WAIT_TIMEOUT_HRESULT => {
                    if Instant::now() >= deadline {
                        return Ok(false);
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub(crate) fn terminate(&self, code: u32) -> Result<(), Win32Error> {
        // SAFETY: the job handle is valid.
        unsafe { TerminateJobObject(self.handle, code)? };
        Ok(())
    }
}

impl Drop for Win32Job {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this wrapper and closed once.
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::process::{Command, Stdio};

    #[test]
    fn new_job_has_no_active_processes() {
        let job = Win32Job::create().expect("create job");
        assert_eq!(job.active_processes().unwrap(), 0);
        assert!(job.wait_until_empty(Duration::from_millis(10)).unwrap());
    }

    #[test]
    fn wait_until_empty_times_out_then_observes_termination() {
        let job = Win32Job::create().expect("create job");
        let mut child = Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 > NUL"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn a long-running child");
        let raw = child.as_raw_handle();
        job.assign(HANDLE(raw)).expect("assign child to job");

        assert!(
            !job.wait_until_empty(Duration::from_millis(100))
                .expect("wait must not fail"),
            "an active child must keep the job non-empty"
        );

        job.terminate(1).expect("terminate the job tree");
        assert!(
            job.wait_until_empty(Duration::from_secs(10))
                .expect("wait must not fail"),
            "the completion-port notification must report an empty job"
        );
        let _ = child.wait();
    }
}
