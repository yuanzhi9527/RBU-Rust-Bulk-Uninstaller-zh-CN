//! UAC elevation checks and relaunch through the `runas` shell verb.

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;

use rbu_core::ports::{ElevationError, ElevationService};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// UAC adapter backed by the process token and ShellExecuteExW.
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32Elevation;

impl Win32Elevation {
    pub fn new() -> Self {
        Self
    }
}

impl ElevationService for Win32Elevation {
    fn is_elevated(&self) -> bool {
        let mut token = HANDLE(std::ptr::null_mut());
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no
        // closing, and `token` is a valid out pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return false;
        }
        let token = OwnedHandle(token);

        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0u32;
        // SAFETY: `elevation` is correctly sized for TOKEN_ELEVATION and the
        // token handle stays alive through the call.
        let result = unsafe {
            GetTokenInformation(
                token.0,
                TokenElevation,
                Some(&mut elevation as *mut TOKEN_ELEVATION as *mut c_void),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut returned,
            )
        };

        result.is_ok() && elevation.TokenIsElevated != 0
    }

    fn relaunch_elevated(&self, program: &Path, args: &[String]) -> Result<(), ElevationError> {
        let process = run_as(program, args)?;

        // SAFETY: `process` is an owned handle from ShellExecuteExW and remains
        // valid until this guard drops.
        let wait = unsafe { WaitForSingleObject(process.0, INFINITE) };
        if wait != WAIT_OBJECT_0 {
            return Err(ElevationError::Failed(format!(
                "waiting for elevated process failed: {wait:?}"
            )));
        }

        let mut exit_code = 0u32;
        // SAFETY: `process` is a valid process handle and `exit_code` is a valid
        // out pointer.
        unsafe { GetExitCodeProcess(process.0, &mut exit_code) }
            .map_err(|error| ElevationError::Failed(error.message()))?;

        if exit_code == 0 {
            Ok(())
        } else {
            Err(ElevationError::ExitCode(exit_code))
        }
    }

    fn spawn_elevated(&self, program: &Path, args: &[String]) -> Result<(), ElevationError> {
        run_as(program, args).map(drop)
    }
}

fn run_as(program: &Path, args: &[String]) -> Result<OwnedHandle, ElevationError> {
    let program = HSTRING::from(program.as_os_str().to_string_lossy().as_ref());
    let parameters = HSTRING::from(
        args.iter()
            .map(|argument| quote_argument(argument))
            .collect::<Vec<_>>()
            .join(" "),
    );

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    // SAFETY: both HSTRINGs stay alive for the call and `info` is a fully
    // initialized SHELLEXECUTEINFOW with the right cbSize.
    if let Err(error) = unsafe { ShellExecuteExW(&mut info) } {
        // SAFETY: `GetLastError` reads the calling thread's last-error code and
        // touches no memory.
        let last = unsafe { GetLastError() };
        let code = error.code().0 as u32;
        // A cancelled UAC prompt surfaces either as HRESULT_FROM_WIN32(1223) or
        // as a bare `ERROR_CANCELLED` last-error, depending on the shell version.
        if last == ERROR_CANCELLED || code == 0x8007_04C7 || code == ERROR_CANCELLED.0 {
            return Err(ElevationError::Cancelled);
        }
        return Err(ElevationError::Failed(error.message()));
    }

    if info.hProcess.is_invalid() {
        return Err(ElevationError::Failed(
            "ShellExecuteExW returned no process handle".to_string(),
        ));
    }
    Ok(OwnedHandle(info.hProcess))
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this guard and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn quote_argument(argument: &str) -> String {
    if !argument.is_empty() && !argument.chars().any(|ch| ch.is_whitespace() || ch == '"') {
        return argument.to_string();
    }

    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for ch in argument.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push(ch);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_only_when_needed() {
        assert_eq!(quote_argument("--flag"), "--flag");
        assert_eq!(quote_argument("two words"), "\"two words\"");
        assert_eq!(quote_argument("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(
            quote_argument(r"C:\path with space\"),
            r#""C:\path with space\\""#
        );
    }

    #[test]
    fn elevation_check_does_not_panic() {
        let _ = Win32Elevation::new().is_elevated();
    }
}
