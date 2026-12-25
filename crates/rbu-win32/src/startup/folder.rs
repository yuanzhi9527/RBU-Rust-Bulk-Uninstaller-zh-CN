//! Startup-folder entries. Disabled items live in a subfolder so Explorer
//! does not try to open them at logon; the old in-place ".rbu-disabled"
//! rename is still recognised for compatibility.

use std::fs;
use std::path::{Component, Path, PathBuf};

use rbu_core::ports::ShortcutResolver;
use rbu_core::{
    StartupEntry, StartupError, StartupFailure, StartupListing, StartupScope, StartupSource,
};

use crate::shortcut::Win32ShortcutResolver;

const DISABLED_SUFFIX: &str = ".rbu-disabled";
const DISABLED_DIR: &str = ".rbu-disabled";

#[derive(Debug, Clone)]
pub(super) struct StartupFolders {
    user: Option<PathBuf>,
    common: Option<PathBuf>,
}

impl StartupFolders {
    pub(super) fn new(paths: &rbu_core::SystemPaths) -> Self {
        Self {
            user: paths.startup_user.clone(),
            common: paths.startup_common.clone(),
        }
    }

    pub(super) fn entries(&self) -> StartupListing {
        let mut listing = StartupListing::default();
        for (root, scope) in self.roots() {
            let Some(root) = root else {
                continue;
            };
            let directory = match fs::read_dir(root) {
                Ok(directory) => directory,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    listing.failures.push(StartupFailure {
                        source: StartupSource::StartupFolder,
                        message: format!("{}: {error}", root.display()),
                    });
                    continue;
                }
            };

            for item in directory {
                let item = match item {
                    Ok(item) => item,
                    Err(error) => {
                        listing.failures.push(StartupFailure {
                            source: StartupSource::StartupFolder,
                            message: format!("{}: {error}", root.display()),
                        });
                        continue;
                    }
                };
                let file_type = match item.file_type() {
                    Ok(file_type) => file_type,
                    Err(error) => {
                        listing.failures.push(StartupFailure {
                            source: StartupSource::StartupFolder,
                            message: format!("{}: {error}", item.path().display()),
                        });
                        continue;
                    }
                };
                if !file_type.is_file() {
                    continue;
                }

                let file_name = item.file_name().to_string_lossy().into_owned();
                if file_name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let (name, enabled) = split_disabled_name(&file_name);
                let original_path = root.join(&name);
                let command = if enabled {
                    command_for(&original_path)
                } else {
                    original_path.to_string_lossy().into_owned()
                };

                listing.entries.push(StartupEntry::new(
                    name,
                    command,
                    StartupSource::StartupFolder,
                    scope,
                    enabled,
                    root.to_string_lossy().into_owned(),
                ));
            }

            // Disabled items moved into the subfolder keep their original
            // names. Explorer only runs files in the startup folder root,
            // so these are inert at logon.
            let disabled_dir = root.join(DISABLED_DIR);
            if let Ok(directory) = fs::read_dir(&disabled_dir) {
                for item in directory.flatten() {
                    if !item.file_type().map(|t| t.is_file()).unwrap_or(false) {
                        continue;
                    }
                    let file_name = item.file_name().to_string_lossy().into_owned();
                    if file_name.eq_ignore_ascii_case("desktop.ini") {
                        continue;
                    }
                    let (name, _) = split_disabled_name(&file_name);
                    let original_path = root.join(&name);
                    listing.entries.push(StartupEntry::new(
                        name,
                        original_path.to_string_lossy().into_owned(),
                        StartupSource::StartupFolder,
                        scope,
                        false,
                        root.to_string_lossy().into_owned(),
                    ));
                }
            }
        }
        listing
    }

    pub(super) fn set_enabled(
        &self,
        entry: &StartupEntry,
        enabled: bool,
    ) -> Result<(), StartupError> {
        let root = self.root_for(entry)?;
        let name = validate_name(&entry.name)?;
        let original = root.join(name);
        let disabled = root.join(DISABLED_DIR).join(name);
        // Pre-zh.9 versions renamed in place; those files sit in the root
        // and make Explorer pop an "open with" dialog at logon.
        let legacy = root.join(format!("{name}{DISABLED_SUFFIX}"));

        let (from, to) = if enabled {
            if disabled.exists() {
                (disabled, original)
            } else {
                (legacy, original)
            }
        } else if original.exists() {
            (original, disabled)
        } else {
            // Already disabled the legacy way: migrate into the subfolder
            // so the logon dialog stops. Only done on an explicit toggle,
            // never during read-only listing.
            (legacy, disabled)
        };

        if !from.exists() {
            return Err(StartupError::new(
                2,
                format!("startup folder item not found: {}", from.display()),
            ));
        }
        if to.exists() {
            return Err(StartupError::new(
                183,
                format!("startup folder item already exists: {}", to.display()),
            ));
        }
        if !fs::metadata(&from).map_err(io_error)?.is_file() {
            return Err(StartupError::new(
                -1,
                format!("startup folder item is not a file: {}", from.display()),
            ));
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(io_error)?;
        }
        fs::rename(&from, &to).map_err(io_error)
    }

    pub(super) fn delete(&self, entry: &StartupEntry) -> Result<(), StartupError> {
        let root = self.root_for(entry)?;
        let name = validate_name(&entry.name)?;
        let path = if entry.enabled {
            root.join(name)
        } else {
            let disabled = root.join(DISABLED_DIR).join(name);
            if disabled.exists() {
                disabled
            } else {
                root.join(format!("{name}{DISABLED_SUFFIX}"))
            }
        };
        fs::remove_file(&path).map_err(io_error)
    }

    fn roots(&self) -> [(Option<&Path>, StartupScope); 2] {
        [
            (self.user.as_deref(), StartupScope::User),
            (self.common.as_deref(), StartupScope::Machine),
        ]
    }

    fn root_for(&self, entry: &StartupEntry) -> Result<PathBuf, StartupError> {
        let root = match entry.scope {
            StartupScope::User => self.user.clone(),
            StartupScope::Machine => self.common.clone(),
        }
        .ok_or_else(|| {
            StartupError::new(
                -1,
                format!("no startup folder for scope {}", entry.scope.label()),
            )
        })?;
        if root.to_string_lossy() != entry.location {
            return Err(StartupError::new(
                -1,
                format!("startup folder location mismatch: {}", entry.location),
            ));
        }
        Ok(root)
    }
}

