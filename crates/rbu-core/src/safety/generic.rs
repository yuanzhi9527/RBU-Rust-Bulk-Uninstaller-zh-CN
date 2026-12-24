//! Generic-name guard. A candidate made only of these words is never enough.

use std::path::Path;

use crate::ports::RegistryKey;
use crate::safety::RegistryRole;

const GENERIC_TOKENS: &[&str] = &[
    "setup",
    "install",
    "installer",
    "uninstall",
    "updater",
    "update",
    "common",
    "shared",
    "files",
    "bin",
    "data",
    "temp",
    "cache",
    "logs",
    "log",
    "microsoft",
    "windows",
    "adobe",
    "google",
    "app",
    "apps",
    "program",
    "programs",
    "software",
    "system",
    "x86",
    "x64",
    "win32",
    "win64",
    "launcher",
    "service",
];

pub fn is_generic_only(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let stem = name
        .strip_suffix(".lnk")
        .or_else(|| name.strip_suffix(".LNK"))
        .unwrap_or(name);
    generic_tokens_only(stem)
}

pub fn generic_registry_reason(key: &RegistryKey, role: RegistryRole) -> Option<String> {
    if role == RegistryRole::UninstallKey {
        return None;
    }
    let leaf = key.path.rsplit('\\').next().unwrap_or_default();
    generic_tokens_only(leaf).then(|| "registry key name is generic".into())
}

fn generic_tokens_only(name: &str) -> bool {
    let mut saw_token = false;
    for token in name
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| !token.is_empty())
    {
        saw_token = true;
        if !GENERIC_TOKENS
            .iter()
            .any(|generic| generic.eq_ignore_ascii_case(token))
        {
            return false;
        }
    }
    saw_token
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_only_generic_names() {
        assert!(is_generic_only(Path::new(r"C:\Program Files\Setup")));
        assert!(is_generic_only(Path::new(r"C:\Program Files\Common Files")));
        assert!(!is_generic_only(Path::new(r"C:\Program Files\Acme Tool")));
        assert!(!is_generic_only(Path::new(
            r"C:\Program Files\Microsoft Teams"
        )));
    }
}
