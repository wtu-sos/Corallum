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
    "https://github.com/wtu-sos/Corallum/releases/latest/download/latest.json";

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
        command.args([
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--max-time",
            "8",
        ]);
        // On Windows schannel, corporate proxies/firewalls often block CRL/OCSP
        // revocation endpoints, triggering CRYPT_E_NO_REVOCATION_CHECK (0x80092012).
        // `--ssl-revoke-best-effort` keeps full TLS chain & hostname verification
        // enabled while ignoring unreachable revocation servers.
        #[cfg(windows)]
        command.arg("--ssl-revoke-best-effort");
        command
            .arg(url)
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

/// Download a release archive from `url` (`https://`, `http://`, or `file://`)
/// to `dest_path` and verify its SHA-256 checksum when `expected_sha256` is
/// non-empty. Deletes `dest_path` on checksum mismatch.
pub fn download_and_verify_asset(
    platform: &dyn PlatformServices,
    url: &str,
    expected_sha256: Option<&str>,
    dest_path: &Path,
) -> Result<(), String> {
    let url = url.trim();
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create update dir {}: {err}", parent.display()))?;
    }
    if let Some(rest) = url.strip_prefix("file://") {
        let cleaned = rest
            .strip_prefix('/')
            .filter(|s| s.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(rest);
        std::fs::copy(Path::new(cleaned), dest_path)
            .map_err(|err| format!("failed to copy update asset {cleaned}: {err}"))?;
    } else if url.starts_with("https://") || url.starts_with("http://") {
        let mut command = Command::new("curl");
        command.args([
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--max-time",
            "120",
        ]);
        #[cfg(windows)]
        command.arg("--ssl-revoke-best-effort");
        command
            .arg("--output")
            .arg(dest_path)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform.configure_background_command(&mut command);
        let output = command
            .output()
            .map_err(|err| format!("failed to invoke curl: {err}"))?;
        if !output.status.success() {
            let _ = std::fs::remove_file(dest_path);
            return Err(format!(
                "download failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    } else {
        return Err(format!("unsupported update asset URL scheme: {url}"));
    }

    if let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        let actual = compute_file_sha256(platform, dest_path)?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(dest_path);
            return Err(format!(
                "SHA-256 mismatch: expected {expected}, got {actual}"
            ));
        }
    }
    Ok(())
}

/// Compute lowercase hex SHA-256 checksum of `path` using OS built-in tools
/// (zero extra dependencies, zero `unsafe`).
pub fn compute_file_sha256(platform: &dyn PlatformServices, path: &Path) -> Result<String, String> {
    #[cfg(windows)]
    {
        // Use native `certutil.exe` instead of PowerShell `Get-FileHash` because
        // CI/restricted environments may omit `Microsoft.PowerShell.Utility` from
        // `PSModulePath`. `certutil` outputs the 64-char hex digest on its own line.
        let mut cmd = Command::new("certutil");
        cmd.arg("-hashfile")
            .arg(path)
            .arg("SHA256")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform.configure_background_command(&mut cmd);
        let out = cmd
            .output()
            .map_err(|err| format!("failed to run certutil SHA-256 check: {err}"))?;
        if !out.status.success() {
            return Err(format!(
                "SHA-256 check failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.len() == 64 && compact.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(compact.to_ascii_lowercase());
            }
        }
        Err(format!(
            "failed to parse SHA-256 digest from certutil output: {}",
            stdout.trim()
        ))
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sha256sum");
        cmd.arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform.configure_background_command(&mut cmd);
        let out = cmd
            .output()
            .map_err(|err| format!("failed to run sha256sum: {err}"))?;
        if !out.status.success() {
            return Err(format!(
                "sha256sum failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(text.split_whitespace().next().unwrap_or("").to_lowercase())
    }
}

/// Extract a downloaded portable Windows ZIP archive and return the path to
/// `corallum.exe` inside `extract_dir`.
pub fn extract_portable_zip(
    platform: &dyn PlatformServices,
    zip_path: &Path,
    extract_dir: &Path,
) -> Result<std::path::PathBuf, String> {
    if extract_dir.exists() {
        let _ = std::fs::remove_dir_all(extract_dir);
    }
    std::fs::create_dir_all(extract_dir)
        .map_err(|err| format!("failed to create extract dir: {err}"))?;

    #[cfg(windows)]
    {
        let script = format!(
            "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::ExtractToDirectory('{}', '{}')",
            zip_path.display().to_string().replace('\'', "''"),
            extract_dir.display().to_string().replace('\'', "''")
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform.configure_background_command(&mut cmd);
        let out = cmd
            .output()
            .map_err(|err| format!("failed to extract update zip: {err}"))?;
        if !out.status.success() {
            return Err(format!(
                "extract failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let exe = extract_dir.join("corallum.exe");
        if !exe.is_file() {
            return Err(format!(
                "extracted archive does not contain corallum.exe at {}",
                exe.display()
            ));
        }
        Ok(exe)
    }
    #[cfg(not(windows))]
    {
        let _ = (platform, zip_path);
        Err("in-place ZIP self-update is currently supported on Windows only".to_string())
    }
}

/// Build the Windows `.cmd` helper script that waits for `current_pid` to exit,
/// backs up `target_exe` to `.old`, replaces it with `new_exe`, relaunches it,
/// and cleans up `staging_dir` plus itself.
pub fn build_windows_replace_script(
    current_pid: u32,
    target_exe: &Path,
    new_exe: &Path,
    staging_dir: &Path,
) -> String {
    let target = target_exe.display();
    let source = new_exe.display();
    let staging = staging_dir.display();
    format!(
        "@echo off\r\n\
setlocal\r\n\
set \"PID={current_pid}\"\r\n\
set \"TARGET={target}\"\r\n\
set \"BACKUP={target}.old\"\r\n\
set \"SOURCE={source}\"\r\n\
set \"STAGING={staging}\"\r\n\
set /a TRIES=0\r\n\
:wait_exit\r\n\
tasklist /FI \"PID eq %PID%\" 2>nul | findstr /R /C:\"\\<%PID%\\>\" >nul\r\n\
if not errorlevel 1 (\r\n\
  set /a TRIES+=1\r\n\
  if %TRIES% GEQ 30 goto replace\r\n\
  timeout /t 1 /nobreak >nul\r\n\
  goto wait_exit\r\n\
)\r\n\
:replace\r\n\
set /a COPYTRIES=0\r\n\
:copy_loop\r\n\
if exist \"%BACKUP%\" del /F /Q \"%BACKUP%\" >nul 2>&1\r\n\
move /Y \"%TARGET%\" \"%BACKUP%\" >nul 2>&1\r\n\
copy /Y \"%SOURCE%\" \"%TARGET%\" >nul 2>&1\r\n\
if errorlevel 1 (\r\n\
  set /a COPYTRIES+=1\r\n\
  if %COPYTRIES% LSS 6 (\r\n\
    timeout /t 1 /nobreak >nul\r\n\
    goto copy_loop\r\n\
  )\r\n\
  if exist \"%BACKUP%\" move /Y \"%BACKUP%\" \"%TARGET%\" >nul 2>&1\r\n\
  goto cleanup\r\n\
)\r\n\
start \"\" \"%TARGET%\"\r\n\
:cleanup\r\n\
rmdir /S /Q \"%STAGING%\" >nul 2>&1\r\n\
del /F /Q \"%~f0\" >nul 2>&1\r\n"
    )
}

/// Verify the target executable's directory is writable, write the helper
/// replacement script, and spawn it detached so the caller can exit cleanly.
pub fn spawn_windows_self_replace_and_relaunch(
    platform: &dyn PlatformServices,
    current_pid: u32,
    target_exe: &Path,
    new_exe: &Path,
    staging_dir: &Path,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let parent = target_exe
            .parent()
            .ok_or_else(|| "cannot determine current executable directory".to_string())?;
        // Quick write-permission probe before replacing anything.
        let probe = parent.join(format!(".corallum-update-probe-{current_pid}"));
        std::fs::write(&probe, b"ok").map_err(|err| {
            format!(
                "no write permission to {} (use the download link instead): {err}",
                parent.display()
            )
        })?;
        let _ = std::fs::remove_file(&probe);

        let script_path = std::env::temp_dir().join(format!("corallum-update-{current_pid}.cmd"));
        let script = build_windows_replace_script(current_pid, target_exe, new_exe, staging_dir);
        std::fs::write(&script_path, script.as_bytes())
            .map_err(|err| format!("failed to write update script: {err}"))?;

        let mut cmd = Command::new("cmd");
        cmd.args(["/C", &script_path.display().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        platform.configure_background_command(&mut cmd);
        cmd.spawn()
            .map_err(|err| format!("failed to spawn update helper: {err}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (platform, current_pid, target_exe, new_exe, staging_dir);
        Err("self-replace updater is currently supported on Windows only".to_string())
    }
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

    #[test]
    fn download_verifies_sha256_and_deletes_on_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let src = dir.path().join("asset.zip");
        let dst_ok = dir.path().join("out-ok.zip");
        let dst_bad = dir.path().join("out-bad.zip");
        std::fs::write(&src, b"corallum-update-payload").expect("write asset");
        let platform = corallum_platform::default_platform();
        let expected = compute_file_sha256(&*platform, &src).expect("compute sha256");
        let file_url = format!("file:///{}", src.display().to_string().replace('\\', "/"));

        download_and_verify_asset(&*platform, &file_url, Some(&expected), &dst_ok)
            .expect("matching sha256 succeeds");
        assert!(dst_ok.is_file());

        let err = download_and_verify_asset(&*platform, &file_url, Some("0000dead"), &dst_bad)
            .expect_err("mismatched sha256 must fail");
        assert!(err.contains("SHA-256 mismatch"));
        assert!(!dst_bad.exists(), "corrupted file must be removed");
    }

    #[test]
    fn build_windows_replace_script_contains_pid_backup_and_relaunch() {
        let script = build_windows_replace_script(
            1234,
            Path::new(r"D:\apps\Corallum\corallum.exe"),
            Path::new(r"D:\cache\extracted\corallum.exe"),
            Path::new(r"D:\cache\v0.3.0"),
        );
        assert!(script.contains("PID=1234"));
        assert!(script.contains(r"TARGET=D:\apps\Corallum\corallum.exe"));
        assert!(script.contains(r"SOURCE=D:\cache\extracted\corallum.exe"));
        assert!(script.contains("start \"\" \"%TARGET%\""));
    }

    #[test]
    fn update_helpers_cover_labels_errors_and_local_zip_extract() {
        assert_eq!(UpdateChannel::Stable.label(), "Stable");
        assert_eq!(UpdateChannel::Beta.label(), "Beta");
        assert_eq!(UpdateChannel::Disabled.label(), "Disabled");
        assert!(!current_platform_key().is_empty());

        let manifest = sample_manifest();
        assert!(compare_release("not-semver", UpdateChannel::Stable, &manifest, "x").is_err());
        let mut bad_manifest = manifest.clone();
        bad_manifest.stable.version = "bad".to_string();
        assert!(compare_release("0.1.0", UpdateChannel::Stable, &bad_manifest, "x").is_err());

        let platform = corallum_platform::default_platform();
        let dir = tempfile::tempdir().expect("temp update dir");

        // Missing local manifest & file:// scheme handling.
        assert!(
            fetch_manifest(
                platform.as_ref(),
                &dir.path().join("missing.json").display().to_string()
            )
            .is_err()
        );
        let manifest_path = dir.path().join("latest.json");
        std::fs::write(
            &manifest_path,
            serde_json::to_string(&manifest).expect("serialize"),
        )
        .expect("write manifest");
        let file_url = format!(
            "file:///{}",
            manifest_path.display().to_string().replace('\\', "/")
        );
        assert_eq!(
            fetch_manifest(platform.as_ref(), &file_url)
                .expect("file url manifest")
                .stable
                .version,
            "0.2.0"
        );

        // Unsupported URL scheme & missing source copy error.
        let dst = dir.path().join("dl.bin");
        assert!(
            download_and_verify_asset(platform.as_ref(), "ftp://example.com/a", None, &dst)
                .is_err()
        );
        assert!(
            download_and_verify_asset(platform.as_ref(), "file:///no/such/file.bin", None, &dst)
                .is_err()
        );

        // Checksum skipped when empty.
        let src = dir.path().join("src.bin");
        std::fs::write(&src, b"payload").expect("write src");
        let src_url = format!("file:///{}", src.display().to_string().replace('\\', "/"));
        download_and_verify_asset(platform.as_ref(), &src_url, Some(""), &dst)
            .expect("download no checksum");
        assert_eq!(std::fs::read(&dst).unwrap(), b"payload");

        // Missing file sha256 error.
        assert!(compute_file_sha256(platform.as_ref(), &dir.path().join("nope.bin")).is_err());

        // Missing zip extract error.
        let extract_dir = dir.path().join("extracted");
        assert!(
            extract_portable_zip(
                platform.as_ref(),
                &dir.path().join("missing.zip"),
                &extract_dir
            )
            .is_err()
        );

        #[cfg(windows)]
        {
            // Real portable zip round-trip containing corallum.exe.
            let payload_dir = dir.path().join("payload");
            std::fs::create_dir_all(&payload_dir).unwrap();
            std::fs::write(payload_dir.join("corallum.exe"), b"MZ-fake").unwrap();
            let zip_path = dir.path().join("portable.zip");
            let ps = format!(
                "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::CreateFromDirectory('{}', '{}')",
                payload_dir.display().to_string().replace('\'', "''"),
                zip_path.display().to_string().replace('\'', "''")
            );
            let status = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
                .status()
                .expect("create zip");
            assert!(status.success());

            let exe = extract_portable_zip(platform.as_ref(), &zip_path, &extract_dir)
                .expect("extract portable zip");
            assert_eq!(std::fs::read(&exe).unwrap(), b"MZ-fake");

            // Missing corallum.exe inside zip fails cleanly.
            let empty_dir = dir.path().join("empty_payload");
            std::fs::create_dir_all(&empty_dir).unwrap();
            std::fs::write(empty_dir.join("other.txt"), b"x").unwrap();
            let bad_zip = dir.path().join("bad.zip");
            let ps2 = format!(
                "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::CreateFromDirectory('{}', '{}')",
                empty_dir.display().to_string().replace('\'', "''"),
                bad_zip.display().to_string().replace('\'', "''")
            );
            assert!(
                Command::new("powershell")
                    .args(["-NoProfile", "-NonInteractive", "-Command", &ps2])
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(
                extract_portable_zip(platform.as_ref(), &bad_zip, &dir.path().join("bad_out"))
                    .is_err()
            );

            // Unwritable parent directory fails probe with clear error without spawning cmd.
            let probe_err = spawn_windows_self_replace_and_relaunch(
                platform.as_ref(),
                99999,
                &dir.path().join("no_such_dir").join("corallum.exe"),
                &exe,
                &extract_dir,
            )
            .expect_err("missing parent must fail probe");
            assert!(probe_err.contains("no write permission"));
        }
    }
}
