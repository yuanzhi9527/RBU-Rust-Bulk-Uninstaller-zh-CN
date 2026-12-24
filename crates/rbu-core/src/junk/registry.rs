//! Registry candidate discovery.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::junk::model::{JunkFailure, JunkKind};
use crate::junk::paths::name_variants;
use crate::model::AppEntry;
use crate::ports::{RegistryHive, RegistryKey, RegistryReader, RegistryView};
use crate::safety::RegistryRole;
use crate::util::{
    exe_path_from_command, expand_env_vars, is_publisher_name, normalize_name_key,
    normalize_path_key, path_is_within,
};

pub(super) struct ScannedRegistry {
    pub app_index: usize,
    pub key: RegistryKey,
    pub kind: JunkKind,
    pub role: RegistryRole,
    pub target: Option<PathBuf>,
}

pub(super) fn collect(
    reader: &dyn RegistryReader,
    apps: &[AppEntry],
    failures: &mut Vec<JunkFailure>,
) -> Vec<ScannedRegistry> {
    // Read the four Software roots once and match every removed app against
    // that snapshot, instead of enumerating all subkeys once per app.
    let roots = RegistryRootsSnapshot::capture(reader);
    let mut publisher_children: HashMap<(usize, String), Vec<(String, RegistryKey)>> =
        HashMap::new();
    let mut found = Vec::new();
    for (app_index, app) in apps.iter().enumerate() {
        if let Some(key) = &app.registry_key {
            match reader.key_exists(key) {
                Ok(true) => found.push(ScannedRegistry {
                    app_index,
                    key: key.clone(),
                    kind: JunkKind::UninstallRegistryKey,
                    role: RegistryRole::UninstallKey,
                    target: None,
                }),
                Ok(false) => {}
                Err(error) => failures.push(JunkFailure {
                    label: key.path.clone(),
                    message: error.to_string(),
                }),
            }
        }
        collect_app_keys(
            reader,
            app,
            app_index,
            &roots,
            &mut publisher_children,
            &mut found,
        );
    }
    found
}

struct AppKeyRoot {
    children: Vec<(String, RegistryKey)>,
}

struct RegistryRootsSnapshot {
    roots: Vec<AppKeyRoot>,
}

impl RegistryRootsSnapshot {
    fn capture(reader: &dyn RegistryReader) -> Self {
        let roots = [
            (RegistryHive::Hkcu, r"Software"),
            (RegistryHive::Hklm, r"Software"),
            (RegistryHive::Hklm, r"Software\WOW6432Node"),
            (RegistryHive::Hkcu, r"Software\WOW6432Node"),
        ];
        let roots = roots
            .into_iter()
            .map(|(hive, root)| {
                let root_key = RegistryKey::new(hive, RegistryView::Native64, root);
                let children = reader
                    .subkeys(&root_key)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|child| {
                        let key = root_key.child(&child);
                        (normalize_name_key(&child), key)
                    })
                    .collect();
                AppKeyRoot { children }
            })
            .collect();
        Self { roots }
    }
}

fn collect_app_keys(
    reader: &dyn RegistryReader,
    app: &AppEntry,
    app_index: usize,
    roots: &RegistryRootsSnapshot,
    publisher_children: &mut HashMap<(usize, String), Vec<(String, RegistryKey)>>,
    found: &mut Vec<ScannedRegistry>,
) {
    let variants = name_variants(app);
    let publisher = app.publisher.as_deref().map(normalize_name_key);
    for (root_index, root) in roots.roots.iter().enumerate() {
        for (child_name, child_key) in &root.children {
            if publisher
                .as_deref()
                .is_some_and(|publisher| is_publisher_name(child_name, publisher))
            {
                // Expand a publisher key once even when several apps share it.
                let grandchildren = publisher_children
                    .entry((root_index, child_name.clone()))
                    .or_insert_with(|| {
                        reader
                            .subkeys(child_key)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|grandchild| {
                                let key = child_key.child(&grandchild);
                                (normalize_name_key(&grandchild), key)
                            })
                            .collect()
                    });
                for (grandchild_name, grandchild_key) in grandchildren.iter() {
                    if variants.contains(grandchild_name) {
                        found.push(ScannedRegistry {
                            app_index,
                            key: grandchild_key.clone(),
                            kind: JunkKind::AppRegistryKey,
                            role: RegistryRole::AppKey,
                            target: None,
                        });
                    }
                }
                continue;
            }
            if variants.contains(child_name) {
                found.push(ScannedRegistry {
                    app_index,
                    key: child_key.clone(),
                    kind: JunkKind::AppRegistryKey,
                    role: RegistryRole::AppKey,
                    target: None,
                });
            }
        }
    }
}

