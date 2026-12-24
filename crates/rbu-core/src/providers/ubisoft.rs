//! Ubisoft Connect installed-game registry entries.
//!
//! Ubisoft Connect keeps one key per installed title under
//! `HKLM\SOFTWARE\Ubisoft\Launcher\Installs\<installId>`. The values usually
//! carry the install directory and version; the display name is derived from
//! the final directory segment when the launcher does not store one.

use std::collections::HashSet;
use std::sync::Arc;

use crate::error::ProviderError;
use crate::model::{AppEntry, AppSource};
use crate::ports::{AppProvider, RegistryKey, RegistryReader, RegistryValue, RegistryView};
use crate::util::stable_id;

use super::game_registry::{
    leaf_name, path_value, scan, size_bytes, string_value, view_tag, GameRoot,
};

const UBISOFT_ROOT: &str = r"Software\Ubisoft\Launcher\Installs";

const ROOTS: [GameRoot; 2] = [
    GameRoot {
        view: RegistryView::Native32,
        path: UBISOFT_ROOT,
    },
    GameRoot {
        view: RegistryView::Native64,
        path: UBISOFT_ROOT,
    },
];

/// Discovers Ubisoft Connect games from the launcher registry.
pub struct UbisoftAppProvider {
    registry: Arc<dyn RegistryReader>,
}

impl UbisoftAppProvider {
    pub fn new(registry: Arc<dyn RegistryReader>) -> Self {
        Self { registry }
    }
}

impl AppProvider for UbisoftAppProvider {
    fn name(&self) -> &'static str {
        "ubisoft"
    }

    fn discover(&self) -> Result<Vec<AppEntry>, ProviderError> {
        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        for (key, values) in scan(self.registry.as_ref(), "ubisoft", &ROOTS)? {
            if let Some(app) = entry(&key, &values) {
                if seen.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        }
        Ok(apps)
    }
}

fn entry(key: &RegistryKey, values: &[RegistryValue]) -> Option<AppEntry> {
    let install_location = path_value(values, &["InstallDir", "InstallLocation", "Path"])?;
    let install_text = install_location.to_string_lossy();
    let display_name = string_value(values, &["DisplayName", "GameName", "Title"])
        .or_else(|| leaf_name(&install_text).map(ToOwned::to_owned))?;

    let install_id = leaf_name(&key.path).map(ToOwned::to_owned);
    let id = install_id.map_or_else(
        || stable_id("ubisoft", &[view_tag(key.view), &key.path]),
        |install_id| format!("ubisoft:{install_id}"),
    );

    let mut app = AppEntry::new(id, display_name, AppSource::Ubisoft);
    app.publisher = Some("Ubisoft".to_owned());
    app.install_location = Some(install_location);
    app.version = string_value(values, &["Version", "DisplayVersion"]);
    app.uninstall_string = string_value(values, &["UninstallString", "Uninstaller", "Uninstall"]);
    app.estimated_size_bytes = size_bytes(values);
    Some(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{RegistryError, RegistryHive};
    use crate::test_support::{dword_value, string_value as value, MockRegistry};

    fn root(view: RegistryView) -> RegistryKey {
        RegistryKey::new(RegistryHive::Hklm, view, UBISOFT_ROOT)
    }

    fn provider(registry: MockRegistry) -> UbisoftAppProvider {
        UbisoftAppProvider::new(Arc::new(registry))
    }

    #[test]
    fn derives_the_display_name_from_the_install_directory() {
        let key = root(RegistryView::Native32).child("635");
        let registry = MockRegistry::new().with_key(
            key,
            vec![
                value(
                    "InstallDir",
                    r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games\Assassin's Creed Valhalla",
                ),
                value("Version", "1.5.3"),
                value(
                    "UninstallString",
                    r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games\Assassin's Creed Valhalla\uninstall.exe",
                ),
            ],
        );

        let apps = provider(registry).discover().unwrap();

        assert_eq!(apps.len(), 1);
        let app = &apps[0];
        assert_eq!(app.id, "ubisoft:635");
        assert_eq!(app.display_name, "Assassin's Creed Valhalla");
        assert_eq!(app.publisher.as_deref(), Some("Ubisoft"));
        assert_eq!(app.version.as_deref(), Some("1.5.3"));
        assert_eq!(
            app.install_location.as_deref(),
            Some(std::path::Path::new(
                r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games\Assassin's Creed Valhalla"
            ))
        );
        assert!(app
            .uninstall_string
            .as_deref()
            .is_some_and(|command| command.ends_with("uninstall.exe")));
        assert_eq!(app.source, AppSource::Ubisoft);
    }

    #[test]
    fn prefers_an_explicit_display_name_and_reads_size() {
        let key = root(RegistryView::Native32).child("42");
        let registry = MockRegistry::new().with_key(
            key,
            vec![
                value("DisplayName", "Prince of Persia"),
                value("InstallDir", r"D:\Ubisoft\PoP"),
                dword_value("EstimatedSize", 512),
            ],
        );

        let apps = provider(registry).discover().unwrap();
        assert_eq!(apps[0].display_name, "Prince of Persia");
        assert_eq!(apps[0].estimated_size_bytes, Some(512 * 1024));
    }

    #[test]
    fn scans_both_registry_views() {
        let registry = MockRegistry::new()
            .with_key(
                root(RegistryView::Native32).child("1"),
                vec![value("InstallDir", r"D:\Ubisoft\Game32")],
            )
            .with_key(
                root(RegistryView::Native64).child("2"),
                vec![value("InstallDir", r"D:\Ubisoft\Game64")],
            );

        assert_eq!(provider(registry).discover().unwrap().len(), 2);
    }

    #[test]
    fn skips_entries_without_an_install_directory() {
        let registry = MockRegistry::new()
            .with_key(
                root(RegistryView::Native32).child("1"),
                vec![value("Version", "1.0")],
            )
            .with_key(
                root(RegistryView::Native32).child("2"),
                vec![value("DisplayName", "No Directory")],
            );

        assert!(provider(registry).discover().unwrap().is_empty());
    }

    #[test]
    fn missing_root_and_denied_root_are_not_errors() {
        assert!(provider(MockRegistry::new()).discover().unwrap().is_empty());

        let denied = MockRegistry::new().with_failure(
            root(RegistryView::Native32),
            RegistryError::new(5, "denied"),
        );
        assert!(provider(denied).discover().unwrap().is_empty());
    }
}
