//! Registry denylist with one narrow exception for uninstall keys.

use crate::model::AppEntry;
use crate::ports::RegistryKey;
use crate::safety::RegistryRole;
use crate::util::{
    app_name_variants, app_name_variants_full, is_publisher_name, names_match, normalize_name_key,
};

const UNINSTALL_ROOTS: &[&str] = &[
    r"software\microsoft\windows\currentversion\uninstall",
    r"software\wow6432node\microsoft\windows\currentversion\uninstall",
];

const PROTECTED_PREFIXES: &[&str] = &[
    r"system",
    r"sam",
    r"security",
    r"software\microsoft",
    r"software\microsoft\windows",
    r"software\microsoft\windows nt",
    r"software\classes",
    r"software\policies",
    r"software\microsoft\windows\currentversion\run",
    r"software\wow6432node\microsoft",
    r"software\wow6432node\microsoft\windows",
    r"software\wow6432node\microsoft\windows nt",
    r"software\wow6432node\classes",
    r"software\wow6432node\policies",
];

/// Parent keys whose individual values may be leftover candidates. The
/// value itself is re-proven against the install location at cleanup time;
/// this list only bounds where value deletion may happen at all.
const VALUE_JUNK_PARENTS: &[&str] = &[
    r"software\microsoft\windows\currentversion\run",
    r"software\microsoft\windows\currentversion\runonce",
    r"software\wow6432node\microsoft\windows\currentversion\run",
    r"software\wow6432node\microsoft\windows\currentversion\runonce",
    r"system\currentcontrolset\services\sharedaccess\parameters\firewallpolicy\firewallrules",
    r"software\microsoft\windows nt\currentversion\appcompatflags\layers",
    r"software\microsoft\windows nt\currentversion\appcompatflags\compatibility assistant\store",
    r"software\microsoft\windows\currentversion\installer\folders",
    r"software\registeredapplications",
];

/// Parents of MSI installer record keys; the leaf must be the removed
/// product's packed GUID (checked by the caller through the role).
const MSI_INSTALLER_PARENTS: &[&str] = &[
    r"software\classes\installer\products",
    r"software\classes\installer\features",
    r"software\classes\installer\patches",
];

