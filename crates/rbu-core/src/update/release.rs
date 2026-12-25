//! Release-feed rules shared by the GUI update modal and `rbu update`.
//!
//! The payload comes from GitHub, so everything here is defensive: a release
//! only counts when it is a stable, newer version served from RBU's own release
//! page, and the notes are only ever displayed, never executed.

use std::fmt;

use serde::Deserialize;

use super::assets::ReleaseAsset;

/// Endpoint that returns the newest published release.
pub const RELEASE_API_URL: &str =
    "https://api.github.com/repos/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/latest";

/// Prefix every release page URL must carry.
pub const RELEASES_URL: &str = "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/";

/// A `major.minor.patch` version with an optional Simplified Chinese build
/// suffix (`-zh.N`), e.g. `0.7.0-zh.7`. A plain upstream version counts as
/// zh build 0, so any zh build of the same base version is newer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    zh_build: u64,
}

impl Version {
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw
            .strip_prefix('v')
            .or_else(|| raw.strip_prefix('V'))
            .unwrap_or(raw);
        let (base, zh_build) = match raw.split_once("-zh.") {
            Some((base, build)) => (base, build.parse().ok()?),
            None => (raw, 0),
        };
        let mut parts = base.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            zh_build,
        })
    }

    /// The running copy's version: the Cargo package version plus the zh
    /// build number injected at compile time (`RBU_ZH_BUILD`, set by the
    /// release workflow from the release tag). Absent means build 0.
    pub fn current(pkg_version: &str, zh_build: Option<&str>) -> Option<Self> {
        let mut version = Self::parse(pkg_version)?;
        if let Some(build) = zh_build {
            version.zh_build = build.trim().parse().ok()?;
        }
        Some(version)
    }

    /// Base `major.minor.patch` without the zh suffix; release asset names
    /// carry only this part.
    pub fn base(&self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.zh_build > 0 {
            write!(
                f,
                "{}.{}.{}-zh.{}",
                self.major, self.minor, self.patch, self.zh_build
            )
        } else {
            write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
        }
    }
}

/// A release that is newer than the running copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub latest: Version,
    pub html_url: String,
    /// Release body, shown verbatim by the caller.
    pub notes: String,
    pub assets: Vec<ReleaseAsset>,
}

