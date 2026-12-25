//! "Uninstall from directory" for portable/green software that has no
//! installed-app entry (modelled on Bulk Crap Uninstaller's directory
//! target flow): synthesize an [`AppEntry`] from a user-chosen folder so
//! the existing force-uninstall wizard can remove the folder and scan for
//! leftovers (shortcuts, AppData, registry, startup entries).

use std::fmt;
use std::path::{Path, PathBuf};

use crate::model::{AppEntry, AppSource, InstallerType};
use crate::paths::SystemPaths;
use crate::ports::FileSystem;
use crate::util::{normalize_path_key, path_is_within, stable_id};

/// Why a chosen path cannot be turned into a directory-uninstall entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectoryUninstallError {
    /// The path (or its parent folder, for a file) does not exist.
    NotFound(PathBuf),
    /// The path is a protected system/shared location or too broad.
    Protected(String),
}

impl fmt::Display for DirectoryUninstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(path) => write!(f, "路径不存在：{}", path.display()),
            Self::Protected(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for DirectoryUninstallError {}

/// Directory names that are never a single portable program (BCU keeps a
/// similar blacklist). Compared case-insensitively against the last segment.
const GENERIC_DIRECTORY_NAMES: &[&str] = &[
    "common files",
    "desktop",
    "documents",
    "downloads",
    "installer",
    "microsoft",
    "programs",
    "system32",
    "syswow64",
    "temp",
    "windows",
    "windowsapps",
    "winsxs",
];

/// A folder holding more top-level executables than this is almost certainly
/// a system/shared directory, not one portable program (BCU uses 40).
const MAX_TOP_LEVEL_EXECUTABLES: usize = 40;

fn last_segment(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    let segment = trimmed.rsplit(['\\', '/']).next()?;
    if segment.is_empty() || segment.ends_with(':') {
        None
    } else {
        Some(segment.to_owned())
    }
}

fn parent_path(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    let (parent, _) = trimmed.rsplit_once(['\\', '/'])?;
    if parent.is_empty() {
        None
    } else if parent.ends_with(':') {
        // `C:\App` -> parent is the drive root `C:\`.
        Some(PathBuf::from(format!("{parent}\\")))
    } else {
        Some(PathBuf::from(parent))
    }
}

fn is_drive_root(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() <= 3
        && bytes.first().is_some_and(|byte| byte.is_ascii_alphabetic())
        && bytes.get(1) == Some(&b':')
}

/// Build an uninstallable entry from a folder, or from a file inside it
/// (typically the program's `.exe`, whose parent folder is removed).
///
/// The entry is marked orphaned/portable with no uninstall command, so the
/// force-uninstall path (delete folder to the Recycle Bin, then leftover
/// scan) is the only way it can run. Dangerous locations are refused up
/// front instead of relying on downstream safety caps alone.
pub fn app_entry_from_directory(
    chosen: &Path,
    fs: &dyn FileSystem,
    paths: &SystemPaths,
) -> Result<AppEntry, DirectoryUninstallError> {
    if !fs.exists(chosen) {
        return Err(DirectoryUninstallError::NotFound(chosen.to_path_buf()));
    }
    let (directory, chosen_exe) = if fs.is_dir(chosen) {
        (chosen.to_path_buf(), None)
    } else {
        let parent = parent_path(chosen)
            .ok_or_else(|| DirectoryUninstallError::NotFound(chosen.to_path_buf()))?;
        (parent, Some(chosen.to_path_buf()))
    };
    if !fs.is_dir(&directory) {
        return Err(DirectoryUninstallError::NotFound(directory));
    }
    if fs.is_reparse_point(&directory) {
        return Err(DirectoryUninstallError::Protected(format!(
            "拒绝从目录卸载符号链接或联接点：{}",
            directory.display()
        )));
    }

    let key = normalize_path_key(&directory);
    if is_drive_root(&key) || last_segment(&directory).is_none() {
        return Err(DirectoryUninstallError::Protected(format!(
            "拒绝卸载驱动器根目录：{}",
            directory.display()
        )));
    }
    let folder_name = last_segment(&directory).unwrap_or_default();
    if GENERIC_DIRECTORY_NAMES
        .iter()
        .any(|name| name.eq_ignore_ascii_case(&folder_name))
    {
        return Err(DirectoryUninstallError::Protected(format!(
            "拒绝卸载系统或共享目录：{}",
            directory.display()
        )));
    }

    // Exact known roots, anything inside the Windows directory, and any
    // ancestor of a known root (too broad, e.g. `C:\Users`) are refused.
    let protected_roots: Vec<&PathBuf> = [
        paths.program_files.as_ref(),
        paths.program_files_x86.as_ref(),
        paths.common_program_files.as_ref(),
        paths.common_program_files_x86.as_ref(),
        paths.program_data.as_ref(),
        paths.user_profile.as_ref(),
        paths.public_root.as_ref(),
        paths.local_appdata.as_ref(),
        paths.appdata.as_ref(),
        paths.desktop_user.as_ref(),
        paths.desktop_public.as_ref(),
        paths.documents.as_ref(),
        paths.start_menu_user.as_ref(),
        paths.start_menu_common.as_ref(),
        paths.startup_user.as_ref(),
        paths.startup_common.as_ref(),
        paths.windows_dir.as_ref(),
    ]
    .into_iter()
    .flatten()
    .collect();
    for root in &protected_roots {
        let root_key = normalize_path_key(root);
        if root_key.is_empty() {
            continue;
        }
        let inside_windows = paths
            .windows_dir
            .as_ref()
            .is_some_and(|windows| root == &windows && path_is_within(&key, &root_key));
        if key == root_key || path_is_within(&root_key, &key) || inside_windows {
            return Err(DirectoryUninstallError::Protected(format!(
                "拒绝卸载系统或共享目录：{}",
                directory.display()
            )));
        }
    }

    let executables = top_level_executables(&directory, fs);
    if executables.len() > MAX_TOP_LEVEL_EXECUTABLES {
        return Err(DirectoryUninstallError::Protected(format!(
            "该目录顶层有 {} 个可执行文件，像是系统或共享目录，已拒绝：{}",
            executables.len(),
            directory.display()
        )));
    }

    let main_exe = chosen_exe.or_else(|| pick_main_executable(&executables, &folder_name));
    let display_name = main_exe
        .as_deref()
        .and_then(|exe| last_segment(exe))
        .and_then(|file| {
            file.rsplit_once('.')
                .map(|(stem, _)| stem.to_owned())
                .filter(|stem| !stem.is_empty())
        })
        .filter(|stem| !is_uninstaller_like(stem))
        .unwrap_or_else(|| folder_name.clone());

    let mut app = AppEntry::new(
        stable_id("directory", &[&key]),
        display_name,
        AppSource::Orphaned,
    );
    app.install_location = Some(directory.clone());
    app.installer_type = InstallerType::Portable;
    app.is_orphaned = true;
    app.display_icon = main_exe.map(|exe| exe.display().to_string());
    app.publisher = parent_path(&directory)
        .and_then(|parent| last_segment(&parent))
        .filter(|name| {
            !GENERIC_DIRECTORY_NAMES
                .iter()
                .any(|generic| generic.eq_ignore_ascii_case(name))
                && !name.eq_ignore_ascii_case("program files")
                && !name.eq_ignore_ascii_case("program files (x86)")
        });
    app.custom_note = Some("从目录卸载（绿色软件，无已安装条目）".into());
    Ok(app)
}

fn top_level_executables(directory: &Path, fs: &dyn FileSystem) -> Vec<PathBuf> {
    let mut executables: Vec<PathBuf> = fs
        .read_dir(directory)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.is_file)
        .map(|entry| entry.path)
        .filter(|path| {
            last_segment(path)
                .is_some_and(|name| name.to_ascii_lowercase().ends_with(".exe"))
        })
        .collect();
    executables.sort();
    executables
}

