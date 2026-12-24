use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use rbu_core::{AppEntry, ElevationError, ElevationService};
use serde::{Deserialize, Serialize};

use crate::state::filters::Filters;
use crate::state::settings::{Tab, ThemeSetting};
use crate::state::sort::SortSpec;
use crate::state::view_model::AppListModel;
use crate::state::wizard::{WizardOptions, WizardState, WizardStep};

pub const RESTORE_FLAG: &str = "--restore-state";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestartState {
    pub tab: Tab,
    pub search: String,
    pub filters: Filters,
    pub sort: SortSpec,
    pub theme: ThemeSetting,
    pub selected: Vec<String>,
    pub focused: Option<String>,
    pub wizard: Option<WizardResume>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WizardResume {
    pub app_ids: Vec<String>,
    pub step: WizardStep,
    pub options: WizardOptions,
}

pub fn restore_path_from_args<I>(args: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg.as_os_str() == OsStr::new(RESTORE_FLAG) {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

/// Write a one-shot handoff file under `root` and return its path.
///
/// The file is created with `create_new` under an unguessable name, so a
/// pre-created file or symlink in the staging directory cannot be hijacked.
pub fn write_handoff(root: &Path, state: &RestartState) -> Result<PathBuf, String> {
    let json = serde_json::to_vec(state).map_err(|error| error.to_string())?;
    rbu_core::staging::write_new_staged_file(root, "restart", ".json", &json)
        .map_err(|error| error.to_string())
}

/// Reads and deletes a one-shot handoff file. Missing or corrupt files are ignored.
pub fn load_once(path: &Path) -> Option<RestartState> {
    let state = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let _ = fs::remove_file(path);
    state
}

pub fn spawn_restart(
    program: &Path,
    state: &RestartState,
    elevation: &dyn ElevationService,
) -> Result<(), ElevationError> {
    let root = rbu_core::staging::staging_root()
        .ok_or_else(|| ElevationError::Failed("无法解析 %LOCALAPPDATA%".into()))?;
    spawn_restart_in(&root, program, state, elevation)
}

/// The root-injectable half of [`spawn_restart`], so tests never touch the real
/// `%LOCALAPPDATA%`.
fn spawn_restart_in(
    root: &Path,
    program: &Path,
    state: &RestartState,
    elevation: &dyn ElevationService,
) -> Result<(), ElevationError> {
    let path = write_handoff(root, state).map_err(ElevationError::Failed)?;
    let args = vec![RESTORE_FLAG.to_owned(), path.to_string_lossy().into_owned()];
    match elevation.spawn_elevated(program, &args) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&path);
            Err(error)
        }
    }
}

pub fn apply_pre_scan(
    state: &RestartState,
    tab: &mut Tab,
    theme: &mut ThemeSetting,
    model: &mut AppListModel,
) {
    *tab = state.tab;
    *theme = state.theme;
    model.filters = state.filters.clone();
    model.sort = state.sort.clone();
    model.set_search(state.search.clone());
}

