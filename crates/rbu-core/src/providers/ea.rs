//! EA App / Origin installed-game registry entries.
//!
//! EA keeps one key per installed title under `EA Games` and, on newer
//! clients, below the `Electronic Arts` subtree. Both registry views are
//! scanned because the launcher has shipped as 32- and 64-bit software.

use std::collections::HashSet;
use std::sync::Arc;

use crate::error::ProviderError;
use crate::model::{AppEntry, AppSource};
use crate::ports::{AppProvider, RegistryKey, RegistryReader, RegistryValue, RegistryView};
use crate::util::{normalize_name_key, normalize_path_key, stable_id};

use super::game_registry::{
    leaf_name, path_value, scan, size_bytes, string_value, view_tag, GameRoot,
};

const EA_GAMES: &str = r"Software\EA Games";
const EA_TITLES: &str = r"Software\Electronic Arts\EA Games";
const ELECTRONIC_ARTS: &str = r"Software\Electronic Arts";

const ROOTS: [GameRoot; 6] = [
    GameRoot {
        view: RegistryView::Native32,
        path: EA_GAMES,
    },
    GameRoot {
        view: RegistryView::Native64,
        path: EA_GAMES,
    },
    GameRoot {
        view: RegistryView::Native32,
        path: EA_TITLES,
    },
    GameRoot {
        view: RegistryView::Native64,
        path: EA_TITLES,
    },
    GameRoot {
        view: RegistryView::Native32,
        path: ELECTRONIC_ARTS,
    },
    GameRoot {
        view: RegistryView::Native64,
        path: ELECTRONIC_ARTS,
    },
];

/// Discovers EA App and Origin games from the launcher registry.
pub struct EaAppProvider {
    registry: Arc<dyn RegistryReader>,
}

impl EaAppProvider {
    pub fn new(registry: Arc<dyn RegistryReader>) -> Self {
        Self { registry }
    }
}

impl AppProvider for EaAppProvider {
    fn name(&self) -> &'static str {
        "ea"
    }

    fn discover(&self) -> Result<Vec<AppEntry>, ProviderError> {
        let mut seen_ids = HashSet::new();
        let mut seen_titles = HashSet::new();
        let mut apps = Vec::new();
        for (key, values) in scan(self.registry.as_ref(), "ea", &ROOTS)? {
            let Some(app) = entry(&key, &values) else {
                continue;
            };
            if let Some(location) = &app.install_location {
                let title = (
                    normalize_path_key(location),
                    normalize_name_key(&app.display_name),
                );
                if !seen_titles.insert(title) {
                    continue;
                }
            }
            if seen_ids.insert(app.id.clone()) {
                apps.push(app);
            }
        }
        Ok(apps)
    }
}

fn entry(key: &RegistryKey, values: &[RegistryValue]) -> Option<AppEntry> {
    let display_name = string_value(values, &["DisplayName", "ProductName", "GameName"])
        .or_else(|| leaf_name(&key.path).map(ToOwned::to_owned))?;
    if is_component_name(&display_name) {
        return None;
    }
    let install_location = path_value(
        values,
        &["Install Dir", "InstallDir", "InstallLocation", "Path"],
    )?;

    let id = stable_id("ea", &[view_tag(key.view), &key.path]);
    let mut app = AppEntry::new(id, display_name, AppSource::Ea);
    app.publisher = Some("Electronic Arts".to_owned());
    app.install_location = Some(install_location);
    app.version = string_value(values, &["Version", "DisplayVersion", "ProductVersion"]);
    app.uninstall_string = string_value(values, &["UninstallString", "Uninstaller", "Uninstall"]);
    app.estimated_size_bytes = size_bytes(values);
    Some(app)
}

