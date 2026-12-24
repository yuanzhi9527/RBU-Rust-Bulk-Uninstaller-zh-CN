use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use egui::{Context, TextureHandle, TextureOptions};
use rbu_core::util::exe_path_from_command;
use rbu_core::{AppEntry, StartupEntry};
use rbu_win32::{IconImage, Win32IconExtractor};

/// Upper bound on the worker's decoded-icon cache. A 512-entry cap is a few
/// megabytes of RGBA and stops a large scan from pinning every icon forever.
const ICON_RAM_CACHE_CAPACITY: usize = 512;

pub enum IconRequest {
    Load {
        app_id: String,
        /// Raw spec handed to the extractor; it may carry the `,index` suffix.
        spec: String,
        /// Shared cache key derived from `spec`.
        key: String,
    },
    Shutdown,
}

pub enum IconResult {
    Loaded {
        app_id: String,
        key: String,
        image: IconImage,
    },
    Failed {
        app_id: String,
        key: String,
        message: String,
    },
}

pub struct IconService {
    pub requests: Sender<IconRequest>,
    pub results: Receiver<IconResult>,
}

impl IconService {
    pub fn spawn(ctx: Context) -> Self {
        let (request_tx, request_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        thread::spawn(move || {
            let extractor = Win32IconExtractor::new();
            let mut cache = RamIconCache::new(ICON_RAM_CACHE_CAPACITY);
            while let Ok(request) = request_rx.recv() {
                let IconRequest::Load { app_id, spec, key } = request else {
                    break;
                };
                let result = cache.get_or_extract(&key, || {
                    extractor
                        .extract_display_icon(&spec)
                        .map_err(|error| error.to_string())
                });
                let sent = match result {
                    Ok(image) => result_tx.send(IconResult::Loaded { app_id, key, image }),
                    Err(message) => result_tx.send(IconResult::Failed {
                        app_id,
                        key,
                        message,
                    }),
                };
                if sent.is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            requests: request_tx,
            results: result_rx,
        }
    }
}

/// LRU cache for decoded icons, keyed by normalized spec.
///
/// `order` is oldest-first, so the front is evicted when the cap is reached;
/// both operations are O(cache size), which is bounded by the cap.
struct RamIconCache {
    capacity: usize,
    entries: HashMap<String, Result<IconImage, String>>,
    order: VecDeque<String>,
}

impl RamIconCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get_or_extract(
        &mut self,
        key: &str,
        extract: impl FnOnce() -> Result<IconImage, String>,
    ) -> Result<IconImage, String> {
        if let Some(value) = self.entries.get(key).cloned() {
            self.touch(key);
            return value;
        }
        let value = extract();
        if self.entries.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key.to_owned(), value.clone());
        self.order.push_back(key.to_owned());
        value
    }

    fn touch(&mut self, key: &str) {
        if let Some(position) = self.order.iter().position(|candidate| candidate == key) {
            if let Some(entry) = self.order.remove(position) {
                self.order.push_back(entry);
            }
        }
    }
}

enum IconSlot {
    Ready(TextureHandle),
    Failed,
}

#[derive(Default)]
pub struct IconCache {
    /// GPU textures keyed by normalized spec, so apps sharing an executable
    /// share one upload.
    slots: HashMap<String, IconSlot>,
    /// Live id → spec key. Ids are app ids and startup-entry ids, so one cache
    /// serves both tables.
    app_specs: HashMap<String, String>,
    /// Spec keys whose request is in flight.
    pending: HashSet<String>,
    /// Ids with no usable icon source, so they are not re-checked per frame.
    no_icon: HashSet<String>,
}

impl IconCache {
    pub fn clear(&mut self) {
        self.slots.clear();
        self.app_specs.clear();
        self.pending.clear();
        self.no_icon.clear();
    }

    pub fn texture(&self, app_id: &str) -> Option<&TextureHandle> {
        let key = self.app_specs.get(app_id)?;
        match self.slots.get(key) {
            Some(IconSlot::Ready(texture)) => Some(texture),
            _ => None,
        }
    }

