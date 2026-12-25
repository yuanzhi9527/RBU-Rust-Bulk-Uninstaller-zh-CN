//! "导出所选应用" modal state.
//!
//! The encoder itself lives in `rbu_core::export` so the GUI and `rbu export`
//! write the same bytes. This module owns only what the dialog needs: the
//! format the user picked, the target path, and the selection being exported.
//!
//! Default-path generation is pure given a cached default directory: the
//! OneDrive-aware Desktop lookup (`SHGetKnownFolderPath`) runs on a detached
//! background thread started from the UI (`ui::export`) and lands here through
//! [`ExportState::poll_default_dir`]. Nothing here probes the filesystem or
//! calls FFI, so `begin` is safe on the UI thread before resolution finishes.
//! The native Browse… picker runs the same way, through
//! [`ExportState::poll_browse_result`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::state::history::now_seconds;

/// One of the three files the selection export can write.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExportFormat {
    /// One app id per line — the exact input `rbu uninstall <file>` reads.
    #[default]
    AppIds,
    Csv,
    Json,
}

impl ExportFormat {
    /// Segmented-toggle label.
    pub fn label(self) -> &'static str {
        match self {
            Self::AppIds => "应用 ID",
            Self::Csv => "CSV",
            Self::Json => "JSON",
        }
    }

    /// Tooltip for the format segment.
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::AppIds => "每行一个应用 ID，可直接用于 `rbu uninstall <file>`",
            Self::Csv => "每个应用一行，单元格已做公式安全处理",
            Self::Json => "与 `rbu export --json` 相同的结构",
        }
    }

    /// Extension without the dot, used in the default file name.
    pub fn extension(self) -> &'static str {
        match self {
            Self::AppIds => "txt",
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }

    /// Every format in toggle order.
    pub fn all() -> [(Self, &'static str, &'static str); 3] {
        [
            (Self::AppIds, Self::AppIds.label(), Self::AppIds.tooltip()),
            (Self::Csv, Self::Csv.label(), Self::Csv.tooltip()),
            (Self::Json, Self::Json.label(), Self::Json.tooltip()),
        ]
    }
}

/// Open/closed state plus the fields the dialog edits.
#[derive(Debug, Default)]
pub struct ExportState {
    pub open: bool,
    pub format: ExportFormat,
    /// Full target path as typed; [`Self::target_path`] validates it.
    pub path: String,
    /// Ids of the apps selected when the dialog opened, in selection order.
    pub app_ids: Vec<String>,
    pub error: Option<String>,
    /// Path last written successfully; the dialog stays open to report it.
    pub done: Option<String>,
    /// A write was handed to the worker and has not reported yet.
    pub pending: bool,
    /// Cached OneDrive-aware Desktop directory, resolved off the UI thread.
    /// `None` until resolution lands (or forever, if it fell back).
    pub default_dir: Option<PathBuf>,
    /// True once Desktop resolution has finished — successfully or not — so
    /// the UI does not respawn the lookup every frame on failure.
    pub default_dir_resolved: bool,
    /// Pending Desktop resolution result from the background thread.
    pub default_dir_rx: Option<Receiver<Option<PathBuf>>>,
    /// True once the user typed a path or picked one via Browse…; the
    /// auto-generated default must never overwrite a user-chosen path.
    pub user_chosen: bool,
    /// Pending Browse… result: `Ok(Some)` chosen path, `Ok(None)` cancelled,
    /// `Err` dialog failure. Present while the native dialog is open.
    pub browse_rx: Option<Receiver<Result<Option<PathBuf>, String>>>,
}

impl ExportState {
    /// Opens for a selection and seeds a path that matches the picked format.
    ///
    /// Pure: uses the cached default directory when present and the
    /// `%USERPROFILE%\Desktop` fallback otherwise — no filesystem probe.
    pub fn begin(&mut self, app_ids: Vec<String>) {
        self.open = true;
        self.error = None;
        self.done = None;
        self.pending = false;
        self.user_chosen = false;
        self.browse_rx = None;
        self.app_ids = app_ids;
        self.path = default_export_path(self.format, self.default_dir.as_deref())
            .display()
            .to_string();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.error = None;
        self.done = None;
        self.pending = false;
        self.browse_rx = None;
    }

    /// Caches the resolved default directory (`None` keeps the fallback).
    ///
    /// Marks resolution finished so the UI stops trying to resolve. Call
    /// [`Self::apply_resolved_default_dir`] to retarget an untouched
    /// auto-generated path; `begin` picks the cache up on the next open.
    pub fn set_default_dir(&mut self, dir: Option<PathBuf>) {
        self.default_dir = dir.filter(|dir| !dir.as_os_str().is_empty());
        self.default_dir_resolved = true;
    }

