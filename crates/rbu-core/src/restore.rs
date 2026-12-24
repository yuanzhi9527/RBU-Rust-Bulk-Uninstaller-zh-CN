//! Restore-point description rules shared by the GUI and the CLI.
//!
//! Windows accepts a restore-point description as a plain string, but the
//! dialog and the terminal must agree on what survives sanitizing and how a
//! failed creation is explained. Both frontends call into this module instead
//! of keeping their own copy.

/// Longest description Windows keeps in a restore point.
pub const MAX_RESTORE_DESCRIPTION: usize = 200;

/// Description used when the caller does not supply one.
pub const DEFAULT_RESTORE_DESCRIPTION: &str = "RBU manual restore point";

/// Collapse control characters and runs of whitespace into single spaces,
/// trim the ends, and cap the result at [`MAX_RESTORE_DESCRIPTION`].
///
/// Returns `None` when nothing printable is left, so callers can reject an
/// empty description before asking Windows for a restore point.
pub fn sanitize_restore_description(input: &str) -> Option<String> {
    let mut output = String::new();
    let mut last_space = false;
    for character in input.trim().chars() {
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
        if character.is_whitespace() {
            if !output.is_empty() && !last_space {
                output.push(' ');
                last_space = true;
            }
        } else {
            output.push(character);
            last_space = false;
            if output.chars().count() >= MAX_RESTORE_DESCRIPTION {
                break;
            }
        }
    }
    let output = output.trim_end();
    if output.is_empty() {
        None
    } else {
        Some(output.to_string())
    }
}

/// Turn a failed restore-point call into an explanation that names the cause.
///
/// The codes cover the raw Win32 values and the `HRESULT_FROM_WIN32` forms the
/// restore-point API can return, so an access denial is not reported as an
/// anonymous failure.
pub fn restore_point_error(code: u32) -> String {
    match code {
        5 | 0x8007_0005 => {
            "Access denied. Restart RBU as administrator and try again.".to_string()
        }
        1056 | 0x8007_0424 => {
            "System Restore is not available on this PC. Check that System Protection is enabled."
                .to_string()
        }
        1058 | 0x8007_0422 => {
            "System Protection is disabled for this drive. Enable it in System Properties and try again."
                .to_string()
        }
        1062 | 0x8007_0426 => {
            "The System Restore service is not running. Start it and try again.".to_string()
        }
        _ => format!(
            "Windows rejected the restore point (code 0x{code:08X}). If System Protection is disabled or a restore point was created in the last 24 hours, wait and try again."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_restore_description() {
        assert_eq!(sanitize_restore_description("   "), None);
        assert_eq!(
            sanitize_restore_description("  before\tupdate \r\n test  ").as_deref(),
            Some("before update test")
        );
        let long = "x".repeat(250);
        assert_eq!(
            sanitize_restore_description(&long).unwrap().chars().count(),
            MAX_RESTORE_DESCRIPTION
        );
    }

    #[test]
    fn keeps_the_default_description_intact() {
        assert_eq!(
            sanitize_restore_description(DEFAULT_RESTORE_DESCRIPTION).as_deref(),
            Some(DEFAULT_RESTORE_DESCRIPTION)
        );
    }

    #[test]
    fn drops_control_characters_and_trailing_space() {
        assert_eq!(
            sanitize_restore_description(" before\u{0}restore ").as_deref(),
            Some("before restore")
        );
        assert_eq!(sanitize_restore_description("\u{7}"), None);
    }

    #[test]
    fn maps_restore_point_errors() {
        assert!(restore_point_error(1058).contains("disabled"));
        assert!(restore_point_error(5).contains("Access denied"));
        assert!(restore_point_error(0x1234_5678).contains("0x12345678"));
        assert!(restore_point_error(0x1234_5678).contains("24 hours"));
    }

    #[test]
    fn maps_hresult_forms_of_the_same_errors() {
        for code in [0x8007_0005, 0x8007_0424, 0x8007_0422, 0x8007_0426] {
            assert!(!restore_point_error(code).contains("0x"));
        }
    }
}
