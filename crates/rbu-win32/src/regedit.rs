//! Open Regedit at a registry key through its LastKey setting, and restore the
//! `.reg` backups RBU wrote before a registry deletion.

use std::path::{Path, PathBuf};
use std::process::Command;

use rbu_core::{RegistryHive, RegistryKey, RegistryView};
use windows::Win32::System::Registry::REG_SZ;

use crate::error::Win32Error;
use crate::process::{system32_executable, CREATE_NO_WINDOW};
use crate::registry::write_raw_value;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Upper bound on one restore: a run writes at most one `.reg` per registry
/// key, and this keeps a hostile folder from turning one click into thousands
/// of child processes.
const MAX_BACKUP_FILES: usize = 512;

/// Resolve `regedit.exe` from `%SystemRoot%` rather than `PATH`, mirroring
/// the `explorer.exe` resolution in the GUI worker.
///
/// `PATH` can contain user-writable directories, so a `regedit.exe` dropped
/// there would run instead of the system editor. `regedit.exe` sits at the
/// root of the Windows directory, not in `System32`.
fn regedit_program() -> Result<PathBuf, Win32Error> {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| Win32Error::Message("SystemRoot is not set".to_owned()))?;
    regedit_in(&root).ok_or_else(|| {
        Win32Error::Message(format!("{} is missing", root.join("regedit.exe").display()))
    })
}

/// The resolved `regedit.exe` inside `system_root`, when it exists.
fn regedit_in(system_root: &Path) -> Option<PathBuf> {
    let program = system_root.join("regedit.exe");
    program.is_file().then_some(program)
}

/// Write the key to Regedit's LastKey value and launch `regedit.exe -m`.
pub fn open_regedit_at(key: &RegistryKey) -> Result<(), Win32Error> {
    let program = regedit_program()?;
    let path = last_key_path(key);
    let mut data = Vec::with_capacity(path.len() * 2 + 2);
    for unit in path.encode_utf16().chain(std::iter::once(0)) {
        data.extend_from_slice(&unit.to_le_bytes());
    }
    write_raw_value(
        RegistryHive::Hkcu,
        RegistryView::Native64,
        r"Software\Microsoft\Windows\CurrentVersion\Applets\Regedit",
        "LastKey",
        REG_SZ,
        &data,
    )
    .map_err(|error| Win32Error::Windows {
        code: error.code,
        message: error.message,
    })?;

    Command::new(program)
        .arg("-m")
        .spawn()
        .map(|_| ())
        .map_err(Win32Error::from)
}

fn last_key_path(key: &RegistryKey) -> String {
    let root = match key.hive {
        RegistryHive::Hklm => "HKEY_LOCAL_MACHINE",
        RegistryHive::Hkcu => "HKEY_CURRENT_USER",
    };
    let path = key.path.trim_start_matches('\\');
    // Only HKLM 32-bit views redirect through WOW6432Node; HKCU 32-bit keys
    // live at their plain path (mirror of rbu-core's backup registry_path).
    let path = if key.hive == RegistryHive::Hklm && key.view == RegistryView::Native32 {
        let lower = path.to_ascii_lowercase();
        if lower.starts_with(r"software\") && !lower.starts_with(r"software\wow6432node\") {
            format!(r"Software\WOW6432Node\{}", &path[r"Software\".len()..])
        } else {
            path.to_owned()
        }
    } else {
        path.to_owned()
    };
    format!("Computer\\{root}\\{path}")
}

/// One `.reg` file that could not be restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryImportFailure {
    pub path: PathBuf,
    pub message: String,
}

/// Outcome of restoring a backup folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistryImport {
    /// Files `reg.exe` reported as imported.
    pub imported: usize,
    pub failures: Vec<RegistryImportFailure>,
}

/// Restore every listed `.reg` backup with `reg.exe import`.
///
/// `reg.exe` is used rather than `regedit.exe /s` because it is the documented
/// non-interactive import and never paints a dialog over the app. The binary is
/// resolved from `%SystemRoot%\System32` (never `PATH`), each path is validated
/// before any child process starts, and no shell is involved, so a file name
/// cannot become a command.
pub fn import_registry_backups(files: &[PathBuf]) -> RegistryImport {
    let mut report = RegistryImport::default();
    if files.is_empty() {
        return report;
    }
    let program = match system32_executable("reg.exe") {
        Ok(program) => program,
        Err(error) => {
            report.failures = files
                .iter()
                .map(|path| RegistryImportFailure {
                    path: path.clone(),
                    message: error.to_string(),
                })
                .collect();
            return report;
        }
    };

    for path in files.iter().take(MAX_BACKUP_FILES) {
        if let Err(message) = validate_backup_file(path) {
            report.failures.push(RegistryImportFailure {
                path: path.clone(),
                message,
            });
            continue;
        }
        let status = Command::new(&program)
            .arg("import")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        match status {
            Ok(status) if status.success() => report.imported += 1,
            Ok(status) => report.failures.push(RegistryImportFailure {
                path: path.clone(),
                message: match status.code() {
                    Some(code) => format!("reg.exe exited with code {code}"),
                    None => "reg.exe was terminated".to_owned(),
                },
            }),
            Err(error) => report.failures.push(RegistryImportFailure {
                path: path.clone(),
                message: error.to_string(),
            }),
        }
    }
    report
}

