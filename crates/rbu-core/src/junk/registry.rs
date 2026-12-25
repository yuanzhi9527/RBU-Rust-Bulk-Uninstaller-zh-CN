//! Registry candidate discovery.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::junk::model::{JunkFailure, JunkKind};
use crate::model::AppEntry;
use crate::ports::{RegistryHive, RegistryKey, RegistryReader, RegistryView};
use crate::safety::{ConfidenceLevel, RegistryRole};
use crate::util::{
    app_name_variants_full, exe_path_from_command, expand_env_vars, is_publisher_name,
    names_match, normalize_name_key, normalize_path_key, path_is_within,
};

pub(super) struct ScannedRegistry {
    pub app_index: usize,
    pub key: RegistryKey,
    pub kind: JunkKind,
    pub role: RegistryRole,
    pub target: Option<PathBuf>,
    /// Set for single-value candidates: the value name inside `key`.
    pub value: Option<String>,
    /// Confidence ceiling for evidence that must not default-select
    /// (RunOnce entries may be post-uninstall cleanup).
    pub cap: Option<ConfidenceLevel>,
}

impl ScannedRegistry {
    fn key(app_index: usize, key: RegistryKey, kind: JunkKind, role: RegistryRole) -> Self {
        Self {
            app_index,
            key,
            kind,
            role,
            target: None,
            value: None,
            cap: None,
        }
    }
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
                Ok(true) => found.push(ScannedRegistry::key(
                    app_index,
                    key.clone(),
                    JunkKind::UninstallRegistryKey,
                    RegistryRole::UninstallKey,
                )),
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
        collect_app_keys_by_path(reader, app, app_index, &roots, &mut found);
    }
    found.extend(collect_values(reader, apps, failures));
    found.extend(collect_msi_keys(reader, apps));
    found.extend(collect_com_keys(reader, apps));
    found.extend(collect_event_log_keys(reader, apps));
    found
}

fn name_matches_any(name: &str, variants: &[String]) -> bool {
    variants.iter().any(|variant| names_match(name, variant))
}

fn inside_install(app: &AppEntry, path: &PathBuf) -> bool {
    app.install_location.as_deref().is_some_and(|install| {
        path_is_within(&normalize_path_key(path), &normalize_path_key(install))
    })
}

fn value_string<'a>(
    values: &'a [crate::ports::RegistryValue],
    name: &str,
) -> Option<&'a str> {
    values
        .iter()
        .find(|value| value.name.eq_ignore_ascii_case(name))
        .and_then(|value| value.as_str())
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
            (
                RegistryHive::Hkcu,
                r"Software\Classes\VirtualStore\MACHINE\SOFTWARE",
            ),
            (
                RegistryHive::Hkcu,
                r"Software\Classes\VirtualStore\MACHINE\SOFTWARE\WOW6432Node",
            ),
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
    let variants = app_name_variants_full(app);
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
                    if name_matches_any(grandchild_name, &variants) {
                        found.push(ScannedRegistry::key(
                            app_index,
                            grandchild_key.clone(),
                            JunkKind::AppRegistryKey,
                            RegistryRole::AppKey,
                        ));
                    }
                }
                continue;
            }
            if name_matches_any(child_name, &variants) {
                found.push(ScannedRegistry::key(
                    app_index,
                    child_key.clone(),
                    JunkKind::AppRegistryKey,
                    RegistryRole::AppKey,
                ));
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
                let mut scanned = ScannedRegistry::key(
                    app_index,
                    key.clone(),
                    JunkKind::Service,
                    RegistryRole::Other,
                );
                scanned.target = Some(target.clone());
                found.push(scanned);
                break;
            }
        }
    }
    found
}

/// Value names that conventionally hold an install or executable path.
/// A Software key carrying one of these pointing into the install location
/// belongs to the removed app even when its name does not match.
const PATH_VALUE_NAMES: &[&str] = &[
    "installdir",
    "install_dir",
    "installpath",
    "install_path",
    "installlocation",
    "targetdir",
    "apppath",
    "path",
    "exepath",
    "executable",
    "exe64",
    "exe32",
    "javahome",
    "home",
    "directory",
    "location",
];

