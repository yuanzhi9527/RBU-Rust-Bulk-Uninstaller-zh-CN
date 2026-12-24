//! Epic Games Launcher game manifests.
//!
//! The launcher writes one JSON `.item` file per installed game under
//! `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests`. RBU reads those files
//! through the [`FileSystem`] seam and never runs the launcher or any helper.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;

use crate::error::ProviderError;
use crate::model::{AppEntry, AppSource};
use crate::ports::{AppProvider, FileSystem};
use crate::util::expand_env_vars;

/// Protocol prefix Epic registers for launcher actions.
const UNINSTALL_SCHEME: &str = "com.epicgames.launcher://apps";

/// Discovers installed games from Epic Games Launcher `.item` manifests.
pub struct EpicAppProvider {
    fs: Arc<dyn FileSystem>,
    manifests: Option<PathBuf>,
}

impl EpicAppProvider {
    pub fn new(fs: Arc<dyn FileSystem>, manifests: Option<PathBuf>) -> Self {
        Self { fs, manifests }
    }
}

impl AppProvider for EpicAppProvider {
    fn name(&self) -> &'static str {
        "epic"
    }

    fn discover(&self) -> Result<Vec<AppEntry>, ProviderError> {
        let Some(root) = self.manifests.as_deref() else {
            return Ok(Vec::new());
        };
        if !self.fs.is_dir(root) {
            return Ok(Vec::new());
        }
        let entries = match self.fs.read_dir(root) {
            Ok(entries) => entries,
            Err(error) => return Err(ProviderError::new("epic", error)),
        };

        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        for entry in entries {
            if !entry.is_file {
                continue;
            }
            let is_manifest = entry
                .path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("item"));
            if !is_manifest {
                continue;
            }
            let contents = match self.fs.read_to_string(&entry.path) {
                Ok(contents) => contents,
                Err(error) => {
                    tracing::warn!(
                        path = %entry.path.display(),
                        error = %error,
                        "failed to read Epic manifest"
                    );
                    continue;
                }
            };
            let Some(manifest) = parse_manifest(&contents) else {
                tracing::warn!(path = %entry.path.display(), "skipping malformed Epic manifest");
                continue;
            };
            if let Some(app) = entry_from_manifest(&manifest) {
                if seen.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        }
        Ok(apps)
    }
}

/// The subset of an Epic `.item` manifest RBU needs.
#[derive(Debug, Default, Deserialize)]
struct Manifest {
    #[serde(rename = "AppName", default)]
    app_name: Option<String>,
    #[serde(rename = "DisplayName", default)]
    display_name: Option<String>,
    #[serde(rename = "AppVersion", default)]
    app_version: Option<String>,
    #[serde(rename = "InstallLocation", default)]
    install_location: Option<String>,
    /// Epic writes this as a JSON number; accept a number or numeric string.
    #[serde(rename = "InstallSize", default)]
    install_size: Option<serde_json::Value>,
    #[serde(rename = "CatalogItemId", default)]
    catalog_item_id: Option<String>,
    #[serde(rename = "AppCategories", default)]
    categories: Vec<String>,
    #[serde(rename = "TechnicalType", default)]
    technical_type: Option<String>,
    #[serde(rename = "bIsDlc", default)]
    is_dlc: Option<bool>,
    #[serde(rename = "bIsIncompleteInstall", default)]
    incomplete: Option<bool>,
    #[serde(rename = "bIsRedistributable", default)]
    redistributable: Option<bool>,
    #[serde(rename = "UninstallActionPath", default)]
    uninstall_action_path: Option<String>,
    #[serde(rename = "Metadata", default)]
    metadata: Option<serde_json::Value>,
}

fn parse_manifest(contents: &str) -> Option<Manifest> {
    serde_json::from_str(contents.trim_start_matches('\u{feff}')).ok()
}

fn entry_from_manifest(manifest: &Manifest) -> Option<AppEntry> {
    if manifest.incomplete.unwrap_or(false)
        || manifest.is_dlc.unwrap_or(false)
        || manifest.redistributable.unwrap_or(false)
        || is_dlc_category(manifest)
    {
        return None;
    }

    // `AppName` is the launcher's stable key and the value used by the
    // uninstall URI. Fall back to the catalog item id for unusual manifests.
    let app_name = clean(manifest.app_name.as_deref())
        .or_else(|| clean(manifest.catalog_item_id.as_deref()))?;
    let display_name = clean(manifest.display_name.as_deref()).unwrap_or_else(|| app_name.clone());
    let install_location = clean(manifest.install_location.as_deref())?;

    let mut app = AppEntry::new(format!("epic:{app_name}"), display_name, AppSource::Epic);
    app.version = clean(manifest.app_version.as_deref());
    app.install_location = Some(PathBuf::from(expand_env_vars(&install_location)));
    app.estimated_size_bytes = manifest.install_size.as_ref().and_then(json_u64);
    app.uninstall_string = Some(uninstall_command(manifest, &app_name));
    Some(app)
}

fn is_dlc_category(manifest: &Manifest) -> bool {
    manifest
        .technical_type
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("dlc"))
        || manifest.categories.iter().any(|category| {
            matches!(
                category.trim().to_ascii_lowercase().as_str(),
                "dlc" | "addon" | "addons" | "expansion"
            )
        })
}

fn uninstall_command(manifest: &Manifest, app_name: &str) -> String {
    if let Some(path) = uninstall_action_path(manifest).and_then(real_uninstaller) {
        return path.to_owned();
    }
    format!("{UNINSTALL_SCHEME}/{app_name}?action=uninstall")
}

