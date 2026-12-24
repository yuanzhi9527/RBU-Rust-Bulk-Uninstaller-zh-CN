//! MTA initialization for WinRT calls.

use std::cell::Cell;

use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

thread_local! {
    static WINRT_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Initialize the calling thread for WinRT once per thread. Already-initialized
/// apartments return `S_FALSE` or `RPC_E_CHANGED_MODE`; both are benign here.
pub(crate) fn initialize_mta() {
    WINRT_INITIALIZED.with(|initialized| {
        if initialized.get() {
            return;
        }
        // SAFETY: RoInitialize has no pointer arguments. The result is intentionally
        // ignored because every apartment state is usable by the caller.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        initialized.set(true);
    });
}
