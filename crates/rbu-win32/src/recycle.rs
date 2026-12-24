//! Recycle Bin deletion through `IFileOperation`.

use std::path::Path;

use rbu_core::ports::{DeleteMode, FileRemover, RemoveError, RemoveOutcome};
use windows::core::{IUnknown, BOOL, PCWSTR};
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::System::Com::{CoCreateInstance, IBindCtx, CLSCTX_ALL};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FOFX_RECYCLEONDELETE,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
};

use crate::com::with_sta;
use crate::error::Win32Error;

#[derive(Debug, Default, Clone, Copy)]
pub struct Win32FileRemover;

impl Win32FileRemover {
    pub fn new() -> Self {
        Self
    }
}

impl FileRemover for Win32FileRemover {
    fn remove(&self, path: &Path, mode: DeleteMode) -> Result<RemoveOutcome, RemoveError> {
        match mode {
            DeleteMode::Permanent => remove_permanent(path),
            DeleteMode::RecycleBin => {
                let owned = path.to_path_buf();
                with_sta(move || recycle(&owned)).map_err(to_remove_error)
            }
        }
    }
}

fn recycle(path: &Path) -> Result<RemoveOutcome, Win32Error> {
    let wide = to_wide(path);
    // SAFETY: `wide` is null-terminated and lives for the call. The returned
    // shell item is reference-counted and owned locally.
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>)? };
    // SAFETY: standard COM activation of the documented FileOperation CLSID.
    let operation: IFileOperation =
        unsafe { CoCreateInstance(&FileOperation, None::<&IUnknown>, CLSCTX_ALL)? };
    let flags =
        FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_RECYCLEONDELETE;
    // SAFETY: `operation` is a live IFileOperation; flags are documented. The
    // progress sink is optional and null.
    unsafe {
        operation.SetOperationFlags(flags)?;
        operation.DeleteItem(&item, None)?;
        operation.PerformOperations()?;
    }
    // SAFETY: `operation` is still live; the out pointer is valid.
    let aborted: BOOL = unsafe { operation.GetAnyOperationsAborted()? };
    finish_recycle(aborted.as_bool(), path.exists())
}

/// Decide the outcome once `IFileOperation` has run.
///
/// Both failure branches carry `ERROR_ACCESS_DENIED` (5) rather than a
/// message-only error: an aborted or silently ineffective recycle almost
/// always means a live process still holds the path, and callers gate the
/// reboot-delete fallback on `RemoveError::is_sharing_violation`.
fn finish_recycle(aborted: bool, still_exists: bool) -> Result<RemoveOutcome, Win32Error> {
    if aborted {
        return Err(Win32Error::Windows {
            code: ERROR_ACCESS_DENIED.0 as i32,
            message: "IFileOperation aborted without recycling the path".into(),
        });
    }
    if still_exists {
        return Err(Win32Error::Windows {
            code: ERROR_ACCESS_DENIED.0 as i32,
            message: "IFileOperation did not remove the path".into(),
        });
    }
    Ok(RemoveOutcome::Recycled)
}

fn remove_permanent(path: &Path) -> Result<RemoveOutcome, RemoveError> {
    // `symlink_metadata` describes the link itself, so a junction or symlink is
    // visible before `remove_dir_all` could recurse through it into a target
    // outside the tree the caller intended to delete.
    let metadata = std::fs::symlink_metadata(path).map_err(to_io_remove_error)?;
    if is_reparse_point(&metadata) {
        return Err(RemoveError::new(
            ERROR_ACCESS_DENIED.0 as i32,
            format!(
                "refusing to permanently delete the reparse point {}",
                path.display()
            ),
        ));
    }
    let result = if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    result.map_err(to_io_remove_error)?;
    Ok(RemoveOutcome::PermanentlyDeleted)
}

/// `FILE_ATTRIBUTE_REPARSE_POINT`; a symlink or junction carries this flag.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn to_io_remove_error(error: std::io::Error) -> RemoveError {
    RemoveError::new(error.raw_os_error().unwrap_or(0), error.to_string())
}

