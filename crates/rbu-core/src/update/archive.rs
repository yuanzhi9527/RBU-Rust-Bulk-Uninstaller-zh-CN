//! Safe extraction for the portable `.zip` update archive.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use zip::ZipArchive;

/// A staged tree without the GUI binary is not a usable update, so it must never
/// replace a working install.
const REQUIRED_BINARY: &str = "rbu-gui.exe";

/// Refuse absurd archives before they fill the disk.
const MAX_EXTRACT_BYTES: u64 = 512 * 1024 * 1024;

/// A portable update ships a few dozen files; thousands of entries is a bomb.
const MAX_EXTRACT_FILES: usize = 4096;

/// Extraction budgets.
///
/// Bytes are counted as they are decompressed, never from the ZIP header, so a
/// hostile archive cannot spend an allowance it did not declare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractLimits {
    pub bytes: u64,
    pub files: usize,
}

impl ExtractLimits {
    pub const PRODUCTION: Self = Self {
        bytes: MAX_EXTRACT_BYTES,
        files: MAX_EXTRACT_FILES,
    };
}

#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("the archive entry {0:?} points outside the staging folder")]
    UnsafeEntry(String),
    #[error("the archive does not contain {0}")]
    MissingBinary(String),
    #[error("the archive expands past the extraction byte budget")]
    TooLarge,
    #[error("the archive contains more than the allowed number of entries")]
    TooManyFiles,
    #[error("could not read the update archive: {0}")]
    Io(#[from] io::Error),
    #[error("the update archive is not a valid zip file: {0}")]
    Zip(#[from] zip::result::ZipError),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ExtractSummary {
    pub files: usize,
    pub bytes: u64,
}

/// A zip entry name that stays inside the staging folder.
///
/// Rejects absolute paths, drive prefixes, `..` traversal, `.` components,
/// empty components, and control characters. Both separators are treated as
/// separators so a Windows-only archive cannot smuggle `..\` through.
pub fn is_safe_entry_path(name: &str) -> bool {
    if name.is_empty() || name.chars().any(char::is_control) {
        return false;
    }
    let normalized = name.replace('\\', "/");
    let trimmed = normalized.strip_suffix('/').unwrap_or(&normalized);
    if trimmed.is_empty() {
        return false;
    }
    for component in trimmed.split('/') {
        if component.is_empty() {
            return false;
        }
        // `PathBuf::push("C:")` replaces the builder instead of appending, so a
        // drive-relative component would write outside the staging folder.
        if component.contains(':') {
            return false;
        }
        // Win32 strips trailing spaces and dots from each component before it
        // resolves the path, so `.. ` and `...` are just `..` in disguise.
        let component = component.trim_end_matches([' ', '.']);
        if component.is_empty() || component == "." || component == ".." {
            return false;
        }
        if is_reserved_device_name(component) {
            return false;
        }
    }
    let bytes = trimmed.as_bytes();
    if bytes[0] == b'/' || (bytes.len() >= 2 && bytes[1] == b':') {
        return false;
    }
    // A single-component name is fine, but `C:` alone is not a file.
    Path::new(trimmed)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
}

/// Win32 resolves `CON`, `NUL`, `COM1`… to a device regardless of extension or
/// trailing dots, so such a component must never reach the filesystem.
fn is_reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(bytes[3], b'1'..=b'9')
}

/// Map an archive entry onto its destination, or `None` when it is unsafe.
pub fn staging_target(staging: &Path, name: &str) -> Option<PathBuf> {
    if !is_safe_entry_path(name) {
        return None;
    }
    let normalized = name.replace('\\', "/");
    let mut target = staging.to_path_buf();
    for component in normalized.split('/').filter(|part| !part.is_empty()) {
        target.push(component);
    }
    target.starts_with(staging).then_some(target)
}

