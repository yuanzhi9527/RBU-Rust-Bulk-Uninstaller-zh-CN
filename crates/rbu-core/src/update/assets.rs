//! Release asset selection and install-mode detection.

use std::path::Path;

use serde::Deserialize;

/// Checksums manifest published next to every release archive.
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS.txt";

/// Hosts a download may come from. `github.com` serves the release page and
/// redirects to the two asset hosts, so all three are needed.
const TRUSTED_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Host architecture, spelled the way RBU names its assets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// Map [`std::env::consts::ARCH`] onto the published asset suffix.
    pub fn detect() -> Result<Self, PlanError> {
        Self::parse(std::env::consts::ARCH)
    }

    /// Only the two architectures RBU publishes artifacts for are accepted.
    pub fn parse(raw: &str) -> Result<Self, PlanError> {
        match raw {
            "x86_64" => Ok(Self::X86_64),
            "aarch64" => Ok(Self::Aarch64),
            other => Err(PlanError::UnsupportedArch(other.to_owned())),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }
}

/// Which artifact replaces a running copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    Installer,
    Portable,
}

/// Whether this copy came from the Inno Setup installer or a portable archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode {
    Installed,
    Portable,
}

impl InstallMode {
    pub const fn asset_kind(self) -> AssetKind {
        match self {
            Self::Installed => AssetKind::Installer,
            Self::Portable => AssetKind::Portable,
        }
    }
}

/// Where an installation lives, which decides whether the updater needs UAC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallScope {
    PerUser,
    Machine,
}

/// One entry of the `assets` array in a GitHub release payload.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
}

/// What to download, and from where, for one host and one install mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePlan {
    pub version: String,
    pub arch: Arch,
    pub kind: AssetKind,
    pub download: ReleaseAsset,
    pub checksums: ReleaseAsset,
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("发布中没有名为 {0} 的文件")]
    MissingAsset(String),
    #[error("发布中没有 SHA256SUMS.txt，无法校验下载文件")]
    MissingChecksums,
    #[error("{name} 来自不可信的位置：{url}")]
    UntrustedUrl { name: String, url: String },
    #[error("没有为此架构发布更新（{0}）")]
    UnsupportedArch(String),
}

/// The exact asset name for one version, architecture and install mode.
///
/// Chinese-edition assets carry only the base version (`0.7.0`), never the
/// `-zh.N` build suffix, so it is stripped here.
pub fn asset_name(version: &str, arch: Arch, kind: AssetKind) -> String {
    let base = version.split("-zh.").next().unwrap_or(version);
    match kind {
        AssetKind::Installer => format!("rbu-zh-CN-{base}-{}-setup.exe", arch.as_str()),
        AssetKind::Portable => format!("rbu-zh-CN-{base}-{}.zip", arch.as_str()),
    }
}

/// Resolve the archive and the checksum manifest for this host.
///
/// The lookup is by exact file name: a fuzzy match could pick a different
/// architecture, and the installer must never run an artifact it did not verify.
pub fn select_assets(
    assets: &[ReleaseAsset],
    version: &str,
    arch: Arch,
    kind: AssetKind,
) -> Result<UpdatePlan, PlanError> {
    let expected = asset_name(version, arch, kind);
    let download = assets
        .iter()
        .find(|asset| asset.name == expected)
        .cloned()
        .ok_or_else(|| PlanError::MissingAsset(expected.clone()))?;
    let checksums = assets
        .iter()
        .find(|asset| asset.name == CHECKSUMS_ASSET)
        .cloned()
        .ok_or(PlanError::MissingChecksums)?;
    for asset in [&download, &checksums] {
        if !is_trusted_download_url(&asset.browser_download_url) {
            return Err(PlanError::UntrustedUrl {
                name: asset.name.clone(),
                url: asset.browser_download_url.clone(),
            });
        }
    }
    Ok(UpdatePlan {
        version: version.to_owned(),
        arch,
        kind,
        download,
        checksums,
    })
}

/// Accept only HTTPS URLs on the GitHub hosts RBU releases from.
///
/// The host is compared whole, never by suffix: `github.com.evil.test` must not
/// pass because it ends in something that looks familiar.
pub fn is_trusted_download_url(url: &str) -> bool {
    match super::redirect::split_absolute_https(url) {
        Ok((authority, path)) => path.len() >= 2 && is_trusted_host(authority),
        Err(_) => false,
    }
}

