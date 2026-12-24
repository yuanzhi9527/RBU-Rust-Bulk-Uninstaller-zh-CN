//! Shared read-only registry plumbing for launcher game providers.
//!
//! GOG Galaxy, the EA App and Ubisoft Connect each keep their installed-title
//! metadata under a machine-wide registry subtree. These helpers read those
//! subtrees through [`RegistryReader`] so every provider is unit-testable with
//! the in-memory [`crate::test_support::MockRegistry`].

use std::path::PathBuf;

use crate::error::ProviderError;
use crate::ports::{RegistryHive, RegistryKey, RegistryReader, RegistryValue, RegistryView};
use crate::util::expand_env_vars;

/// One machine-wide root to enumerate, already mapped onto a registry view.
pub(crate) struct GameRoot {
    pub view: RegistryView,
    pub path: &'static str,
}

/// A registry child key and its values.
pub(crate) type GameKey = (RegistryKey, Vec<RegistryValue>);

/// Enumerate every child of every root, skipping absent and denied roots.
///
/// Missing launcher roots are normal (the launcher is not installed), so they
/// must not fail discovery. Unexpected errors still surface as a provider
/// failure so the report can name the source.
pub(crate) fn scan(
    registry: &dyn RegistryReader,
    provider: &'static str,
    roots: &[GameRoot],
) -> Result<Vec<GameKey>, ProviderError> {
    let mut found = Vec::new();
    for root in roots {
        let key = RegistryKey::new(RegistryHive::Hklm, root.view, root.path);
        let subkeys = match registry.subkeys(&key) {
            Ok(subkeys) => subkeys,
            Err(error) if error.is_access_denied() || error.is_not_found() => continue,
            Err(error) => return Err(ProviderError::new(provider, error)),
        };
        for name in subkeys {
            let child = key.child(&name);
            match registry.values(&child) {
                Ok(values) => found.push((child, values)),
                Err(error) if error.is_access_denied() || error.is_not_found() => {}
                Err(error) => return Err(ProviderError::new(provider, error)),
            }
        }
    }
    Ok(found)
}

/// First non-empty string value matching one of `names`, case-insensitively.
pub(crate) fn string_value(values: &[RegistryValue], names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        values
            .iter()
            .find(|value| value.name.eq_ignore_ascii_case(name))
            .and_then(RegistryValue::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    })
}

/// First numeric value matching one of `names`, case-insensitively.
pub(crate) fn u64_value(values: &[RegistryValue], names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| {
        values
            .iter()
            .find(|value| value.name.eq_ignore_ascii_case(name))
            .and_then(|value| {
                value
                    .as_u64()
                    .or_else(|| value.as_str()?.trim().parse::<u64>().ok())
            })
    })
}

/// First path value matching one of `names`, expanded and non-empty.
pub(crate) fn path_value(values: &[RegistryValue], names: &[&str]) -> Option<PathBuf> {
    string_value(values, names).map(|path| PathBuf::from(expand_env_vars(&path)))
}

/// Installed size, preferring explicit byte counts over `EstimatedSize` KB.
pub(crate) fn size_bytes(values: &[RegistryValue]) -> Option<u64> {
    u64_value(values, &["SizeOnDisk", "totalSize"]).or_else(|| {
        u64_value(values, &["EstimatedSize"]).and_then(|kilobytes| kilobytes.checked_mul(1024))
    })
}

/// Last non-empty segment of a Windows path, without touching the filesystem.
pub(crate) fn leaf_name(path: &str) -> Option<&str> {
    path.rsplit(['\\', '/'])
        .find(|segment| !segment.trim().is_empty())
        .map(str::trim)
}

/// `64`/`32` tag used to keep stable ids distinct across registry views.
pub(crate) fn view_tag(view: RegistryView) -> &'static str {
    match view {
        RegistryView::Native64 => "64",
        RegistryView::Native32 => "32",
    }
}