pub(super) fn collect_services(
    reader: &dyn RegistryReader,
    apps: &[AppEntry],
    failures: &mut Vec<JunkFailure>,
) -> Vec<ScannedRegistry> {
    let root = RegistryKey::new(
        RegistryHive::Hklm,
        RegistryView::Native64,
        r"SYSTEM\CurrentControlSet\Services",
    );
    let services = match reader.subkeys(&root) {
        Ok(services) => services,
        Err(error) if error.is_access_denied() => Vec::new(),
        Err(error) => {
            failures.push(JunkFailure {
                label: "services".into(),
                message: error.to_string(),
            });
            Vec::new()
        }
    };
    let mut found = Vec::new();
    for service in services {
        let key = root.child(&service);
        let Ok(values) = reader.values(&key) else {
            continue;
        };
        let Some(image) = values
            .iter()
            .find(|value| value.name.eq_ignore_ascii_case("ImagePath"))
            .and_then(|value| value.as_str())
        else {
            continue;
        };
        let expanded = expand_env_vars(image.trim());
        let Some(exe) = exe_path_from_command(&expanded) else {
            continue;
        };
        let target = exe;
        for (app_index, app) in apps.iter().enumerate() {
            let Some(install) = &app.install_location else {
                continue;
            };
            if path_is_within(&normalize_path_key(&target), &normalize_path_key(install)) {
                found.push(ScannedRegistry {
                    app_index,
                    key: key.clone(),
                    kind: JunkKind::Service,
                    role: RegistryRole::Other,
                    target: Some(target.clone()),
                });
                break;
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AppSource;
    use crate::ports::{RegistryValue, RegistryValueKind};
    use crate::test_support::{string_value, MockRegistry};

    fn app() -> AppEntry {
        let mut app = AppEntry::new("a", "Acme Editor", AppSource::Registry);
        app.publisher = Some("Acme".into());
        app.registry_key = Some(RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native64,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\AcmeEditor",
        ));
        app
    }

    #[test]
    fn finds_exact_uninstall_and_publisher_app_keys() {
        let app = app();
        let uninstall = app.registry_key.clone().unwrap();
        let publisher =
            RegistryKey::new(RegistryHive::Hkcu, RegistryView::Native64, r"Software\Acme");
        let app_key = publisher.child("Acme Editor");
        let registry = MockRegistry::new()
            .with_key(app_key.clone(), vec![])
            .with_key(uninstall.clone(), vec![])
            .with_key(publisher, vec![]);
        let mut failures = Vec::new();
        let found = collect(&registry, &[app], &mut failures);
        let keys: Vec<_> = found
            .iter()
            .map(|candidate| candidate.key.clone())
            .collect();
        assert!(keys.contains(&uninstall));
        assert!(keys.contains(&app_key));
        assert!(failures.is_empty());
    }

    #[test]
    fn finds_services_pointing_inside_install_location() {
        let temp = tempfile::TempDir::new().unwrap();
        let install = temp.path().join(r"Program Files\Acme");
        let mut app = AppEntry::new("a", "Acme", AppSource::Registry);
        app.install_location = Some(install.clone());
        let root = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"SYSTEM\CurrentControlSet\Services",
        );
        let service = root.child("AcmeSvc");
        let registry = MockRegistry::new()
            .with_key(
                service.clone(),
                vec![RegistryValue {
                    name: "ImagePath".into(),
                    kind: RegistryValueKind::ExpandString,
                    data: crate::ports::RegistryData::String(format!(
                        "\"{}\\acme.exe\" /service",
                        install.display()
                    )),
                }],
            )
            .with_key(root, vec![]);
        let mut failures = Vec::new();
        let found = collect_services(&registry, &[app], &mut failures);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, service);
    }

    #[test]
    fn helper_string_value_is_available() {
        let value = string_value("DisplayName", "Acme");
        assert_eq!(
            value.data,
            crate::ports::RegistryData::String("Acme".into())
        );
    }
}
