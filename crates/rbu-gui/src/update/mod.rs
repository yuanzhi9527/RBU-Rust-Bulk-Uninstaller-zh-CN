//! Update checking and the verified in-app update flow.

mod apply;
mod download;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use rbu_core::update::{
    detect_install_mode, detect_scope, parse_latest_release, valid_release_url, Arch, InstallMode,
    InstallScope, RELEASE_API_URL,
};
pub use rbu_core::update::{UpdateInfo, Version};

pub use apply::apply_update;
pub use download::{prepare, PrepareError, PreparedUpdate};

const MAX_BODY_BYTES: u64 = 512 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Where this copy lives, which decides what an update replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateTarget {
    pub arch: Arch,
    pub mode: InstallMode,
    pub scope: InstallScope,
    pub dir: PathBuf,
}

impl UpdateTarget {
    /// Short label for the modal, e.g. `Installer (x64)`.
    pub fn label(&self) -> String {
        format!(
            "{} ({})",
            match self.mode {
                InstallMode::Installed => "安装程序",
                InstallMode::Portable => "便携",
            },
            match self.arch {
                Arch::X86_64 => "x64",
                Arch::Aarch64 => "ARM64",
            }
        )
    }
}

/// Detect architecture, install mode and install scope of this copy.
pub fn detect_target() -> Result<UpdateTarget, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("找不到 rbu-gui.exe：{error}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "rbu-gui.exe has no parent folder".to_owned())?
        .to_path_buf();
    let arch = Arch::detect().map_err(|error| error.to_string())?;
    let mode = detect_install_mode(&dir);
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    let root_refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
    let scope = detect_scope(&dir, &root_refs);
    Ok(UpdateTarget {
        arch,
        mode,
        scope,
        dir,
    })
}

pub fn current_version() -> Version {
    #[cfg(debug_assertions)]
    if let Some(overridden) = std::env::var("RBU_TEST_CURRENT_VERSION")
        .ok()
        .and_then(|raw| Version::parse(&raw))
    {
        return overridden;
    }
    Version::current(env!("CARGO_PKG_VERSION"), option_env!("RBU_ZH_BUILD"))
        .expect("rbu-gui version is valid SemVer")
}

fn check(current: Version) -> Option<UpdateInfo> {
    let user_agent = format!("RBU/{current}");
    let body =
        match rbu_win32::http::http_get(RELEASE_API_URL, &user_agent, TIMEOUT, MAX_BODY_BYTES) {
            Ok(body) => body,
            Err(error) => {
                tracing::debug!(%error, "检查更新失败");
                return None;
            }
        };
    let body = match String::from_utf8(body) {
        Ok(body) => body,
        Err(error) => {
            tracing::debug!(%error, "更新检查响应正文不是有效的 UTF-8");
            return None;
        }
    };
    parse_latest_release(&body, current)
}

pub fn spawn_check(ctx: egui::Context) -> Receiver<UpdateInfo> {
    let (tx, rx) = channel();
    let current = current_version();
    std::thread::spawn(move || {
        if let Some(info) = check(current) {
            if tx.send(info).is_ok() {
                ctx.request_repaint();
            }
        }
    });
    rx
}

pub fn open_release(ctx: &egui::Context, url: &str) {
    if !valid_release_url(url) {
        tracing::debug!("拒绝打开无效的发布 URL");
        return;
    }
    ctx.open_url(egui::OpenUrl::new_tab(url));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_labels_name_the_install_mode_and_architecture() {
        let target = |mode, arch| UpdateTarget {
            arch,
            mode,
            scope: InstallScope::PerUser,
            dir: PathBuf::from(r"C:\RBU"),
        };
        assert_eq!(
            target(InstallMode::Installed, Arch::X86_64).label(),
            "Installer (x64)"
        );
        assert_eq!(
            target(InstallMode::Portable, Arch::Aarch64).label(),
            "Portable (ARM64)"
        );
    }
}
