//! Minimal WinHTTP client used by `rbu update`.
//!
//! The updater must reach the GitHub release feed and download the verified
//! asset without pulling a TLS stack into the workspace, so the platform client
//! is used directly.
//!
//! Redirects are never followed by WinHTTP itself: `WINHTTP_OPTION_REDIRECT_POLICY_NEVER`
//! is set on every request, each `Location` is validated by
//! [`rbu_core::update::resolve_redirect`], and at most
//! [`rbu_core::update::MAX_REDIRECT_HOPS`] hops are followed. Every response is
//! capped while it streams, and a failed download leaves no partial file.
//! [`http_download_with_progress`] additionally polls a cancellation flag
//! before each chunk and reports `(downloaded, total)` progress, returning
//! [`DownloadError::Cancelled`] when the caller asks to stop.

use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use rbu_core::update::{is_redirect_status, resolve_redirect};
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};

use crate::error::Win32Error;

/// Bytes requested from the socket per read.
const READ_CHUNK: usize = 64 * 1024;
/// HTTPS port; WinHTTP's default for secure requests.
const HTTPS_PORT: u16 = 443;

/// Why a streaming download stopped.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// The caller's cancellation flag was set before a chunk was read.
    #[error("the download was cancelled")]
    Cancelled,
    /// Any platform or I/O failure surfaced by the transfer.
    #[error(transparent)]
    Win32(#[from] Win32Error),
}

impl From<DownloadError> for Win32Error {
    fn from(error: DownloadError) -> Self {
        match error {
            DownloadError::Cancelled => {
                Win32Error::Message("the download was cancelled".to_owned())
            }
            DownloadError::Win32(error) => error,
        }
    }
}

/// Owns one WinHTTP handle and closes it on drop.
///
/// Handles are closed in whatever order the locals drop, which WinHTTP allows:
/// each handle is independent and closing a parent does not invalidate a child
/// that is still in use during the call's own scope.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from WinHTTP, is owned by this guard, and
            // is closed exactly once because `Drop` runs once per value.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Split an `https://host/path` URL into the host and the request target.
///
/// Only the shapes RBU itself requests are accepted: no userinfo, no port, no
/// whitespace, and no non-host characters in the authority.
fn split_https(url: &str) -> Result<(&str, &str), Win32Error> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| Win32Error::Message(format!("only https URLs are supported: {url}")))?;
    let slash = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(slash);
    if authority.is_empty()
        || authority.contains(['@', ':'])
        || !authority
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '-'))
    {
        return Err(Win32Error::Message(format!(
            "refusing an unsafe host in {url}"
        )));
    }
    let path = if path.is_empty() { "/" } else { path };
    Ok((authority, path))
}

fn session(user_agent: &str, timeout: Duration) -> Result<Handle, Win32Error> {
    let agent = wide(user_agent);
    // SAFETY: the agent string outlives the call; the remaining arguments are
    // the documented "use the platform defaults" values, and the returned
    // handle is null-checked before it is wrapped in a guard.
    let raw = unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if raw.is_null() {
        return Err(Win32Error::last());
    }
    let handle = Handle(raw);
    let millis = timeout.as_millis().min(i32::MAX as u128) as i32;
    // SAFETY: `handle` owns a live session and the timeout values are bounded
    // to `i32::MAX` above, which is what the API expects.
    unsafe {
        WinHttpSetTimeouts(handle.0, millis, millis, millis, millis)?;
    }
    Ok(handle)
}

/// One received response: the request plus the connection it was derived from.
///
/// WinHTTP requires the parent handle to stay open while the request is read, so
/// they travel together instead of dropping when `open_request` returns.
struct Exchange {
    request: Handle,
    _connect: Handle,
}