fn collect_app_keys_by_path(
    reader: &dyn RegistryReader,
    app: &AppEntry,
    app_index: usize,
    roots: &RegistryRootsSnapshot,
    found: &mut Vec<ScannedRegistry>,
) {
    if app.install_location.is_none() {
        return;
    }
    let publisher = app.publisher.as_deref().map(normalize_name_key);
    for root in &roots.roots {
        for (child_name, child_key) in &root.children {
            if matches!(
                child_name.as_str(),
                "microsoft" | "wow6432node" | "classes" | "policies" | "registeredapplications"
            ) {
                continue;
            }
            let mut keys = vec![child_key.clone()];
            if publisher
                .as_deref()
                .is_some_and(|publisher| is_publisher_name(child_name, publisher))
            {
                if let Ok(grandchildren) = reader.subkeys(child_key) {
                    keys.extend(grandchildren.iter().map(|name| child_key.child(name)));
                }
            }
            for key in keys {
                let Ok(values) = reader.values(&key) else {
                    continue;
                };
                for value in &values {
                    if !PATH_VALUE_NAMES
                        .contains(&value.name.to_ascii_lowercase().as_str())
                    {
                        continue;
                    }
                    let Some(data) = value.as_str() else { continue };
                    let expanded = expand_env_vars(data.trim().trim_matches('"'));
                    let candidate = exe_path_from_command(&expanded)
                        .unwrap_or_else(|| PathBuf::from(expanded.trim()));
                    if inside_install(app, &candidate) {
                        let mut scanned = ScannedRegistry::key(
                            app_index,
                            key.clone(),
                            JunkKind::AppRegistryKey,
                            RegistryRole::AppKeyByPath,
                        );
                        scanned.target = Some(candidate);
                        found.push(scanned);
                        break;
                    }
                }
            }
        }
    }
}