/// A manifest-level uninstaller path, when one is present and executable.
fn uninstall_action_path(manifest: &Manifest) -> Option<&str> {
    manifest.uninstall_action_path.as_deref().or_else(|| {
        manifest
            .metadata
            .as_ref()?
            .get("UninstallActionPath")?
            .as_str()
    })
}

/// Manifest fields are occasionally placeholder paths rather than programs.
fn real_uninstaller(path: &str) -> Option<&str> {
    let path = path.trim();
    (!path.is_empty() && path.to_ascii_lowercase().ends_with(".exe")).then_some(path)
}

fn json_u64(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse::<u64>().ok())
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::RealFileSystem;
    use crate::test_support::InMemoryFileSystem;
    use std::path::Path;

    const ROOT: &str = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";

    fn item(name: &str) -> PathBuf {
        Path::new(ROOT).join(name)
    }

    fn provider(fs: InMemoryFileSystem) -> EpicAppProvider {
        EpicAppProvider::new(Arc::new(fs), Some(PathBuf::from(ROOT)))
    }

    #[test]
    fn parses_a_valid_manifest() {
        let fs = InMemoryFileSystem::new().with_text(
            item("Fortnite.item"),
            include_str!("../../../../tests/fixtures/epic/Fortnite.item"),
        );

        let apps = provider(fs).discover().unwrap();

        assert_eq!(apps.len(), 1);
        let app = &apps[0];
        assert_eq!(app.id, "epic:Fortnite");
        assert_eq!(app.display_name, "Fortnite");
        assert_eq!(
            app.version.as_deref(),
            Some("++Fortnite+Release-29.10-CL-32058932")
        );
        assert_eq!(app.estimated_size_bytes, Some(987_654_321));
        assert_eq!(
            app.install_location.as_deref(),
            Some(Path::new(r"C:\Program Files\Epic Games\Fortnite"))
        );
        assert_eq!(
            app.uninstall_string.as_deref(),
            Some("com.epicgames.launcher://apps/Fortnite?action=uninstall")
        );
        assert_eq!(app.source, AppSource::Epic);

        let manifest = parse_manifest(include_str!(
            "../../../../tests/fixtures/epic/Fortnite.item"
        ))
        .unwrap();
        assert_eq!(
            manifest.catalog_item_id.as_deref(),
            Some("4fe75bbc5a674f4f9b356b5c90567da5")
        );
    }

    #[test]
    fn skips_dlc_and_incomplete_manifests() {
        let fs = InMemoryFileSystem::new()
            .with_text(
                item("FortniteDlc.item"),
                include_str!("../../../../tests/fixtures/epic/FortniteDlc.item"),
            )
            .with_text(
                item("IncompleteInstall.item"),
                include_str!("../../../../tests/fixtures/epic/IncompleteInstall.item"),
            );

        assert!(provider(fs).discover().unwrap().is_empty());
    }

    #[test]
    fn malformed_manifest_is_skipped_without_failing_discovery() {
        let fs = InMemoryFileSystem::new()
            .with_text(
                item("Fortnite.item"),
                include_str!("../../../../tests/fixtures/epic/Fortnite.item"),
            )
            .with_text(
                item("Malformed.item"),
                include_str!("../../../../tests/fixtures/epic/Malformed.item"),
            );

        let apps = provider(fs).discover().unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].id, "epic:Fortnite");
    }

    #[test]
    fn missing_install_location_is_skipped() {
        let fs = InMemoryFileSystem::new().with_text(
            item("MissingLocation.item"),
            include_str!("../../../../tests/fixtures/epic/MissingLocation.item"),
        );

        assert!(provider(fs).discover().unwrap().is_empty());
    }

    #[test]
    fn missing_manifest_root_is_not_an_error() {
        let empty = EpicAppProvider::new(
            Arc::new(InMemoryFileSystem::new()),
            Some(PathBuf::from(ROOT)),
        );
        assert!(empty.discover().unwrap().is_empty());

        let unconfigured = EpicAppProvider::new(Arc::new(RealFileSystem), None);
        assert!(unconfigured.discover().unwrap().is_empty());
    }

    #[test]
    fn ignores_files_that_are_not_item_manifests() {
        let fs = InMemoryFileSystem::new()
            .with_text(item("readme.txt"), "not a manifest")
            .with_text(item("Fortnite.item.bak"), "not a manifest");

        assert!(provider(fs).discover().unwrap().is_empty());
    }

    #[test]
    fn tolerates_a_utf8_bom() {
        let contents = format!(
            "\u{feff}{}",
            include_str!("../../../../tests/fixtures/epic/Fortnite.item")
        );
        let manifest = parse_manifest(&contents).unwrap();
        assert_eq!(manifest.app_name.as_deref(), Some("Fortnite"));
    }

    #[test]
    fn uses_a_manifest_uninstaller_when_one_is_recorded() {
        let manifest = parse_manifest(
            r#"{
                "AppName": "Example",
                "DisplayName": "Example Game",
                "InstallLocation": "C:\\Games\\Example",
                "UninstallActionPath": "C:\\Games\\Example\\uninstall.exe"
            }"#,
        )
        .unwrap();

        let app = entry_from_manifest(&manifest).unwrap();
        assert_eq!(
            app.uninstall_string.as_deref(),
            Some(r"C:\Games\Example\uninstall.exe")
        );
    }
}