    /// Whether `app_id`'s current spec is already cached, in flight, or known
    /// to have no icon. Avoids rebuilding and normalizing its icon spec every
    /// frame while the row paints its fallback tile, without suppressing a new
    /// spec that `retain_live` mapped after a scan or startup reload.
    pub fn is_known(&self, app_id: &str) -> bool {
        if self.no_icon.contains(app_id) {
            return true;
        }
        self.app_specs
            .get(app_id)
            .is_some_and(|key| self.slots.contains_key(key) || self.pending.contains(key))
    }

    pub fn request(&mut self, app: &AppEntry, requests: &Sender<IconRequest>) {
        self.request_spec(&app.id, icon_spec_for(app), requests);
    }

    /// Register one icon source under `id` and queue its extraction.
    ///
    /// `spec` is `None` when the owner names no extractable program. Both tables
    /// use this: an app passes its display icon, a startup entry its executable.
    pub fn request_spec(&mut self, id: &str, spec: Option<String>, requests: &Sender<IconRequest>) {
        let Some(spec) = spec else {
            if !self.no_icon.contains(id) {
                self.no_icon.insert(id.to_owned());
                self.app_specs.remove(id);
            }
            return;
        };
        self.no_icon.remove(id);
        let key = normalize_icon_spec(&spec);
        self.app_specs.insert(id.to_owned(), key.clone());
        if self.slots.contains_key(&key) || self.pending.contains(&key) {
            return;
        }
        self.pending.insert(key.clone());
        if requests
            .send(IconRequest::Load {
                app_id: id.to_owned(),
                spec,
                key: key.clone(),
            })
            .is_err()
        {
            self.pending.remove(&key);
        }
    }

    pub fn handle_result(&mut self, ctx: &Context, result: IconResult) {
        match result {
            IconResult::Loaded { key, image, .. } => {
                let in_flight = self.pending.remove(&key);
                let still_referenced = self.app_specs.values().any(|live| live == &key);
                if !in_flight && !still_referenced {
                    return;
                }
                if matches!(self.slots.get(&key), Some(IconSlot::Ready(_))) {
                    return;
                }
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [image.width as usize, image.height as usize],
                    &image.rgba,
                );
                let texture =
                    ctx.load_texture(format!("app-icon:{key}"), color, TextureOptions::LINEAR);
                self.slots.insert(key, IconSlot::Ready(texture));
            }
            IconResult::Failed { key, .. } => {
                let in_flight = self.pending.remove(&key);
                let still_referenced = self.app_specs.values().any(|live| live == &key);
                if !in_flight && !still_referenced {
                    return;
                }
                self.slots.entry(key).or_insert(IconSlot::Failed);
            }
        }
    }

    /// Re-point the cache at the live rows after a rescan or a startup reload.
    ///
    /// Both tables share one cache, so the live set is the app list plus the
    /// startup listing. Textures whose spec is still referenced are kept —
    /// identity included — so neither icon column flashes; specs no longer named
    /// by a live row are dropped.
    pub fn retain_live(&mut self, apps: &[AppEntry], startup: &[StartupEntry]) {
        let mut live_keys = HashSet::new();
        self.app_specs.clear();
        self.no_icon.clear();
        for app in apps {
            match icon_spec_for(app) {
                Some(spec) => {
                    let key = normalize_icon_spec(&spec);
                    live_keys.insert(key.clone());
                    self.app_specs.insert(app.id.clone(), key);
                }
                None => {
                    self.no_icon.insert(app.id.clone());
                }
            }
        }
        for entry in startup {
            match startup_icon_spec(entry) {
                Some(spec) => {
                    let key = normalize_icon_spec(&spec);
                    live_keys.insert(key.clone());
                    self.app_specs.insert(entry.id.clone(), key);
                }
                None => {
                    self.no_icon.insert(entry.id.clone());
                }
            }
        }
        self.slots.retain(|key, _| live_keys.contains(key));
        self.pending.retain(|key| live_keys.contains(key));
    }
}