/// Single-value leftovers proven by an explicit path into the install
/// location: startup entries, firewall rules, compatibility flags and
/// Installer Folders records, plus RegisteredApplications entries proven by
/// name and capability path.
fn collect_values(
    reader: &dyn RegistryReader,
    apps: &[AppEntry],
    failures: &mut Vec<JunkFailure>,
) -> Vec<ScannedRegistry> {
    let mut found = Vec::new();

    let mut run_keys = Vec::new();
    for hive in [RegistryHive::Hkcu, RegistryHive::Hklm] {
        for wow in ["", r"WOW6432Node\"] {
            for leaf in ["Run", "RunOnce"] {
                run_keys.push((
                    RegistryKey::new(
                        hive,
                        RegistryView::Native64,
                        format!(r"Software\{wow}Microsoft\Windows\CurrentVersion\{leaf}"),
                    ),
                    leaf == "RunOnce",
                ));
            }
        }
    }
    for (key, run_once) in &run_keys {
        let Ok(values) = reader.values(key) else {
            continue;
        };
        for value in &values {
            let Some(data) = value.as_str() else { continue };
            let Some(exe) = exe_path_from_command(data) else {
                continue;
            };
            for (app_index, app) in apps.iter().enumerate() {
                if inside_install(app, &exe) {
                    let mut scanned = ScannedRegistry::key(
                        app_index,
                        key.clone(),
                        JunkKind::StartupRegistryValue,
                        RegistryRole::RegistryValue,
                    );
                    scanned.value = Some(value.name.clone());
                    scanned.target = Some(exe.clone());
                    if *run_once {
                        scanned.cap = Some(ConfidenceLevel::Questionable);
                    }
                    found.push(scanned);
                    break;
                }
            }
        }
    }

    let firewall = RegistryKey::new(
        RegistryHive::Hklm,
        RegistryView::Native64,
        r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules",
    );
    if let Ok(values) = reader.values(&firewall) {
        for value in &values {
            let Some(data) = value.as_str() else { continue };
            let Some(app_path) = firewall_app_path(data) else {
                continue;
            };
            for (app_index, app) in apps.iter().enumerate() {
                if inside_install(app, &app_path) {
                    let mut scanned = ScannedRegistry::key(
                        app_index,
                        firewall.clone(),
                        JunkKind::FirewallRule,
                        RegistryRole::RegistryValue,
                    );
                    scanned.value = Some(value.name.clone());
                    scanned.target = Some(app_path.clone());
                    found.push(scanned);
                    break;
                }
            }
        }
    }

    for hive in [RegistryHive::Hkcu, RegistryHive::Hklm] {
        for leaf in ["Layers", r"Compatibility Assistant\Store"] {
            let key = RegistryKey::new(
                hive,
                RegistryView::Native64,
                format!(
                    r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\{leaf}"
                ),
            );
            let Ok(values) = reader.values(&key) else {
                continue;
            };
            for value in &values {
                let exe = PathBuf::from(expand_env_vars(value.name.trim().trim_matches('"')));
                for (app_index, app) in apps.iter().enumerate() {
                    if inside_install(app, &exe) {
                        let mut scanned = ScannedRegistry::key(
                            app_index,
                            key.clone(),
                            JunkKind::AppCompatEntry,
                            RegistryRole::RegistryValue,
                        );
                        scanned.value = Some(value.name.clone());
                        scanned.target = Some(exe.clone());
                        found.push(scanned);
                        break;
                    }
                }
            }
        }
    }

    let installer_folders = RegistryKey::new(
        RegistryHive::Hklm,
        RegistryView::Native64,
        r"Software\Microsoft\Windows\CurrentVersion\Installer\Folders",
    );
    if let Ok(values) = reader.values(&installer_folders) {
        for value in &values {
            let folder = PathBuf::from(expand_env_vars(value.name.trim()));
            for (app_index, app) in apps.iter().enumerate() {
                if inside_install(app, &folder) {
                    let mut scanned = ScannedRegistry::key(
                        app_index,
                        installer_folders.clone(),
                        JunkKind::InstallerFolderEntry,
                        RegistryRole::RegistryValue,
                    );
                    scanned.value = Some(value.name.clone());
                    scanned.target = Some(folder.clone());
                    found.push(scanned);
                    break;
                }
            }
        }
    }

    for hive in [RegistryHive::Hkcu, RegistryHive::Hklm] {
        let key = RegistryKey::new(
            hive,
            RegistryView::Native64,
            r"Software\RegisteredApplications",
        );
        let Ok(values) = reader.values(&key) else {
            continue;
        };
        for value in &values {
            let Some(data) = value.as_str() else { continue };
            for (app_index, app) in apps.iter().enumerate() {
                let variants = app_name_variants_full(app);
                let publisher = app
                    .publisher
                    .as_deref()
                    .map(normalize_name_key)
                    .unwrap_or_default();
                let name_hit = variants
                    .iter()
                    .filter(|variant| **variant != publisher)
                    .any(|variant| names_match(&value.name, variant));
                // The capability path must also carry an app-name segment,
                // so a same-named value for another product is not claimed.
                let path_hit = data
                    .split('\\')
                    .any(|segment| name_matches_any(segment, &variants));
                if !name_hit || !path_hit {
                    continue;
                }
                let mut scanned = ScannedRegistry::key(
                    app_index,
                    key.clone(),
                    JunkKind::RegisteredApplication,
                    RegistryRole::RegistryValue,
                );
                scanned.value = Some(value.name.clone());
                found.push(scanned);
                if let Some(parent) = data.trim().strip_suffix(r"\Capabilities") {
                    let capabilities = RegistryKey::new(hive, RegistryView::Native64, parent);
                    if reader.key_exists(&capabilities).unwrap_or(false) {
                        found.push(ScannedRegistry::key(
                            app_index,
                            capabilities,
                            JunkKind::AppRegistryKey,
                            RegistryRole::AppKey,
                        ));
                    }
                }
                break;
            }
        }
    }

    let _ = failures;
    found
}

