//! Default-browser search dispatch.
//!
//! Resolves the Windows `https` handler, launches known Gecko/Chromium
//! browsers detached with their native search argv (never through a shell),
//! and falls back to `ShellExecuteW` with an encoded Google URL.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, ShellExecuteW, ASSOCF_NONE, ASSOCSTR_EXECUTABLE,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::error::Win32Error;

/// Fallback endpoint when the default browser's family is unknown or a direct
/// launch fails. Never Bing: the user's browser/search choice wins.
pub const GOOGLE_SEARCH_BASE: &str = "https://www.google.com/search?q=";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserSearchFamily {
    Gecko,
    Chromium,
    Unknown,
}

/// Classify the resolved default browser executable by its filename.
pub fn classify_browser_path(path: &Path) -> BrowserSearchFamily {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return BrowserSearchFamily::Unknown;
    };
    match name.to_ascii_lowercase().as_str() {
        "firefox.exe" | "zen.exe" | "librewolf.exe" | "floorp.exe" | "waterfox.exe"
        | "palemoon.exe" | "basilisk.exe" | "tor.exe" => BrowserSearchFamily::Gecko,
        "chrome.exe"
        | "msedge.exe"
        | "brave.exe"
        | "opera.exe"
        | "vivaldi.exe"
        | "chromium.exe"
        | "helium.exe"
        | "thorium.exe"
        | "arc.exe"
        | "comet.exe"
        | "supermium.exe"
        | "ungoogled-chromium.exe" => BrowserSearchFamily::Chromium,
        "launcher.exe" if path_is_opera(path) => BrowserSearchFamily::Chromium,
        _ => BrowserSearchFamily::Unknown,
    }
}

fn path_is_opera(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|part| part.to_ascii_lowercase().contains("opera"))
    })
}

/// Strip control characters/newlines and surrounding whitespace.
pub fn sanitize_search_query(query: &str) -> String {
    query
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Browser-native search argv for the known families.
///
/// Each argument is a single OS argument (no shell metacharacter parsing),
/// so quotes, `&` and `|` in an app name stay literal query text.
pub fn browser_search_arguments(family: BrowserSearchFamily, query: &str) -> Option<Vec<OsString>> {
    let query = sanitize_search_query(query);
    if query.is_empty() {
        return None;
    }
    match family {
        BrowserSearchFamily::Gecko => Some(vec![OsString::from("--search"), OsString::from(query)]),
        BrowserSearchFamily::Chromium => Some(vec![OsString::from(format!("? {query}"))]),
        BrowserSearchFamily::Unknown => None,
    }
}

/// Percent-encode one query component (RFC 3986 unreserved characters stay).
pub fn percent_encode_query(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}

/// Encoded Google fallback URL for a sanitized query.
pub fn fallback_search_url(query: &str) -> String {
    let query = sanitize_search_query(query);
    format!("{GOOGLE_SEARCH_BASE}{}", percent_encode_query(&query))
}

/// Resolve the executable registered for the `https` URL scheme.
pub fn default_https_browser_exe() -> Option<PathBuf> {
    let assoc = wide("https");
    let mut len: u32 = 0;
    // SAFETY: `assoc` is NUL-terminated and lives for the call; a null output
    // buffer makes AssocQueryStringW write only the required length to `len`.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(assoc.as_ptr()),
            PCWSTR::null(),
            None,
            &mut len,
        )
    };
    let required = len as usize;
    if hr.0 < 0 || required == 0 || required > 32_767 {
        return None;
    }
    // One spare unit covers implementations that report the size without the
    // terminator; the API receives the full writable capacity.
    let mut buffer = vec![0u16; required + 1];
    let mut written = buffer.len() as u32;
    // SAFETY: `buffer` has `written` writable u16 elements, `assoc` is
    // NUL-terminated, and the API writes at most `written` UTF-16 units.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(assoc.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut written,
        )
    };
    if hr.0 < 0 {
        return None;
    }
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    if end == 0 {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&buffer[..end]));
    (!path.as_os_str().is_empty()).then_some(path)
}

/// Open an `https` URL in the user's default browser through ShellExecuteW.
pub fn open_url_in_default_browser(url: &str) -> Result<(), Win32Error> {
    if !url.starts_with("https://") {
        return Err(Win32Error::Message(
            "Refusing to open a non-https URL".into(),
        ));
    }
    let operation = wide("open");
    let target = wide(url);
    // SAFETY: `operation` and `target` are NUL-terminated UTF-16 buffers that
    // stay alive for the call; ShellExecuteW copies what it needs.
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(Win32Error::Message(format!(
            "Could not open the default browser (ShellExecuteW code {code})"
        )))
    }
}

