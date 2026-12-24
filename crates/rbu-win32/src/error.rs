//! Error types shared by the Win32 adapters.

use rbu_core::ports::RegistryError;
use thiserror::Error;
use windows::Win32::Foundation::WIN32_ERROR;

/// Failure from a safe Win32 wrapper.
#[derive(Debug, Error)]
pub enum Win32Error {
    #[error("Windows error {code}: {message}")]
    Windows { code: i32, message: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Message(String),
}

impl Win32Error {
    /// Build an error from a Win32 status code.
    pub fn windows(code: i32) -> Self {
        Self::Windows {
            code,
            message: std::io::Error::from_raw_os_error(code).to_string(),
        }
    }

    /// Build an error from the calling thread's last error.
    pub fn last() -> Self {
        Self::windows(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }

    pub fn code(&self) -> i32 {
        match self {
            Self::Windows { code, .. } => *code,
            Self::Io(error) => error.raw_os_error().unwrap_or(0),
            Self::Message(_) => -1,
        }
    }
}

impl From<windows::core::Error> for Win32Error {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows {
            code: normalize_facility_win32_code(error.code().0),
            message: error.message(),
        }
    }
}

/// `FACILITY_WIN32` HRESULTs (e.g. `0x8007_0005`) wrap a bare Win32 code in
/// their low 16 bits; unwrap them so callers comparing against bare codes
/// (5, 32, ...) match. Every other code — including shell HRESULTs such as
/// `0x8027_0009` — is preserved verbatim.
fn normalize_facility_win32_code(raw: i32) -> i32 {
    if (raw as u32 & 0xFFFF_0000) == 0x8007_0000 {
        raw & 0xFFFF
    } else {
        raw
    }
}

pub(crate) fn registry_error(code: WIN32_ERROR) -> RegistryError {
    RegistryError {
        code: code.0 as i32,
        message: std::io::Error::from_raw_os_error(code.0 as i32).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::HRESULT;

    #[test]
    fn facility_win32_hresults_normalize_to_bare_codes() {
        assert_eq!(normalize_facility_win32_code(0x8007_0005_u32 as i32), 5);
        assert_eq!(normalize_facility_win32_code(0x8007_0020_u32 as i32), 32);
        assert_eq!(normalize_facility_win32_code(0x8007_0021_u32 as i32), 33);

        let error = Win32Error::from(windows::core::Error::from(HRESULT(0x8007_0005_u32 as i32)));
        assert_eq!(error.code(), 5);
    }

    #[test]
    fn non_facility_win32_codes_are_preserved() {
        let shell_sharing = 0x8027_0009_u32 as i32;
        assert_eq!(normalize_facility_win32_code(shell_sharing), shell_sharing);
        assert_eq!(normalize_facility_win32_code(5), 5);
        assert_eq!(normalize_facility_win32_code(-1), -1);

        let error = Win32Error::from(windows::core::Error::from(HRESULT(shell_sharing)));
        assert_eq!(error.code(), shell_sharing);
    }
}