/// Extract the `App=` path from a firewall rule value.
pub(crate) fn firewall_app_path(data: &str) -> Option<PathBuf> {
    for part in data.split('|') {
        if let Some(path) = part.strip_prefix("App=") {
            let expanded = expand_env_vars(path.trim().trim_matches('"'));
            if !expanded.is_empty() {
                return Some(PathBuf::from(expanded));
            }
        }
    }
    None
}

/// MSI packed GUID: the first three groups reversed, the rest nibble-swapped.
pub(crate) fn packed_msi_guid(guid: &str) -> Option<String> {
    let guid = guid.trim().trim_matches(['{', '}']);
    let groups: Vec<&str> = guid.split('-').collect();
    if groups.len() != 5
        || groups
            .iter()
            .any(|group| !group.chars().all(|c| c.is_ascii_hexdigit()))
        || groups[0].len() != 8
        || groups[1].len() != 4
        || groups[2].len() != 4
        || groups[3].len() != 4
        || groups[4].len() != 12
    {
        return None;
    }
    let mut packed = String::with_capacity(32);
    for group in &groups[..3] {
        packed.extend(group.chars().rev());
    }
    for group in &groups[3..] {
        let chars: Vec<char> = group.chars().collect();
        for pair in chars.chunks(2) {
            packed.push(pair[1]);
            packed.push(pair[0]);
        }
    }
    Some(packed.to_ascii_uppercase())
}

fn app_product_guid(app: &AppEntry) -> Option<String> {
    if let Some(rest) = app.id.strip_prefix("msi:") {
        if packed_msi_guid(rest).is_some() {
            return Some(rest.to_string());
        }
    }
    let leaf = app
        .registry_key
        .as_ref()?
        .path
        .rsplit('\\')
        .next()?
        .to_string();
    packed_msi_guid(&leaf).map(|_| leaf)
}

fn collect_msi_keys(reader: &dyn RegistryReader, apps: &[AppEntry]) -> Vec<ScannedRegistry> {
    let mut found = Vec::new();
    for (app_index, app) in apps.iter().enumerate() {
        let Some(guid) = app_product_guid(app) else {
            continue;
        };
        let Some(packed) = packed_msi_guid(&guid) else {
            continue;
        };
        let mut parents = vec![
            r"Software\Classes\Installer\Products".to_string(),
            r"Software\Classes\Installer\Features".to_string(),
            r"Software\Classes\Installer\Patches".to_string(),
        ];
        let user_data = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"Software\Microsoft\Windows\CurrentVersion\Installer\UserData",
        );
        if let Ok(sids) = reader.subkeys(&user_data) {
            for sid in sids {
                parents.push(format!(
                    r"Software\Microsoft\Windows\CurrentVersion\Installer\UserData\{sid}\Products"
                ));
                parents.push(format!(
                    r"Software\Microsoft\Windows\CurrentVersion\Installer\UserData\{sid}\Patches"
                ));
            }
        }
        for parent in parents {
            let key = RegistryKey::new(
                RegistryHive::Hklm,
                RegistryView::Native64,
                format!(r"{parent}\{packed}"),
            );
            if reader.key_exists(&key).unwrap_or(false) {
                found.push(ScannedRegistry::key(
                    app_index,
                    key,
                    JunkKind::MsiInstallerKey,
                    RegistryRole::MsiInstallerKey,
                ));
            }
        }
    }
    found
}