fn command_for(path: &Path) -> String {
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
    {
        if let Ok(target) = Win32ShortcutResolver::new().resolve(path) {
            return target.to_string_lossy().into_owned();
        }
    }
    path.to_string_lossy().into_owned()
}

fn split_disabled_name(file_name: &str) -> (String, bool) {
    let suffix_len = DISABLED_SUFFIX.len();
    if let Some(index) = file_name.len().checked_sub(suffix_len) {
        if index > 0 {
            if let Some(suffix) = file_name.get(index..) {
                if suffix.eq_ignore_ascii_case(DISABLED_SUFFIX) {
                    return (file_name[..index].to_string(), false);
                }
            }
        }
    }
    (file_name.to_string(), true)
}

fn validate_name(name: &str) -> Result<&str, StartupError> {
    let mut components = Path::new(name).components();
    let valid = matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(['\\', '/', ':']);
    if !valid {
        return Err(StartupError::new(
            -1,
            format!("invalid startup folder name: {name}"),
        ));
    }
    Ok(name)
}

fn io_error(error: std::io::Error) -> StartupError {
    StartupError::new(
        error.raw_os_error().unwrap_or(-1),
        format!("startup folder: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(root: &Path) -> StartupFolders {
        StartupFolders {
            user: Some(root.to_path_buf()),
            common: None,
        }
    }

    #[test]
    fn splits_disabled_names_without_byte_slicing_panics() {
        let suffix = DISABLED_SUFFIX;
        assert_eq!(
            split_disabled_name(&format!("Demo.lnk{suffix}")),
            ("Demo.lnk".to_string(), false)
        );
        assert_eq!(
            split_disabled_name(&format!("Demo.lnk{}", suffix.to_ascii_uppercase())),
            ("Demo.lnk".to_string(), false)
        );
        assert_eq!(split_disabled_name("a.lnk"), ("a.lnk".to_string(), true));
        // The window that starts the suffix can fall inside a multi-byte
        // character; slicing at that byte index must not panic.
        for name in ["日本語版x.lnk", "és-ünïcode.exe", "日本語版"] {
            assert_eq!(split_disabled_name(name), (name.to_string(), true));
            assert_eq!(
                split_disabled_name(&format!("{name}{suffix}")),
                (name.to_string(), false)
            );
        }
    }

    #[test]
    fn lists_enabled_and_disabled_files() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("alpha.exe"), b"").unwrap();
        std::fs::write(temp.path().join("beta.exe.rbu-disabled"), b"").unwrap();
        std::fs::create_dir(temp.path().join(DISABLED_DIR)).unwrap();
        std::fs::write(temp.path().join(DISABLED_DIR).join("gamma.exe"), b"").unwrap();
        std::fs::write(temp.path().join("desktop.ini"), b"").unwrap();

        let listing = folders(temp.path()).entries();
        assert_eq!(listing.entries.len(), 3);
        let alpha = listing
            .entries
            .iter()
            .find(|entry| entry.name == "alpha.exe")
            .unwrap();
        assert!(alpha.enabled);
        let beta = listing
            .entries
            .iter()
            .find(|entry| entry.name == "beta.exe")
            .unwrap();
        assert!(!beta.enabled);
        let gamma = listing
            .entries
            .iter()
            .find(|entry| entry.name == "gamma.exe")
            .unwrap();
        assert!(!gamma.enabled);
    }

    #[test]
    fn disable_enable_and_delete_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("alpha.exe");
        std::fs::write(&path, b"").unwrap();
        let store = folders(temp.path());
        let entry = StartupEntry::new(
            "alpha.exe",
            path.to_string_lossy(),
            StartupSource::StartupFolder,
            StartupScope::User,
            true,
            temp.path().to_string_lossy(),
        );

        store.set_enabled(&entry, false).unwrap();
        assert!(!path.exists());
        assert!(temp.path().join(DISABLED_DIR).join("alpha.exe").exists());
        // Nothing disabled may remain in the root: Explorer would try to
        // open it at logon.
        assert!(!temp.path().join("alpha.exe.rbu-disabled").exists());

        store.set_enabled(&entry, true).unwrap();
        assert!(path.exists());
        assert!(!temp.path().join(DISABLED_DIR).join("alpha.exe").exists());

        store.delete(&entry).unwrap();
        assert!(!path.exists());
    }


    #[test]
    fn legacy_disabled_files_enable_migrate_and_delete() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = temp.path().join("old.exe.rbu-disabled");
        std::fs::write(&legacy, b"").unwrap();
        let store = folders(temp.path());
        let entry = StartupEntry::new(
            "old.exe",
            "",
            StartupSource::StartupFolder,
            StartupScope::User,
            false,
            temp.path().to_string_lossy(),
        );

        // Toggling "disable" on a legacy entry migrates it into the
        // subfolder under its original name.
        store.set_enabled(&entry, false).unwrap();
        assert!(!legacy.exists());
        assert!(temp.path().join(DISABLED_DIR).join("old.exe").exists());

        // Enabling from the subfolder restores the root file.
        store.set_enabled(&entry, true).unwrap();
        assert!(temp.path().join("old.exe").exists());

        // Enabling a legacy file directly strips the suffix.
        std::fs::rename(temp.path().join("old.exe"), &legacy).unwrap();
        store.set_enabled(&entry, true).unwrap();
        assert!(temp.path().join("old.exe").exists());
        assert!(!legacy.exists());

        // Deleting a legacy disabled entry removes the suffixed file.
        std::fs::rename(temp.path().join("old.exe"), &legacy).unwrap();
        store.delete(&entry).unwrap();
        assert!(!legacy.exists());
    }

    #[test]
    fn rejects_path_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let store = folders(temp.path());
        let entry = StartupEntry::new(
            r"..\outside.exe",
            "",
            StartupSource::StartupFolder,
            StartupScope::User,
            true,
            temp.path().to_string_lossy(),
        );
        assert!(store.delete(&entry).is_err());
    }
}
