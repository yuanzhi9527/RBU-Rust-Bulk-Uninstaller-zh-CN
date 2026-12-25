//! Leftover candidate model.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ports::{RegistryHive, RegistryKey};
use crate::safety::ConfidenceLevel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JunkKind {
    InstallDirectory,
    PublisherDirectory,
    AppDataDirectory,
    /// Leftover folder under Program Files that is not the recorded install
    /// location (the app moved, or only part of it was removed).
    ProgramDirectory,
    StartMenuShortcut,
    DesktopShortcut,
    UninstallRegistryKey,
    AppRegistryKey,
    ScheduledTask,
    Service,
    /// A single value under a Run/RunOnce key pointing into the install
    /// location.
    StartupRegistryValue,
    /// A single Windows Firewall rule whose `App=` path is inside the
    /// install location.
    FirewallRule,
    /// A single AppCompatFlags value keyed by an executable inside the
    /// install location.
    AppCompatEntry,
    /// A single `Installer\Folders` value naming a folder inside the install
    /// location.
    InstallerFolderEntry,
    /// A single `RegisteredApplications` value naming the removed app.
    RegisteredApplication,
    /// An MSI Installer Products/Features/Patches key for the removed
    /// product GUID.
    MsiInstallerKey,
    /// A COM CLSID/TypeLib key whose server binary is inside the install
    /// location. Shared registrations are possible, so these are never
    /// selected by default.
    ComRegistryKey,
    /// An EventLog Application source key whose message file is inside the
    /// install location.
    EventLogKey,
    /// The uninstaller executable itself, left outside the install location.
    UninstallerFile,
    /// A Windows Error Reporting report folder for one of the app's
    /// executables.
    WerReport,
    /// A Prefetch file for one of the app's executables.
    PrefetchFile,
}

impl JunkKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::InstallDirectory => "install",
            Self::PublisherDirectory => "publisher",
            Self::AppDataDirectory => "appdata",
            Self::ProgramDirectory => "program",
            Self::StartMenuShortcut => "start-menu",
            Self::DesktopShortcut => "desktop",
            Self::UninstallRegistryKey => "uninstall-key",
            Self::AppRegistryKey => "app-key",
            Self::ScheduledTask => "task",
            Self::Service => "service",
            Self::StartupRegistryValue => "startup-value",
            Self::FirewallRule => "firewall-rule",
            Self::AppCompatEntry => "appcompat",
            Self::InstallerFolderEntry => "installer-folder",
            Self::RegisteredApplication => "registered-app",
            Self::MsiInstallerKey => "msi-key",
            Self::ComRegistryKey => "com-key",
            Self::EventLogKey => "eventlog-key",
            Self::UninstallerFile => "uninstaller-file",
            Self::WerReport => "wer-report",
            Self::PrefetchFile => "prefetch",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::InstallDirectory => "安装目录",
            Self::PublisherDirectory => "发布者文件夹",
            Self::AppDataDirectory => "应用数据",
            Self::ProgramDirectory => "程序文件夹",
            Self::StartMenuShortcut => "开始菜单快捷方式",
            Self::DesktopShortcut => "桌面快捷方式",
            Self::UninstallRegistryKey => "卸载注册表键",
            Self::AppRegistryKey => "应用注册表键",
            Self::ScheduledTask => "计划任务",
            Self::Service => "Windows 服务",
            Self::StartupRegistryValue => "启动项注册表值",
            Self::FirewallRule => "防火墙规则",
            Self::AppCompatEntry => "兼容性标志",
            Self::InstallerFolderEntry => "安装程序文件夹记录",
            Self::RegisteredApplication => "已注册应用",
            Self::MsiInstallerKey => "MSI 安装记录",
            Self::ComRegistryKey => "COM 注册",
            Self::EventLogKey => "事件日志来源",
            Self::UninstallerFile => "卸载程序文件",
            Self::WerReport => "错误报告",
            Self::PrefetchFile => "预读文件",
        }
    }

    /// Candidates backed by a registry key or value; deletion is preceded by
    /// a `.reg` backup of the containing key.
    pub fn is_registry(self) -> bool {
        matches!(
            self,
            Self::UninstallRegistryKey
                | Self::AppRegistryKey
                | Self::StartupRegistryValue
                | Self::FirewallRule
                | Self::AppCompatEntry
                | Self::InstallerFolderEntry
                | Self::RegisteredApplication
                | Self::MsiInstallerKey
                | Self::ComRegistryKey
                | Self::EventLogKey
        )
    }

    /// Candidates that delete one registry value instead of a whole key.
    pub fn is_registry_value(self) -> bool {
        matches!(
            self,
            Self::StartupRegistryValue
                | Self::FirewallRule
                | Self::AppCompatEntry
                | Self::InstallerFolderEntry
                | Self::RegisteredApplication
        )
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
    /// For registry-value candidates, the value name inside `registry_key`.
    #[serde(default)]
    pub registry_value: Option<String>,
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

impl JunkCandidate {
    /// Full location shown to the user before deletion: the complete file
    /// system path, or the registry key with its hive (and value name for
    /// registry-value candidates). `display` alone is only the leaf name,
    /// which cannot distinguish same-named leftovers in different places.
    pub fn full_location(&self) -> String {
        if let Some(path) = &self.path {
            return path.display().to_string();
        }
        if let Some(key) = &self.registry_key {
            let hive = match key.hive {
                RegistryHive::Hklm => "HKEY_LOCAL_MACHINE",
                RegistryHive::Hkcu => "HKEY_CURRENT_USER",
            };
            return match &self.registry_value {
                Some(value) => format!("{hive}\\{}\\{value}", key.path),
                None => format!("{hive}\\{}", key.path),
            };
        }
        self.display.clone()
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{RegistryHive, RegistryView};
    use crate::safety::ConfidenceLevel;

    fn candidate() -> JunkCandidate {
        JunkCandidate {
            id: "junk:test".into(),
            app_ids: vec!["app".into()],
            kind: JunkKind::AppDataDirectory,
            path: None,
            registry_key: None,
            registry_value: None,
            target: None,
            display: "VMware".into(),
            size_bytes: None,
            confidence: ConfidenceLevel::Questionable,
            hard_blocked: false,
            reasons: Vec::new(),
            selected_by_default: false,
            manual_only: false,
            reparse_point: false,
        }
    }

    #[test]
    fn full_location_shows_complete_path_not_leaf_name() {
        let mut c = candidate();
        c.path = Some(PathBuf::from(r"C:\Users\zjw\AppData\Roaming\VMware"));
        assert_eq!(
            c.full_location(),
            r"C:\Users\zjw\AppData\Roaming\VMware"
        );
    }

    #[test]
    fn full_location_shows_registry_hive_key_and_value() {
        let mut c = candidate();
        c.registry_key = Some(RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            r"Software\VMware, Inc.\VMware Workstation",
        ));
        assert_eq!(
            c.full_location(),
            r"HKEY_LOCAL_MACHINE\Software\VMware, Inc.\VMware Workstation"
        );
        c.registry_value = Some("VMware Tray".into());
        assert_eq!(
            c.full_location(),
            r"HKEY_LOCAL_MACHINE\Software\VMware, Inc.\VMware Workstation\VMware Tray"
        );
    }
}