/// COM CLSID/TypeLib keys whose server binary lives in the install
/// location. Questionable by role: a registration may be shared with a
/// sibling product, so these never default-select.
fn collect_com_keys(reader: &dyn RegistryReader, apps: &[AppEntry]) -> Vec<ScannedRegistry> {
    let mut found = Vec::new();
    if !apps.iter().any(|app| app.install_location.is_some()) {
        return found;
    }
    let mut budget = 40_000_usize;
    for hive in [RegistryHive::Hklm, RegistryHive::Hkcu] {
        for wow in ["", r"WOW6432Node\"] {
            for class in ["CLSID", "TypeLib"] {
                let root = RegistryKey::new(
                    hive,
                    RegistryView::Native64,
                    format!(r"Software\{wow}Classes\{class}"),
                );
                let Ok(children) = reader.subkeys(&root) else {
                    continue;
                };
                for child in children {
                    if budget == 0 {
                        return found;
                    }
                    budget -= 1;
                    if !child.starts_with('{') || child.contains("-0000-") {
                        continue;
                    }
                    let key = root.child(&child);
                    let server = if class == "CLSID" {
                        reader
                            .values(&key.child("InprocServer32"))
                            .ok()
                            .and_then(|values| {
                                value_string(&values, "").map(str::to_string)
                            })
                    } else {
                        type_lib_server(reader, &key)
                    };
                    let Some(server) = server else { continue };
                    let server_path =
                        PathBuf::from(expand_env_vars(server.trim().trim_matches('"')));
                    for (app_index, app) in apps.iter().enumerate() {
                        if inside_install(app, &server_path) {
                            let mut scanned = ScannedRegistry::key(
                                app_index,
                                key.clone(),
                                JunkKind::ComRegistryKey,
                                RegistryRole::ComKey,
                            );
                            scanned.target = Some(server_path.clone());
                            found.push(scanned);
                            break;
                        }
                    }
                }
            }
        }
    }
    found
}

fn type_lib_server(reader: &dyn RegistryReader, key: &RegistryKey) -> Option<String> {
    for version in reader.subkeys(key).ok()? {
        let zero = key.child(&version).child("0");
        for arch in ["win64", "win32"] {
            if let Ok(values) = reader.values(&zero.child(arch)) {
                if let Some(path) = value_string(&values, "") {
                    return Some(path.to_string());
                }
            }
        }
    }
    None
}

fn collect_event_log_keys(
    reader: &dyn RegistryReader,
    apps: &[AppEntry],
) -> Vec<ScannedRegistry> {
    let mut found = Vec::new();
    let root = RegistryKey::new(
        RegistryHive::Hklm,
        RegistryView::Native64,
        r"SYSTEM\CurrentControlSet\Services\EventLog\Application",
    );
    let Ok(children) = reader.subkeys(&root) else {
        return found;
    };
    for child in children {
        let key = root.child(&child);
        let Ok(values) = reader.values(&key) else {
            continue;
        };
        let Some(message_file) = value_string(&values, "EventMessageFile") else {
            continue;
        };
        let first = message_file.split(';').next().unwrap_or_default();
        let path = PathBuf::from(expand_env_vars(first.trim().trim_matches('"')));
        for (app_index, app) in apps.iter().enumerate() {
            if !inside_install(app, &path) {
                continue;
            }
            let variants = app_name_variants_full(app);
            if !name_matches_any(&child, &variants) {
                continue;
            }
            let mut scanned = ScannedRegistry::key(
                app_index,
                key.clone(),
                JunkKind::EventLogKey,
                RegistryRole::EventLogKey,
            );
            scanned.target = Some(path.clone());
            found.push(scanned);
            break;
        }
    }
    found
}

