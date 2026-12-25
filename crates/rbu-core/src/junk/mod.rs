//! Leftover scanner. Produces candidates only; deletion lives in cleanup.

mod backup;
mod cleanup;
mod model;
mod paths;
mod reboot;
mod registry;

pub use backup::{BackupEntry, BackupManifest, RegistryBackup};
pub use cleanup::{
    CleanupEngine, CleanupOptions, CleanupReport, CleanupResult, CleanupStatus, CleanupSummary,
    ScheduledOnRebootSummary,
};
pub use model::{JunkCandidate, JunkFailure, JunkKind, JunkReport};
pub use reboot::{RebootScheduleFailure, RebootScheduleReport, RebootScheduler};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::model::AppEntry;
use crate::paths::SystemPaths;
use crate::ports::{FileSystem, RegistryReader, ShortcutResolver};
use crate::safety::{CandidateRef, ConfidenceLevel, SafetyAssessment, SafetyEngine};
use crate::util::{normalize_path_key, stable_id};

pub struct JunkScanner {
    fs: Arc<dyn FileSystem>,
    registry: Arc<dyn RegistryReader>,
    shortcuts: Arc<dyn ShortcutResolver>,
    paths: SystemPaths,
}

impl JunkScanner {
    pub fn new(
        fs: Arc<dyn FileSystem>,
        registry: Arc<dyn RegistryReader>,
        shortcuts: Arc<dyn ShortcutResolver>,
        paths: SystemPaths,
    ) -> Self {
        Self {
            fs,
            registry,
            shortcuts,
            paths,
        }
    }

    /// Scan leftovers from `uninstalled`, protecting anything referenced by
    /// `remaining`.
    pub fn scan(&self, uninstalled: &[AppEntry], remaining: &[AppEntry]) -> JunkReport {
        let _span = tracing::info_span!("junk_scan").entered();
        let mut report = JunkReport::default();
        let mut candidates: BTreeMap<String, JunkCandidate> = BTreeMap::new();
        let safety = SafetyEngine::new(self.fs.as_ref(), &self.paths, remaining);
        for app in uninstalled
            .iter()
            .filter(|app| app.source.skips_leftovers())
        {
            report.failures.push(JunkFailure {
                label: app.display_name.clone(),
                message: "leftover scan skipped: Windows features and updates are managed by Component Based Servicing".into(),
            });
        }
        let filtered_storage;
        let scannable = if uninstalled.iter().any(|app| app.source.skips_leftovers()) {
            filtered_storage = uninstalled
                .iter()
                .filter(|app| !app.source.skips_leftovers())
                .cloned()
                .collect::<Vec<_>>();
            filtered_storage.as_slice()
        } else {
            uninstalled
        };
        if scannable.is_empty() {
            return report;
        }

        for scanned in paths::collect(
            self.fs.as_ref(),
            self.shortcuts.as_ref(),
            &self.paths,
            scannable,
            remaining,
            &mut report.failures,
        ) {
            let app = &scannable[scanned.app_index];
            let assessment = safety.assess_path(app, &scanned.path, &scanned.role);
            let candidate =
                self.path_candidate(app, scanned.kind, scanned.path, scanned.target, assessment);
            merge(&mut candidates, candidate);
        }

        let mut registry_scanned =
            registry::collect(self.registry.as_ref(), scannable, &mut report.failures);
        registry_scanned.extend(registry::collect_services(
            self.registry.as_ref(),
            scannable,
            &mut report.failures,
        ));
        for scanned in registry_scanned {
            let app = &scannable[scanned.app_index];
            let mut assessment = safety.assess_registry(app, &scanned.key, scanned.role);
            if let Some(cap) = scanned.cap {
                if assessment.level > cap {
                    assessment.level = cap;
                    assessment
                        .reasons
                        .push("run-once entry may be post-uninstall cleanup".into());
                }
            }
            let mut candidate = registry_candidate(
                app,
                scanned.kind,
                scanned.key,
                scanned.value,
                scanned.target,
                assessment,
            );
            candidate.manual_only = scanned.kind.is_manual_only();
            merge(&mut candidates, candidate);
        }

        report.candidates = candidates.into_values().collect();
        report.candidates.sort_by_cached_key(|candidate| {
            (
                std::cmp::Reverse(candidate.confidence),
                candidate.display.to_lowercase(),
            )
        });
        report
    }

    fn path_candidate(
        &self,
        app: &AppEntry,
        kind: JunkKind,
        path: PathBuf,
        target: Option<PathBuf>,
        assessment: SafetyAssessment,
    ) -> JunkCandidate {
        // The safety pass already walked this tree; reuse its counts instead of
        // traversing the directory a second time. The fallback only runs for
        // paths whose walk could not produce a complete count.
        let size_bytes = if assessment.level >= ConfidenceLevel::Good {
            assessment
                .stats
                .map(|(bytes, _)| bytes)
                .or_else(|| directory_size(self.fs.as_ref(), &path))
        } else {
            None
        };
        let display = display_for(&path);
        let reparse_point = self.fs.is_reparse_point(&path);
        let manual_only = kind.is_manual_only();
        finalize(
            app,
            kind,
            Some(path.clone()),
            None,
            target,
            display,
            size_bytes,
            assessment,
            manual_only,
            reparse_point,
            CandidateRef::Path(path),
        )
    }
}