/// Normalize an icon spec into a key shared by every app naming the same icon.
///
/// Windows paths are case-insensitive, quoting and `/` separators are
/// presentation noise, and a missing index means zero. The `,index` suffix is
/// preserved because it selects a different image out of the same file.
pub fn normalize_icon_spec(raw: &str) -> String {
    let trimmed = raw.trim();
    let (path, index) = match trimmed.rsplit_once(',') {
        Some((path, suffix)) => match suffix.trim().parse::<i32>() {
            Ok(index) => (path.trim(), index),
            Err(_) => (trimmed, 0),
        },
        None => (trimmed, 0),
    };
    let path = path.trim_matches('"').trim();
    format!("{}#{index}", path.replace('/', "\\").to_ascii_lowercase())
}

/// DisplayIcon first, then the uninstaller executable for registry entries.
pub fn icon_spec_for(app: &AppEntry) -> Option<String> {
    if let Some(display_icon) = app
        .display_icon
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(display_icon.to_owned());
    }

    let raw = app
        .uninstall_string
        .as_deref()
        .or(app.quiet_uninstall_string.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let program = first_program(raw)?;
    let name = Path::new(&program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(name.as_str(), "msiexec.exe" | "cmd.exe" | "rundll32.exe") {
        return None;
    }
    Some(program)
}

/// The executable a startup command launches, as an extractable icon spec.
///
/// A Startup-folder shortcut or a task action that names no `.exe` yields `None`,
/// so the table falls back to the linked app's icon and then to the monogram.
pub fn startup_icon_spec(entry: &StartupEntry) -> Option<String> {
    exe_path_from_command(&entry.command).map(|path| path.display().to_string())
}

fn first_program(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let program = rest[..end].trim();
        return (!program.is_empty()).then(|| program.to_owned());
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some(position) = lower.find(".exe") {
        let end = position + 4;
        let program = trimmed[..end].trim();
        if !program.is_empty() {
            return Some(program.to_owned());
        }
    }
    if let Some(position) = lower.find(".ico") {
        let end = position + 4;
        let program = trimmed[..end].trim();
        if !program.is_empty() {
            return Some(program.to_owned());
        }
    }
    let token = trimmed.split_whitespace().next()?;
    (!token.is_empty()).then(|| token.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbu_core::AppSource;

    fn registry_app(uninstall: Option<&str>) -> AppEntry {
        let mut app = AppEntry::new("reg:x", "App", AppSource::Registry);
        app.uninstall_string = uninstall.map(str::to_owned);
        app
    }

    fn icon_app(id: &str, icon: &str) -> AppEntry {
        let mut app = AppEntry::new(id, id, AppSource::Registry);
        app.display_icon = Some(icon.to_owned());
        app
    }

    fn image(seed: u8) -> IconImage {
        IconImage {
            width: 1,
            height: 1,
            rgba: vec![seed, 0, 0, 255],
        }
    }

    #[test]
    fn normalizes_specs_that_name_the_same_icon() {
        assert_eq!(
            normalize_icon_spec(r#""C:/Apps/App.exe",0"#),
            normalize_icon_spec("C:/apps/APP.EXE")
        );
        let base = normalize_icon_spec("C:/Apps/App.exe");
        let indexed = normalize_icon_spec("C:/Apps/App.exe,2");
        assert!(indexed.starts_with(base.trim_end_matches("#0")));
        assert!(indexed.ends_with("#2"));
        assert_ne!(
            normalize_icon_spec("C:/Apps/App.exe,0"),
            normalize_icon_spec("C:/Apps/App.exe,2")
        );
    }

    #[test]
    fn ram_cache_evicts_the_least_recently_used_entry() {
        let mut cache = RamIconCache::new(2);
        cache
            .get_or_extract("a", || Ok(image(1)))
            .expect("insert a");
        cache
            .get_or_extract("b", || Ok(image(2)))
            .expect("insert b");
        // A hit refreshes "a", so "b" is now the oldest.
        cache
            .get_or_extract("a", || unreachable!("cached icons are not re-extracted"))
            .expect("hit a");
        cache
            .get_or_extract("c", || Ok(image(3)))
            .expect("insert c");

        assert!(cache.entries.contains_key("a"));
        assert!(!cache.entries.contains_key("b"), "b should be evicted");
        assert!(cache.entries.contains_key("c"));
        assert_eq!(cache.entries["a"].as_ref().unwrap().rgba[0], 1);
    }

    #[test]
    fn apps_sharing_a_spec_share_one_texture() {
        let ctx = Context::default();
        let (requests, _rx) = mpsc::channel();
        let mut cache = IconCache::default();
        let first = icon_app("one", "C:/Apps/shared.exe");
        let second = icon_app("two", "c:/apps/SHARED.EXE");
        cache.request(&first, &requests);
        cache.request(&second, &requests);

        cache.handle_result(
            &ctx,
            IconResult::Loaded {
                app_id: "one".to_owned(),
                key: normalize_icon_spec("C:/Apps/shared.exe"),
                image: image(7),
            },
        );

        let one = cache.texture("one").expect("first app texture");
        let two = cache.texture("two").expect("second app texture");
        assert_eq!(one.id(), two.id(), "shared specs must share one upload");
    }

    #[test]
    fn rescan_keeps_live_textures_and_drops_stale_ones() {
        let ctx = Context::default();
        let (requests, _rx) = mpsc::channel();
        let mut cache = IconCache::default();
        let kept = icon_app("kept", "C:/Apps/kept.exe");
        let removed = icon_app("removed", "C:/Apps/removed.exe");
        cache.request(&kept, &requests);
        cache.request(&removed, &requests);
        cache.handle_result(
            &ctx,
            IconResult::Loaded {
                app_id: "kept".to_owned(),
                key: normalize_icon_spec("C:/Apps/kept.exe"),
                image: image(1),
            },
        );
        cache.handle_result(
            &ctx,
            IconResult::Loaded {
                app_id: "removed".to_owned(),
                key: normalize_icon_spec("C:/Apps/removed.exe"),
                image: image(2),
            },
        );
        let before = cache.texture("kept").expect("kept texture").id();

        cache.retain_live(std::slice::from_ref(&kept), &[]);

        assert_eq!(
            cache.texture("kept").expect("retained texture").id(),
            before,
            "a live texture must not be re-uploaded"
        );
        assert!(cache.texture("removed").is_none());
    }

    #[test]
    fn rescan_with_changed_spec_requests_the_new_icon() {
        let (requests, rx) = mpsc::channel();
        let mut cache = IconCache::default();
        let old = icon_app("one", "C:/Apps/old.exe");
        cache.request(&old, &requests);
        let _ = rx.try_recv().expect("first request");

        let new = icon_app("one", "C:/Apps/new.exe");
        cache.retain_live(std::slice::from_ref(&new), &[]);
        assert!(!cache.is_known("one"));

        cache.request(&new, &requests);
        assert!(cache.is_known("one"));
        let IconRequest::Load { key, .. } = rx.try_recv().expect("new request") else {
            panic!("expected a load request");
        };
        assert_eq!(key, normalize_icon_spec("C:/Apps/new.exe"));
    }

    #[test]
    fn prefers_display_icon() {
        let mut app = registry_app(Some(r"C:\App\unins.exe"));
        app.display_icon = Some(r#""C:\App\app.exe",0"#.into());
        assert_eq!(
            icon_spec_for(&app).as_deref(),
            Some(r#""C:\App\app.exe",0"#)
        );
    }

    #[test]
    fn falls_back_to_quoted_uninstaller() {
        let app = registry_app(Some(r#""C:\Program Files\App\unins.exe" /S"#));
        assert_eq!(
            icon_spec_for(&app).as_deref(),
            Some(r"C:\Program Files\App\unins.exe")
        );
    }

    #[test]
    fn excludes_generic_launchers() {
        let app = registry_app(Some(r"C:\Windows\System32\msiexec.exe /x {X}"));
        assert_eq!(icon_spec_for(&app), None);
    }

    #[test]
    fn handles_unquoted_exe_with_arguments() {
        let app = registry_app(Some(r"C:\App\unins.exe /S"));
        assert_eq!(icon_spec_for(&app).as_deref(), Some(r"C:\App\unins.exe"));
    }
}