/// Extract a verified archive into `staging`, refusing traversal entries.
///
/// Every entry is validated before it is written, so nothing is created outside
/// `staging` even if the archive is hostile.
pub fn extract_zip(zip_path: &Path, staging: &Path) -> Result<ExtractSummary, ExtractError> {
    extract_with_limits(zip_path, staging, ExtractLimits::PRODUCTION)
}

fn extract_with_limits(
    zip_path: &Path,
    staging: &Path,
    limits: ExtractLimits,
) -> Result<ExtractSummary, ExtractError> {
    let mut archive = ZipArchive::new(File::open(zip_path)?)?;
    let mut summary = ExtractSummary::default();
    let mut remaining = limits.bytes;
    for index in 0..archive.len() {
        if index >= limits.files {
            return Err(ExtractError::TooManyFiles);
        }
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.into_owned();
        let Some(target) = staging_target(staging, &name) else {
            return Err(ExtractError::UnsafeEntry(name));
        };
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170_000 == 0o120_000)
        {
            return Err(ExtractError::UnsafeEntry(name));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let copied = copy_entry_budgeted(&mut entry, &target, remaining)?;
        remaining -= copied;
        summary.bytes = summary.bytes.saturating_add(copied);
        summary.files += 1;
    }

    if !staging.join(REQUIRED_BINARY).is_file() {
        return Err(ExtractError::MissingBinary(REQUIRED_BINARY.to_owned()));
    }
    Ok(summary)
}