/// Rejects anything that is not an existing, absolute `.reg` file.
///
/// A double quote is refused outright: `reg.exe` parses its own command line,
/// so a quote in a file name is the one character that could change the
/// meaning of the argument.
fn validate_backup_file(path: &Path) -> Result<(), String> {
    let text = path.to_string_lossy();
    if text.contains('"') {
        return Err("path contains a double quote".to_owned());
    }
    if !path.is_absolute() {
        return Err("path is not absolute".to_owned());
    }
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("reg"))
    {
        return Err("not a .reg file".to_owned());
    }
    if !path.is_file() {
        return Err("file no longer exists".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{import_registry_backups, last_key_path, regedit_in, validate_backup_file};
    use rbu_core::{RegistryHive, RegistryKey, RegistryView};
    use std::path::{Path, PathBuf};

    #[test]
    fn builds_full_last_key_path() {
        let key = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"SOFTWARE\Vendor\App",
        );
        assert_eq!(
            last_key_path(&key),
            r"Computer\HKEY_LOCAL_MACHINE\SOFTWARE\Vendor\App"
        );
    }

    #[test]
    fn includes_wow6432node_for_32_bit_views() {
        let key = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native32,
            r"SOFTWARE\Vendor\App",
        );
        assert_eq!(
            last_key_path(&key),
            r"Computer\HKEY_LOCAL_MACHINE\Software\WOW6432Node\Vendor\App"
        );
    }

    #[test]
    fn hkcu_32_bit_view_has_no_wow6432node_redirect() {
        let key = RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native32,
            r"Software\Vendor\App",
        );
        assert_eq!(
            last_key_path(&key),
            r"Computer\HKEY_CURRENT_USER\Software\Vendor\App"
        );
    }

    #[test]
    fn already_redirected_hklm_path_is_not_doubled() {
        let key = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native32,
            r"Software\WOW6432Node\Vendor\App",
        );
        assert_eq!(
            last_key_path(&key),
            r"Computer\HKEY_LOCAL_MACHINE\Software\WOW6432Node\Vendor\App"
        );
    }

    #[test]
    fn regedit_in_finds_a_created_regedit_exe() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(regedit_in(dir.path()), None);
        let program = dir.path().join("regedit.exe");
        std::fs::write(&program, b"").unwrap();
        assert_eq!(regedit_in(dir.path()), Some(program));
    }

    #[test]
    fn backup_validation_rejects_anything_but_a_reg_file() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("run.reg");
        std::fs::write(&good, b"Windows Registry Editor Version 5.00\r\n").unwrap();
        assert!(validate_backup_file(&good).is_ok());

        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"nope").unwrap();
        assert_eq!(validate_backup_file(&text).unwrap_err(), "not a .reg file");

        assert_eq!(
            validate_backup_file(&dir.path().join("absent.reg")).unwrap_err(),
            "file no longer exists"
        );
        assert_eq!(
            validate_backup_file(Path::new(r"relative.reg")).unwrap_err(),
            "path is not absolute"
        );
        assert_eq!(
            validate_backup_file(&dir.path().join(r#"quote".reg"#)).unwrap_err(),
            "path contains a double quote"
        );
    }

    /// A refused list never starts a child process: every entry reports the
    /// validation error and nothing was imported.
    #[test]
    fn invalid_backup_lists_are_reported_without_importing() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            dir.path().join("missing.reg"),
            dir.path().to_path_buf(),
            PathBuf::from(r"..\escape.reg"),
        ];
        let report = import_registry_backups(&files);
        assert_eq!(report.imported, 0);
        assert_eq!(report.failures.len(), files.len());
    }

    #[test]
    fn an_empty_list_imports_nothing() {
        let report = import_registry_backups(&[]);
        assert_eq!(report.imported, 0);
        assert!(report.failures.is_empty());
    }
}