/// Re-prove a registry candidate against the live registry before deletion.
/// A candidate cached in a report must not delete a value or key that has
/// since been repointed at another application.
pub(crate) fn revalidate(
    reader: &dyn RegistryReader,
    app: &AppEntry,
    kind: JunkKind,
    key: &RegistryKey,
    value_name: Option<&str>,
) -> Result<(), String> {
    match kind {
        JunkKind::StartupRegistryValue => {
            let data = read_value(reader, key, value_name)?;
            let exe = exe_path_from_command(&data)
                .ok_or_else(|| "startup value no longer names an executable".to_string())?;
            inside_install(app, &exe)
                .then_some(())
                .ok_or_else(|| "startup value no longer points into the install location".into())
        }
        JunkKind::FirewallRule => {
            let data = read_value(reader, key, value_name)?;
            let path = firewall_app_path(&data)
                .ok_or_else(|| "firewall rule no longer names an application".to_string())?;
            inside_install(app, &path)
                .then_some(())
                .ok_or_else(|| "firewall rule no longer points into the install location".into())
        }
        JunkKind::AppCompatEntry | JunkKind::InstallerFolderEntry => {
            let name = value_name.ok_or_else(|| "candidate has no value name".to_string())?;
            // The value must still exist and still name a path inside the
            // install location.
            read_value(reader, key, Some(name))?;
            let path = PathBuf::from(expand_env_vars(name.trim().trim_matches('"')));
            inside_install(app, &path)
                .then_some(())
                .ok_or_else(|| "registry value no longer points into the install location".into())
        }
        JunkKind::RegisteredApplication => {
            let data = read_value(reader, key, value_name)?;
            let variants = app_name_variants_full(app);
            data.split('\\')
                .any(|segment| name_matches_any(segment, &variants))
                .then_some(())
                .ok_or_else(|| "registered application no longer names the removed app".into())
        }
        JunkKind::MsiInstallerKey => {
            let leaf = key.path.rsplit('\\').next().unwrap_or_default();
            let expected = app_product_guid(app)
                .and_then(|guid| packed_msi_guid(&guid))
                .ok_or_else(|| "removed app has no MSI product GUID".to_string())?;
            leaf.eq_ignore_ascii_case(&expected)
                .then_some(())
                .ok_or_else(|| "MSI key does not match the removed product GUID".into())
        }
        JunkKind::ComRegistryKey => {
            let is_clsid = key
                .path
                .to_ascii_lowercase()
                .contains(r"\classes\clsid\");
            let server = if is_clsid {
                reader
                    .values(&key.child("InprocServer32"))
                    .ok()
                    .and_then(|values| value_string(&values, "").map(str::to_string))
            } else {
                type_lib_server(reader, key)
            }
            .ok_or_else(|| "COM server registration is gone".to_string())?;
            let path = PathBuf::from(expand_env_vars(server.trim().trim_matches('"')));
            inside_install(app, &path)
                .then_some(())
                .ok_or_else(|| "COM server no longer points into the install location".into())
        }
        JunkKind::EventLogKey => {
            let values = reader
                .values(key)
                .map_err(|error| error.to_string())?;
            let message_file = value_string(&values, "EventMessageFile")
                .ok_or_else(|| "event log source has no message file".to_string())?;
            let first = message_file.split(';').next().unwrap_or_default();
            let path = PathBuf::from(expand_env_vars(first.trim().trim_matches('"')));
            inside_install(app, &path)
                .then_some(())
                .ok_or_else(|| "event log source no longer points into the install location".into())
        }
        JunkKind::AppRegistryKey => {
            // Name-matched keys are re-judged by the safety engine; a
            // path-proven key must still carry a path value into the
            // install location when its name alone would not match.
            let leaf = key.path.rsplit('\\').next().unwrap_or_default();
            let variants = app_name_variants_full(app);
            if name_matches_any(leaf, &variants) {
                return Ok(());
            }
            let values = reader.values(key).map_err(|error| error.to_string())?;
            for value in &values {
                if !PATH_VALUE_NAMES.contains(&value.name.to_ascii_lowercase().as_str()) {
                    continue;
                }
                let Some(data) = value.as_str() else { continue };
                let expanded = expand_env_vars(data.trim().trim_matches('"'));
                let candidate = exe_path_from_command(&expanded)
                    .unwrap_or_else(|| PathBuf::from(expanded.trim()));
                if inside_install(app, &candidate) {
                    return Ok(());
                }
            }
            Err("registry key no longer points into the install location".into())
        }
        _ => Ok(()),
    }
}

fn read_value(
    reader: &dyn RegistryReader,
    key: &RegistryKey,
    value_name: Option<&str>,
) -> Result<String, String> {
    let name = value_name.ok_or_else(|| "candidate has no value name".to_string())?;
    let values = reader.values(key).map_err(|error| error.to_string())?;
    value_string(&values, name)
        .map(str::to_string)
        .ok_or_else(|| "registry value no longer exists".to_string())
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
    fn installed_app() -> AppEntry {
        let mut app = AppEntry::new("a", "Acme Editor", AppSource::Registry);
        app.publisher = Some("Acme".into());
        app.install_location = Some(PathBuf::from(r"C:\Program Files\Acme Editor"));
        app
    }

    #[test]
    fn packed_msi_guid_matches_windows_layout() {
        assert_eq!(
            packed_msi_guid("{12345678-1234-1234-1234-1234567890AB}").as_deref(),
            Some("876543214321432121432143658709BA")
        );
        assert!(packed_msi_guid("not-a-guid").is_none());
    }

    #[test]
    fn value_scanners_find_explicit_path_leftovers() {
        let app = installed_app();
        let run = RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native64,
            r"Software\Microsoft\Windows\CurrentVersion\Run",
        );
        let run_once = RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native64,
            r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
        );
        let firewall = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules",
        );
        let layers = RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native64,
            r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers",
        );
        let registry = MockRegistry::new()
            .with_key(
                run,
                vec![string_value(
                    "AcmeEditor",
                    r#""C:\Program Files\Acme Editor\acme.exe" /tray"#,
                )],
            )
            .with_key(
                run_once,
                vec![string_value(
                    "AcmeCleanup",
                    r"C:\Program Files\Acme Editor\cleanup.exe",
                )],
            )
            .with_key(
                firewall,
                vec![string_value(
                    "Rule1",
                    r"v2.10|Action=Allow|App=C:\Program Files\Acme Editor\acme.exe|Name=Acme|",
                )],
            )
            .with_key(
                layers,
                vec![string_value(
                    r"C:\Program Files\Acme Editor\acme.exe",
                    "~ RUNASADMIN",
                )],
            );
        let mut failures = Vec::new();
        let found = collect_values(&registry, &[app], &mut failures);
        let kinds: Vec<_> = found.iter().map(|item| item.kind).collect();
        assert!(kinds.contains(&JunkKind::StartupRegistryValue));
        assert!(kinds.contains(&JunkKind::FirewallRule));
        assert!(kinds.contains(&JunkKind::AppCompatEntry));
        let run_once_item = found
            .iter()
            .find(|item| item.value.as_deref() == Some("AcmeCleanup"))
            .expect("run-once entry");
        assert_eq!(run_once_item.cap, Some(ConfidenceLevel::Questionable));
    }

    #[test]
    fn msi_and_com_and_eventlog_keys_are_found() {
        let mut app = installed_app();
        app.id = "msi:{12345678-1234-1234-1234-1234567890AB}".into();
        let products = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"Software\Classes\Installer\Products\876543214321432121432143658709BA",
        );
        let clsid_root = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"Software\Classes\CLSID",
        );
        let clsid = clsid_root.child("{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}");
        let inproc = clsid.child("InprocServer32");
        let event_root = RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"SYSTEM\CurrentControlSet\Services\EventLog\Application",
        );
        let event = event_root.child("Acme Editor");
        let registry = MockRegistry::new()
            .with_key(products.clone(), vec![])
            .with_key(clsid_root, vec![])
            .with_key(clsid.clone(), vec![])
            .with_key(
                inproc,
                vec![string_value(
                    "",
                    r"C:\Program Files\Acme Editor\acmecom.dll",
                )],
            )
            .with_key(event_root, vec![])
            .with_key(
                event.clone(),
                vec![string_value(
                    "EventMessageFile",
                    r"C:\Program Files\Acme Editor\acme.exe",
                )],
            );
        let apps = [app];
        assert_eq!(collect_msi_keys(&registry, &apps).len(), 1);
        let com = collect_com_keys(&registry, &apps);
        assert_eq!(com.len(), 1);
        assert_eq!(com[0].key, clsid);
        let events = collect_event_log_keys(&registry, &apps);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].key, event);
    }

    #[test]
    fn revalidate_rejects_repointed_values() {
        let app = installed_app();
        let run = RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native64,
            r"Software\Microsoft\Windows\CurrentVersion\Run",
        );
        let registry = MockRegistry::new().with_key(
            run.clone(),
            vec![string_value("AcmeEditor", r"C:\Other\other.exe")],
        );
        assert!(revalidate(
            &registry,
            &app,
            JunkKind::StartupRegistryValue,
            &run,
            Some("AcmeEditor")
        )
        .is_err());
    }
}