/// Launcher/runtime keys share the `Electronic Arts` subtree with games.
fn is_component_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "ea core"
            | "ea shared"
            | "ea desktop"
            | "ea app"
            | "ea connect"
            | "ea games"
            | "origin"
            | "electronic arts"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{RegistryError, RegistryHive};
    use crate::test_support::{dword_value, string_value as value, MockRegistry};

    fn root(view: RegistryView, path: &'static str) -> RegistryKey {
        RegistryKey::new(RegistryHive::Hklm, view, path)
    }

    fn provider(registry: MockRegistry) -> EaAppProvider {
        EaAppProvider::new(Arc::new(registry))
    }

    fn game(name: &str, path: &str) -> Vec<RegistryValue> {
        vec![
            value("DisplayName", name),
            value("Install Dir", path),
            value("Version", "1.2.3"),
            value(
                "UninstallString",
                r"C:\Program Files\EA Games\Game\uninstall.exe",
            ),
        ]
    }

    #[test]
    fn maps_a_typical_ea_games_entry() {
        let key = root(RegistryView::Native32, EA_GAMES).child("Battlefield 4");
        let mut values = game("Battlefield 4", r"C:\Program Files\EA Games\Battlefield 4");
        values.push(dword_value("EstimatedSize", 2048));

        let apps = provider(MockRegistry::new().with_key(key, values))
            .discover()
            .unwrap();

        assert_eq!(apps.len(), 1);
        let app = &apps[0];
        assert!(app.id.starts_with("ea:"));
        assert_eq!(app.display_name, "Battlefield 4");
        assert_eq!(app.publisher.as_deref(), Some("Electronic Arts"));
        assert_eq!(app.version.as_deref(), Some("1.2.3"));
        assert_eq!(
            app.install_location.as_deref(),
            Some(std::path::Path::new(
                r"C:\Program Files\EA Games\Battlefield 4"
            ))
        );
        assert_eq!(
            app.uninstall_string.as_deref(),
            Some(r"C:\Program Files\EA Games\Game\uninstall.exe")
        );
        assert_eq!(app.estimated_size_bytes, Some(2 * 1024 * 1024));
        assert_eq!(app.source, AppSource::Ea);
    }

    #[test]
    fn scans_the_electronic_arts_title_root() {
        let key = root(RegistryView::Native64, EA_TITLES).child("Mass Effect");
        let registry = MockRegistry::new().with_key(
            key,
            game(
                "Mass Effect",
                r"C:\Program Files\Electronic Arts\Mass Effect",
            ),
        );

        let apps = provider(registry).discover().unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].display_name, "Mass Effect");
    }

    #[test]
    fn dedupes_titles_reported_by_overlapping_roots() {
        let location = r"C:\Program Files\EA Games\The Sims 4";
        let registry = MockRegistry::new()
            .with_key(
                root(RegistryView::Native32, EA_GAMES).child("The Sims 4"),
                game("The Sims 4", location),
            )
            .with_key(
                root(RegistryView::Native32, EA_TITLES).child("The Sims 4"),
                game("The Sims 4", location),
            );

        assert_eq!(provider(registry).discover().unwrap().len(), 1);
    }

    #[test]
    fn falls_back_to_the_key_name_for_the_display_name() {
        let key = root(RegistryView::Native32, EA_GAMES).child("Plants vs Zombies");
        let registry = MockRegistry::new().with_key(
            key,
            vec![value(
                "Install Dir",
                r"C:\Program Files\EA Games\Plants vs Zombies",
            )],
        );

        let apps = provider(registry).discover().unwrap();
        assert_eq!(apps[0].display_name, "Plants vs Zombies");
    }

    #[test]
    fn skips_launcher_components_and_entries_without_a_location() {
        let registry = MockRegistry::new()
            .with_key(
                root(RegistryView::Native32, ELECTRONIC_ARTS).child("EA Core"),
                game("EA Core", r"C:\Program Files\Electronic Arts\EA Core"),
            )
            .with_key(
                root(RegistryView::Native32, EA_GAMES).child("No Location"),
                vec![value("DisplayName", "No Location")],
            );

        assert!(provider(registry).discover().unwrap().is_empty());
    }

    #[test]
    fn missing_root_and_denied_root_are_not_errors() {
        assert!(provider(MockRegistry::new()).discover().unwrap().is_empty());

        let denied = MockRegistry::new().with_failure(
            root(RegistryView::Native32, EA_GAMES),
            RegistryError::new(5, "denied"),
        );
        assert!(provider(denied).discover().unwrap().is_empty());
    }
}