fn to_remove_error(error: Win32Error) -> RemoveError {
    RemoveError::new(error.code(), error.to_string())
}

fn to_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recycle_flags_include_undo_and_recycle_only() {
        let flags =
            FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_RECYCLEONDELETE;
        assert!(flags.contains(FOF_ALLOWUNDO));
        assert!(flags.contains(FOFX_RECYCLEONDELETE));
    }

    /// Junctions need no elevation, unlike symlinks, so this test runs anywhere.
    fn create_junction(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    #[test]
    fn remove_permanent_refuses_a_junction_instead_of_deleting_its_target() {
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("target");
        std::fs::create_dir(&target).expect("target dir");
        let sentinel = target.join("keep.txt");
        std::fs::write(&sentinel, b"keep").expect("sentinel");

        let link = dir.path().join("link");
        if !create_junction(&link, &target) {
            return; // Junctions are unavailable in this environment.
        }

        let error = remove_permanent(&link).expect_err("a junction must be refused");
        assert!(error.to_string().contains("reparse point"), "{error}");
        assert!(link.exists(), "the junction itself must survive");
        assert_eq!(
            std::fs::read(&sentinel).expect("sentinel survived"),
            b"keep"
        );
    }

    #[test]
    fn remove_permanent_refuses_a_file_symlink() {
        use std::os::windows::fs::symlink_file;

        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("target.txt");
        std::fs::write(&target, b"keep").expect("target file");
        let link = dir.path().join("link.txt");
        if symlink_file(&target, &link).is_err() {
            return; // Developer Mode is off.
        }

        let error = remove_permanent(&link).expect_err("a symlink must be refused");
        assert!(error.to_string().contains("reparse point"), "{error}");
        assert_eq!(std::fs::read(&target).expect("target survived"), b"keep");
    }

    #[test]
    fn remove_permanent_still_deletes_regular_files_and_trees() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, b"x").expect("file");
        assert_eq!(
            remove_permanent(&file).expect("file removed"),
            RemoveOutcome::PermanentlyDeleted
        );
        assert!(!file.exists());

        let tree = dir.path().join("nested");
        std::fs::create_dir_all(tree.join("deeper")).expect("tree");
        std::fs::write(tree.join("deeper").join("payload.bin"), b"x").expect("payload");
        assert_eq!(
            remove_permanent(&tree).expect("tree removed"),
            RemoveOutcome::PermanentlyDeleted
        );
        assert!(!tree.exists());
    }

    #[test]
    fn finish_recycle_aborted_is_a_sharing_violation() {
        let error = finish_recycle(true, false).expect_err("aborted recycle must fail");
        assert_eq!(error.code(), ERROR_ACCESS_DENIED.0 as i32);

        let remove = to_remove_error(error);
        assert!(remove.is_sharing_violation(), "{remove}");
        assert!(
            remove.message.contains("aborted without recycling"),
            "{}",
            remove.message
        );
    }

    #[test]
    fn finish_recycle_still_exists_is_a_sharing_violation() {
        let error = finish_recycle(false, true).expect_err("unremoved path must fail");
        assert_eq!(error.code(), ERROR_ACCESS_DENIED.0 as i32);

        let remove = to_remove_error(error);
        assert!(remove.is_sharing_violation(), "{remove}");
        assert!(
            remove.message.contains("did not remove the path"),
            "{}",
            remove.message
        );
    }

    #[test]
    fn finish_recycle_success_returns_recycled() {
        assert_eq!(
            finish_recycle(false, false).expect("successful recycle"),
            RemoveOutcome::Recycled
        );
    }

    #[test]
    fn hresult_sharing_codes_classify_as_sharing_violations() {
        for code in [0x8007_0020_u32 as i32, 0x8027_0009_u32 as i32] {
            let remove = to_remove_error(Win32Error::Windows {
                code,
                message: "locked".into(),
            });
            assert!(
                remove.is_sharing_violation(),
                "code {code:#010x} must be a sharing violation"
            );
        }
    }
}