pub fn apply_after_scan(
    model: &mut AppListModel,
    wizard: &mut WizardState,
    pending: &mut Option<RestartState>,
) {
    let Some(state) = pending.take() else {
        return;
    };

    for id in &state.selected {
        if model.app(id).is_some() {
            model.selected.insert(id.clone());
        }
    }
    if let Some(focused) = state.focused {
        if model.app(&focused).is_some() {
            model.focused = Some(focused);
        }
    }
    model.recompute();

    let Some(resume) = state.wizard else {
        return;
    };
    let apps: Vec<AppEntry> = resume
        .app_ids
        .iter()
        .filter_map(|id| model.app(id).cloned())
        .collect();
    if apps.is_empty() {
        return;
    }
    wizard.open(apps);
    // The snapshot carries the per-run choices the user made before elevating,
    // so it replaces the fresh run's saved-preference defaults wholesale.
    wizard.options = resume.options;
    // Never resume into an active uninstall after a restart.
    wizard.step = match resume.step {
        WizardStep::Options => WizardStep::Options,
        _ => WizardStep::Review,
    };
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use rbu_core::AppSource;

    use super::*;
    use crate::state::settings::Tab;
    use crate::state::sort::SortKey;

    fn app(name: &str) -> AppEntry {
        AppEntry::new(name, name, AppSource::Registry)
    }

    fn sample_state() -> RestartState {
        RestartState {
            tab: Tab::Startup,
            search: "alpha".into(),
            filters: Filters {
                hide_system: false,
                ..Filters::default()
            },
            sort: SortSpec {
                key: SortKey::Size,
                ascending: false,
            },
            theme: ThemeSetting::Dark,
            selected: vec!["a".into()],
            focused: Some("a".into()),
            wizard: Some(WizardResume {
                app_ids: vec!["a".into(), "b".into()],
                step: WizardStep::Options,
                options: WizardOptions {
                    quiet: false,
                    ..WizardOptions::default()
                },
            }),
        }
    }

    struct MockElevation {
        result: Result<(), ElevationError>,
        calls: Mutex<Vec<(PathBuf, Vec<String>)>>,
    }

    impl MockElevation {
        fn new(result: Result<(), ElevationError>) -> Self {
            Self {
                result,
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl ElevationService for MockElevation {
        fn is_elevated(&self) -> bool {
            false
        }

        fn relaunch_elevated(&self, _: &Path, _: &[String]) -> Result<(), ElevationError> {
            unreachable!()
        }

        fn spawn_elevated(&self, program: &Path, args: &[String]) -> Result<(), ElevationError> {
            self.calls
                .lock()
                .unwrap()
                .push((program.to_path_buf(), args.to_vec()));
            self.result.clone()
        }
    }

    #[test]
    fn state_round_trips_through_json() {
        let state = sample_state();
        let json = serde_json::to_string(&state).unwrap();
        let decoded: RestartState = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn restore_path_is_parsed_from_args() {
        let args = vec![
            OsString::from("--other"),
            OsString::from(RESTORE_FLAG),
            OsString::from(r"C:\tmp\state.json"),
        ];
        assert_eq!(
            restore_path_from_args(args),
            Some(PathBuf::from(r"C:\tmp\state.json"))
        );
        assert_eq!(
            restore_path_from_args(vec![OsString::from("--other")]),
            None
        );
        assert_eq!(
            restore_path_from_args(vec![OsString::from(RESTORE_FLAG)]),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn non_utf8_args_do_not_panic() {
        use std::os::windows::ffi::OsStringExt;

        let path = OsString::from_wide(&[0xD800]);
        let args = vec![OsString::from(RESTORE_FLAG), path.clone()];
        assert_eq!(restore_path_from_args(args), Some(PathBuf::from(path)));
    }

    #[test]
    fn load_once_ignores_missing_and_removes_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_once(&dir.path().join("missing.json")), None);

        let path = dir.path().join("corrupt.json");
        fs::write(&path, b"not json").unwrap();
        assert_eq!(load_once(&path), None);
        assert!(!path.exists());
    }

    #[test]
    fn load_once_returns_state_and_deletes_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let state = sample_state();
        fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(load_once(&path), Some(state));
        assert!(!path.exists());
    }

    #[test]
    fn spawn_restart_writes_json_and_passes_flag() {
        let dir = tempfile::tempdir().unwrap();
        let elevation = MockElevation::new(Ok(()));
        let program = PathBuf::from(r"C:\Program Files\RBU\rbu-gui.exe");
        let state = sample_state();
        spawn_restart_in(dir.path(), &program, &state, &elevation).unwrap();

        let calls = elevation.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let (recorded_program, args) = &calls[0];
        assert_eq!(recorded_program, &program);
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], RESTORE_FLAG);
        let path = PathBuf::from(&args[1]);
        assert!(
            path.starts_with(dir.path()),
            "handoff staged outside the private root: {}",
            path.display()
        );
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("restart-"));
        let decoded: RestartState = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(decoded, state);
        drop(calls);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn spawn_restart_removes_file_when_elevation_fails() {
        let dir = tempfile::tempdir().unwrap();
        let elevation = MockElevation::new(Err(ElevationError::Cancelled));
        let program = PathBuf::from(r"C:\RBU\rbu-gui.exe");
        assert_eq!(
            spawn_restart_in(dir.path(), &program, &sample_state(), &elevation),
            Err(ElevationError::Cancelled)
        );

        let calls = elevation.calls.lock().unwrap();
        let path = PathBuf::from(&calls[0].1[1]);
        assert!(!path.exists());
    }

    #[test]
    fn post_scan_restores_selection_focus_and_wizard() {
        let mut model = AppListModel::default();
        model.set_apps(vec![app("a"), app("b"), app("c")]);
        let state = RestartState {
            tab: Tab::Startup,
            search: "a".into(),
            filters: Filters {
                hide_system: false,
                show_store: false,
                ..Filters::default()
            },
            sort: SortSpec {
                key: SortKey::Size,
                ascending: false,
            },
            theme: ThemeSetting::Dark,
            selected: vec!["a".into(), "b".into()],
            focused: Some("a".into()),
            wizard: Some(WizardResume {
                app_ids: vec!["a".into(), "c".into()],
                step: WizardStep::Options,
                options: WizardOptions {
                    quiet: false,
                    restore_point: false,
                    kill_locking: true,
                    backup_registry: false,
                    ..WizardOptions::default()
                },
            }),
        };
        let mut pending = Some(state);
        let mut wizard = WizardState::default();
        let mut tab = Tab::Applications;
        let mut theme = ThemeSetting::System;

        apply_pre_scan(pending.as_ref().unwrap(), &mut tab, &mut theme, &mut model);
        apply_after_scan(&mut model, &mut wizard, &mut pending);

        assert_eq!(tab, Tab::Startup);
        assert_eq!(theme, ThemeSetting::Dark);
        assert_eq!(model.search, "a");
        assert!(!model.filters.hide_system);
        assert!(!model.filters.show_store);
        assert_eq!(
            model.sort,
            SortSpec {
                key: SortKey::Size,
                ascending: false
            }
        );
        assert_eq!(
            model
                .selected
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["a", "b"],
            "off-filter selection restored from the restart snapshot stays selected"
        );
        assert_eq!(model.focused.as_deref(), Some("a"));
        assert!(wizard.open);
        assert_eq!(wizard.step, WizardStep::Options);
        assert!(!wizard.options.quiet);
        // The elevated snapshot's per-run choices beat the fresh run's defaults.
        assert!(!wizard.options.restore_point);
        assert!(wizard.options.kill_locking);
        assert!(!wizard.options.backup_registry);
        assert_eq!(
            wizard
                .apps
                .iter()
                .map(|app| app.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(pending.is_none());
    }

    #[test]
    fn active_wizard_steps_clamp_to_review() {
        for step in [
            WizardStep::Running,
            WizardStep::Leftovers,
            WizardStep::Done,
            WizardStep::Review,
        ] {
            let mut model = AppListModel::default();
            model.set_apps(vec![app("a")]);
            let mut wizard = WizardState::default();
            let mut pending = Some(RestartState {
                wizard: Some(WizardResume {
                    app_ids: vec!["a".into()],
                    step,
                    ..WizardResume::default()
                }),
                ..RestartState::default()
            });
            apply_after_scan(&mut model, &mut wizard, &mut pending);
            assert_eq!(wizard.step, WizardStep::Review);
        }
    }

    #[test]
    fn pending_restore_fires_only_once() {
        let mut model = AppListModel::default();
        model.set_apps(vec![app("a")]);
        let mut wizard = WizardState::default();
        let mut pending = Some(RestartState {
            wizard: Some(WizardResume {
                app_ids: vec!["a".into()],
                step: WizardStep::Review,
                ..WizardResume::default()
            }),
            ..RestartState::default()
        });

        apply_after_scan(&mut model, &mut wizard, &mut pending);
        assert!(wizard.open);
        wizard.close();
        apply_after_scan(&mut model, &mut wizard, &mut pending);
        assert!(!wizard.open);
    }

    #[test]
    fn unmatched_wizard_ids_do_not_reopen() {
        let mut model = AppListModel::default();
        model.set_apps(vec![app("a")]);
        let mut wizard = WizardState::default();
        let mut pending = Some(RestartState {
            wizard: Some(WizardResume {
                app_ids: vec!["missing".into()],
                ..WizardResume::default()
            }),
            ..RestartState::default()
        });

        apply_after_scan(&mut model, &mut wizard, &mut pending);
        assert!(!wizard.open);
        assert!(pending.is_none());
    }
}