/// True when `host` is one of the GitHub hosts RBU downloads releases from.
pub(crate) fn is_trusted_host(host: &str) -> bool {
    TRUSTED_HOSTS
        .iter()
        .any(|trusted| host.eq_ignore_ascii_case(trusted))
}

/// Inno Setup leaves `unins000.exe` next to the binaries it installed.
pub fn detect_install_mode(exe_dir: &Path) -> InstallMode {
    if exe_dir.join("unins000.exe").is_file() || exe_dir.join("unins000.dat").is_file() {
        InstallMode::Installed
    } else {
        InstallMode::Portable
    }
}

/// A directory under a machine-wide root needs elevation to replace binaries.
pub fn detect_scope(exe_dir: &Path, machine_roots: &[&Path]) -> InstallScope {
    if machine_roots
        .iter()
        .any(|root| path_is_under(exe_dir, root))
    {
        InstallScope::Machine
    } else {
        InstallScope::PerUser
    }
}

/// Windows paths compare case-insensitively, so every component does too.
fn path_is_under(path: &Path, root: &Path) -> bool {
    if root.as_os_str().is_empty() {
        return false;
    }
    let mut path_components = path.components();
    for root_component in root.components() {
        match path_components.next() {
            Some(component)
                if component
                    .as_os_str()
                    .eq_ignore_ascii_case(root_component.as_os_str()) => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn asset(name: &str) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_owned(),
            browser_download_url: format!(
                "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/download/v0.4.0-zh.1/{name}"
            ),
        }
    }

    fn release_assets() -> Vec<ReleaseAsset> {
        vec![
            asset("rbu-zh-CN-0.4.0-x86_64-setup.exe"),
            asset("rbu-zh-CN-0.4.0-aarch64-setup.exe"),
            asset("rbu-zh-CN-0.4.0-x86_64.zip"),
            asset("rbu-zh-CN-0.4.0-aarch64.zip"),
            asset(CHECKSUMS_ASSET),
        ]
    }

    #[test]
    fn detects_the_two_published_architectures() {
        assert!(matches!(Arch::parse("x86_64"), Ok(Arch::X86_64)));
        assert!(matches!(Arch::parse("aarch64"), Ok(Arch::Aarch64)));
        assert_eq!(Arch::X86_64.as_str(), "x86_64");
        assert_eq!(Arch::Aarch64.as_str(), "aarch64");
        assert!(Arch::parse("i686").is_err());
        assert!(Arch::parse("X86_64").is_err());
    }

    #[test]
    fn maps_host_architectures() {
        assert!(matches!(Arch::parse("x86_64"), Ok(Arch::X86_64)));
        assert!(matches!(Arch::parse("aarch64"), Ok(Arch::Aarch64)));
        assert!(Arch::parse(std::env::consts::ARCH).is_ok());
    }

    #[test]
    fn selects_installer_and_portable_assets_per_architecture() {
        let assets = release_assets();
        for (arch, kind, expected) in [
            (
                Arch::X86_64,
                AssetKind::Installer,
                "rbu-zh-CN-0.4.0-x86_64-setup.exe",
            ),
            (
                Arch::Aarch64,
                AssetKind::Installer,
                "rbu-zh-CN-0.4.0-aarch64-setup.exe",
            ),
            (
                Arch::X86_64,
                AssetKind::Portable,
                "rbu-zh-CN-0.4.0-x86_64.zip",
            ),
            (
                Arch::Aarch64,
                AssetKind::Portable,
                "rbu-zh-CN-0.4.0-aarch64.zip",
            ),
        ] {
            let plan = select_assets(&assets, "0.4.0-zh.1", arch, kind).expect("asset is published");
            assert_eq!(plan.download.name, expected);
            assert_eq!(plan.checksums.name, CHECKSUMS_ASSET);
            assert_eq!(plan.arch, arch);
            assert_eq!(plan.kind, kind);
        }
    }

    #[test]
    fn install_mode_picks_the_artifact_kind() {
        assert_eq!(InstallMode::Installed.asset_kind(), AssetKind::Installer);
        assert_eq!(InstallMode::Portable.asset_kind(), AssetKind::Portable);
    }

    #[test]
    fn missing_asset_names_the_artifact_it_wanted() {
        let assets = vec![asset("rbu-zh-CN-0.4.0-aarch64-setup.exe"), asset(CHECKSUMS_ASSET)];
        let error = select_assets(&assets, "0.4.0", Arch::X86_64, AssetKind::Installer)
            .expect_err("x64 installer is missing");
        assert!(
            matches!(&error, PlanError::MissingAsset(name) if name == "rbu-zh-CN-0.4.0-x86_64-setup.exe"),
            "{error}"
        );
    }

    #[test]
    fn missing_checksums_refuses_to_plan() {
        let assets = vec![asset("rbu-zh-CN-0.4.0-x86_64-setup.exe")];
        assert!(matches!(
            select_assets(&assets, "0.4.0", Arch::X86_64, AssetKind::Installer),
            Err(PlanError::MissingChecksums)
        ));
    }

    #[test]
    fn rejects_untrusted_download_locations() {
        for url in [
            "http://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/download/v1/x.exe",
            "https://evil.test/rbu.exe",
            "https://github.com.evil.test/rbu.exe",
            "https://raw.githubusercontent.com/5wi5wi/rbu/rbu.exe",
            "https://github.com@evil.test/rbu.exe",
            "https://github.com:8443/rbu.exe",
            "https://github.com",
            "https://github.com/",
            "https://github.com/rbu exe",
            "https://github.com/rbu\texe",
            "https://github.com/rbu\\exe",
            "https://github.com/rbu.exe#fragment",
            "file:///C:/rbu.exe",
            "",
        ] {
            assert!(!is_trusted_download_url(url), "accepted {url:?}");
        }
    }

    #[test]
    fn accepts_the_three_release_hosts() {
        for url in [
            "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/download/v0.4.0-zh.1/rbu.zip",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/1/rbu.zip",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/rbu.zip",
        ] {
            assert!(is_trusted_download_url(url), "rejected {url:?}");
        }
    }

    #[test]
    fn an_untrusted_url_fails_the_plan_even_when_the_name_matches() {
        let assets = vec![
            ReleaseAsset {
                name: "rbu-zh-CN-0.4.0-x86_64-setup.exe".to_owned(),
                browser_download_url: "http://github.com/rbu.exe".to_owned(),
            },
            asset(CHECKSUMS_ASSET),
        ];
        assert!(matches!(
            select_assets(&assets, "0.4.0", Arch::X86_64, AssetKind::Installer),
            Err(PlanError::UntrustedUrl { .. })
        ));
    }

    #[test]
    fn detects_an_inno_installation() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(detect_install_mode(dir.path()), InstallMode::Portable);
        std::fs::write(dir.path().join("unins000.exe"), b"stub").expect("write stub");
        assert_eq!(detect_install_mode(dir.path()), InstallMode::Installed);
    }

    #[test]
    fn machine_roots_need_elevation() {
        let program_files = PathBuf::from(r"C:\Program Files");
        let machine = PathBuf::from(r"C:\Program Files\RBU");
        let per_user = PathBuf::from(r"C:\Users\ana\AppData\Local\Programs\RBU");
        let roots: [&Path; 1] = [program_files.as_path()];
        assert_eq!(detect_scope(&machine, &roots), InstallScope::Machine);
        assert_eq!(detect_scope(&per_user, &roots), InstallScope::PerUser);
    }

    #[test]
    fn scope_comparison_ignores_case_and_rejects_siblings() {
        let root = PathBuf::from(r"C:\Program Files");
        let roots: [&Path; 1] = [root.as_path()];
        assert_eq!(
            detect_scope(Path::new(r"c:\program files\RBU"), &roots),
            InstallScope::Machine
        );
        assert_eq!(
            detect_scope(Path::new(r"C:\Program Files (x86)\RBU"), &roots),
            InstallScope::PerUser
        );
        assert_eq!(
            detect_scope(Path::new(r"C:\Program Files Old\RBU"), &roots),
            InstallScope::PerUser
        );
    }
}