impl UpdateInfo {
    /// Release notes trimmed to what a dialog or a terminal should show.
    pub fn summary(&self, limit: usize) -> String {
        let notes = self.notes.trim();
        if notes.chars().count() <= limit {
            return notes.to_owned();
        }
        let clipped: String = notes.chars().take(limit).collect();
        format!("{clipped}…")
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// Accept only release pages on RBU's own repository.
pub fn valid_release_url(url: &str) -> bool {
    url.starts_with(RELEASES_URL)
        && !url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

/// Parse a GitHub "latest release" payload, keeping it only when it is a
/// stable release newer than `current`.
pub fn parse_latest_release(json: &str, current: Version) -> Option<UpdateInfo> {
    let release: Release = serde_json::from_str(json).ok()?;
    if release.draft || release.prerelease || !valid_release_url(&release.html_url) {
        return None;
    }
    let latest = Version::parse(&release.tag_name)?;
    (latest > current).then_some(UpdateInfo {
        latest,
        html_url: release.html_url,
        notes: release.body,
        assets: release.assets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(raw: &str) -> Version {
        Version::parse(raw).expect("valid version")
    }

    fn release_json(tag: &str, url: &str, draft: bool, prerelease: bool) -> String {
        serde_json::json!({
            "tag_name": tag,
            "html_url": url,
            "draft": draft,
            "prerelease": prerelease,
            "body": "Fixes and improvements",
            "assets": [
                {
                    "name": "rbu-zh-CN-0.4.0-x86_64-setup.exe",
                    "browser_download_url": "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/download/v0.4.0/rbu-zh-CN-0.4.0-x86_64-setup.exe"
                }
            ],
        })
        .to_string()
    }

    const RELEASE_URL: &str =
        "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/tag/v0.3.0";

    #[test]
    fn parses_versions_with_and_without_prefix() {
        assert_eq!(version("0.2.1"), version("v0.2.1"));
        assert_eq!(version("v0.2.1"), version("V0.2.1"));
    }

    #[test]
    fn compares_numeric_components() {
        assert!(version("0.2.0") < version("0.2.1"));
        assert!(version("0.2.9") < version("0.2.10"));
        assert!(version("0.10.0") > version("0.2.0"));
        assert_eq!(version("0.2.1"), version("0.2.1"));
    }

    #[test]
    fn formats_the_parsed_version() {
        assert_eq!(version("v1.2.3").to_string(), "1.2.3");
    }

    #[test]
    fn rejects_malformed_versions() {
        for raw in [
            "",
            "v",
            "0.2",
            "0.2.0.1",
            "0.2.0-beta",
            "0.2.x",
            "abc",
            " 0.2.0",
            "0.2.0 ",
            "0.2.99999999999999999999",
        ] {
            assert!(Version::parse(raw).is_none(), "accepted {raw:?}");
        }
    }

    #[test]
    fn accepts_newer_release() {
        let json = release_json("v0.3.0", RELEASE_URL, false, false);
        let info = parse_latest_release(&json, version("0.2.1")).expect("newer release");
        assert_eq!(info.latest, version("0.3.0"));
        assert_eq!(info.html_url, RELEASE_URL);
        assert_eq!(info.assets.len(), 1);
        assert_eq!(info.notes, "Fixes and improvements");
    }

    #[test]
    fn keeps_release_notes_within_the_summary_limit() {
        let info = UpdateInfo {
            latest: version("0.3.0"),
            html_url: RELEASE_URL.to_owned(),
            notes: "abcdef".to_owned(),
            assets: Vec::new(),
        };
        assert_eq!(info.summary(6), "abcdef");
        assert_eq!(info.summary(3), "abc…");
    }

    #[test]
    fn ignores_draft_and_prerelease() {
        let current = version("0.2.1");
        for json in [
            release_json("v0.3.0", RELEASE_URL, true, false),
            release_json("v0.3.0", RELEASE_URL, false, true),
        ] {
            assert!(parse_latest_release(&json, current).is_none());
        }
    }

    #[test]
    fn ignores_equal_or_older_release() {
        let current = version("0.2.1");
        for tag in ["v0.2.1", "v0.2.0", "v0.1.9"] {
            let json = release_json(tag, RELEASE_URL, false, false);
            assert!(
                parse_latest_release(&json, current).is_none(),
                "accepted {tag}"
            );
        }
    }

    #[test]
    fn rejects_foreign_or_unsafe_urls() {
        let current = version("0.2.1");
        for url in [
            "https://example.com/releases/tag/v0.3.0",
            "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases-evil/tag/v0.3.0",
            "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/tag/v0.3.0\n",
            "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/tag/v0.3.0 extra",
        ] {
            let json = release_json("v0.3.0", url, false, false);
            assert!(
                parse_latest_release(&json, current).is_none(),
                "accepted {url:?}"
            );
        }
    }

    #[test]
    fn rejects_malformed_payload_or_tag() {
        let current = version("0.2.1");
        assert!(parse_latest_release("not json", current).is_none());
        assert!(parse_latest_release("{}", current).is_none());
        let json = release_json("0.3", RELEASE_URL, false, false);
        assert!(parse_latest_release(&json, current).is_none());
    }

    #[test]
    fn accepts_only_the_public_releases_url() {
        assert!(valid_release_url(RELEASE_URL));
        assert!(!valid_release_url(
            "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN"
        ));
    }

    #[test]
    fn parses_and_compares_zh_builds() {
        assert_eq!(version("v0.7.0-zh.7").to_string(), "0.7.0-zh.7");
        assert_eq!(version("v0.7.0-zh.7").base(), "0.7.0");
        assert!(version("0.7.0-zh.7") > version("0.7.0-zh.6"));
        assert!(version("0.7.0-zh.1") > version("0.7.0"));
        assert!(version("0.8.0") > version("0.7.0-zh.99"));
        assert_eq!(version("0.7.0-zh.7"), version("v0.7.0-zh.7"));
        for raw in ["0.7.0-zh.", "0.7.0-zh.x", "0.7.0-zh.1.2", "0.7.0-beta.1"] {
            assert!(Version::parse(raw).is_none(), "accepted {raw:?}");
        }
    }

    #[test]
    fn current_version_carries_the_injected_zh_build() {
        assert_eq!(
            Version::current("0.7.0", Some("7")).expect("current"),
            version("0.7.0-zh.7")
        );
        assert_eq!(
            Version::current("0.7.0", None).expect("current"),
            version("0.7.0")
        );
        assert!(Version::current("0.7.0", Some("x")).is_none());
    }

    #[test]
    fn zh_release_only_counts_when_newer() {
        let url = "https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/tag/v0.7.0-zh.7";
        let json = release_json("v0.7.0-zh.7", url, false, false);
        assert!(parse_latest_release(&json, version("0.7.0-zh.6")).is_some());
        assert!(parse_latest_release(&json, version("0.7.0-zh.7")).is_none());
        assert!(parse_latest_release(&json, version("0.7.0-zh.8")).is_none());
    }
}
