//! Confirmation state for removing dead uninstall registry keys.

use std::path::{Path, PathBuf};

use rbu_core::{AppEntry, DeadRegistryRemovalResult, RegistryHive, RegistryView};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadRegistryTarget {
    pub app_id: String,
    pub display_name: String,
    pub key_path: String,
    pub size_bytes: Option<u64>,
    pub install_location_exists: bool,
    pub requires_elevation: bool,
}

impl DeadRegistryTarget {
    pub fn from_app(app: &AppEntry, install_location_exists: bool) -> Option<Self> {
        let key = app.registry_key.as_ref()?;
        let hive = match key.hive {
            RegistryHive::Hklm => "HKLM",
            RegistryHive::Hkcu => "HKCU",
        };
        let view = match key.view {
            RegistryView::Native64 => "",
            RegistryView::Native32 => "（32 位）",
        };
        Some(Self {
            app_id: app.id.clone(),
            display_name: app.display_name.clone(),
            key_path: format!("{hive}{view}\\{}", key.path),
            size_bytes: app.estimated_size_bytes,
            install_location_exists,
            requires_elevation: key.hive == RegistryHive::Hklm,
        })
    }
}

#[derive(Default)]
pub struct DeadRegistryState {
    pub open: bool,
    pub targets: Vec<DeadRegistryTarget>,
    pub busy: bool,
    pub results: Option<Vec<DeadRegistryRemovalResult>>,
    pub error: Option<String>,
}

impl DeadRegistryState {
    pub fn begin(&mut self, targets: Vec<DeadRegistryTarget>) {
        if targets.is_empty() {
            return;
        }
        self.open = true;
        self.targets = targets;
        self.busy = false;
        self.results = None;
        self.error = None;
    }

    pub fn begin_remove(&mut self, elevated: bool) -> Option<Vec<String>> {
        if self.busy
            || self.targets.is_empty()
            || (self.targets.iter().any(|target| target.requires_elevation) && !elevated)
        {
            return None;
        }
        self.busy = true;
        self.error = None;
        Some(
            self.targets
                .iter()
                .map(|target| target.app_id.clone())
                .collect(),
        )
    }

    pub fn on_removed(&mut self, results: Vec<DeadRegistryRemovalResult>) {
        self.busy = false;
        self.results = Some(results);
    }

    pub fn on_failed(&mut self, message: String) {
        self.busy = false;
        self.error = Some(message);
    }

    pub fn close(&mut self) {
        if self.busy {
            return;
        }
        self.open = false;
        self.targets.clear();
        self.results = None;
        self.error = None;
    }

    pub fn removed_count(&self) -> usize {
        self.results.as_ref().map_or(0, |results| {
            results
                .iter()
                .filter(|result| result.error.is_none())
                .count()
        })
    }

    pub fn backup_dir(&self) -> Option<PathBuf> {
        self.results.as_ref()?.iter().find_map(|result| {
            result
                .backup_path
                .as_ref()
                .and_then(|path| path.parent().map(Path::to_path_buf))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbu_core::{AppSource, RegistryKey};

    fn target(hive: RegistryHive) -> DeadRegistryTarget {
        DeadRegistryTarget {
            app_id: "reg:1".into(),
            display_name: "Ghost".into(),
            key_path: r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\Ghost".into(),
            size_bytes: Some(100),
            install_location_exists: false,
            requires_elevation: hive == RegistryHive::Hklm,
        }
    }

    #[test]
    fn opens_and_confirms_without_elevation_for_hkcu() {
        let mut state = DeadRegistryState::default();
        state.begin(vec![target(RegistryHive::Hkcu)]);
        assert!(state.open);
        assert_eq!(
            state.begin_remove(false).unwrap(),
            vec!["reg:1".to_string()]
        );
        assert!(state.busy);
    }

    #[test]
    fn hklm_is_blocked_without_elevation() {
        let mut state = DeadRegistryState::default();
        state.begin(vec![target(RegistryHive::Hklm)]);
        assert!(state.begin_remove(false).is_none());
        assert!(!state.busy);
        assert_eq!(state.begin_remove(true).unwrap(), vec!["reg:1".to_string()]);
    }

    #[test]
    fn busy_modal_cannot_close_and_results_reset_busy() {
        let mut state = DeadRegistryState::default();
        state.begin(vec![target(RegistryHive::Hkcu)]);
        state.begin_remove(false).unwrap();
        state.close();
        assert!(state.open);
        state.on_removed(vec![DeadRegistryRemovalResult {
            app_id: "reg:1".into(),
            display_name: "Ghost".into(),
            key_path: "path".into(),
            backup_path: Some(PathBuf::from(r"C:\backups\dead\reg1\key.reg")),
            error: None,
        }]);
        assert!(!state.busy);
        assert_eq!(state.removed_count(), 1);
        assert_eq!(
            state.backup_dir(),
            Some(PathBuf::from(r"C:\backups\dead\reg1"))
        );
        state.close();
        assert!(!state.open);
    }

    #[test]
    fn target_uses_app_key_and_install_folder_state() {
        let mut app = AppEntry::new("reg:1", "Ghost", AppSource::Registry);
        app.registry_key = Some(RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native32,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Ghost",
        ));
        app.install_location = Some(PathBuf::from(r"C:\definitely-not-here-rbu"));
        let target = DeadRegistryTarget::from_app(&app, false).unwrap();
        assert!(target.requires_elevation);
        assert!(target.key_path.contains("HKLM (32-bit)"));
        assert!(!target.install_location_exists);
        // The precomputed answer is stored verbatim; no filesystem probe here.
        let target = DeadRegistryTarget::from_app(&app, true).unwrap();
        assert!(target.install_location_exists);
    }
}
