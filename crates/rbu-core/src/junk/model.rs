//! Leftover candidate model.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ports::RegistryKey;
use crate::safety::ConfidenceLevel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JunkKind {
    InstallDirectory,
    PublisherDirectory,
    AppDataDirectory,
    StartMenuShortcut,
    DesktopShortcut,
    UninstallRegistryKey,
    AppRegistryKey,
    ScheduledTask,
    Service,
}

impl JunkKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::InstallDirectory => "install",
            Self::PublisherDirectory => "publisher",
            Self::AppDataDirectory => "appdata",
            Self::StartMenuShortcut => "start-menu",
            Self::DesktopShortcut => "desktop",
            Self::UninstallRegistryKey => "uninstall-key",
            Self::AppRegistryKey => "app-key",
            Self::ScheduledTask => "task",
            Self::Service => "service",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::InstallDirectory => "install directory",
            Self::PublisherDirectory => "publisher folder",
            Self::AppDataDirectory => "application data",
            Self::StartMenuShortcut => "Start Menu shortcut",
            Self::DesktopShortcut => "desktop shortcut",
            Self::UninstallRegistryKey => "uninstall registry key",
            Self::AppRegistryKey => "application registry key",
            Self::ScheduledTask => "scheduled task",
            Self::Service => "Windows service",
        }
    }

    pub fn is_registry(self) -> bool {
        matches!(self, Self::UninstallRegistryKey | Self::AppRegistryKey)
    }

    pub fn is_manual_only(self) -> bool {
        matches!(self, Self::ScheduledTask | Self::Service)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JunkCandidate {
    pub id: String,
    pub app_ids: Vec<String>,
    pub kind: JunkKind,
    pub path: Option<PathBuf>,
    pub registry_key: Option<RegistryKey>,
    pub target: Option<PathBuf>,
    pub display: String,
    pub size_bytes: Option<u64>,
    pub confidence: ConfidenceLevel,
    /// The safety engine rejected the path/key itself (system/shared/protected),
    /// not merely its content confidence. Hard-blocked candidates are never
    /// selectable, even after the user unlocks risky items.
    #[serde(default)]
    pub hard_blocked: bool,
    pub reasons: Vec<String>,
    pub selected_by_default: bool,
    pub manual_only: bool,
    pub reparse_point: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JunkFailure {
    pub label: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JunkReport {
    pub candidates: Vec<JunkCandidate>,
    pub failures: Vec<JunkFailure>,
}
