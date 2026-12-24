//! System restore point creation.

use rbu_core::ports::{RestorePointError, RestorePointService};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Restore::{
    SRSetRestorePointW, APPLICATION_INSTALL, BEGIN_SYSTEM_CHANGE, END_SYSTEM_CHANGE,
    RESTOREPOINTINFOW, RESTOREPOINTINFO_EVENT_TYPE, STATEMGRSTATUS,
};

/// Win32 system restore adapter.
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32RestorePoint;

impl Win32RestorePoint {
    pub fn new() -> Self {
        Self
    }
}

impl RestorePointService for Win32RestorePoint {
    fn create(&self, description: &str) -> Result<(), RestorePointError> {
        // A restore point is a bracketed BEGIN/END pair: the system only commits
        // it once the matching END_SYSTEM_CHANGE carries the sequence number the
        // BEGIN returned. Issuing only BEGIN leaves the point open and uncommitted.
        let begin = restore_point_info(BEGIN_SYSTEM_CHANGE, 0, description);
        let sequence = issue(&begin)?;
        let end = restore_point_info(END_SYSTEM_CHANGE, sequence, description);
        issue(&end).map(|_| ())
    }
}

/// Build the descriptor for one half of a BEGIN/END system-change pair.
fn restore_point_info(
    event_type: RESTOREPOINTINFO_EVENT_TYPE,
    sequence: i64,
    description: &str,
) -> RESTOREPOINTINFOW {
    let encoded: Vec<u16> = description.encode_utf16().take(255).collect();
    let mut description_field = [0u16; 256];
    description_field[..encoded.len()].copy_from_slice(&encoded);
    RESTOREPOINTINFOW {
        dwEventType: event_type,
        dwRestorePtType: APPLICATION_INSTALL,
        llSequenceNumber: sequence,
        szDescription: description_field,
    }
}

/// Hand one descriptor to the system and return the sequence number it reports.
fn issue(info: &RESTOREPOINTINFOW) -> Result<i64, RestorePointError> {
    let mut status = STATEMGRSTATUS {
        nStatus: ERROR_SUCCESS,
        llSequenceNumber: 0,
    };

    // SAFETY: `info` is a fully initialized RESTOREPOINTINFOW whose description
    // is null-padded, and `status` is valid out storage for the call.
    let result = unsafe { SRSetRestorePointW(info, &mut status) };

    if result.as_bool() {
        Ok(status.llSequenceNumber)
    } else {
        Err(RestorePointError {
            code: status.nStatus.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_info_reuses_the_begin_sequence_number() {
        let begin = restore_point_info(BEGIN_SYSTEM_CHANGE, 0, "RBU uninstall");
        // RESTOREPOINTINFOW is packed(1): copy each field out before asserting.
        let begin_event = begin.dwEventType;
        let begin_sequence = begin.llSequenceNumber;
        assert_eq!(begin_event, BEGIN_SYSTEM_CHANGE);
        assert_eq!(begin_sequence, 0);

        let end = restore_point_info(END_SYSTEM_CHANGE, 42, "ignored for END");
        let end_event = end.dwEventType;
        let end_sequence = end.llSequenceNumber;
        assert_eq!(end_event, END_SYSTEM_CHANGE);
        assert_eq!(
            end_sequence, 42,
            "END_SYSTEM_CHANGE must reference the point BEGIN opened"
        );
    }

    #[test]
    fn description_is_nul_padded_and_bounded() {
        let info = restore_point_info(BEGIN_SYSTEM_CHANGE, 0, &"x".repeat(300));
        // RESTOREPOINTINFOW is packed(1): copy the array out before indexing it.
        let description = info.szDescription;
        assert_eq!(description[254], u16::from(b'x'));
        assert_eq!(description[255], 0, "description must be NUL padded");
    }
}