/// Copy one entry while counting the bytes actually decompressed.
///
/// `entry.size()` is attacker-controlled header data, so the budget is enforced
/// by reading at most `remaining + 1` bytes: a stream that yields even one byte
/// past the allowance proves the header lied, and the partial file is removed.
fn copy_entry_budgeted<R: Read + ?Sized>(
    entry: &mut R,
    target: &Path,
    remaining: u64,
) -> Result<u64, ExtractError> {
    let mut output = File::create(target)?;
    let copied = io::copy(&mut entry.take(remaining.saturating_add(1)), &mut output)?;
    if copied > remaining {
        drop(output);
        let _ = fs::remove_file(target);
        return Err(ExtractError::TooLarge);
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).expect("create zip");
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        for (name, body) in entries {
            writer.start_file(*name, options).expect("start entry");
            writer.write_all(body).expect("write entry");
        }
        writer.finish().expect("finish zip");
    }

    #[test]
    fn accepts_plain_relative_paths() {
        for name in [
            "rbu-gui.exe",
            "docs/README.md",
            "a/b/c.txt",
            "rbu-0.4.0-x86_64-pc-windows-msvc/",
        ] {
            assert!(is_safe_entry_path(name), "rejected {name:?}");
        }
    }

    #[test]
    fn rejects_drive_relative_and_space_padded_components() {
        for name in [
            // `PathBuf::push("C:")` replaces the builder, escaping staging.
            "docs/C:/evil.exe",
            "a/C:/Windows/evil.exe",
            "C:evil.exe",
            // Win32 strips trailing spaces and dots before resolving.
            ".. /evil.exe",
            ".. ./evil.exe",
            "docs/ .. /evil.exe",
            ".../evil.exe",
        ] {
            assert!(!is_safe_entry_path(name), "accepted {name:?}");
        }
    }

    #[test]
    fn refuses_an_archive_with_a_drive_relative_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("drive.zip");
        write_zip(
            &zip_path,
            &[("rbu-gui.exe", b"gui"), ("docs/C:/evil.exe", b"pwned")],
        );
        let staging = dir.path().join("staged");
        let error = extract_zip(&zip_path, &staging).expect_err("drive entry must fail");
        assert!(matches!(error, ExtractError::UnsafeEntry(_)), "{error}");
        assert!(!dir.path().join("evil.exe").exists());
    }

    #[test]
    fn refuses_an_archive_with_a_space_padded_traversal_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("padded.zip");
        write_zip(
            &zip_path,
            &[("rbu-gui.exe", b"gui"), (".. /evil.exe", b"pwned")],
        );
        let staging = dir.path().join("staged");
        let error = extract_zip(&zip_path, &staging).expect_err("padded traversal must fail");
        assert!(matches!(error, ExtractError::UnsafeEntry(_)), "{error}");
        assert!(!dir.path().join("evil.exe").exists());
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        for name in [
            "../evil.exe",
            "..\\evil.exe",
            "docs/../../evil.exe",
            "docs\\..\\..\\evil.exe",
            "/etc/passwd",
            "\\windows\\system32\\evil.exe",
            "C:/evil.exe",
            "C:\\evil.exe",
            "c:evil.exe",
            "./rbu-gui.exe",
            "docs//evil.exe",
            "docs/./evil.exe",
            "",
            "..",
            "docs/..",
            "evil\0.exe",
        ] {
            assert!(!is_safe_entry_path(name), "accepted {name:?}");
        }
    }

    #[test]
    fn staging_target_stays_inside_the_root() {
        let root = Path::new(r"C:\Temp\rbu-update-0.4.0\staged");
        let target = staging_target(root, "docs/README.md").expect("safe entry");
        assert_eq!(target, root.join("docs").join("README.md"));
        assert!(staging_target(root, "../evil.exe").is_none());
        assert!(staging_target(root, "C:\\evil.exe").is_none());
    }

    #[test]
    fn extracts_a_normal_archive() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("update.zip");
        write_zip(
            &zip_path,
            &[
                ("rbu-gui.exe", b"gui"),
                ("rbu.exe", b"cli"),
                ("README.md", b"readme"),
                ("docs/LICENSE-MIT", b"license"),
            ],
        );
        let staging = dir.path().join("staged");
        let summary = extract_zip(&zip_path, &staging).expect("extract");
        assert_eq!(summary.files, 4);
        assert_eq!(
            fs::read(staging.join("rbu-gui.exe")).expect("staged gui"),
            b"gui"
        );
        assert_eq!(
            fs::read(staging.join("docs").join("LICENSE-MIT")).expect("nested file"),
            b"license"
        );
    }

    #[test]
    fn refuses_an_archive_with_a_traversal_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("hostile.zip");
        write_zip(
            &zip_path,
            &[("rbu-gui.exe", b"gui"), ("../evil.exe", b"pwned")],
        );
        let staging = dir.path().join("staged");
        let error = extract_zip(&zip_path, &staging).expect_err("traversal must fail");
        assert!(matches!(error, ExtractError::UnsafeEntry(_)), "{error}");
        assert!(!dir.path().join("evil.exe").exists());
    }

    #[test]
    fn refuses_an_archive_without_the_gui_binary() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("partial.zip");
        write_zip(&zip_path, &[("README.md", b"readme")]);
        let staging = dir.path().join("staged");
        assert!(matches!(
            extract_zip(&zip_path, &staging),
            Err(ExtractError::MissingBinary(_))
        ));
    }

    /// A reader whose header lies: it keeps yielding bytes past any declaration.
    struct DeceptiveStream {
        remaining: usize,
    }

    impl io::Read for DeceptiveStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let len = self.remaining.min(buf.len());
            buf[..len].fill(b'A');
            self.remaining -= len;
            Ok(len)
        }
    }

    fn files_under(root: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let Ok(entries) = fs::read_dir(root) else {
            return files;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(files_under(&path));
            } else {
                files.push(path);
            }
        }
        files
    }

    /// Rewrite the uncompressed-size field of both the local header and the
    /// central directory so the archive advertises `declared` bytes per entry.
    fn patch_declared_uncompressed_size(zip_path: &Path, declared: u32) {
        fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
            haystack
                .windows(needle.len())
                .position(|part| part == needle)
        }

        let mut bytes = fs::read(zip_path).expect("read zip");
        for (signature, offset) in [
            (b"PK\x03\x04".as_slice(), 22usize),
            (b"PK\x01\x02".as_slice(), 24),
        ] {
            let mut cursor = 0;
            while let Some(found) = find(&bytes[cursor..], signature) {
                let at = cursor + found + offset;
                bytes[at..at + 4].copy_from_slice(&declared.to_le_bytes());
                cursor += found + signature.len();
            }
        }
        fs::write(zip_path, bytes).expect("write patched zip");
    }

    #[test]
    fn budgeted_copy_refuses_a_stream_that_exceeds_the_remaining_budget() {
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("entry.bin");
        let mut stream = DeceptiveStream { remaining: 4096 };
        let error = copy_entry_budgeted(&mut stream, &target, 1024).expect_err("must exceed");
        assert!(matches!(error, ExtractError::TooLarge), "{error}");
        assert!(!target.exists(), "a refused entry must not be left behind");
    }

    #[test]
    fn rejects_an_archive_that_expands_past_the_byte_budget() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("big.zip");
        let first = vec![b'A'; 600];
        let second = vec![b'B'; 600];
        write_zip(
            &zip_path,
            &[
                ("rbu-gui.exe", first.as_slice()),
                ("docs/extra.bin", second.as_slice()),
            ],
        );
        let staging = dir.path().join("staged");
        let limits = ExtractLimits {
            bytes: 1024,
            files: 16,
        };
        let error = extract_with_limits(&zip_path, &staging, limits).expect_err("over budget");
        assert!(matches!(error, ExtractError::TooLarge), "{error}");
        let written: u64 = files_under(&staging)
            .iter()
            .map(|file| fs::metadata(file).expect("metadata").len())
            .sum();
        assert!(
            written <= limits.bytes,
            "wrote {written} bytes past the budget"
        );
    }

    #[test]
    fn ignores_a_declared_size_that_is_larger_than_the_data() {
        // A hostile header can claim gigabytes while the stream is tiny. The
        // budget must follow the bytes actually read, never the declaration.
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("liar.zip");
        write_zip(&zip_path, &[("rbu-gui.exe", b"gui")]);
        patch_declared_uncompressed_size(&zip_path, 1024 * 1024 * 1024);
        let mut archive = ZipArchive::new(File::open(&zip_path).expect("open")).expect("zip");
        let declared = archive.by_index(0).expect("entry").size();
        assert_eq!(
            declared,
            1024 * 1024 * 1024,
            "the regression archive must advertise the lie"
        );
        let staging = dir.path().join("staged");
        let limits = ExtractLimits {
            bytes: 1024,
            files: 16,
        };
        let summary = extract_with_limits(&zip_path, &staging, limits).expect("tiny archive");
        assert_eq!(summary.bytes, 3);
        assert_eq!(fs::read(staging.join("rbu-gui.exe")).unwrap(), b"gui");
    }

    #[test]
    fn enforces_the_extracted_file_count_cap() {
        let dir = tempfile::tempdir().expect("temp dir");
        let zip_path = dir.path().join("many.zip");
        write_zip(
            &zip_path,
            &[("rbu-gui.exe", b"gui"), ("docs/one.txt", b"one")],
        );
        let staging = dir.path().join("staged");
        let limits = ExtractLimits {
            bytes: 1024,
            files: 1,
        };
        let error = extract_with_limits(&zip_path, &staging, limits).expect_err("too many entries");
        assert!(matches!(error, ExtractError::TooManyFiles), "{error}");
    }

    #[test]
    fn rejects_windows_reserved_device_names() {
        for name in [
            "CON",
            "con",
            "CON.txt",
            "NUL",
            "nul",
            "NUL.dat",
            "PRN",
            "AUX",
            "COM1",
            "com9",
            "COM1.log",
            "LPT1",
            "lpt9.txt",
            "docs/CON.txt",
            "NUL/evil.exe",
            "COM1. .txt",
        ] {
            assert!(!is_safe_entry_path(name), "accepted {name:?}");
        }
        for name in [
            "console.txt",
            "com0",
            "com10",
            "lpt0",
            "auxiliary.txt",
            "nullable",
        ] {
            assert!(is_safe_entry_path(name), "rejected {name:?}");
        }
    }
}
