//! Run and RunOnce startup entries stored in the registry.

use rbu_core::ports::{RegistryError, RegistryHive, RegistryKey, RegistryReader, RegistryView};
use rbu_core::{
    StartupEntry, StartupError, StartupFailure, StartupListing, StartupScope, StartupSource,
};

use crate::registry::{delete_raw_value, read_raw_value, write_raw_value, Win32Registry};

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct RegistryStartup;

impl RegistryStartup {
    pub(super) fn new() -> Self {
        Self
    }

    pub(super) fn entries(&self) -> StartupListing {
        let registry = Win32Registry::new();
        let mut listing = StartupListing::default();

        for location in locations() {
            let key = RegistryKey::new(location.hive, location.view, location.key_path);
            match registry.values(&key) {
                Ok(values) => {
                    for value in values {
                        let command = value.as_str().unwrap_or_default().to_string();
                        listing.entries.push(StartupEntry::new(
                            value.name,
                            command,
                            location.source,
                            location.scope,
                            true,
                            location.label,
                        ));
                    }
                }
                Err(error) if missing_key(&error) => {}
                Err(error) => listing.failures.push(StartupFailure {
                    source: location.source,
                    message: format!("{}: {}", location.label, error.message),
                }),
            }

            let quarantine = RegistryKey::new(
                location.hive,
                location.view,
                quarantine_path(location.source),
            );
            match registry.values(&quarantine) {
                Ok(values) => {
                    for value in values {
                        let command = value.as_str().unwrap_or_default().to_string();
                        listing.entries.push(StartupEntry::new(
                            value.name,
                            command,
                            location.source,
                            location.scope,
                            false,
                            location.label,
                        ));
                    }
                }
                Err(error) if missing_key(&error) => {}
                Err(error) => listing.failures.push(StartupFailure {
                    source: location.source,
                    message: format!("{} quarantine: {}", location.label, error.message),
                }),
            }
        }

        listing
    }

    pub(super) fn set_enabled(
        &self,
        entry: &StartupEntry,
        enabled: bool,
    ) -> Result<(), StartupError> {
        let location = location_for(entry).ok_or_else(|| {
            StartupError::new(
                -1,
                format!("unknown registry startup location: {}", entry.location),
            )
        })?;
        let quarantine = quarantine_path(entry.source);

        if enabled {
            let raw = read_raw_value(location.hive, location.view, quarantine, &entry.name)
                .map_err(startup_error)?
                .ok_or_else(|| {
                    StartupError::new(
                        2,
                        format!("disabled startup value not found: {}", entry.name),
                    )
                })?;
            if read_raw_value(location.hive, location.view, location.key_path, &entry.name)
                .map_err(startup_error)?
                .is_some()
            {
                return Err(StartupError::new(
                    183,
                    format!("startup value already exists: {}", entry.name),
                ));
            }
            write_raw_value(
                location.hive,
                location.view,
                location.key_path,
                &entry.name,
                raw.kind,
                &raw.bytes,
            )
            .map_err(startup_error)?;
            if let Err(error) =
                delete_raw_value(location.hive, location.view, quarantine, &entry.name)
            {
                let _ =
                    delete_raw_value(location.hive, location.view, location.key_path, &entry.name);
                return Err(startup_error(error));
            }
            return Ok(());
        }

        let raw = read_raw_value(location.hive, location.view, location.key_path, &entry.name)
            .map_err(startup_error)?
            .ok_or_else(|| {
                StartupError::new(2, format!("startup value not found: {}", entry.name))
            })?;
        if read_raw_value(location.hive, location.view, quarantine, &entry.name)
            .map_err(startup_error)?
            .is_some()
        {
            return Err(StartupError::new(
                183,
                format!("disabled startup value already exists: {}", entry.name),
            ));
        }
        write_raw_value(
            location.hive,
            location.view,
            quarantine,
            &entry.name,
            raw.kind,
            &raw.bytes,
        )
        .map_err(startup_error)?;
        if let Err(error) =
            delete_raw_value(location.hive, location.view, location.key_path, &entry.name)
        {
            let _ = delete_raw_value(location.hive, location.view, quarantine, &entry.name);
            return Err(startup_error(error));
        }
        Ok(())
    }