/// Dispatch a default-browser search for `query`.
///
/// Known Gecko/Chromium executables get their native search argv; an unknown
/// browser (or a failed direct spawn) falls back to the encoded Google URL in
/// the default browser.
pub fn open_default_browser_search(query: &str) -> Result<(), Win32Error> {
    let query = sanitize_search_query(query);
    if query.is_empty() {
        return Err(Win32Error::Message("Search query is empty".into()));
    }
    if let Some(exe) = default_https_browser_exe() {
        let family = classify_browser_path(&exe);
        if let Some(arguments) = browser_search_arguments(family, &query) {
            let borrowed: Vec<&OsStr> = arguments.iter().map(OsString::as_os_str).collect();
            if crate::process::spawn_detached(&exe, &borrowed).is_ok() {
                return Ok(());
            }
        }
    }
    open_url_in_default_browser(&fallback_search_url(&query))
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_gecko_chromium_and_unknown_browsers() {
        for path in [
            r"C:\Program Files\Mozilla Firefox\firefox.exe",
            r"C:\Program Files\Zen\zen.exe",
            r"C:\Program Files\LibreWolf\librewolf.exe",
            r"C:\Program Files\Floorp\floorp.exe",
            r"C:\Program Files\Waterfox\waterfox.exe",
            r"C:\Program Files\PaleMoon\palemoon.exe",
            r"C:\Program Files\Basilisk\basilisk.exe",
            r"C:\Tor Browser\Browser\tor.exe",
        ] {
            assert_eq!(
                classify_browser_path(Path::new(path)),
                BrowserSearchFamily::Gecko,
                "{path}"
            );
        }
        for path in [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
            r"C:\Program Files\Opera\opera.exe",
            r"C:\Program Files\Opera\launcher.exe",
            r"C:\Program Files\Vivaldi\Application\vivaldi.exe",
            r"C:\Program Files\Chromium\Application\chromium.exe",
            r"C:\Program Files\Helium\helium.exe",
            r"C:\Program Files\Thorium\thorium.exe",
            r"C:\Program Files\Arc\arc.exe",
            r"C:\Program Files\Comet\comet.exe",
            r"C:\Program Files\Supermium\supermium.exe",
            r"C:\Program Files\Ungoogled Chromium\ungoogled-chromium.exe",
        ] {
            assert_eq!(
                classify_browser_path(Path::new(path)),
                BrowserSearchFamily::Chromium,
                "{path}"
            );
        }
        for path in [
            r"C:\Windows\notepad.exe",
            r"C:\Program Files\SomeApp\launcher.exe",
            r"C:\Program Files\Unknown\browser.bin",
        ] {
            assert_eq!(
                classify_browser_path(Path::new(path)),
                BrowserSearchFamily::Unknown,
                "{path}"
            );
        }
    }

    #[test]
    fn argv_matches_each_family_and_never_uses_a_shell() {
        let gecko = browser_search_arguments(BrowserSearchFamily::Gecko, "Alpha windows")
            .expect("gecko args");
        assert_eq!(
            gecko,
            vec![OsString::from("--search"), OsString::from("Alpha windows")]
        );
        let chromium = browser_search_arguments(BrowserSearchFamily::Chromium, "Alpha windows")
            .expect("chromium args");
        assert_eq!(chromium, vec![OsString::from("? Alpha windows")]);
        assert!(browser_search_arguments(BrowserSearchFamily::Unknown, "Alpha windows").is_none());
        assert!(browser_search_arguments(BrowserSearchFamily::Gecko, " \n\t ").is_none());
    }

    #[test]
    fn query_sanitization_strips_controls_and_trims_for_argv() {
        let query = "  Notepad++\n\u{0007} & Friends\t ";
        assert_eq!(sanitize_search_query(query), "Notepad++ & Friends");
        let chromium =
            browser_search_arguments(BrowserSearchFamily::Chromium, query).expect("chromium args");
        assert_eq!(chromium.len(), 1);
        let argument = chromium[0].to_string_lossy();
        assert!(argument.starts_with("? Notepad++ & Friends"));
        assert!(!argument.chars().any(char::is_control));

        let quoted = r#"App "quoted" & | calc.exe"#;
        let gecko =
            browser_search_arguments(BrowserSearchFamily::Gecko, quoted).expect("gecko args");
        assert_eq!(gecko.len(), 2);
        assert_eq!(gecko[1], OsString::from(quoted));
    }

    #[test]
    fn fallback_url_is_https_google_and_percent_encoded() {
        let url = fallback_search_url("Notepad++ Don Ho & Friends\nCafé");
        assert_eq!(
            url,
            "https://www.google.com/search?q=Notepad%2B%2B%20Don%20Ho%20%26%20FriendsCaf%C3%A9"
        );
        assert!(url.starts_with("https://www.google.com/search?q="));
        assert!(!url.contains(' '));
        assert_eq!(url.matches('?').count(), 1);
    }

    #[test]
    fn open_url_rejects_non_https_schemes() {
        assert!(open_url_in_default_browser("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(open_url_in_default_browser("cmd.exe /c calc").is_err());
    }
}