fn registry_candidate(
    app: &AppEntry,
    kind: JunkKind,
    key: crate::ports::RegistryKey,
    value: Option<String>,
    target: Option<PathBuf>,
    assessment: SafetyAssessment,
) -> JunkCandidate {
    let display = match &value {
        Some(value) => format!("{}\\{value}", key.path),
        None => key.path.clone(),
    };
    let reference = CandidateRef::Registry(key.clone());
    let mut candidate = finalize(
        app,
        kind,
        None,
        Some(key),
        target,
        display,
        None,
        assessment,
        kind.is_manual_only(),
        false,
        reference,
    );
    if let Some(value) = value {
        candidate.id = stable_id("junk", &[kind.tag(), &candidate.id, &value.to_lowercase()]);
        candidate.registry_value = Some(value);
    }
    candidate
}

#[allow(clippy::too_many_arguments)]
fn finalize(
    app: &AppEntry,
    kind: JunkKind,
    path: Option<PathBuf>,
    registry_key: Option<crate::ports::RegistryKey>,
    target: Option<PathBuf>,
    display: String,
    size_bytes: Option<u64>,
    assessment: SafetyAssessment,
    manual_only: bool,
    reparse_point: bool,
    reference: CandidateRef,
) -> JunkCandidate {
    let id = stable_id("junk", &[kind.tag(), &reference_key(&reference)]);
    JunkCandidate {
        id,
        app_ids: vec![app.id.clone()],
        kind,
        path,
        registry_key,
        registry_value: None,
        target,
        display,
        size_bytes,
        confidence: assessment.level,
        hard_blocked: assessment.hard_blocked,
        reasons: assessment.reasons,
        selected_by_default: !manual_only
            && !assessment.hard_blocked
            && assessment.level >= ConfidenceLevel::Good,
        manual_only,
        reparse_point,
    }
}

fn merge(candidates: &mut BTreeMap<String, JunkCandidate>, candidate: JunkCandidate) {
    let key = candidate
        .registry_key
        .as_ref()
        .map(|key| {
            format!(
                "reg:{}:{:?}:{}:{}",
                hive(key.hive),
                key.view,
                normalize_path_key(Path::new(&key.path)),
                candidate
                    .registry_value
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
            )
        })
        .or_else(|| {
            candidate
                .path
                .as_ref()
                .map(|path| format!("path:{}", normalize_path_key(path)))
        })
        .unwrap_or_else(|| format!("id:{}", candidate.id));

    match candidates.get_mut(&key) {
        Some(existing) => {
            for app_id in candidate.app_ids {
                if !existing.app_ids.contains(&app_id) {
                    existing.app_ids.push(app_id);
                }
            }
            for reason in candidate.reasons {
                if !existing.reasons.contains(&reason) {
                    existing.reasons.push(reason);
                }
            }
            if candidate.confidence > existing.confidence {
                existing.confidence = candidate.confidence;
            }
            existing.selected_by_default =
                existing.selected_by_default || candidate.selected_by_default;
            existing.manual_only = existing.manual_only || candidate.manual_only;
            existing.hard_blocked = existing.hard_blocked || candidate.hard_blocked;
            existing.reparse_point = existing.reparse_point || candidate.reparse_point;
            existing.size_bytes = existing.size_bytes.or(candidate.size_bytes);
        }
        None => {
            candidates.insert(key, candidate);
        }
    }
}

fn directory_size(fs: &dyn FileSystem, path: &Path) -> Option<u64> {
    directory_stats(fs, path).map(|(bytes, _)| bytes)
}

pub(crate) fn directory_stats(fs: &dyn FileSystem, path: &Path) -> Option<(u64, u64)> {
    if !fs.is_dir(path) {
        return fs.file_size(path).map(|size| (size, 1));
    }
    let mut total = 0_u64;
    let mut files = 0_u64;
    let mut budget = 20_000_usize;
    walk_stats(fs, path, 0, &mut total, &mut files, &mut budget)?;
    Some((total, files))
}

fn walk_stats(
    fs: &dyn FileSystem,
    path: &Path,
    depth: usize,
    total: &mut u64,
    files: &mut u64,
    budget: &mut usize,
) -> Option<()> {
    if depth >= 16 || *budget == 0 {
        return None;
    }
    for entry in fs.read_dir_meta(path).ok()? {
        *budget -= 1;
        if *budget == 0 {
            return None;
        }
        if entry.is_reparse_point {
            continue;
        }
        if entry.is_dir {
            walk_stats(fs, &entry.path, depth + 1, total, files, budget)?;
        } else {
            *total = total.saturating_add(entry.file_size);
            *files = files.saturating_add(1);
        }
    }
    Some(())
}

fn display_for(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn hive(hive: crate::ports::RegistryHive) -> &'static str {
    match hive {
        crate::ports::RegistryHive::Hklm => "hklm",
        crate::ports::RegistryHive::Hkcu => "hkcu",
    }
}

fn reference_key(reference: &CandidateRef) -> String {
    match reference {
        CandidateRef::Path(path) => normalize_path_key(path),
        CandidateRef::Registry(key) => format!(
            "{}:{:?}:{}",
            hive(key.hive),
            key.view,
            normalize_path_key(Path::new(&key.path))
        ),
    }
}
