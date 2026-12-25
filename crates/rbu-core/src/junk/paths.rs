//! Filesystem candidate discovery.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::junk::model::{JunkFailure, JunkKind};
use crate::model::AppEntry;
use crate::paths::SystemPaths;
use crate::ports::{FileSystem, ShortcutResolver};
use crate::safety::PathRole;
use crate::util::{
    app_name_variants, app_name_variants_full, decode_text, decode_xml_entities,
    exe_path_from_command, expand_env_vars, names_match, normalize_name_key, normalize_path_key,
    path_is_within,
};

pub(super) struct ScannedPath {
    pub app_index: usize,
    pub path: PathBuf,
    pub kind: JunkKind,
    pub role: PathRole,
    pub target: Option<PathBuf>,
}

pub(super) fn collect(
    fs: &dyn FileSystem,
    shortcuts: &dyn ShortcutResolver,
    paths: &SystemPaths,
    apps: &[AppEntry],
    remaining: &[AppEntry],
    failures: &mut Vec<JunkFailure>,
) -> Vec<ScannedPath> {
    // Enumerate the shared system locations once, then match every removed app
    // against that snapshot in memory. Re-reading AppData, Start Menu/Desktop
    // shortcuts, task XML and the four Software roots per app made this scan
    // O(apps x system) in both I/O and COM calls.
    let appdata = AppDataSnapshot::capture(fs, paths);
    let shortcuts = ShortcutSnapshot::capture(fs, shortcuts, paths);
    let tasks = TaskSnapshot::capture(fs, paths);
    let mut appdata_children: HashMap<PathBuf, Vec<(PathBuf, String)>> = HashMap::new();

    let mut found = Vec::new();
    for (app_index, app) in apps.iter().enumerate() {
        if let Some(install) = &app.install_location {
            if fs.exists(install) && fs.is_dir(install) {
                found.push(ScannedPath {
                    app_index,
                    path: install.clone(),
                    kind: JunkKind::InstallDirectory,
                    role: PathRole::InstallDirectory,
                    target: None,
                });
            }
            if let Some(parent) = install.parent() {
                if is_publisher_parent(parent, paths)
                    && fs.is_dir(parent)
                    && fs.read_dir(parent).is_ok_and(|entries| entries.is_empty())
                {
                    found.push(ScannedPath {
                        app_index,
                        path: parent.to_path_buf(),
                        kind: JunkKind::PublisherDirectory,
                        role: PathRole::PublisherDirectory,
                        target: None,
                    });
                }
            }
        }
        collect_appdata(&appdata, app, app_index, &mut appdata_children, &mut found);
        collect_program_dirs(fs, paths, app, app_index, remaining, &mut found);
        collect_shortcuts(&shortcuts, app, app_index, failures, &mut found);
        collect_tasks(&tasks, app, app_index, &mut found);
        collect_wer(fs, paths, app, app_index, &mut found);
        collect_prefetch(fs, paths, app, app_index, &mut found);
        collect_uninstaller_file(fs, app, app_index, remaining, &mut found);
    }
    found
}