/// Reason a registry key must not be touched.
pub fn protected_registry_reason(
    key: &RegistryKey,
    app: &AppEntry,
    role: RegistryRole,
) -> Option<String> {
    let path = normalize_registry_path(&key.path);

    if role == RegistryRole::RegistryValue {
        return (!VALUE_JUNK_PARENTS.contains(&path.as_str()))
            .then(|| "registry value is not under an allowlisted leftover key".into());
    }

    if role == RegistryRole::MsiInstallerKey {
        let (parent, leaf) = path.rsplit_once('\\').unwrap_or_default();
        let user_data = parent.starts_with(
            r"software\microsoft\windows\currentversion\installer\userdata\",
        ) && (parent.ends_with(r"\products") || parent.ends_with(r"\patches"));
        if !MSI_INSTALLER_PARENTS.contains(&parent) && !user_data {
            return Some("MSI key is not under an installer record root".into());
        }
        if leaf.len() != 32 || !leaf.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some("MSI key leaf is not a packed product GUID".into());
        }
        return None;
    }

    if role == RegistryRole::ComKey {
        let (parent, leaf) = path.rsplit_once('\\').unwrap_or_default();
        let com_parent = matches!(
            parent,
            r"software\classes\clsid"
                | r"software\classes\typelib"
                | r"software\wow6432node\classes\clsid"
                | r"software\wow6432node\classes\typelib"
        );
        if !com_parent || !leaf.starts_with('{') || !leaf.ends_with('}') {
            return Some("COM key is not a CLSID/TypeLib GUID key".into());
        }
        return None;
    }

    if role == RegistryRole::EventLogKey {
        let (parent, leaf) = path.rsplit_once('\\').unwrap_or_default();
        if parent != r"system\currentcontrolset\services\eventlog\application" {
            return Some("event log key is not an Application source key".into());
        }
        let leaf = normalize_name_key(leaf);
        if !app_name_variants_full(app)
            .iter()
            .any(|variant| names_match(&leaf, variant))
        {
            return Some("event log source name does not match the removed application".into());
        }
        return None;
    }

    if role == RegistryRole::UninstallKey {
        let remainder = path
            .strip_prefix(&format!("{}\\", UNINSTALL_ROOTS[0]))
            .or_else(|| path.strip_prefix(&format!("{}\\", UNINSTALL_ROOTS[1])));
        if remainder.is_none_or(|leaf| leaf.is_empty() || leaf.contains('\\')) {
            return Some("uninstall key is not a direct child of the uninstall root".into());
        }
        if app.registry_key.as_ref() != Some(key) {
            return Some("uninstall key does not belong to the removed application".into());
        }
        return None;
    }

    // VirtualStore mirrors Software for legacy apps; judge the mirrored
    // path by the same rules as the real one.
    let path = path
        .strip_prefix(r"software\classes\virtualstore\machine\")
        .map(|rest| format!(r"software\{rest}"))
        .unwrap_or(path);

    for prefix in PROTECTED_PREFIXES {
        if path == *prefix || path.starts_with(&format!("{prefix}\\")) {
            return Some(format!("registry key is inside protected subtree {prefix}"));
        }
    }

    if path == "software" || path == "software\\wow6432node" {
        return Some("registry key is a registry root".into());
    }

    if role == RegistryRole::AppKeyByPath {
        // Proven by a path value at scan time and re-proven at cleanup; the
        // name only has to not be a bare publisher or a root component.
        let leaf = normalize_name_key(path.rsplit('\\').next().unwrap_or_default());
        let nested = path
            .strip_prefix(r"software\wow6432node\")
            .or_else(|| path.strip_prefix(r"software\"))
            .is_some_and(|relative| relative.contains('\\'));
        let publisher_like = app
            .publisher
            .as_deref()
            .is_some_and(|publisher| is_publisher_name(&leaf, publisher));
        if leaf.is_empty() || (publisher_like && !nested) {
            return Some("registry key is a bare publisher key".into());
        }
        return None;
    }

    if role == RegistryRole::AppKey {
        let leaf = normalize_name_key(path.rsplit('\\').next().unwrap_or_default());
        if leaf.is_empty() {
            return Some("registry key has no application component".into());
        }
        // Match the same name variants discovery proposes, never a bare
        // publisher name: "7-Zip 24.08 (x64)" owns "Software\7-Zip", and
        // "Acme Editor" owns "Software\AcmeEditor". A nested app key such as
        // "Software\StreamRift\StreamRift" is still owned by the app even
        // when its leaf matches the publisher prefix.
        let variants = app_name_variants_full(app);
        let publisher_key = app
            .publisher
            .as_deref()
            .map(normalize_name_key)
            .unwrap_or_default();
        let display_variants = app_name_variants(&app.display_name);
        let app_key = variants
            .iter()
            .filter(|variant| {
                **variant != publisher_key || display_variants.contains(variant)
            })
            .any(|variant| names_match(&leaf, variant));
        let publisher_like = app
            .publisher
            .as_deref()
            .is_some_and(|publisher| is_publisher_name(&leaf, publisher));
        let nested = path
            .strip_prefix(r"software\wow6432node\")
            .or_else(|| path.strip_prefix(r"software\"))
            .is_some_and(|relative| relative.contains('\\'));
        if !app_key || (publisher_like && !nested) {
            return Some("registry key name does not match the removed application".into());
        }
    }

    None
}

fn normalize_registry_path(path: &str) -> String {
    path.replace('/', "\\").trim_matches('\\').to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AppSource;
    use crate::ports::{RegistryHive, RegistryView};

    fn app() -> AppEntry {
        let mut app = AppEntry::new("a", "Demo", AppSource::Registry);
        app.registry_key = Some(RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{11111111-1111-1111-1111-111111111111}",
        ));
        app
    }

    #[test]
    fn allows_only_the_exact_uninstall_key() {
        let app = app();
        let key = app.registry_key.clone().unwrap();
        assert!(protected_registry_reason(&key, &app, RegistryRole::UninstallKey).is_none());
        let sibling = RegistryKey::new(
            key.hive,
            key.view,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Other",
        );
        assert!(protected_registry_reason(&sibling, &app, RegistryRole::UninstallKey).is_some());
    }

    #[test]
    fn publisher_only_app_key_is_blocked() {
        let mut app = app();
        app.publisher = Some("Acme".into());
        let key = RegistryKey::new(RegistryHive::Hkcu, RegistryView::Native64, r"Software\Acme");
        assert!(protected_registry_reason(&key, &app, RegistryRole::AppKey).is_some());
        let app_key = key.child("Demo");
        assert!(protected_registry_reason(&app_key, &app, RegistryRole::AppKey).is_none());
    }

    #[test]
    fn blocks_vendor_subtrees_under_software_microsoft() {
        // An application literally named "Office" must not unlock Microsoft's
        // shared user-settings subtree.
        let mut app = app();
        app.display_name = "Office".into();
        app.publisher = Some("Microsoft".into());
        for path in [
            r"Software\Microsoft\Office",
            r"Software\Microsoft\Office\16.0",
            r"Software\WOW6432Node\Microsoft\Office",
        ] {
            let key = RegistryKey::new(RegistryHive::Hkcu, RegistryView::Native64, path);
            assert!(
                protected_registry_reason(&key, &app, RegistryRole::AppKey).is_some(),
                "{path} should be blocked"
            );
        }
    }

    #[test]
    fn blocks_critical_hives_and_windows_subtrees() {
        let app = app();
        for path in [
            r"SYSTEM\CurrentControlSet\Services",
            r"SOFTWARE\Microsoft\Windows\CurrentVersion",
            r"SOFTWARE\Classes\CLSID",
            r"SOFTWARE\Policies\Microsoft",
        ] {
            let key = RegistryKey::new(RegistryHive::Hklm, RegistryView::Native64, path);
            assert!(
                protected_registry_reason(&key, &app, RegistryRole::Other).is_some(),
                "{path} should be blocked"
            );
        }
    }

    fn app_key(path: &str) -> RegistryKey {
        RegistryKey::new(RegistryHive::Hkcu, RegistryView::Native64, path)
    }

    #[test]
    fn versioned_display_name_allows_its_plain_app_key() {
        // The uninstaller writes "7-Zip 24.08 (x64)" but the settings key is
        // just "7-Zip"; discovery proposes it, so safety must not hard-block it.
        let mut app = app();
        app.display_name = "7-Zip 24.08 (x64)".into();
        app.publisher = Some("Igor Pavlov".into());
        for path in [r"Software\7-Zip", r"Software\7-zip"] {
            assert!(
                protected_registry_reason(&app_key(path), &app, RegistryRole::AppKey).is_none(),
                "{path} belongs to the removed application"
            );
        }
        assert!(
            protected_registry_reason(
                &app_key(r"Software\Igor Pavlov"),
                &app,
                RegistryRole::AppKey
            )
            .is_some(),
            "a bare publisher folder must stay blocked"
        );
        assert!(
            protected_registry_reason(&app_key(r"Software\Other"), &app, RegistryRole::AppKey)
                .is_some(),
            "an unrelated vendor key must stay blocked"
        );
    }

    #[test]
    fn punctuated_display_name_allows_its_app_key() {
        let mut app = app();
        app.display_name = "Notepad++ (64-bit x64)".into();
        app.publisher = Some("Don Ho".into());
        assert!(protected_registry_reason(
            &app_key(r"Software\Notepad++"),
            &app,
            RegistryRole::AppKey
        )
        .is_none());
    }

    #[test]
    fn version_stripped_name_never_becomes_the_publisher_root() {
        // "Acme 2024" strips to "acme", which is the leading word of the
        // publisher "Acme Inc": that must stay a bare-publisher block.
        let mut app = app();
        app.display_name = "Acme 2024".into();
        app.publisher = Some("Acme Inc".into());
        assert!(
            protected_registry_reason(&app_key(r"Software\Acme"), &app, RegistryRole::AppKey)
                .is_some(),
            "a publisher root is never enough evidence"
        );
        assert!(protected_registry_reason(
            &app_key(r"Software\Acme 2024"),
            &app,
            RegistryRole::AppKey
        )
        .is_none());
    }

    #[test]
    fn nested_app_key_matching_the_publisher_name_is_allowed() {
        let mut app = app();
        app.display_name = "StreamRift".into();
        app.publisher = Some("StreamRift".into());
        assert!(protected_registry_reason(
            &app_key(r"Software\streamrift\StreamRift"),
            &app,
            RegistryRole::AppKey
        )
        .is_none());
        assert!(
            protected_registry_reason(&app_key(r"Software\StreamRift"), &app, RegistryRole::AppKey)
                .is_some(),
            "a top-level publisher root remains blocked"
        );
    }
}
