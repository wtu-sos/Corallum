# update-checker-and-channels Specification

## Purpose
TBD - created by archiving change m4-plugins-and-distribution. Update Purpose after archive.
## Requirements
### Requirement: Non-intrusive semver update checker with configurable channels
`corallum-workspace` SHALL provide `corallum-workspace::update` supporting:
- `UpdateChannel::{Stable, Beta, Disabled}` and optional `update_feed_url: String` persisted in `config.toml` (`AppConfig`).
- `UpdateManifest` JSON parsing (`schema_version`, `stable: ReleaseInfo`, `beta: Option<ReleaseInfo>`) where `ReleaseInfo` carries `version`, `published_at`, `notes`, and per-platform `assets: HashMap<String, ReleaseAsset { url, sha256 }>`.
- `compare_release(current_version, channel, manifest, platform_key) -> UpdateCheckOutcome::{UpToDate, UpdateAvailable(AvailableUpdate), Disabled}` using `semver::Version` comparison.
- Async/background feed fetch supporting both `file://` / local paths (for offline/enterprise/unit testing) and HTTP(S) feeds without blocking the UI thread.

`corallum-ui` SHALL expose update channel selection and a manual `Check for Updates` button in Settings, and render a non-intrusive dismissible update banner in `MainShell` when a newer version is available (displaying version, notes summary, and a link/copy action without forced silent binary replacement).

#### Scenario: Update checker detects newer semver release for selected channel
- **WHEN** current version is `0.1.0` and `latest.json` advertises `stable = "0.2.0"` and `beta = "0.3.0-beta.1"`
- **THEN** checking on `Stable` SHALL report `UpdateAvailable(0.2.0)`, checking on `Beta` SHALL report `UpdateAvailable(0.3.0-beta.1)`, and checking when `Disabled` SHALL return `Disabled`

#### Scenario: Matching or older manifest version reports UpToDate
- **WHEN** current version is `0.2.0` and `latest.json` advertises `0.2.0` or `0.1.9`
- **THEN** `compare_release` SHALL return `UpToDate`