/// Executable file names belonging to the app: the recorded icon and
/// uninstaller plus executables still present in the install location.
fn app_exe_names(fs: &dyn FileSystem, app: &AppEntry) -> Vec<String> {
    let mut names = Vec::new();
    for command in [
        app.display_icon.as_deref(),
        app.uninstall_string.as_deref(),
        app.quiet_uninstall_string.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(exe) = exe_path_from_command(command) {
            if let Some(name) = exe.file_name().and_then(|name| name.to_str()) {
                names.push(name.to_ascii_lowercase());
            }
        }
    }
    if let Some(install) = &app.install_location {
        if let Ok(entries) = fs.read_dir(install) {
            for entry in entries {
                if entry.is_dir {
                    continue;
                }
                if let Some(name) = entry.path.file_name().and_then(|name| name.to_str()) {
                    if name.to_ascii_lowercase().ends_with(".exe") {
                        names.push(name.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Leftover folders under Program Files matching the app by name, when the
/// recorded install location is elsewhere or already gone.
fn collect_program_dirs(
    fs: &dyn FileSystem,
    paths: &SystemPaths,
    app: &AppEntry,
    app_index: usize,
    remaining: &[AppEntry],
    found: &mut Vec<ScannedPath>,
) {
    let variants = app_name_variants_full(app);
    let publisher = app.publisher.as_deref().map(normalize_name_key);
    let install_key = app.install_location.as_deref().map(normalize_path_key);
    for root in [&paths.program_files, &paths.program_files_x86]
        .into_iter()
        .flatten()
    {
        for (path, leaf_key) in child_dirs(fs, root) {
            let mut candidates = Vec::new();
            if variants.iter().any(|variant| names_match(&leaf_key, variant))
                && publisher.as_deref() != Some(leaf_key.as_str())
            {
                candidates.push(path.clone());
            }
            if publisher.as_deref() == Some(leaf_key.as_str()) {
                for (child_path, child_key) in child_dirs(fs, &path) {
                    if variants.iter().any(|variant| names_match(&child_key, variant)) {
                        candidates.push(child_path);
                    }
                }
            }
            for candidate in candidates {
                let key = normalize_path_key(&candidate);
                if install_key.as_deref() == Some(key.as_str()) {
                    continue;
                }
                // Another installed app living inside keeps the folder.
                let still_used = remaining.iter().any(|other| {
                    other.install_location.as_deref().is_some_and(|install| {
                        path_is_within(&normalize_path_key(install), &key)
                    })
                });
                if still_used {
                    continue;
                }
                found.push(ScannedPath {
                    app_index,
                    path: candidate,
                    kind: JunkKind::ProgramDirectory,
                    role: PathRole::AppDataDirectory,
                    target: None,
                });
            }
        }
    }
}

/// Windows Error Reporting report folders named after the app's executables.
fn collect_wer(
    fs: &dyn FileSystem,
    paths: &SystemPaths,
    app: &AppEntry,
    app_index: usize,
    found: &mut Vec<ScannedPath>,
) {
    let exe_names = app_exe_names(fs, app);
    if exe_names.is_empty() {
        return;
    }
    let mut roots = Vec::new();
    for base in [&paths.program_data, &paths.local_appdata]
        .into_iter()
        .flatten()
    {
        for leaf in ["ReportArchive", "ReportQueue"] {
            roots.push(base.join("Microsoft").join("Windows").join("WER").join(leaf));
        }
    }
    for root in roots {
        for (path, leaf_key) in child_dirs(fs, &root) {
            // Report folders look like AppCrash_<exe>_<hash>_<...>.
            let Some(rest) = leaf_key.strip_prefix("appcrash_") else {
                continue;
            };
            if exe_names.iter().any(|exe| rest.starts_with(exe.as_str())) {
                found.push(ScannedPath {
                    app_index,
                    path,
                    kind: JunkKind::WerReport,
                    role: PathRole::Other,
                    target: None,
                });
            }
        }
    }
}

/// Prefetch files for the app's executables. Questionable by role: the
/// match is by executable file name only.
fn collect_prefetch(
    fs: &dyn FileSystem,
    paths: &SystemPaths,
    app: &AppEntry,
    app_index: usize,
    found: &mut Vec<ScannedPath>,
) {
    let Some(windows) = &paths.windows_dir else {
        return;
    };
    let exe_names = app_exe_names(fs, app);
    if exe_names.is_empty() {
        return;
    }
    let root = windows.join("Prefetch");
    let Ok(entries) = fs.read_dir(&root) else {
        return;
    };
    for entry in entries {
        if entry.is_dir {
            continue;
        }
        let Some(name) = entry.path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(".pf") else {
            continue;
        };
        // Prefetch names are <EXE NAME>-<hash>.pf.
        let Some((exe, _hash)) = stem.rsplit_once('-') else {
            continue;
        };
        if exe_names.iter().any(|known| known == exe) {
            found.push(ScannedPath {
                app_index,
                path: entry.path.clone(),
                kind: JunkKind::PrefetchFile,
                role: PathRole::PrefetchFile,
                target: None,
            });
        }
    }
}

/// The uninstaller executable itself when it lives outside the install
/// location (and is not shared with a remaining app).
fn collect_uninstaller_file(
    fs: &dyn FileSystem,
    app: &AppEntry,
    app_index: usize,
    remaining: &[AppEntry],
    found: &mut Vec<ScannedPath>,
) {
    let Some(command) = app.uninstaller_command() else {
        return;
    };
    let Some(exe) = exe_path_from_command(command) else {
        return;
    };
    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name == "msiexec.exe" || !fs.exists(&exe) || fs.is_dir(&exe) {
        return;
    }
    if app.install_location.as_deref().is_some_and(|install| {
        path_is_within(&normalize_path_key(&exe), &normalize_path_key(install))
    }) {
        return;
    }
    let exe_key = normalize_path_key(&exe);
    let shared = remaining.iter().any(|other| {
        other
            .uninstaller_command()
            .and_then(exe_path_from_command)
            .is_some_and(|other_exe| normalize_path_key(&other_exe) == exe_key)
    });
    if shared {
        return;
    }
    found.push(ScannedPath {
        app_index,
        path: exe,
        kind: JunkKind::UninstallerFile,
        role: PathRole::UninstallerFile,
        target: None,
    });
}

/// Directory children of one AppData root, captured once per batch scan.
struct AppDataRoot {
    dirs: Vec<(PathBuf, String)>,
}

struct AppDataSnapshot<'a> {
    fs: &'a dyn FileSystem,
    roots: Vec<AppDataRoot>,
}

impl<'a> AppDataSnapshot<'a> {
    fn capture(fs: &'a dyn FileSystem, paths: &SystemPaths) -> Self {
        let roots: Vec<PathBuf> = [
            paths.appdata.as_ref(),
            paths.local_appdata.as_ref(),
            paths.program_data.as_ref(),
        ]
        .into_iter()
        .flatten()
        .cloned()
        .chain(
            paths
                .local_appdata
                .as_ref()
                .map(|root| root.join("Programs")),
        )
        .chain(
            paths
                .local_appdata
                .as_ref()
                .and_then(|root| root.parent().map(|parent| parent.join("LocalLow"))),
        )
        .chain(
            paths
                .local_appdata
                .as_ref()
                .map(|root| root.join("VirtualStore")),
        )
        .collect();
        let roots = roots
            .into_iter()
            .map(|root| AppDataRoot {
                dirs: child_dirs(fs, &root),
            })
            .collect();
        Self { fs, roots }
    }
}

/// Direct child directories with their normalized leaf names.
fn child_dirs(fs: &dyn FileSystem, root: &Path) -> Vec<(PathBuf, String)> {
    fs.read_dir(root)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.is_dir)
        .filter_map(|entry| {
            let leaf = entry.path.file_name()?.to_str()?.to_string();
            Some((entry.path, normalize_name_key(&leaf)))
        })
        .collect()
}

fn collect_appdata(
    snapshot: &AppDataSnapshot<'_>,
    app: &AppEntry,
    app_index: usize,
    publisher_children: &mut HashMap<PathBuf, Vec<(PathBuf, String)>>,
    found: &mut Vec<ScannedPath>,
) {
    let variants = name_variants(app);
    // `variants` also contains the bare publisher, so it alone cannot tell an
    // app folder named after its publisher (Spotify) from a publisher
    // container (Acme for Acme Editor). The display-name variants can.
    let display_variants = app_name_variants(&app.display_name);
    let publisher = app.publisher.as_deref().map(normalize_name_key);

    for root in &snapshot.roots {
        for (path, leaf_key) in &root.dirs {
            if name_matches_any(leaf_key, &variants) && name_matches_any(leaf_key, &display_variants) {
                found.push(ScannedPath {
                    app_index,
                    path: path.clone(),
                    kind: JunkKind::AppDataDirectory,
                    role: PathRole::AppDataDirectory,
                    target: None,
                });
                continue;
            }
            let is_publisher = publisher.as_deref() == Some(leaf_key.as_str());
            if is_publisher {
                // Publisher folders are only expanded for actual publisher
                // matches, and only once even when several apps share it.
                let children = publisher_children
                    .entry(path.clone())
                    .or_insert_with(|| child_dirs(snapshot.fs, path));
                // Empty means no entries at all: loose files count too, and
                // an unreadable folder is treated as not empty.
                let is_empty = snapshot
                    .fs
                    .read_dir(path)
                    .is_ok_and(|entries| entries.is_empty());
                if is_empty {
                    found.push(ScannedPath {
                        app_index,
                        path: path.clone(),
                        kind: JunkKind::PublisherDirectory,
                        role: PathRole::PublisherDirectory,
                        target: None,
                    });
                    continue;
                }
                for (child_path, child_key) in children.iter() {
                    if name_matches_any(child_key, &variants) {
                        found.push(ScannedPath {
                            app_index,
                            path: child_path.clone(),
                            kind: JunkKind::AppDataDirectory,
                            role: PathRole::AppDataDirectory,
                            target: None,
                        });
                    }
                }
                continue;
            }
            if name_matches_any(leaf_key, &variants) {
                found.push(ScannedPath {
                    app_index,
                    path: path.clone(),
                    kind: JunkKind::AppDataDirectory,
                    role: PathRole::AppDataDirectory,
                    target: None,
                });
                continue;
            }
            // Second level: <root>\<anything>\<app> folders whose parent is
            // not the publisher (suite folders, vendor abbreviations).
            // Display-name variants only, never the bare publisher.
            let grandchildren = publisher_children
                .entry(path.clone())
                .or_insert_with(|| child_dirs(snapshot.fs, path));
            for (child_path, child_key) in grandchildren.iter() {
                if name_matches_any(child_key, &display_variants) {
                    found.push(ScannedPath {
                        app_index,
                        path: child_path.clone(),
                        kind: JunkKind::AppDataDirectory,
                        role: PathRole::AppDataDirectory,
                        target: None,
                    });
                }
            }
        }
    }
}

struct ShortcutLink {
    path: PathBuf,
    leaf_key: String,
    kind: JunkKind,
    target: Result<PathBuf, String>,
}

struct ShortcutSnapshot {
    links: Vec<ShortcutLink>,
}

impl ShortcutSnapshot {
    fn capture(fs: &dyn FileSystem, shortcuts: &dyn ShortcutResolver, paths: &SystemPaths) -> Self {
        let mut roots = Vec::new();
        if let Some(root) = &paths.start_menu_user {
            roots.push((root.clone(), JunkKind::StartMenuShortcut, 5));
        }
        if let Some(root) = &paths.start_menu_common {
            roots.push((root.clone(), JunkKind::StartMenuShortcut, 5));
        }
        if let Some(root) = &paths.desktop_user {
            roots.push((root.clone(), JunkKind::DesktopShortcut, 1));
        }
        if let Some(root) = &paths.desktop_public {
            roots.push((root.clone(), JunkKind::DesktopShortcut, 1));
        }

        let mut links = Vec::new();
        for (root, kind, max_depth) in roots {
            let mut walked = Vec::new();
            walk_links(fs, &root, max_depth, &mut walked);
            for path in walked {
                let leaf_key = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .map(normalize_name_key)
                    .unwrap_or_default();
                // Resolve each shortcut once per batch instead of once per app.
                let target = shortcuts.resolve(&path).map_err(|error| error.to_string());
                links.push(ShortcutLink {
                    path,
                    leaf_key,
                    kind,
                    target,
                });
            }
        }
        Self { links }
    }
}

fn collect_shortcuts(
    snapshot: &ShortcutSnapshot,
    app: &AppEntry,
    app_index: usize,
    failures: &mut Vec<JunkFailure>,
    found: &mut Vec<ScannedPath>,
) {
    let variants = name_variants(app);
    for link in &snapshot.links {
        let target = match &link.target {
            Ok(target) => Some(target.clone()),
            Err(message) => {
                if name_matches_any(&link.leaf_key, &variants) {
                    failures.push(JunkFailure {
                        label: link.path.display().to_string(),
                        message: message.clone(),
                    });
                }
                None
            }
        };
        let target_inside = target
            .as_deref()
            .is_some_and(|target| target_belongs_to(target, app));
        if target_inside || name_matches_any(&link.leaf_key, &variants) {
            found.push(ScannedPath {
                app_index,
                path: link.path.clone(),
                kind: link.kind,
                role: PathRole::Shortcut {
                    target: target.clone(),
                },
                target,
            });
        }
    }
}

fn walk_links(fs: &dyn FileSystem, root: &Path, max_depth: usize, links: &mut Vec<PathBuf>) {
    if links.len() >= 3_000 || max_depth == 0 || !fs.is_dir(root) {
        return;
    }
    let Ok(entries) = fs.read_dir(root) else {
        return;
    };
    for entry in entries {
        if fs.is_reparse_point(&entry.path) {
            continue;
        }
        if entry.is_dir {
            walk_links(fs, &entry.path, max_depth - 1, links);
        } else if entry
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            links.push(entry.path);
        }
    }
}

#[derive(Default)]
struct TaskSnapshot {
    files: Vec<TaskFile>,
}

struct TaskFile {
    path: PathBuf,
    target: PathBuf,
    target_key: String,
}

impl TaskSnapshot {
    fn capture(fs: &dyn FileSystem, paths: &SystemPaths) -> Self {
        let Some(tasks_root) = paths
            .windows_dir
            .as_ref()
            .map(|root| root.join(r"System32\Tasks"))
        else {
            return Self::default();
        };
        let mut walked = Vec::new();
        walk_files(fs, &tasks_root, 4, &mut walked);
        // Parse each task's XML once; the old code re-read every task for
        // every removed application.
        let files = walked
            .into_iter()
            .filter_map(|path| {
                let text = read_task_xml(fs, &path)?;
                let command = xml_tag(&text, "Command")?;
                let command = expand_env_vars(command.trim_matches('"').trim());
                let target = exe_path_from_command(&command)?;
                let target_key = normalize_path_key(&target);
                Some(TaskFile {
                    path,
                    target,
                    target_key,
                })
            })
            .collect();
        Self { files }
    }
}

fn collect_tasks(
    snapshot: &TaskSnapshot,
    app: &AppEntry,
    app_index: usize,
    found: &mut Vec<ScannedPath>,
) {
    let install_key = app
        .install_location
        .as_deref()
        .map(normalize_path_key)
        .unwrap_or_default();
    let variants = app_name_variants_full(app);
    for task in &snapshot.files {
        let task_name = task
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .map(normalize_name_key)
            .unwrap_or_default();
        if (!install_key.is_empty() && path_is_within(&task.target_key, &install_key))
            || name_matches_any(&task_name, &variants)
        {
            found.push(ScannedPath {
                app_index,
                path: task.path.clone(),
                kind: JunkKind::ScheduledTask,
                role: PathRole::Other,
                target: Some(task.target.clone()),
            });
        }
    }
}

fn walk_files(fs: &dyn FileSystem, root: &Path, max_depth: usize, files: &mut Vec<PathBuf>) {
    if files.len() >= 2_000 || max_depth == 0 || !fs.is_dir(root) {
        return;
    }
    let Ok(entries) = fs.read_dir(root) else {
        return;
    };
    for entry in entries {
        if fs.is_reparse_point(&entry.path) {
            continue;
        }
        if entry.is_dir {
            walk_files(fs, &entry.path, max_depth - 1, files);
        } else {
            files.push(entry.path);
        }
    }
}

/// Task XML is tiny metadata; cap the read so a corrupt path cannot balloon it.
const TASK_XML_LIMIT: usize = 256 * 1024;

/// Read a scheduled-task XML as text. Task Scheduler stores UTF-16 LE, which
/// `read_to_string` rejects as invalid UTF-8, so decode the raw bytes instead.
fn read_task_xml(fs: &dyn FileSystem, path: &Path) -> Option<String> {
    let bytes = fs.read_prefix(path, TASK_XML_LIMIT).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(decode_text(&bytes))
}

fn xml_tag(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(decode_xml_entities(text[start..end].trim()))
}

pub(super) fn name_variants(app: &AppEntry) -> Vec<String> {
    app_name_variants_full(app)
}

fn name_matches_any(name: &str, variants: &[String]) -> bool {
    variants.iter().any(|variant| names_match(name, variant))
}

fn target_belongs_to(target: &Path, app: &AppEntry) -> bool {
    app.install_location.as_deref().is_some_and(|install| {
        path_is_within(&normalize_path_key(target), &normalize_path_key(install))
    })
}

fn is_publisher_parent(parent: &Path, paths: &SystemPaths) -> bool {
    let key = normalize_path_key(parent);
    let roots = [
        paths.program_files.as_ref(),
        paths.program_files_x86.as_ref(),
    ]
    .into_iter()
    .flatten()
    .map(|root| normalize_path_key(root));
    for root in roots {
        if key == root || !path_is_within(&key, &root) {
            continue;
        }
        let parent_key = parent.parent().map(normalize_path_key).unwrap_or_default();
        return parent_key == root;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::junk::model::JunkKind;
    use crate::model::AppSource;
    use crate::ports::ShortcutError;
    use crate::test_support::InMemoryFileSystem;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn app() -> AppEntry {
        let mut app = AppEntry::new("a", "Acme Editor", AppSource::Registry);
        app.publisher = Some("Acme".into());
        app
    }

    struct NoShortcuts;

    impl ShortcutResolver for NoShortcuts {
        fn resolve(&self, _shortcut: &Path) -> Result<PathBuf, ShortcutError> {
            Err(ShortcutError::new(0, "shortcuts disabled"))
        }
    }

    #[derive(Default)]
    struct CountingShortcuts {
        calls: AtomicUsize,
    }

    impl CountingShortcuts {
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl ShortcutResolver for CountingShortcuts {
        fn resolve(&self, shortcut: &Path) -> Result<PathBuf, ShortcutError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(shortcut.with_extension("exe"))
        }
    }

    #[test]
    fn variants_include_publisher_and_truncated_name() {
        let variants = name_variants(&app());
        assert!(variants.contains(&"acme editor".into()));
        assert!(variants.contains(&"acme".into()));
    }

    #[test]
    fn variants_strip_marketing_and_version_suffixes() {
        let mut app = app();
        app.display_name = "7-Zip 24.08 (x64)".into();
        let variants = name_variants(&app);
        assert!(
            variants.contains(&"7-zip".to_string()),
            "version suffix must not hide the app name: {variants:?}"
        );
    }

    #[test]
    fn appdata_candidates_match_app_and_publisher_children() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let app = app();
        let appdata = paths.appdata.clone().unwrap();
        let fs = InMemoryFileSystem::new()
            .with_file(appdata.join("Acme Editor").join("config.json"), b"{}")
            .with_file(
                appdata.join("Acme").join("Acme Editor").join("cache.bin"),
                b"x",
            );
        let snapshot = AppDataSnapshot::capture(&fs, &paths);
        let mut children = HashMap::new();
        let mut found = Vec::new();
        collect_appdata(&snapshot, &app, 0, &mut children, &mut found);
        let names: Vec<_> = found
            .iter()
            .map(|candidate| {
                candidate
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        assert!(names.contains(&"Acme Editor".to_string()));
    }

    #[test]
    fn file_only_publisher_directory_is_not_emitted_as_publisher_directory() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let app = app();
        let appdata = paths.appdata.clone().unwrap();
        let publisher_dir = appdata.join("Acme");
        let fs = InMemoryFileSystem::new().with_file(publisher_dir.join("loose.txt"), b"x");
        let snapshot = AppDataSnapshot::capture(&fs, &paths);
        let mut children = HashMap::new();
        let mut found = Vec::new();
        collect_appdata(&snapshot, &app, 0, &mut children, &mut found);
        assert!(
            !found.iter().any(|candidate| {
                candidate.path == publisher_dir && candidate.kind == JunkKind::PublisherDirectory
            }),
            "a publisher folder holding loose files is not empty: {found:?}",
            found = found
                .iter()
                .map(|candidate| (&candidate.path, candidate.kind))
                .collect::<Vec<_>>()
        );
        assert!(
            !found
                .iter()
                .any(|candidate| candidate.path == publisher_dir),
            "a file-only publisher folder must not be emitted at all: {found:?}",
            found = found
                .iter()
                .map(|candidate| (&candidate.path, candidate.kind))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn app_named_after_its_publisher_is_emitted_as_appdata_directory() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let mut named = AppEntry::new("spotify", "Spotify", AppSource::Registry);
        named.publisher = Some("Spotify".into());
        let appdata = paths.appdata.clone().unwrap();
        let app_dir = appdata.join("Spotify");
        let fs = InMemoryFileSystem::new().with_file(app_dir.join("data.bin"), b"x");
        let snapshot = AppDataSnapshot::capture(&fs, &paths);
        let mut children = HashMap::new();
        let mut found = Vec::new();
        collect_appdata(&snapshot, &named, 0, &mut children, &mut found);
        assert!(
            found.iter().any(|candidate| {
                candidate.path == app_dir && candidate.kind == JunkKind::AppDataDirectory
            }),
            "display_name == publisher must not be skipped as a container: {found:?}",
            found = found
                .iter()
                .map(|candidate| (&candidate.path, candidate.kind))
                .collect::<Vec<_>>()
        );
        assert!(
            !found.iter().any(|candidate| {
                candidate.path == app_dir && candidate.kind == JunkKind::PublisherDirectory
            }),
            "the app folder itself is not an empty publisher folder: {found:?}",
            found = found
                .iter()
                .map(|candidate| (&candidate.path, candidate.kind))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn publisher_container_with_matching_child_is_expanded_not_emitted_as_appdata() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let app = app();
        let appdata = paths.appdata.clone().unwrap();
        let container = appdata.join("Acme");
        let child = container.join("Acme Editor");
        let fs = InMemoryFileSystem::new().with_file(child.join("cache.bin"), b"x");
        let snapshot = AppDataSnapshot::capture(&fs, &paths);
        let mut children = HashMap::new();
        let mut found = Vec::new();
        collect_appdata(&snapshot, &app, 0, &mut children, &mut found);
        assert!(
            !found.iter().any(|candidate| candidate.path == container),
            "a publisher container must not be emitted itself: {found:?}",
            found = found
                .iter()
                .map(|candidate| (&candidate.path, candidate.kind))
                .collect::<Vec<_>>()
        );
        assert!(
            found
                .iter()
                .any(|candidate| candidate.path == child
                    && candidate.kind == JunkKind::AppDataDirectory),
            "the matching app child inside the publisher container must still be emitted: {found:?}",
            found = found
                .iter()
                .map(|candidate| (&candidate.path, candidate.kind))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn local_appdata_programs_is_scanned() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let app = app();
        let programs = paths.local_appdata.as_ref().unwrap().join("Programs");
        let fs = InMemoryFileSystem::new()
            .with_file(programs.join("Acme Editor").join("app.exe"), b"exe");
        let snapshot = AppDataSnapshot::capture(&fs, &paths);
        let mut children = HashMap::new();
        let mut found = Vec::new();
        collect_appdata(&snapshot, &app, 0, &mut children, &mut found);
        assert!(found
            .iter()
            .any(|candidate| candidate.path == programs.join("Acme Editor")));
    }

    #[test]
    fn bulk_scan_matches_every_app_against_one_snapshot() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let appdata = paths.appdata.clone().unwrap();

        let mut acme = app();
        acme.install_location = Some(paths.program_files.clone().unwrap().join("Acme Editor"));
        let mut other = AppEntry::new("b", "Other Tool", AppSource::Registry);
        other.publisher = Some("Other Corp".into());
        other.install_location = Some(paths.program_files.clone().unwrap().join("Other Tool"));

        let fs = InMemoryFileSystem::new()
            .with_file(appdata.join("Acme Editor").join("config.json"), b"{}")
            .with_file(
                appdata.join("Acme").join("Acme Editor").join("cache.bin"),
                b"x",
            )
            .with_file(
                appdata
                    .join("Other Corp")
                    .join("Other Tool")
                    .join("data.bin"),
                b"y",
            );
        let apps = vec![acme, other];
        let found = collect(&fs, &NoShortcuts, &paths, &apps, &[], &mut Vec::new());

        let for_app = |index: usize| {
            found
                .iter()
                .filter(|candidate| candidate.app_index == index)
                .map(|candidate| candidate.path.clone())
                .collect::<Vec<_>>()
        };
        assert!(for_app(0).contains(&appdata.join("Acme Editor")));
        assert!(for_app(0).contains(&appdata.join(r"Acme\Acme Editor")));
        assert!(for_app(1).contains(&appdata.join(r"Other Corp\Other Tool")));
    }

    #[test]
    fn shortcuts_are_resolved_once_per_batch_not_per_app() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let link = paths.desktop_user.as_ref().unwrap().join("Acme Editor.lnk");
        let fs = InMemoryFileSystem::new().with_file(&link, b"lnk");
        let shortcut = CountingShortcuts::default();
        let apps = vec![app(), app()];
        let mut failures = Vec::new();

        let found = collect(&fs, &shortcut, &paths, &apps, &[], &mut failures);

        assert_eq!(
            shortcut.calls(),
            1,
            "a batch scan must resolve each .lnk once, not once per app"
        );
        assert_eq!(found.len(), 2, "both apps should see the matching shortcut");
        assert!(failures.is_empty());
    }

    fn task_path(paths: &SystemPaths, name: &str) -> PathBuf {
        paths
            .windows_dir
            .as_ref()
            .unwrap()
            .join("System32")
            .join("Tasks")
            .join(name)
    }

    fn utf16le_with_bom(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn task_xml(command: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task><Actions><Exec><Command>{command}</Command></Exec></Actions></Task>"#
        )
    }

    #[test]
    fn utf16le_task_xml_with_entities_finds_the_installer() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let install = paths.program_files.as_ref().unwrap().join("Acme Editor");
        let mut app = app();
        app.install_location = Some(install.clone());
        let exe = install.join("acme.exe");
        let xml = task_xml(&format!("&quot;{}&quot; /background", exe.display()));
        let path = task_path(&paths, "Acme Editor");
        let fs = InMemoryFileSystem::new().with_file(path.clone(), utf16le_with_bom(&xml));

        let snapshot = TaskSnapshot::capture(&fs, &paths);
        let mut found = Vec::new();
        collect_tasks(&snapshot, &app, 0, &mut found);

        assert_eq!(found.len(), 1, "the UTF-16 task XML must be readable");
        assert_eq!(found[0].kind, JunkKind::ScheduledTask);
        assert_eq!(found[0].path, path);
        assert_eq!(found[0].target.as_deref(), Some(exe.as_path()));
    }

    #[test]
    fn utf8_task_xml_entities_are_decoded() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let install = paths.program_files.as_ref().unwrap().join("Acme & Co");
        let mut app = app();
        app.install_location = Some(install.clone());
        let exe = install.join("acme.exe");
        // Task Scheduler escapes the ampersand as `&amp;`.
        let xml = task_xml(&format!("&quot;{}&quot;", exe.display())).replace('&', "&amp;");
        let xml = xml.replace("&amp;quot;", "&quot;");
        let path = task_path(&paths, "Acme & Co");
        let fs = InMemoryFileSystem::new().with_file(path, xml.as_bytes());

        let snapshot = TaskSnapshot::capture(&fs, &paths);
        let mut found = Vec::new();
        collect_tasks(&snapshot, &app, 0, &mut found);

        assert_eq!(
            found.len(),
            1,
            "`&amp;` must decode to `&` for path matching"
        );
        assert_eq!(found[0].target.as_deref(), Some(exe.as_path()));
    }
    #[test]
    fn compact_and_locallow_appdata_are_found() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let app = app();
        let compact = paths.appdata.clone().unwrap().join("AcmeEditor");
        let locallow = paths
            .local_appdata
            .as_ref()
            .unwrap()
            .parent()
            .unwrap()
            .join("LocalLow")
            .join("Acme Editor");
        let nested = paths
            .appdata
            .clone()
            .unwrap()
            .join("Suite")
            .join("Acme Editor");
        let fs = InMemoryFileSystem::new()
            .with_file(compact.join("config.json"), b"{}")
            .with_file(locallow.join("save.dat"), b"x")
            .with_file(nested.join("cache.bin"), b"x");
        let snapshot = AppDataSnapshot::capture(&fs, &paths);
        let mut children = HashMap::new();
        let mut found = Vec::new();
        collect_appdata(&snapshot, &app, 0, &mut children, &mut found);
        let found_paths: Vec<_> = found.iter().map(|item| item.path.clone()).collect();
        assert!(found_paths.contains(&compact), "{found_paths:?}");
        assert!(found_paths.contains(&locallow), "{found_paths:?}");
        assert!(found_paths.contains(&nested), "{found_paths:?}");
    }

    #[test]
    fn wer_and_prefetch_match_app_executables() {
        let temp = tempfile::TempDir::new().unwrap();
        let paths = SystemPaths::for_test(temp.path());
        let install = paths.program_files.clone().unwrap().join("Acme Editor");
        let mut app = app();
        app.install_location = Some(install.clone());
        app.display_icon = Some(install.join("acme.exe").display().to_string());
        let wer = paths
            .program_data
            .clone()
            .unwrap()
            .join("Microsoft").join("Windows").join("WER").join("ReportArchive")
            .join("AppCrash_acme.exe_1234");
        let prefetch = paths
            .windows_dir
            .clone()
            .unwrap()
            .join("Prefetch")
            .join("ACME.EXE-1234ABCD.pf");
        let fs = InMemoryFileSystem::new()
            .with_file(install.join("acme.exe"), b"exe")
            .with_file(wer.join("Report.wer"), b"x")
            .with_file(prefetch.clone(), b"x");
        let mut found = Vec::new();
        collect_wer(&fs, &paths, &app, 0, &mut found);
        collect_prefetch(&fs, &paths, &app, 0, &mut found);
        assert!(found.iter().any(|item| item.path == wer));
        assert!(found.iter().any(|item| item.path == prefetch));
    }
}
