//! Redirect policy for the update feed and release downloads.
//!
//! WinHTTP's automatic redirect handling is turned off by the caller, and every
//! `Location` passes through [`resolve_redirect`] before the next hop is
//! requested. Only absolute HTTPS URLs on hosts RBU already trusts — or on the
//! request's own origin — are accepted, so a hostile `Location` cannot send the
//! updater to a plaintext or foreign endpoint.

use thiserror::Error;

use super::assets::is_trusted_host;

/// Redirects one request may follow before it is refused.
pub const MAX_REDIRECT_HOPS: usize = 5;

/// Statuses that carry a redirect `Location` header.
pub fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RedirectError {
    #[error("refusing a redirect to {0:?}: only absolute https URLs are allowed")]
    NotHttps(String),
    #[error("refusing a redirect to {0:?}: the authority is unsafe")]
    UnsafeAuthority(String),
    #[error("refusing a redirect to untrusted host {0}")]
    UntrustedHost(String),
    #[error("refusing a redirect after {MAX_REDIRECT_HOPS} hops")]
    TooManyHops,
}

/// Validate one redirect target against the request's origin.
///
/// `followed` is the number of redirects already followed for this request. A
/// location is accepted when it is an absolute `https://` URL with a plain host
/// name and the host is either trusted for downloads or the origin's own host.
/// Protocol-relative locations, plaintext HTTP, userinfo, ports, backslashes,
/// whitespace, control characters, and fragments are all refused.
pub fn resolve_redirect(
    origin: &str,
    location: &str,
    followed: usize,
) -> Result<String, RedirectError> {
    if followed >= MAX_REDIRECT_HOPS {
        return Err(RedirectError::TooManyHops);
    }
    let (origin_host, _) = split_absolute_https(origin)?;
    let (host, _) = split_absolute_https(location)?;
    if !is_trusted_host(host) && !host.eq_ignore_ascii_case(origin_host) {
        return Err(RedirectError::UntrustedHost(host.to_owned()));
    }
    Ok(location.to_owned())
}

/// Parse one absolute HTTPS URL into its host and request target.
///
/// This is the only URL parser the update path uses; [`super::assets`] and the
/// redirect check call it so the host rules cannot drift apart.
pub(crate) fn split_absolute_https(url: &str) -> Result<(&str, &str), RedirectError> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(RedirectError::NotHttps(url.to_owned()));
    };
    if url.contains('\\') || url.contains('#') {
        return Err(RedirectError::UnsafeAuthority(url.to_owned()));
    }
    if url
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(RedirectError::UnsafeAuthority(url.to_owned()));
    }
    let end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    if authority.is_empty()
        || authority.contains(['@', ':', '?'])
        || !authority
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '-'))
    {
        return Err(RedirectError::UnsafeAuthority(url.to_owned()));
    }
    let path = if path.is_empty() { "/" } else { path };
    Ok((authority, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str =
        "https://api.github.com/repos/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/latest";
    const RELEASE: &str =
        "https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/download/v0.4.0/rbu.exe";
    const ASSET: &str =
        "https://objects.githubusercontent.com/github-production-release-asset/file.zip";

    #[test]
    fn classifies_redirect_statuses() {
        for status in [301, 302, 303, 307, 308] {
            assert!(is_redirect_status(status), "accepted {status}");
        }
        for status in [200, 204, 300, 304, 404, 500] {
            assert!(!is_redirect_status(status), "accepted {status}");
        }
    }

    #[test]
    fn accepts_a_same_origin_redirect() {
        assert_eq!(
            resolve_redirect(FEED, FEED, 0).unwrap(),
            FEED,
            "the feed host must be able to redirect to itself"
        );
    }

    #[test]
    fn accepts_github_and_its_asset_hosts() {
        assert!(resolve_redirect(FEED, RELEASE, 0).is_ok());
        assert!(resolve_redirect(RELEASE, ASSET, 0).is_ok());
        assert!(resolve_redirect(
            RELEASE,
            "https://release-assets.githubusercontent.com/file.zip",
            0
        )
        .is_ok());
    }

    #[test]
    fn the_path_is_preserved_verbatim() {
        let target = "https://objects.githubusercontent.com/a/b?token=1";
        assert_eq!(resolve_redirect(RELEASE, target, 2).unwrap(), target);
    }

    #[test]
    fn rejects_untrusted_hosts() {
        for target in [
            "https://evil.example/file.zip",
            "https://github.com.evil.example/rbu.exe",
            "https://raw.githubusercontent.com/rbu.exe",
        ] {
            let error = resolve_redirect(RELEASE, target, 0).unwrap_err();
            assert!(
                matches!(error, RedirectError::UntrustedHost(_)),
                "accepted {target:?}"
            );
        }
    }

    #[test]
    fn rejects_plaintext_http() {
        let error =
            resolve_redirect(RELEASE, "http://objects.githubusercontent.com/a", 0).unwrap_err();
        assert!(matches!(error, RedirectError::NotHttps(_)));
    }

    #[test]
    fn rejects_protocol_relative_and_scheme_less_locations() {
        for target in [
            "//objects.githubusercontent.com/a",
            "objects.githubusercontent.com/a",
            "/relative/path",
        ] {
            let error = resolve_redirect(RELEASE, target, 0).unwrap_err();
            assert!(
                matches!(error, RedirectError::NotHttps(_)),
                "accepted {target:?}"
            );
        }
    }

    #[test]
    fn rejects_userinfo_ports_and_other_unsafe_authorities() {
        for target in [
            "https://user@objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com:443/a",
            "https://github.com:8443/a",
            "https://objects.githubusercontent.com\\@evil.example/a",
            "https://objects.githubusercontent.com/a b",
            "https://objects.githubusercontent.com/a#fragment",
            "https:///missing-host",
        ] {
            let error = resolve_redirect(RELEASE, target, 0).unwrap_err();
            assert!(
                matches!(error, RedirectError::UnsafeAuthority(_)),
                "accepted {target:?}"
            );
        }
    }

    #[test]
    fn refuses_the_hop_limit_and_keeps_the_last_allowed_hop() {
        assert!(resolve_redirect(RELEASE, ASSET, MAX_REDIRECT_HOPS - 1).is_ok());
        let error = resolve_redirect(RELEASE, ASSET, MAX_REDIRECT_HOPS).unwrap_err();
        assert_eq!(error, RedirectError::TooManyHops);
    }

    #[test]
    fn an_unsafe_origin_is_refused() {
        let error = resolve_redirect("http://github.com/x", RELEASE, 0).unwrap_err();
        assert!(matches!(error, RedirectError::NotHttps(_)));
    }
}
