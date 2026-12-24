//! Shortcut target resolution through `IShellLinkW`.

use std::path::{Path, PathBuf};

use rbu_core::ports::{ShortcutError, ShortcutResolver};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::STGM_READ;

use crate::com::{with_shell_link, with_sta};
use crate::error::Win32Error;

#[derive(Debug, Default, Clone, Copy)]
pub struct Win32ShortcutResolver;

impl Win32ShortcutResolver {
    pub fn new() -> Self {
        Self
    }
}

impl ShortcutResolver for Win32ShortcutResolver {
    fn resolve(&self, shortcut: &Path) -> Result<PathBuf, ShortcutError> {
        let path = shortcut.to_path_buf();
        with_sta(move || resolve_sta(&path)).map_err(to_shortcut_error)
    }
}

fn resolve_sta(shortcut: &Path) -> Result<PathBuf, Win32Error> {
    let wide = to_wide(shortcut);
    // The Shell Link object and its 32 KiB scratch buffer are created once on
    // the shared STA worker and reused for every resolution.
    with_shell_link(|link, persist, buffer| {
        // SAFETY: `wide` is null-terminated and lives for the call, and
        // `persist` is the live persistence interface of the worker's link.
        unsafe { persist.Load(PCWSTR(wide.as_ptr()), STGM_READ)? };

        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: `buffer` is valid for its full length and `data` is a valid
        // out pointer. Flags are zero, so the raw path is returned.
        unsafe { link.GetPath(buffer, &mut data, 0)? };
        let length = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        if length == 0 {
            return Err(Win32Error::Message("shortcut has no target".into()));
        }
        Ok(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
    })
}

fn to_shortcut_error(error: Win32Error) -> ShortcutError {
    ShortcutError::new(error.code(), error.to_string())
}

fn to_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