    /// Retargets the path at the cached default directory, but only while it
    /// still holds the untouched auto-generated `rbu-selected-<stamp>.<ext>`
    /// name for the current format. A user-edited or Browse…-chosen path, and
    /// any other typed name, is left alone.
    pub fn apply_resolved_default_dir(&mut self) {
        if !self.open || self.user_chosen {
            return;
        }
        let Some(dir) = self.default_dir.clone() else {
            return;
        };
        let path = Path::new(&self.path);
        let Some(name) = path.file_name() else {
            return;
        };
        let name_text = name.to_string_lossy();
        let wanted = format!(".{}", self.format.extension());
        if !name_text.starts_with("rbu-selected-")
            || !name_text.to_ascii_lowercase().ends_with(&wanted)
        {
            return;
        }
        self.path = dir.join(name).display().to_string();
    }

    /// Polls the background Desktop lookup once. Cheap and non-blocking.
    pub fn poll_default_dir(&mut self) {
        let Some(rx) = &self.default_dir_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(resolved) => {
                self.default_dir_rx = None;
                self.set_default_dir(resolved);
                self.apply_resolved_default_dir();
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.default_dir_rx = None;
                self.default_dir_resolved = true;
            }
        }
    }

    /// File name suggested to the native Browse… picker: the current path's
    /// file name when there is one, else a fresh stamped default name.
    pub fn browse_default_name(&self) -> String {
        if let Some(name) = Path::new(&self.path)
            .file_name()
            .and_then(|value| value.to_str())
            .filter(|value| !value.trim().is_empty())
        {
            return name.to_owned();
        }
        default_export_path(self.format, self.default_dir.as_deref())
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("rbu-selected.{}", self.format.extension()))
    }

    /// Whether a native Browse… dialog is currently open.
    pub fn browse_pending(&self) -> bool {
        self.browse_rx.is_some()
    }

    /// Polls the native Browse… thread once. A chosen path replaces the
    /// typed path and counts as user-chosen; a cancel leaves everything
    /// untouched; a failure surfaces as the inline dialog error.
    pub fn poll_browse_result(&mut self) {
        let Some(rx) = &self.browse_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(Some(path))) => {
                self.browse_rx = None;
                self.path = path.display().to_string();
                self.user_chosen = true;
                self.error = None;
            }
            Ok(Ok(None)) => {
                self.browse_rx = None;
            }
            Ok(Err(message)) => {
                self.browse_rx = None;
                self.error = Some(message);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.browse_rx = None;
                self.error = Some("文件对话框未完成。".to_owned());
            }
        }
    }

    /// Switches format, retargeting the file name so the extension matches.
    pub fn set_format(&mut self, format: ExportFormat) {
        if self.format == format {
            return;
        }
        self.format = format;
        self.error = None;
        self.done = None;
        self.path = retarget_extension(&self.path, format.extension());
    }

    pub fn count(&self) -> usize {
        self.app_ids.len()
    }

    /// Folds the writer's result back into the dialog.
    ///
    /// A success keeps the dialog open so the full path stays readable; a
    /// failure replaces any earlier success so the notice is never stale.
    pub fn on_finished(&mut self, result: Result<String, String>) {
        self.pending = false;
        match result {
            Ok(message) => {
                self.error = None;
                self.done = Some(message);
            }
            Err(message) => {
                self.done = None;
                self.error = Some(message);
            }
        }
    }

    /// Validated destination.
    ///
    /// Refuses a relative or extension-less path: a silent write next to the
    /// working directory is not what "export" should mean, and the format is
    /// chosen in the dialog, so the name has to agree with it.
    pub fn target_path(&self) -> Result<PathBuf, String> {
        let trimmed = self.path.trim();
        if trimmed.is_empty() {
            return Err("为导出文件选择文件名。".to_owned());
        }
        let path = PathBuf::from(trimmed);
        if !path.is_absolute() {
            return Err("导出路径必须是绝对路径。".to_owned());
        }
        let extension = path.extension().and_then(|value| value.to_str());
        if !extension.is_some_and(|value| value.eq_ignore_ascii_case(self.format.extension())) {
            return Err(format!(
                "文件名必须以 .{} 结尾",
                self.format.extension()
            ));
        }
        if path
            .file_name()
            .is_none_or(|name| name.to_string_lossy().trim().is_empty())
        {
            return Err("导出路径必须指定文件。".to_owned());
        }
        Ok(path)
    }
}

