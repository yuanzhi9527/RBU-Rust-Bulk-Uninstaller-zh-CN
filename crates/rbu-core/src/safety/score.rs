//! Evidence scoring and content caps.

use std::io;
use std::path::Path;

use crate::model::AppEntry;
use crate::ports::{DirEntryMeta, FileSystem, RegistryKey};
use crate::safety::{ConfidenceLevel, PathRole, RegistryRole, SafetyAssessment};
use crate::util::{names_match, normalize_name_key, normalize_path_key, path_is_within};

const USER_DATA_EXTENSIONS: &[&str] = &[
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pdf", "sqlite", "sqlite3", "db", "save", "json",
    "psd", "odt", "ods", "odp",
];

/// Score a path against the removed app.
///
/// `key` is the caller's [`normalize_path_key`] of `path`; passing it in avoids
/// re-normalizing a candidate that the safety engine already keyed.
/// `install_key` is the filesystem-normalized key of the removed app's install
/// location, when scoring an install directory.
pub fn score_path_with_key(
    app: &AppEntry,
    path: &Path,
    key: &str,
    role: &PathRole,
    install_key: &str,
) -> SafetyAssessment {
    let (level, reason) = match role {
        PathRole::InstallDirectory => {
            if !install_key.is_empty() && key == install_key {
                (
                    ConfidenceLevel::VeryGood,
                    "exact install location of removed app",
                )
            } else {
                (
                    ConfidenceLevel::Questionable,
                    "install directory does not exactly match the removed app",
                )
            }
        }
        PathRole::PublisherDirectory => (
            ConfidenceLevel::Good,
            "empty publisher folder after removing the app subfolder",
        ),
        PathRole::AppDataDirectory => {
            let leaf = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(normalize_name_key)
                .unwrap_or_default();
            let app_name = normalize_name_key(&app.display_name);
            let publisher = app
                .publisher
                .as_deref()
                .map(normalize_name_key)
                .unwrap_or_default();
            if names_match(&leaf, &app_name)
                || (!publisher.is_empty() && leaf == publisher)
            {
                (
                    ConfidenceLevel::Good,
                    "app data folder name matches the removed app or publisher",
                )
            } else {
                (
                    ConfidenceLevel::Questionable,
                    "app data folder name only partially matches the removed app",
                )
            }
        }
        PathRole::Shortcut { target } => {
            let install = app
                .install_location
                .as_deref()
                .map(normalize_path_key)
                .filter(|install| !install.is_empty());
            let inside_install = target
                .as_deref()
                .map(normalize_path_key)
                .zip(install)
                .is_some_and(|(target, install)| path_is_within(&target, &install));
            if inside_install {
                (
                    ConfidenceLevel::Good,
                    "shortcut target is inside the removed install location",
                )
            } else {
                (
                    ConfidenceLevel::Questionable,
                    "shortcut target is not provably inside the removed install location",
                )
            }
        }
        PathRole::PrefetchFile => (
            ConfidenceLevel::Questionable,
            "prefetch file name matches an executable of the removed app",
        ),
        PathRole::UninstallerFile => (
            ConfidenceLevel::Good,
            "exact uninstaller executable recorded for the removed app",
        ),
        PathRole::Other => (ConfidenceLevel::Questionable, "path requires manual review"),
    };

    SafetyAssessment {
        level,
        hard_blocked: false,
        reasons: vec![reason.into()],
        stats: None,
    }
}

pub fn score_registry(app: &AppEntry, key: &RegistryKey, role: RegistryRole) -> SafetyAssessment {
    let (level, reason) = match role {
        RegistryRole::UninstallKey if app.registry_key.as_ref() == Some(key) => (
            ConfidenceLevel::VeryGood,
            "exact uninstall registry key of removed app",
        ),
        RegistryRole::UninstallKey => (
            ConfidenceLevel::Questionable,
            "uninstall key does not exactly match the removed app",
        ),
        RegistryRole::AppKey => (
            ConfidenceLevel::Good,
            "registry key name matches the removed app",
        ),
        RegistryRole::AppKeyByPath => (
            ConfidenceLevel::Good,
            "registry key value points inside the removed install location",
        ),
        RegistryRole::RegistryValue => (
            ConfidenceLevel::Good,
            "registry value points inside the removed install location",
        ),
        RegistryRole::MsiInstallerKey => (
            ConfidenceLevel::VeryGood,
            "MSI installer record for the removed product GUID",
        ),
        RegistryRole::ComKey => (
            ConfidenceLevel::Questionable,
            "COM server binary is inside the removed install location; registration may be shared",
        ),
        RegistryRole::EventLogKey => (
            ConfidenceLevel::Good,
            "event log source message file is inside the removed install location",
        ),
        RegistryRole::Other => (
            ConfidenceLevel::Questionable,
            "registry key requires manual review",
        ),
    };
    SafetyAssessment {
        level,
        hard_blocked: false,
        reasons: vec![reason.into()],
        stats: None,
    }
}