/// Send one GET request and return its status without following a redirect.
fn open_request(session: &Handle, url: &str) -> Result<(Exchange, u16), Win32Error> {
    let (host, path) = split_https(url)?;
    let host = wide(host);
    let path = wide(path);
    // SAFETY: `session` is a live handle, both strings outlive the call, and the
    // returned connection handle is null-checked before use.
    let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host.as_ptr()), HTTPS_PORT, 0) };
    if connect.is_null() {
        return Err(Win32Error::last());
    }
    let connect = Handle(connect);
    // SAFETY: the connection handle is live and the verb/path strings outlive
    // the call. `WINHTTP_FLAG_SECURE` forces TLS, so an http URL can never be
    // silently upgraded or downgraded by this helper.
    let request = unsafe {
        WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if request.is_null() {
        return Err(Win32Error::last());
    }
    let request = Handle(request);

    // RBU follows redirects one hop at a time so every `Location` can be vetted
    // against the trusted-host rules before the next request is issued. The
    // policy value is a DWORD, which is what WinHttpSetOption expects.
    let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
    // SAFETY: `request` is a live handle and the four-byte policy buffer
    // outlives the call, matching the documented WINHTTP_OPTION_REDIRECT_POLICY
    // contract (a DWORD value).
    unsafe {
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy),
        )?;
    }

    // SAFETY: no body and no extra headers are sent, which is the documented
    // contract for a bodyless GET. The request handle is live.
    unsafe {
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
    }

    let status = status_code(&request)?;
    Ok((
        Exchange {
            request,
            _connect: connect,
        },
        status,
    ))
}

/// Read the numeric HTTP status of a received response.
fn status_code(request: &Handle) -> Result<u16, Win32Error> {
    let mut status = 0u32;
    let mut length = std::mem::size_of::<u32>() as u32;
    // SAFETY: `status` is a `u32` and `length` describes its size, which is what
    // a numeric query header expects. `lpdwindex` is allowed to be null for a
    // single-valued header.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut length,
            std::ptr::null_mut(),
        )?;
    }
    u16::try_from(status)
        .map_err(|_| Win32Error::Message(format!("unexpected HTTP status value {status}")))
}

/// Read one single-valued response header as a string.
fn header_string(request: &Handle, query: u32) -> Result<String, Win32Error> {
    let mut length = 0u32;
    let mut index = 0u32;
    // SAFETY: this is the documented size probe: a null buffer makes WinHTTP
    // report the required byte count in `length` (while returning
    // ERROR_INSUFFICIENT_BUFFER, which is expected here).
    let _ = unsafe {
        WinHttpQueryHeaders(
            request.0,
            query,
            PCWSTR::null(),
            None,
            &mut length,
            &mut index,
        )
    };
    if length == 0 {
        return Err(Win32Error::Message(
            "the response has no such header".into(),
        ));
    }
    let mut buffer = vec![0u16; (length as usize).div_ceil(2)];
    // SAFETY: the buffer was sized from the byte count WinHTTP reported, the
    // request handle is live, and `length` describes the buffer's byte size.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            query,
            PCWSTR::null(),
            Some(buffer.as_mut_ptr().cast()),
            &mut length,
            &mut index,
        )?;
    }
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).map_err(|error| {
        Win32Error::Message(format!("a response header was not valid UTF-16: {error}"))
    })
}

/// Read the `Location` header of a redirect response.
fn location_header(request: &Handle) -> Result<String, Win32Error> {
    let location = header_string(request, WINHTTP_QUERY_LOCATION)
        .map_err(|_| Win32Error::Message("the redirect response has no Location header".into()))?;
    if location.is_empty() {
        return Err(Win32Error::Message(
            "the redirect response has an empty Location header".into(),
        ));
    }
    Ok(location)
}