fn is_uninstaller_like(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    lower.starts_with("unins")
        || lower.starts_with("uninstall")
        || lower.starts_with("uninst")
        || lower.ends_with("uninstaller")
        || lower.contains("crash")
        || lower.contains("report")
}

fn pick_main_executable(executables: &[PathBuf], folder_name: &str) -> Option<PathBuf> {
    let folder_key = folder_name.to_ascii_lowercase().replace([' ', '-', '_'], "");
    executables
        .iter()
        .find(|exe| {
            last_segment(exe).is_some_and(|file| {
                file.trim_end_matches(".exe")
                    .trim_end_matches(".EXE")
                    .to_ascii_lowercase()
                    .replace([' ', '-', '_'], "")
                    == folder_key
            })
        })
        .or_else(|| {
            executables.iter().find(|exe| {
                last_segment(exe).is_some_and(|file| {
                    !is_uninstaller_like(file.trim_end_matches(".exe").trim_end_matches(".EXE"))
                })
            })
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::InMemoryFileSystem;

    fn paths() -> SystemPaths {
        SystemPaths::for_test(Path::new(r"C:/Root"))
    }

    #[test]
    fn folder_becomes_portable_orphan_entry() {
        let fs = InMemoryFileSystem::new()
            .with_file(r"D:/Tools/GreenApp/GreenApp.exe", b"exe")
            .with_file(r"D:/Tools/GreenApp/unins000.exe", b"exe");
        let app =
            app_entry_from_directory(Path::new(r"D:/Tools/GreenApp"), &fs, &paths()).unwrap();
        assert_eq!(app.display_name, "GreenApp");
        assert_eq!(
            app.install_location.as_deref(),
            Some(Path::new(r"D:/Tools/GreenApp"))
        );
        assert_eq!(app.installer_type, InstallerType::Portable);
        assert!(app.is_orphaned);
        assert!(app.uninstall_string.is_none());
        assert!(app.id.starts_with("directory:"));
    }

    #[test]
    fn exe_file_uses_parent_folder() {
        let fs = InMemoryFileSystem::new().with_file(r"D:/Green/player.exe", b"exe");
        let app =
            app_entry_from_directory(Path::new(r"D:/Green/player.exe"), &fs, &paths()).unwrap();
        assert_eq!(app.display_name, "player");
        assert_eq!(
            app.install_location.as_deref(),
            Some(Path::new(r"D:/Green"))
        );
    }

    #[test]
    fn drive_root_and_windows_are_refused() {
        let fs = InMemoryFileSystem::new()
            .with_file(r"C:/Windows/System32/cmd.exe", b"exe")
            .with_file(r"C:/keep.txt", b"x");
        assert!(matches!(
            app_entry_from_directory(Path::new(r"C:/"), &fs, &paths()),
            Err(DirectoryUninstallError::Protected(_))
        ));
        assert!(matches!(
            app_entry_from_directory(Path::new(r"C:/Windows/System32"), &fs, &paths()),
            Err(DirectoryUninstallError::Protected(_))
        ));
    }

    #[test]
    fn missing_path_is_reported() {
        let fs = InMemoryFileSystem::new();
        assert!(matches!(
            app_entry_from_directory(Path::new(r"D:/Nope"), &fs, &paths()),
            Err(DirectoryUninstallError::NotFound(_))
        ));
    }
}