/// Result of a single-pass bounded directory tree inspection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TreeInspection {
    pub empty: bool,
    pub has_reparse_point: bool,
    /// A single folder listed more than [`MAX_DIRECTORY_ENTRIES`] entries, so
    /// the walk stopped before the tree was fully reviewed.
    pub oversized: bool,
    pub user_data: bool,
    pub foreign_binary: bool,
    pub stats: Option<(u64, u64)>,
}

/// Entries in one directory beyond which the bounded walk gives up.
pub(crate) const MAX_DIRECTORY_ENTRIES: usize = 10_000;

impl TreeInspection {
    /// Why a candidate tree cannot be reviewed automatically, if anything
    /// stopped the walk. The reasons stay distinct: a large plain directory is
    /// not evidence of a symlink or junction.
    pub(crate) fn block_reason(self) -> Option<&'static str> {
        if self.has_reparse_point {
            return Some("candidate tree contains a symlink or junction; manual review required");
        }
        if self.oversized {
            return Some(
                "candidate tree holds more than 10,000 entries in one folder; manual review required",
            );
        }
        None
    }

    pub(crate) fn content_cap(self) -> Option<(ConfidenceLevel, String)> {
        if self.foreign_binary {
            return Some((
                ConfidenceLevel::Bad,
                "tree contains .dll or .sys outside the app's own install directory".into(),
            ));
        }
        if self.user_data {
            return Some((
                ConfidenceLevel::Questionable,
                "tree contains likely user-created data files".into(),
            ));
        }
        None
    }
}

/// Inspect a directory tree in a single bounded pass, collecting reparse-point
/// presence, content risk flags, and `(size_bytes, file_count)` without
/// following reparse points.
pub(crate) fn inspect_directory_tree(
    fs: &dyn FileSystem,
    path: &Path,
    role: &PathRole,
) -> io::Result<TreeInspection> {
    let entries = fs.read_dir_meta(path)?;
    if entries.is_empty() {
        return Ok(TreeInspection {
            empty: true,
            stats: Some((0, 0)),
            ..Default::default()
        });
    }

    let mut state = TreeWalkState {
        budget: 20_000,
        stats_valid: true,
        ..Default::default()
    };
    walk_tree_entries(fs, entries, role, 0, &mut state);

    Ok(TreeInspection {
        empty: false,
        has_reparse_point: state.has_reparse_point,
        oversized: state.oversized,
        user_data: state.risk.user_data,
        foreign_binary: state.risk.foreign_binary,
        stats: state
            .stats_valid
            .then_some((state.total_bytes, state.file_count)),
    })
}

#[derive(Default)]
struct TreeWalkState {
    budget: usize,
    stats_valid: bool,
    total_bytes: u64,
    file_count: u64,
    has_reparse_point: bool,
    oversized: bool,
    risk: ContentRisk,
}

fn walk_tree_entries(
    fs: &dyn FileSystem,
    entries: Vec<DirEntryMeta>,
    role: &PathRole,
    depth: usize,
    state: &mut TreeWalkState,
) {
    if depth < 8 && entries.len() > MAX_DIRECTORY_ENTRIES {
        state.oversized = true;
        return;
    }

    for entry in entries {
        if state.stats_valid {
            if state.budget == 0 {
                state.stats_valid = false;
            } else {
                state.budget -= 1;
                if state.budget == 0 {
                    state.stats_valid = false;
                }
            }
        }

        if entry.is_reparse_point {
            if depth < 8 {
                state.has_reparse_point = true;
                return;
            }
            continue;
        }

        if entry.is_dir {
            let next_depth = depth + 1;
            if next_depth >= 16 {
                state.stats_valid = false;
            }
            if next_depth < 8 || (state.stats_valid && next_depth < 16) {
                match fs.read_dir_meta(&entry.path) {
                    Ok(sub_entries) => {
                        walk_tree_entries(fs, sub_entries, role, next_depth, state);
                        if state.has_reparse_point {
                            return;
                        }
                    }
                    Err(_) => {
                        state.stats_valid = false;
                    }
                }
            }
        } else {
            if depth < 8 {
                inspect_entry(&entry.path, role, &mut state.risk);
            }
            if state.stats_valid {
                state.total_bytes = state.total_bytes.saturating_add(entry.file_size);
                state.file_count = state.file_count.saturating_add(1);
            }
        }
    }
}

