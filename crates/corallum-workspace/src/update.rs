//! Non-intrusive `semver`-based update checker reading `latest.json` manifests
//! from local paths, `file://` URLs, or HTTP(S) feeds (via system `curl`).

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use corallum_platform::PlatformServices;
use semver::Version;
use serde::{Deserialize, Serialize};

/// Current manifest schema version.
pub const UPDATE_MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Default public update manifest URL.
pub const DEFAULT_UPDATE_FEED_URL: &str =
    "https://github.com/corallum/corallum/releases/latest/download/latest.json";

/// Configured update channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    /// Stable releases only (default).
    #[default]
    Stable,
    /// Beta/prerelease channel (falls back to stable when no newer beta exists).
    Beta,
    /// Disable automatic and manual update checks.
    Disabled,
}

impl UpdateChannel {
    /// Display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Beta => "Beta",
            Self::Disabled => "Disabled",
        }
    }
}

/// Platform-specific downloadable release asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    /// Download URL (or release page link).
    pub url: String,
    /// SHA-256 hex checksum, if provided.
    #[serde(default)]
    pub sha256: String,
}

/// Metadata for one published release channel entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    /// Semantic version string (e.g. `"0.2.0"` or `"0.3.0-beta.1"`).
    pub version: String,
    /// Publication timestamp (ISO 8601).
    #[serde(default)]
    pub published_at: String,
    /// Short release notes summary.
    #[serde(default)]
    pub notes: String,
    /// Platform-keyed download assets (e.g. `"x86_64-pc-windows-msvc"`).
    #[serde(default)]
    pub assets: HashMap<String, ReleaseAsset>,
}

/// JSON document served as `latest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    /// Schema version (`1`).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Latest stable release.
    pub stable: ReleaseInfo,
    /// Optional latest beta release.
    #[serde(default)]
    pub beta: Option<ReleaseInfo>,
}

fn default_schema_version() -> u32 {
    UPDATE_MANIFEST_SCHEMA_VERSION
}

/// Details returned when a newer release is available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    /// Advertised semantic version.
    pub version: String,
    /// Channel that matched.
    pub channel: UpdateChannel,
    /// Release notes summary.
    pub notes: String,
    /// Best download URL for the current platform, if present.
    pub download_url: Option<String>,
    /// SHA-256 checksum for the matched asset, if present.
    pub sha256: Option<String>,
}

/// Result of comparing the current version against an [`UpdateManifest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    /// Running version is already up to date (or newer than the feed).
    UpToDate,
    /// A newer version is available on the configured channel.
    UpdateAvailable(AvailableUpdate),
    /// Update checking is disabled.
    Disabled,
}

/// Return the canonical platform asset key for the current build target.
pub fn current_platform_key() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "x86_64-pc-windows-msvc"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "aarch64-pc-windows-msvc"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(not(any(
        all(
            target_os = "windows",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(
            target_os = "macos",
            any(target_arch = "aarch64", target_arch = "x86_64")
        ),
        all(target_os = "linux", target_arch = "x86_64"),
    )))]
    {
        "unknown"
    }
}

/// Compare `current_version` against `manifest` for `channel` and
/// `platform_key`.
pub fn compare_release(
    current_version: &str,
    channel: UpdateChannel,
    manifest: &UpdateManifest,
    platform_key: &str,
) -> Result<UpdateCheckOutcome, String> {
    if channel == UpdateChannel::Disabled {
        return Ok(UpdateCheckOutcome::Disabled);
    }
    let current = Version::parse(current_version.trim())
        .map_err(|err| format!("invalid current version '{current_version}': {err}"))?;

    let candidate = match channel {
        UpdateChannel::Stable => &manifest.stable,
        UpdateChannel::Beta => manifest.beta.as_ref().unwrap_or(&manifest.stable),
        UpdateChannel::Disabled => return Ok(UpdateCheckOutcome::Disabled),
    };
    let latest = Version::parse(candidate.version.trim())
        .map_err(|err| format!("invalid manifest version '{}': {err}", candidate.version))?;

    if latest > current {
        let asset = candidate.assets.get(platform_key);
        Ok(UpdateCheckOutcome::UpdateAvailable(AvailableUpdate {
            version: candidate.version.clone(),
            channel,
            notes: candidate.notes.clone(),
            download_url: asset.map(|a| a.url.clone()),
            sha256: asset.map(|a| a.sha256.clone()).filter(|s| !s.is_empty()),
        }))
    } else {
        Ok(UpdateCheckOutcome::UpToDate)
    }
}