    pub(super) fn delete(&self, entry: &StartupEntry) -> Result<(), StartupError> {
        let location = location_for(entry).ok_or_else(|| {
            StartupError::new(
                -1,
                format!("unknown registry startup location: {}", entry.location),
            )
        })?;
        let path = if entry.enabled {
            location.key_path
        } else {
            quarantine_path(entry.source)
        };
        delete_raw_value(location.hive, location.view, path, &entry.name).map_err(startup_error)
    }
}

#[derive(Clone, Copy)]
struct Location {
    hive: RegistryHive,
    view: RegistryView,
    key_path: &'static str,
    source: StartupSource,
    scope: StartupScope,
    label: &'static str,
}

const RUN_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";

fn locations() -> [Location; 6] {
    [
        Location {
            hive: RegistryHive::Hklm,
            view: RegistryView::Native64,
            key_path: RUN_PATH,
            source: StartupSource::Run,
            scope: StartupScope::Machine,
            label: r"HKLM64\Software\Microsoft\Windows\CurrentVersion\Run",
        },
        Location {
            hive: RegistryHive::Hklm,
            view: RegistryView::Native64,
            key_path: RUN_ONCE_PATH,
            source: StartupSource::RunOnce,
            scope: StartupScope::Machine,
            label: r"HKLM64\Software\Microsoft\Windows\CurrentVersion\RunOnce",
        },
        Location {
            hive: RegistryHive::Hklm,
            view: RegistryView::Native32,
            key_path: RUN_PATH,
            source: StartupSource::Run,
            scope: StartupScope::Machine,
            label: r"HKLM32\Software\Microsoft\Windows\CurrentVersion\Run",
        },
        Location {
            hive: RegistryHive::Hklm,
            view: RegistryView::Native32,
            key_path: RUN_ONCE_PATH,
            source: StartupSource::RunOnce,
            scope: StartupScope::Machine,
            label: r"HKLM32\Software\Microsoft\Windows\CurrentVersion\RunOnce",
        },
        Location {
            hive: RegistryHive::Hkcu,
            view: RegistryView::Native64,
            key_path: RUN_PATH,
            source: StartupSource::Run,
            scope: StartupScope::User,
            label: r"HKCU64\Software\Microsoft\Windows\CurrentVersion\Run",
        },
        Location {
            hive: RegistryHive::Hkcu,
            view: RegistryView::Native64,
            key_path: RUN_ONCE_PATH,
            source: StartupSource::RunOnce,
            scope: StartupScope::User,
            label: r"HKCU64\Software\Microsoft\Windows\CurrentVersion\RunOnce",
        },
    ]
}

fn location_for(entry: &StartupEntry) -> Option<Location> {
    locations()
        .into_iter()
        .find(|location| location.label == entry.location && location.source == entry.source)
}

fn quarantine_path(source: StartupSource) -> &'static str {
    match source {
        StartupSource::RunOnce => r"Software\RBU\Startup\Disabled\RunOnce",
        _ => r"Software\RBU\Startup\Disabled\Run",
    }
}

fn missing_key(error: &RegistryError) -> bool {
    error.code == 2 || error.code == 3
}

fn startup_error(error: RegistryError) -> StartupError {
    StartupError::new(error.code, error.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_locations_are_unique_and_stable() {
        let locations = locations();
        assert_eq!(locations.len(), 6);
        for (index, left) in locations.iter().enumerate() {
            for right in &locations[index + 1..] {
                assert_ne!(left.label, right.label);
            }
        }
    }

    #[test]
    fn finds_location_by_entry_label() {
        let entry = StartupEntry::new(
            "Example",
            "example.exe",
            StartupSource::Run,
            StartupScope::Machine,
            true,
            r"HKLM64\Software\Microsoft\Windows\CurrentVersion\Run",
        );
        let location = location_for(&entry).expect("location");
        assert_eq!(location.hive, RegistryHive::Hklm);
        assert_eq!(location.view, RegistryView::Native64);
    }

    #[test]
    fn quarantine_paths_are_separate() {
        assert_ne!(
            quarantine_path(StartupSource::Run),
            quarantine_path(StartupSource::RunOnce)
        );
    }
}