/// `rbu-selected-<UTC stamp>.<ext>` under `default_dir`, or the no-I/O
/// fallback directory when no directory has been resolved yet.
fn default_export_path(format: ExportFormat, default_dir: Option<&Path>) -> PathBuf {
    let name = format!("rbu-selected-{}.{}", stamp(), format.extension());
    let dir = default_dir
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(fallback_directory);
    dir.join(name)
}

/// `%USERPROFILE%\Desktop` from the environment alone — no filesystem probe,
/// so a slow or redirected profile can never stall the UI thread. The
/// resolved known-folder path replaces this as soon as it lands.
fn fallback_directory() -> PathBuf {
    match std::env::var_os("USERPROFILE") {
        Some(home) if !home.is_empty() => PathBuf::from(home).join("Desktop"),
        _ => PathBuf::from("."),
    }
}

/// Compact UTC stamp: `20261213-0115`.
fn stamp() -> String {
    let seconds = now_seconds();
    let Ok(seconds) = i64::try_from(seconds) else {
        return "00000000-0000".to_owned();
    };
    match time::OffsetDateTime::from_unix_timestamp(seconds) {
        Ok(stamp) => format!(
            "{:04}{:02}{:02}-{:02}{:02}",
            stamp.year(),
            u8::from(stamp.month()),
            stamp.day(),
            stamp.hour(),
            stamp.minute()
        ),
        Err(_) => "00000000-0000".to_owned(),
    }
}

