## Why

With M0–M3 complete, Corallum covers daily Git workflows, multi-repo Workspaces, built-in 3-way conflict resolution, and visual interactive Rebase. To enable community extensibility (replacing Git Extensions' legacy .NET plugin model) and production-ready cross-platform distribution, M4 delivers a dual-runtime plugin host (JSON-RPC 2.0 external process plugins + pure-Rust `wasmi` WASM sandbox plugins), a non-intrusive update checker, first-class macOS/Linux platform adapters, and Windows/macOS/Linux packaging & Release CI assets. (Hosting platform PR/CI integration and VS Code extension are explicitly deferred.)

## What Changes

- **Dual-Runtime Plugin Host (`corallum-plugin` — new UI-agnostic crate)**:
  - Scan and parse `<config_dir>/plugins/<dir>/plugin.toml` manifests declaring `id`, `name`, `version`, `runtime` (`process` | `wasm`), `entry`, `permissions` (`read_repo`, `run_git_read`, `notify_ui`, `write_repo`), `commands`, and subscribed `events`.
  - Implement `CommandRegistry` (registering plugin commands for Command Palette & menus) and typed `EventBus` (`RepoOpened`, `CommitCreated`, `BranchCheckedOut`, `RefsChanged`, `OperationFailed`).
  - Implement **JSON-RPC 2.0 over stdio** runtime for external process plugins (any language) with per-call timeout (default 10s) and crash isolation (`Faulted` state without affecting the main UI).
  - Implement **`wasmi` pure-Rust WASM sandbox** runtime with Fuel step limits to prevent infinite loops and permission-gated host functions.
- **Plugin Manager UI & Command Palette Integration (`corallum-workspace`, `corallum-ui`)**:
  - Persist `disabled_plugins` in `config.toml`; render a Plugin Manager section/view in Settings displaying discovered plugins, runtime badges, declared permissions, status (`Active`/`Disabled`/`Faulted`), enable/disable toggle, reload button, and reveal plugins directory.
  - Expose enabled plugin commands in the `Ctrl+P` Command Palette (6th category: **Plugins**), log plugin executions in the Command Log drawer, and show returned notifications in the status banner.
- **Non-Intrusive Update Checker (`corallum-workspace`, `corallum-ui`)**:
  - Persist `update_channel` (`stable` | `beta` | `disabled`) and optional `update_feed_url` in `config.toml`.
  - Implement `UpdateChecker` parsing `latest.json` release manifests and comparing versions via `semver`; support startup async check and manual "Check for Updates" in Settings, displaying a non-intrusive banner with Release Notes summary and download link.
- **Cross-Platform Platform Layer & Packaging/Release CI (`corallum-platform`, `installer/`, `.github/workflows/`)**:
  - Split `corallum-platform` into first-class `windows.rs`, `macos.rs`, `linux.rs`, and `fallback.rs` with platform-specific config paths, terminals, file-manager reveal, and external Diff/Merge/Editor tool discovery (all command builders unit-tested).
  - Add Windows packaging assets: Portable ZIP builder (`installer/windows/package-portable.ps1` + `SHA256SUMS.txt`), NSIS user-level installer (`installer/windows/corallum.nsi` with optional desktop shortcut / PATH / HKCU Explorer context menu & clean uninstall), WiX MSI template (`installer/windows/corallum.wxs`), and Winget manifest templates (`installer/winget/`).
  - Add macOS (`.app`/`.dmg` script `installer/macos/bundle.sh`) and Linux (`.desktop`/`.tar.gz` script `installer/linux/package.sh`) packaging scripts plus cross-platform Release CI (`.github/workflows/release.yml`).

## Capabilities

### New Capabilities
- `plugin-host-and-runtimes`: New `corallum-plugin` crate providing `plugin.toml` manifest discovery, `CommandRegistry`, typed `EventBus`, permission enforcement, JSON-RPC 2.0 stdio process runtime, and `wasmi` Fuel-limited WASM sandbox runtime.
- `plugin-manager-ui`: Plugin enable/disable persistence in `config.toml`, Plugin Manager UI in Settings, Command Log auditing, and UI notification dispatch for plugin results.
- `update-checker-and-channels`: `semver`-based `latest.json` update manifest parser & async checker with `stable`/`beta`/`disabled` channels and non-intrusive UI update banner.
- `cross-platform-and-installers`: First-class `macos.rs` / `linux.rs` platform adapters in `corallum-platform`, Windows Portable ZIP / NSIS / MSI / Winget packaging assets, macOS/Linux bundle scripts, and GitHub Actions Release CI workflow.

### Modified Capabilities
- `command-palette-and-shortcuts`: Add **Plugins** as the 6th searchable category in the `Ctrl+P` Command Palette so enabled plugin commands are fuzzy-searchable and executable.
- `gpui-windows-shell`: Integrate the Plugin Manager section, non-intrusive update banner, and update channel controls into `MainShell` / Settings.

## Impact

- **`Cargo.toml`**: Add new workspace member `crates/corallum-plugin`; add `wasmi` (pure Rust, zero `unsafe` in our workspace) and promote `semver = "1"` (already in `Cargo.lock`).
- **`corallum-platform`**: Add `src/macos.rs` and `src/linux.rs` alongside `windows.rs` and `fallback.rs`.
- **`corallum-workspace`**: Extend `AppConfig` (`disabled_plugins`, `update_channel`, `update_feed_url`) and add `update.rs` (`UpdateChecker`, `UpdateManifest`, `UpdateCheckResult`).
- **`corallum-ui`**: Wire `PluginHost` and `UpdateChecker` into `AppState` / `MainShell`, extend `command_palette.rs` and `settings_dialog.rs`, add non-intrusive update banner.
- **`installer/` & `.github/workflows/release.yml`**: Packaging scripts, installer templates, Winget manifests, and cross-platform Release CI.
