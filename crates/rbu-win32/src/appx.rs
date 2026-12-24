//! Installed AppX/MSIX package enumeration through WinRT.

use std::path::PathBuf;

use rayon::prelude::*;
use rbu_core::error::ProviderError;
use rbu_core::model::Architecture;
use rbu_core::ports::{AppxPackageInfo, AppxPackageSource};
use windows::core::HSTRING;
use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Management::Deployment::PackageManager;
use windows::System::ProcessorArchitecture;
use windows::Win32::Foundation::E_ACCESSDENIED;

use crate::winrt;

/// AppX adapter backed by `PackageManager::FindPackages`.
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32AppxPackages;

impl Win32AppxPackages {
    pub fn new() -> Self {
        Self
    }
}

impl AppxPackageSource for Win32AppxPackages {
    fn packages(&self) -> Result<Vec<AppxPackageInfo>, ProviderError> {
        self.packages_filtered(true)
    }

    fn packages_filtered(
        &self,
        include_frameworks: bool,
    ) -> Result<Vec<AppxPackageInfo>, ProviderError> {
        winrt::initialize_mta();
        let started = std::time::Instant::now();

        let manager = PackageManager::new().map_err(appx_error)?;
        let iterable = match manager.FindPackages() {
            Ok(iterable) => iterable,
            Err(error) if error.code() == E_ACCESSDENIED => manager
                .FindPackagesByUserSecurityId(&HSTRING::new())
                .map_err(appx_error)?,
            Err(error) => return Err(appx_error(error)),
        };
        let iterator = iterable.First().map_err(appx_error)?;
        let mut packages = Vec::new();
        while iterator.HasCurrent().map_err(appx_error)? {
            packages.push(iterator.Current().map_err(appx_error)?);
            iterator.MoveNext().map_err(appx_error)?;
        }
        drop(iterator);
        tracing::debug!(
            packages = packages.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "appx package enumeration"
        );

        let resolve_started = std::time::Instant::now();
        let infos: Vec<AppxPackageInfo> = packages
            .par_iter()
            .filter_map(|package| {
                winrt::initialize_mta();
                package_info(package, include_frameworks)
            })
            .collect();
        tracing::debug!(
            kept = infos.len(),
            elapsed_ms = resolve_started.elapsed().as_millis() as u64,
            "appx package field resolution"
        );
        Ok(infos)
    }
}

fn appx_error(error: windows::core::Error) -> ProviderError {
    ProviderError::new("appx", error.message())
}

fn package_info(package: &Package, include_frameworks: bool) -> Option<AppxPackageInfo> {
    let is_resource_package = package.IsResourcePackage().unwrap_or(false);
    if is_resource_package {
        return None;
    }
    let is_bundle = package.IsBundle().unwrap_or(false);
    if is_bundle {
        return None;
    }
    let is_framework = package.IsFramework().unwrap_or(false);
    if is_framework && !include_frameworks {
        return None;
    }

    let id = package.Id().ok()?;
    let full_name = id.FullName().ok()?.to_string();
    let family_name = id.FamilyName().ok()?.to_string();
    let name = id.Name().ok()?.to_string();

    let version = id
        .Version()
        .ok()
        .map(|version| {
            format!(
                "{}.{}.{}.{}",
                version.Major, version.Minor, version.Build, version.Revision
            )
        })
        .unwrap_or_default();

    let architecture = id
        .Architecture()
        .ok()
        .map(map_architecture)
        .unwrap_or(Architecture::Neutral);

    let display_name = package
        .DisplayName()
        .ok()
        .map(|value| value.to_string())
        .filter(|value| !value.trim().is_empty() && !value.starts_with("ms-resource:"));

    let publisher_display_name = package
        .PublisherDisplayName()
        .ok()
        .map(|value| value.to_string())
        .filter(|value| !value.trim().is_empty() && !value.starts_with("ms-resource:"));

    let publisher = publisher_display_name.or_else(|| {
        id.Publisher()
            .ok()
            .map(|value| value.to_string())
            .filter(|value| !value.is_empty())
    });

    let install_location = package
        .InstalledLocation()
        .ok()
        .and_then(|folder| folder.Path().ok())
        .map(|path| PathBuf::from(path.to_string()));

    Some(AppxPackageInfo {
        full_name,
        family_name,
        name,
        display_name,
        publisher,
        version,
        architecture,
        install_location,
        is_framework,
        is_resource_package,
        is_bundle,
        is_system: package
            .SignatureKind()
            .map(|kind| kind.0 == PackageSignatureKind::System.0)
            .unwrap_or(false),
    })
}

fn map_architecture(architecture: ProcessorArchitecture) -> Architecture {
    match architecture {
        ProcessorArchitecture::X64 => Architecture::X64,
        ProcessorArchitecture::X86 => Architecture::X86,
        ProcessorArchitecture::Arm64 => Architecture::Arm64,
        _ => Architecture::Neutral,
    }
}