/// Replaces the extension in a typed path, keeping its directory.
fn retarget_extension(path: &str, extension: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return path.to_owned();
    }
    let path = Path::new(trimmed);
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return trimmed.to_owned();
    };
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let renamed = format!("{stem}.{extension}");
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            parent.join(renamed).display().to_string()
        }
        _ => renamed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute(name: &str) -> String {
        std::env::temp_dir().join(name).display().to_string()
    }

    #[test]
    fn switching_format_retargets_the_extension() {
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);
        assert_eq!(state.format, ExportFormat::AppIds);
        assert!(state.path.ends_with(".txt"), "{}", state.path);
        assert!(state.target_path().is_ok());

        state.set_format(ExportFormat::Csv);
        assert!(state.path.ends_with(".csv"), "{}", state.path);
        assert_eq!(state.target_path().unwrap().extension().unwrap(), "csv");

        state.set_format(ExportFormat::Json);
        assert!(state.path.ends_with(".json"), "{}", state.path);
        assert_eq!(state.count(), 1);
    }

    #[test]
    fn only_a_matching_absolute_file_name_is_accepted() {
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);

        state.path = String::new();
        assert_eq!(
            state.target_path().unwrap_err(),
            "Choose a file name for the export."
        );

        state.path = "relative.txt".to_owned();
        assert_eq!(
            state.target_path().unwrap_err(),
            "The export path must be absolute."
        );

        state.path = absolute("list.csv");
        assert_eq!(
            state.target_path().unwrap_err(),
            "The file name must end in .txt"
        );

        state.path = absolute("list.txt");
        assert!(state.target_path().is_ok());
        // The extension check is case-insensitive, like Explorer's.
        state.path = absolute("list.TXT");
        assert!(state.target_path().is_ok());
    }

    #[test]
    fn reopening_clears_the_previous_result() {
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);
        state.error = Some("disk full".into());
        state.done = Some("wrote".into());
        state.begin(vec!["app:2".into()]);
        assert!(state.open);
        assert!(state.error.is_none());
        assert!(state.done.is_none());
        assert_eq!(state.app_ids, vec!["app:2".to_owned()]);

        state.done = Some("wrote".into());
        state.close();
        assert!(!state.open);
        assert!(state.done.is_none());
    }

    #[test]
    fn default_name_is_stamped_and_format_tagged() {
        let path = default_export_path(ExportFormat::Csv, None);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("rbu-selected-"), "{name}");
        assert!(name.ends_with(".csv"), "{name}");
        // `rbu-selected-YYYYMMDD-HHMM.csv`: the stamp carries exactly one dash.
        let stamp = name
            .trim_start_matches("rbu-selected-")
            .trim_end_matches(".csv");
        let (date, time) = stamp.split_once('-').expect("YYYYMMDD-HHMM");
        assert_eq!((date.len(), time.len()), (8, 4), "{stamp}");
        assert!(
            date.chars()
                .chain(time.chars())
                .all(|ch| ch.is_ascii_digit()),
            "{stamp}"
        );
        assert!(path.parent().is_some_and(|parent| parent.is_absolute()));
    }

    /// A cached directory is used verbatim — even one that does not exist —
    /// proving `begin` performs no `is_dir()`/filesystem probe on it.
    #[test]
    fn cached_default_dir_is_used_without_a_filesystem_probe() {
        let missing = std::env::temp_dir()
            .join("rbu-export-no-such-dir-xyz")
            .join("Desktop");
        assert!(!missing.exists());

        let mut state = ExportState::default();
        state.set_default_dir(Some(missing.clone()));
        state.begin(vec!["app:1".into()]);
        assert_eq!(Path::new(&state.path).parent(), Some(missing.as_path()));
        assert!(!state.user_chosen);
        assert!(state.target_path().is_ok());
    }

    #[test]
    fn none_fallback_is_deterministic_and_probe_free() {
        let first = default_export_path(ExportFormat::Csv, None);
        let second = default_export_path(ExportFormat::Csv, None);
        assert_eq!(first.parent(), second.parent());
        match std::env::var_os("USERPROFILE") {
            Some(home) if !home.is_empty() => {
                assert_eq!(
                    first.parent(),
                    Some(Path::new(&home).join("Desktop").as_path())
                );
            }
            _ => assert_eq!(first.parent(), Some(Path::new("."))),
        }
        // An empty cached path falls back too, rather than joining to a
        // relative name.
        assert_eq!(
            default_export_path(ExportFormat::Csv, Some(Path::new(""))).parent(),
            first.parent()
        );
    }

    #[test]
    fn reopening_keeps_the_cached_default_dir() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = ExportState::default();
        state.set_default_dir(Some(dir.path().to_path_buf()));
        state.begin(vec!["app:1".into()]);
        state.begin(vec!["app:2".into()]);
        assert_eq!(state.default_dir.as_deref(), Some(dir.path()));
        assert!(state.default_dir_resolved);
        assert_eq!(Path::new(&state.path).parent(), Some(dir.path()));
    }

    #[test]
    fn resolved_dir_retargets_only_an_untouched_auto_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);
        let auto_name = Path::new(&state.path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(auto_name.starts_with("rbu-selected-"), "{auto_name}");

        state.set_default_dir(Some(dir.path().to_path_buf()));
        state.apply_resolved_default_dir();
        assert_eq!(
            state.path,
            dir.path().join(&auto_name).display().to_string()
        );

        // A user-chosen path is never overwritten, even a stamped-looking one.
        let other = tempfile::tempdir().unwrap();
        state.path = other
            .path()
            .join("rbu-selected-x.txt")
            .display()
            .to_string();
        state.user_chosen = true;
        state.apply_resolved_default_dir();
        assert!(state.path.starts_with(&other.path().display().to_string()));

        // A hand-typed name is left alone even before the flag is set.
        state.user_chosen = false;
        state.path = absolute("my-list.txt");
        state.apply_resolved_default_dir();
        assert_eq!(state.path, absolute("my-list.txt"));
    }

    #[test]
    fn poll_browse_result_applies_choice_cancel_and_error() {
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);
        let auto_path = state.path.clone();

        // Cancel: path untouched, nothing pending.
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        tx.send(Ok(None)).unwrap();
        state.poll_browse_result();
        assert_eq!(state.path, auto_path);
        assert!(!state.user_chosen);
        assert!(!state.browse_pending());

        // Failure: inline error, path untouched.
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        tx.send(Err("dialog unavailable".into())).unwrap();
        state.poll_browse_result();
        assert_eq!(state.error.as_deref(), Some("dialog unavailable"));
        assert_eq!(state.path, auto_path);

        // Choice: path replaced, marked user-chosen, error cleared.
        let chosen = std::env::temp_dir().join("picked.csv");
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        tx.send(Ok(Some(chosen.clone()))).unwrap();
        state.poll_browse_result();
        assert_eq!(state.path, chosen.display().to_string());
        assert!(state.user_chosen);
        assert!(state.error.is_none());
    }

    #[test]
    fn browse_default_name_prefers_the_current_file_name() {
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);
        assert!(state.browse_default_name().ends_with(".txt"));
        state.path = absolute("my-list.txt");
        assert_eq!(state.browse_default_name(), "my-list.txt");
        state.path = String::new();
        assert!(state.browse_default_name().starts_with("rbu-selected-"));
    }
}