/// Fetch and parse `latest.json` from a local path, `file://` URL, or HTTP(S)
/// URL (using the OS-bundled `curl` windowlessly so no extra TLS stack is
/// required in `corallum-workspace`).
pub fn fetch_manifest(
    platform: &dyn PlatformServices,
    feed_url: &str,
) -> Result<UpdateManifest, String> {
    let url = if feed_url.trim().is_empty() {
        DEFAULT_UPDATE_FEED_URL
    } else {
        feed_url.trim()
    };

    let body = if let Some(rest) = url.strip_prefix("file://") {
        let cleaned = rest
            .strip_prefix('/')
            .filter(|s| s.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(rest);
        std::fs::read_to_string(Path::new(cleaned))
            .map_err(|err| format!("failed to read update manifest {cleaned}: {err}"))?
    } else if !url.starts_with("http://") && !url.starts_with("https://") {
        std::fs::read_to_string(Path::new(url))
            .map_err(|err| format!("failed to read update manifest {url}: {err}"))?
    } else {
        let mut command = Command::new("curl");
        command
            .args([
                "--silent",
                "--show-error",
                "--fail",
                "--location",
                "--max-time",
                "8",
                url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform.configure_background_command(&mut command);
        let output = command
            .output()
            .map_err(|err| format!("failed to invoke curl: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "update feed request failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        String::from_utf8_lossy(&output.stdout).into_owned()
    };

    serde_json::from_str::<UpdateManifest>(&body)
        .map_err(|err| format!("invalid update manifest JSON: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> UpdateManifest {
        let mut assets = HashMap::new();
        assets.insert(
            "x86_64-pc-windows-msvc".to_string(),
            ReleaseAsset {
                url: "https://example.com/corallum.zip".to_string(),
                sha256: "deadbeef".to_string(),
            },
        );
        UpdateManifest {
            schema_version: 1,
            stable: ReleaseInfo {
                version: "0.2.0".to_string(),
                published_at: "2026-12-29".to_string(),
                notes: "M4 release".to_string(),
                assets: assets.clone(),
            },
            beta: Some(ReleaseInfo {
                version: "0.3.0-beta.1".to_string(),
                published_at: "2026-12-30".to_string(),
                notes: "Beta preview".to_string(),
                assets,
            }),
        }
    }

    #[test]
    fn compares_stable_beta_disabled_and_up_to_date() {
        let m = sample_manifest();
        assert_eq!(
            compare_release(
                "0.1.0",
                UpdateChannel::Disabled,
                &m,
                "x86_64-pc-windows-msvc"
            )
            .unwrap(),
            UpdateCheckOutcome::Disabled
        );
        match compare_release("0.1.0", UpdateChannel::Stable, &m, "x86_64-pc-windows-msvc").unwrap()
        {
            UpdateCheckOutcome::UpdateAvailable(u) => {
                assert_eq!(u.version, "0.2.0");
                assert_eq!(
                    u.download_url.as_deref(),
                    Some("https://example.com/corallum.zip")
                );
                assert_eq!(u.sha256.as_deref(), Some("deadbeef"));
            }
            other => panic!("expected stable update, got {other:?}"),
        }
        match compare_release("0.1.0", UpdateChannel::Beta, &m, "x86_64-pc-windows-msvc").unwrap() {
            UpdateCheckOutcome::UpdateAvailable(u) => assert_eq!(u.version, "0.3.0-beta.1"),
            other => panic!("expected beta update, got {other:?}"),
        }
        assert_eq!(
            compare_release("0.2.0", UpdateChannel::Stable, &m, "x86_64-pc-windows-msvc").unwrap(),
            UpdateCheckOutcome::UpToDate
        );
        assert_eq!(
            compare_release("0.3.0", UpdateChannel::Stable, &m, "x86_64-pc-windows-msvc").unwrap(),
            UpdateCheckOutcome::UpToDate
        );
    }

    #[test]
    fn fetches_local_manifest_and_rejects_malformed_json() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("latest.json");
        std::fs::write(&file, serde_json::to_string(&sample_manifest()).unwrap()).unwrap();
        let platform = corallum_platform::default_platform();
        let loaded = fetch_manifest(&*platform, &file.to_string_lossy()).expect("load local");
        assert_eq!(loaded.stable.version, "0.2.0");

        std::fs::write(&file, "{ invalid").unwrap();
        assert!(fetch_manifest(&*platform, &file.to_string_lossy()).is_err());
    }
}