/// The final response's `Content-Length`, or 0 when it is missing, invalid,
/// or the body is chunked. Used for progress reporting only, never as a
/// trust decision: the byte cap is enforced against bytes actually read.
fn content_length(request: &Handle) -> u64 {
    header_string(request, WINHTTP_QUERY_CONTENT_LENGTH)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

/// Follow redirects manually, validating every hop against the origin.
fn fetch(session: &Handle, url: &str) -> Result<Exchange, Win32Error> {
    let mut current = url.to_owned();
    let mut followed = 0usize;
    loop {
        let (exchange, status) = open_request(session, &current)?;
        if (200..300).contains(&status) {
            return Ok(exchange);
        }
        if !is_redirect_status(status) {
            return Err(Win32Error::Message(format!(
                "the release server answered with HTTP {status}"
            )));
        }
        let location = location_header(&exchange.request)?;
        // `resolve_redirect` also enforces the hop cap, so a redirect chain that
        // never ends still terminates with a clear error.
        current = resolve_redirect(url, &location, followed)
            .map_err(|error| Win32Error::Message(error.to_string()))?;
        followed += 1;
    }
}

/// Read one chunk from a received response. Returns 0 at end of body.
fn winhttp_read(request: &Handle, buffer: &mut [u8]) -> Result<usize, Win32Error> {
    let mut read = 0u32;
    // SAFETY: the buffer is valid for `buffer.len()` bytes and `read` is a
    // live out-parameter owned by this stack frame.
    unsafe {
        WinHttpReadData(
            request.0,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut read,
        )?;
    }
    Ok(read as usize)
}

/// Drive a chunk reader into a sink: poll `cancel` before each read, enforce
/// `max_bytes` against bytes actually read (before the sink sees the
/// offending chunk), and report `(downloaded, total)` progress — an initial
/// `(0, total)` before the first read, then one tick per accepted chunk. No
/// extra final tick is synthesized here; callers own throttling/final ticks.
fn stream_body(
    read_chunk: &mut dyn FnMut(&mut [u8]) -> Result<usize, Win32Error>,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), Win32Error>,
    total: u64,
    max_bytes: u64,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, DownloadError> {
    progress(0, total);
    let mut buffer = vec![0u8; READ_CHUNK];
    let mut downloaded = 0u64;
    loop {
        if cancel() {
            return Err(DownloadError::Cancelled);
        }
        let read = read_chunk(&mut buffer).map_err(|error| {
            DownloadError::Win32(Win32Error::Message(format!(
                "download interrupted: {error}"
            )))
        })?;
        if read == 0 {
            return Ok(downloaded);
        }
        if read as u64 > max_bytes.saturating_sub(downloaded) {
            return Err(Win32Error::Message(format!(
                "the response is larger than the {max_bytes} byte limit"
            ))
            .into());
        }
        sink(&buffer[..read])?;
        downloaded += read as u64;
        progress(downloaded, total);
    }
}

/// [`stream_body`] into `destination`: creates the file, flushes on success,
/// and on cancel/read/write/limit/flush failure drops the file first and
/// removes the partial destination before returning the error.
fn copy_to_file(
    read_chunk: &mut dyn FnMut(&mut [u8]) -> Result<usize, Win32Error>,
    destination: &Path,
    total: u64,
    max_bytes: u64,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, DownloadError> {
    let mut file = File::create(destination).map_err(Win32Error::from)?;
    let result = stream_body(
        read_chunk,
        &mut |chunk| file.write_all(chunk).map_err(Win32Error::from),
        total,
        max_bytes,
        cancel,
        progress,
    )
    .and_then(|written| {
        file.flush().map_err(Win32Error::from)?;
        Ok(written)
    });
    match result {
        Ok(written) => Ok(written),
        Err(error) => {
            drop(file);
            let _ = std::fs::remove_file(destination);
            Err(error)
        }
    }
}

/// Fetch a small HTTPS resource into memory.
///
/// `max_bytes` is refused before the body is copied, so a hostile or broken
/// server cannot make the caller allocate without bound.
pub fn http_get(
    url: &str,
    user_agent: &str,
    timeout: Duration,
    max_bytes: u64,
) -> Result<Vec<u8>, Win32Error> {
    let session = session(user_agent, timeout)?;
    let exchange = fetch(&session, url)?;
    let total = content_length(&exchange.request);
    let mut body = Vec::new();
    let mut read_chunk = |buffer: &mut [u8]| winhttp_read(&exchange.request, buffer);
    stream_body(
        &mut read_chunk,
        &mut |chunk| {
            body.extend_from_slice(chunk);
            Ok(())
        },
        total,
        max_bytes,
        &|| false,
        &mut |_, _| {},
    )?;
    Ok(body)
}

/// Stream an HTTPS resource to `destination`, returning the bytes written.
///
/// A partial file is removed when the transfer fails, so the caller never sees
/// a truncated asset that could be mistaken for a complete download. The digest
/// gate lives in the caller; a mismatch there deletes the staging directory.
pub fn http_download(
    url: &str,
    destination: &Path,
    user_agent: &str,
    timeout: Duration,
    max_bytes: u64,
) -> Result<u64, Win32Error> {
    Ok(http_download_with_progress(
        url,
        destination,
        user_agent,
        timeout,
        max_bytes,
        || false,
        |_, _| {},
    )?)
}

/// Stream an HTTPS resource to `destination`, polling `cancel` before each
/// chunk and reporting `(downloaded, total)` progress (`total` is the final
/// response's `Content-Length`, or 0 when unknown/chunked). Cancellation,
/// read/write/flush failures, and exceeding `max_bytes` delete the partial
/// destination. Unverified bytes are the caller's to reject (e.g. by digest).
pub fn http_download_with_progress(
    url: &str,
    destination: &Path,
    user_agent: &str,
    timeout: Duration,
    max_bytes: u64,
    cancel: impl Fn() -> bool,
    progress: impl FnMut(u64, u64),
) -> Result<u64, DownloadError> {
    let session = session(user_agent, timeout)?;
    let exchange = fetch(&session, url)?;
    let total = content_length(&exchange.request);
    let mut progress = progress;
    let mut read_chunk = |buffer: &mut [u8]| winhttp_read(&exchange.request, buffer);
    copy_to_file(
        &mut read_chunk,
        destination,
        total,
        max_bytes,
        &cancel,
        &mut progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_secure_url_into_host_and_target() {
        assert_eq!(
            split_https("https://api.github.com/repos/a/b/releases/latest").unwrap(),
            ("api.github.com", "/repos/a/b/releases/latest")
        );
        assert_eq!(
            split_https("https://github.com").unwrap(),
            ("github.com", "/")
        );
    }

    #[test]
    fn refuses_plain_http_and_unsafe_authorities() {
        for url in [
            "http://api.github.com/repos",
            "https://",
            "https://user@github.com/x",
            "https://github.com:443/x",
            "https://git hub.com/x",
        ] {
            assert!(split_https(url).is_err(), "accepted {url:?}");
        }
    }

    #[test]
    fn a_non_secure_url_fails_before_opening_a_connection() {
        let error = http_get(
            "http://github.com/",
            "RBU/test",
            Duration::from_secs(1),
            1024,
        )
        .expect_err("plain http must not be requested");
        assert!(error.to_string().contains("https"));
    }

    /// Network smoke test: GitHub answers `/releases/latest` with a redirect to
    /// the concrete tag page, which exercises the manual hop path and
    /// same-host validation. Ignored by default because the workspace suite
    /// must not depend on the network.
    #[test]
    #[ignore = "network access; run with --ignored"]
    fn follows_a_github_redirect_manually() {
        let body = http_get(
            "https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/latest",
            "RBU/test",
            Duration::from_secs(30),
            8 * 1024 * 1024,
        )
        .expect("GitHub's latest-release redirect must be followed");
        assert!(!body.is_empty(), "the redirect target returned no body");
    }

    use std::io::Read as _;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Drive [`copy_to_file`] from an in-memory cursor (the ported GUI
    /// streaming tests, minus the network transport).
    fn copy_bytes(
        bytes: Vec<u8>,
        path: &Path,
        total: u64,
        max_bytes: u64,
        cancel: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<u64, DownloadError> {
        let mut cursor = std::io::Cursor::new(bytes);
        let mut read_chunk = |buffer: &mut [u8]| cursor.read(buffer).map_err(Win32Error::from);
        copy_to_file(&mut read_chunk, path, total, max_bytes, cancel, progress)
    }

    #[test]
    fn payload_over_the_byte_limit_is_rejected_and_deleted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rbu.zip");

        let error = copy_bytes(vec![7u8; 16], &path, 16, 8, &|| false, &mut |_, _| {})
            .expect_err("over-limit payload must be rejected");

        assert!(
            matches!(&error, DownloadError::Win32(message) if message.to_string().contains("8 byte limit")),
            "{error}"
        );
        assert!(!path.exists(), "an over-limit payload must be deleted");
    }

    #[test]
    fn payload_exactly_at_the_byte_limit_is_accepted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rbu.zip");

        let written = copy_bytes(vec![7u8; 16], &path, 16, 16, &|| false, &mut |_, _| {})
            .expect("exactly-at-limit payload");

        assert_eq!(written, 16);
        assert_eq!(std::fs::read(&path).expect("payload"), vec![7u8; 16]);
    }

    #[test]
    fn cancel_during_streaming_deletes_the_partial_and_reports_cancelled() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rbu.zip");
        // Flip the flag once the first chunk lands; the next loop poll stops.
        // The reader yields 1 KiB at a time so a chunk remains after the flip.
        let cancelled = AtomicBool::new(false);
        let mut offset = 0usize;
        let data = vec![7u8; 4096];
        let mut read_chunk = |buffer: &mut [u8]| -> Result<usize, Win32Error> {
            let left = data.len() - offset;
            let read = left.min(1024).min(buffer.len());
            buffer[..read].copy_from_slice(&data[offset..offset + read]);
            offset += read;
            Ok(read)
        };

        let error = copy_to_file(
            &mut read_chunk,
            &path,
            4096,
            u64::MAX,
            &|| cancelled.load(Ordering::Relaxed),
            &mut |downloaded, _| {
                if downloaded > 0 {
                    cancelled.store(true, Ordering::Relaxed);
                }
            },
        )
        .expect_err("cancel during streaming");

        assert!(matches!(error, DownloadError::Cancelled), "{error}");
        assert!(!path.exists(), "a cancelled payload must be deleted");
    }

    #[test]
    fn read_error_surfaces_download_interrupted_and_deletes_the_partial() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rbu.zip");
        let mut sent = false;
        let mut read_chunk = |buffer: &mut [u8]| -> Result<usize, Win32Error> {
            if sent {
                return Err(Win32Error::Message("read blew up".into()));
            }
            sent = true;
            buffer[..3].copy_from_slice(b"abc");
            Ok(3)
        };

        let error = copy_to_file(
            &mut read_chunk,
            &path,
            16,
            u64::MAX,
            &|| false,
            &mut |_, _| {},
        )
        .expect_err("read error");

        assert!(
            matches!(&error, DownloadError::Win32(message) if message.to_string().contains("download interrupted: read blew up")),
            "{error}"
        );
        assert!(!path.exists(), "a partial payload must be deleted");
    }

    #[test]
    fn progress_reports_the_initial_tick_and_advances_per_chunk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rbu.zip");
        let data = [7u8; 16];
        let mut offset = 0usize;
        let mut read_chunk = |buffer: &mut [u8]| -> Result<usize, Win32Error> {
            let left = data.len() - offset;
            let read = left.min(4).min(buffer.len());
            buffer[..read].copy_from_slice(&data[offset..offset + read]);
            offset += read;
            Ok(read)
        };
        let mut events = Vec::new();

        let written = copy_to_file(
            &mut read_chunk,
            &path,
            16,
            u64::MAX,
            &|| false,
            &mut |downloaded, total| events.push((downloaded, total)),
        )
        .expect("streamed payload");

        assert_eq!(written, 16);
        assert_eq!(
            events,
            vec![(0, 16), (4, 16), (8, 16), (12, 16), (16, 16)],
            "initial tick, then one tick per accepted chunk, no extra final tick"
        );
    }

    #[test]
    fn download_with_progress_rejects_plain_http_before_creating_the_destination() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("rbu.zip");

        let error = http_download_with_progress(
            "http://github.com/5wi5wi/rbu.zip",
            &path,
            "RBU/test",
            Duration::from_secs(1),
            1024,
            || false,
            |_, _| {},
        )
        .expect_err("plain http must not be requested");

        assert!(
            matches!(&error, DownloadError::Win32(message) if message.to_string().contains("https")),
            "{error}"
        );
        assert!(!path.exists(), "destination must not be created");
    }

    const RELEASE_URL: &str =
        "https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/download/v0.4.0/rbu.zip";

    // Ported from the GUI updater: only absolute HTTPS locations on trusted
    // or same-origin hosts are accepted, so relative same-origin paths and
    // every untrusted shape are refused before any request is made for them.
    #[test]
    fn refuses_redirects_to_untrusted_targets() {
        for location in [
            "http://github.com/5wi5wi/rbu/releases/download/rbu.zip",
            "https://evil.example/rbu.zip",
            "https://github.com.evil.example/rbu.zip",
            "https://user@github.com/rbu.zip",
            "https://github.com:8443/rbu.zip",
            "//evil.example/rbu.zip",
            "//objects.githubusercontent.com/asset/1",
            "/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/download/v0.4.0/rbu.zip",
            "../../etc/passwd",
            "rbu.zip",
            "",
        ] {
            resolve_redirect(RELEASE_URL, location, 0)
                .expect_err(&format!("accepted {location:?}"));
        }
    }

    #[test]
    fn accepts_absolute_same_origin_and_trusted_redirect_targets() {
        assert_eq!(
            resolve_redirect(
                RELEASE_URL,
                "https://objects.githubusercontent.com/asset/1",
                0
            )
            .expect("trusted hop"),
            "https://objects.githubusercontent.com/asset/1"
        );
        assert_eq!(
            resolve_redirect(
                RELEASE_URL,
                "https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/download/v0.4.0/rbu.zip",
                0,
            )
            .expect("absolute same-origin hop"),
            "https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/download/v0.4.0/rbu.zip"
        );
    }
}
