//! GOG Galaxy installed-game registry entries.
//!
//! GOG writes one key per installed game under
//! `HKLM\SOFTWARE\GOG.com\Games\<gameID>`. The 32-bit view maps onto
//! `WOW6432Node`; the 64-bit view is checked as well for native installs.

use std::collections::HashSet;
use std::sync::Arc;

use crate::error::ProviderError;
use crate::model::{AppEntry, AppSource};
use crate::ports::{AppProvider, RegistryKey, RegistryReader, RegistryValue, RegistryView};
use crate::util::stable_id;

use super::game_registry::{
    leaf_name, path_value, scan, size_bytes, string_value, u64_value, view_tag, GameRoot,
};

const GOG_ROOT: &str = r"Software\GOG.com\Games";

const ROOTS: [GameRoot; 2] = [
    GameRoot {
        view: RegistryView::Native32,
        path: GOG_ROOT,
    },
    GameRoot {
        view: RegistryView::Native64,
        path: GOG_ROOT,
    },
];

/// Discovers GOG Galaxy games from the machine-wide launcher registry.
pub struct GogAppProvider {
    registry: Arc<dyn RegistryReader>,
}

impl GogAppProvider {
    pub fn new(registry: Arc<dyn RegistryReader>) -> Self {
        Self { registry }
    }
}

impl AppProvider for GogAppProvider {
    fn name(&self) -> &'static str {
        "gog"
    }

    fn discover(&self) -> Result<Vec<AppEntry>, ProviderError> {
        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        for (key, values) in scan(self.registry.as_ref(), "gog", &ROOTS)? {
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
    let display_name = string_value(values, &["gameName", "GameName", "DisplayName"])?;
    let install_location = path_value(values, &["path", "installPath", "InstallLocation"])?;
    let game_id = string_value(values, &["gameID", "GameID"])
        .or_else(|| u64_value(values, &["gameID", "GameID"]).map(|id| id.to_string()))
        .or_else(|| leaf_name(&key.path).map(ToOwned::to_owned));
    let id = game_id.map_or_else(
        || stable_id("gog", &[view_tag(key.view), &key.path]),
        |game_id| format!("gog:{game_id}"),
    );

    let mut app = AppEntry::new(id, display_name, AppSource::Gog);
    app.install_location = Some(install_location);
    app.version = string_value(values, &["version", "Version"]);
    app.uninstall_string = string_value(
        values,
        &["uninstallCommand", "UninstallString", "uninstaller"],
    );
    app.estimated_size_bytes = size_bytes(values);
    Some(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{RegistryError, RegistryHive};
    use crate::test_support::{dword_value, string_value as value, MockRegistry};

    fn root(view: RegistryView) -> RegistryKey {
        RegistryKey::new(RegistryHive::Hklm, view, GOG_ROOT)
    }

    fn provider(registry: MockRegistry) -> GogAppProvider {
        GogAppProvider::new(Arc::new(registry))
    }

    fn game(name: &str, path: &str) -> Vec<RegistryValue> {
        vec![
            value("gameName", name),
            value("path", path),
            value("version", "2.6.0"),
            value(
                "uninstallCommand",
                r"D:\GOG Games\Baldur's Gate II\unins000.exe",
            ),
        ]
    }

    #[test]
    fn maps_a_typical_gog_entry() {
        let key = root(RegistryView::Native32).child("1207658924");
        let mut values = game("Baldur's Gate II", r"D:\GOG Games\Baldur's Gate II");
        values.push(dword_value("totalSize", 4096));

        let apps = provider(MockRegistry::new().with_key(key, values))
            .discover()
            .unwrap();

        assert_eq!(apps.len(), 1);
        let app = &apps[0];
        assert_eq!(app.id, "gog:1207658924");
        assert_eq!(app.display_name, "Baldur's Gate II");
        assert_eq!(app.version.as_deref(), Some("2.6.0"));
        assert_eq!(
            app.install_location.as_deref(),
            Some(std::path::Path::new(r"D:\GOG Games\Baldur's Gate II"))
        );
        assert_eq!(
            app.uninstall_string.as_deref(),
            Some(r"D:\GOG Games\Baldur's Gate II\unins000.exe")
        );
        assert_eq!(app.estimated_size_bytes, Some(4096));
        assert_eq!(app.source, AppSource::Gog);
    }

    #[test]
    fn scans_both_registry_views() {
        let registry = MockRegistry::new()
            .with_key(
                root(RegistryView::Native32).child("1"),
                game("32-bit Game", r"C:\GOG Games\Game32"),
            )
            .with_key(
                root(RegistryView::Native64).child("2"),
                game("64-bit Game", r"C:\GOG Games\Game64"),
            );

        assert_eq!(provider(registry).discover().unwrap().len(), 2);
    }

    #[test]
    fn missing_name_or_location_is_skipped() {
        let registry = MockRegistry::new()
            .with_key(
                root(RegistryView::Native32).child("1"),
                vec![value("path", r"D:\GOG Games\Anonymous")],
            )
            .with_key(
                root(RegistryView::Native32).child("2"),
                vec![value("gameName", "No Location")],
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

    #[test]
    fn accepts_a_numeric_game_id() {
        let key = root(RegistryView::Native32).child("1207658924");
        let registry = MockRegistry::new().with_key(
            key,
            vec![
                dword_value("gameID", 1207658924),
                value("gameName", "Numeric Game"),
                value("path", r"D:\Games\Numeric"),
            ],
        );

        let apps = provider(registry).discover().unwrap();
        assert_eq!(apps[0].id, "gog:1207658924");
    }

    #[test]
    fn falls_back_to_the_subkey_as_the_game_id() {
        let key = root(RegistryView::Native32).child("998877");
        let registry = MockRegistry::new().with_key(
            key,
            vec![
                value("gameName", "Fallback Game"),
                value("path", r"D:\Games\Fallback"),
            ],
        );

        let apps = provider(registry).discover().unwrap();
        assert_eq!(apps[0].id, "gog:998877");
    }
}