/// Cap trust when a candidate contains user data or foreign binaries.
pub fn content_risk(
    fs: &dyn FileSystem,
    path: &Path,
    role: &PathRole,
) -> Option<(ConfidenceLevel, String)> {
    let mut risk = ContentRisk::default();
    inspect(fs, path, role, 0, &mut risk);
    if risk.foreign_binary {
        return Some((
            ConfidenceLevel::Bad,
            "tree contains .dll or .sys outside the app's own install directory".into(),
        ));
    }
    if risk.user_data {
        return Some((
            ConfidenceLevel::Questionable,
            "tree contains likely user-created data files".into(),
        ));
    }
    None
}

#[derive(Default)]
struct ContentRisk {
    user_data: bool,
    foreign_binary: bool,
}

fn inspect(
    fs: &dyn FileSystem,
    path: &Path,
    role: &PathRole,
    depth: usize,
    risk: &mut ContentRisk,
) {
    if depth >= 8 || risk.foreign_binary {
        return;
    }
    if !fs.is_dir(path) {
        inspect_entry(path, role, risk);
        return;
    }

    let Ok(entries) = fs.read_dir(path) else {
        return;
    };
    if entries.len() > 10_000 {
        risk.foreign_binary = true;
        return;
    }
    for entry in entries {
        if fs.is_reparse_point(&entry.path) {
            continue;
        }
        if entry.is_dir {
            inspect(fs, &entry.path, role, depth + 1, risk);
        } else {
            inspect_entry(&entry.path, role, risk);
        }
    }
}

fn inspect_entry(path: &Path, role: &PathRole, risk: &mut ContentRisk) {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if USER_DATA_EXTENSIONS.contains(&extension.as_str())
        && !matches!(role, PathRole::Shortcut { .. })
    {
        risk.user_data = true;
    }
    if matches!(extension.as_str(), "dll" | "sys") && !matches!(role, PathRole::InstallDirectory) {
        risk.foreign_binary = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::InMemoryFileSystem;
    use std::path::PathBuf;

    fn file(path: String) -> DirEntryMeta {
        DirEntryMeta {
            path: PathBuf::from(path),
            is_dir: false,
            is_file: true,
            is_reparse_point: false,
            file_size: 0,
        }
    }

    #[test]
    fn oversized_listing_is_not_reported_as_a_reparse_point() {
        let entries: Vec<DirEntryMeta> = (0..10_001)
            .map(|index| file(format!(r"C:\Demo\{index}.dll")))
            .collect();
        let mut state = TreeWalkState {
            budget: 20_000,
            stats_valid: true,
            ..Default::default()
        };
        walk_tree_entries(
            &InMemoryFileSystem::new(),
            entries,
            &PathRole::InstallDirectory,
            0,
            &mut state,
        );
        assert!(
            state.oversized,
            "a >10k listing must set the oversized flag"
        );
        assert!(
            !state.has_reparse_point,
            "a large plain directory is not a symlink"
        );
    }

    #[test]
    fn oversized_and_reparse_reasons_are_distinct() {
        let oversized = TreeInspection {
            oversized: true,
            ..Default::default()
        };
        let reason = oversized.block_reason().expect("oversized blocks");
        assert!(reason.contains("10,000"), "{reason}");
        assert!(!reason.contains("symlink"), "{reason}");

        let reparse = TreeInspection {
            has_reparse_point: true,
            ..Default::default()
        };
        let reason = reparse.block_reason().expect("reparse blocks");
        assert!(reason.contains("symlink or junction"), "{reason}");

        assert!(TreeInspection::default().block_reason().is_none());
    }
}
