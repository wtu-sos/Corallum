## 1. Plugin Host Crate: Manifests, Permissions, CommandRegistry & EventBus (`corallum-plugin`)

- [x] 1.1 Add `crates/corallum-plugin` to Cargo workspace (`Cargo.toml`) with `wasmi` dependency (zero `gpui`, `unsafe_code = "forbid"`), and implement `manifest.rs` (`plugin.toml` parsing, `PluginRuntimeKind::{Process, Wasm}`, `PluginPermission::{ReadRepo, RunGitRead, NotifyUi, WriteRepo}`, `PluginCommandDescriptor`, `PluginEventKind`) plus unit tests for valid and corrupted manifests.
- [x] 1.2 Implement `CommandRegistry`, typed `EventBus` (`RepoOpened`, `CommitCreated`, `BranchCheckedOut`, `RefsChanged`, `OperationFailed`), and `PluginHost` discovery/enable/disable/permission-check orchestration (`crates/corallum-plugin/src/host.rs`) with unit tests.

## 2. Dual Plugin Runtimes: JSON-RPC 2.0 Process & `wasmi` WASM Sandbox (`corallum-plugin`)

- [x] 2.1 Implement JSON-RPC 2.0 stdio external process runtime (`crates/corallum-plugin/src/process_runtime.rs`) with windowless spawning, newline-delimited JSON-RPC (`initialize`/`execute_command`/`on_event`/`shutdown`), configurable timeout (default 10s), subprocess termination, and `Faulted` crash isolation, plus integration tests (valid command, malformed JSON/crash, timeout).
- [x] 2.2 Implement `wasmi` WASM sandbox runtime (`crates/corallum-plugin/src/wasm_runtime.rs`) with Fuel metering (default 1,000,000 units), permission-gated host imports (`host_read_context`, `host_write_result`, `host_log`), and integration tests covering valid WASM execution, permission denial, and infinite-loop Fuel exhaustion.

## 3. Update Checker & Config Extensions (`corallum-workspace`)

- [x] 3.1 Extend `AppConfig` in `corallum-workspace::config` with `disabled_plugins: Vec<String>`, `update_channel: UpdateChannel` (`Stable`/`Beta`/`Disabled`), and `update_feed_url: String` (backward-compatible `#[serde(default)]`).
- [x] 3.2 Add `semver` to `corallum-workspace` and implement `corallum-workspace::update` (`UpdateManifest`, `ReleaseInfo`, `ReleaseAsset`, `compare_release`, local/`file://` + windowless HTTP(S) `fetch_manifest`) with unit/integration tests covering Stable, Beta, Disabled, UpToDate, and malformed feed fallback.

## 4. First-Class Cross-Platform `corallum-platform` & Packaging/CI Assets

- [x] 4.1 Split `corallum-platform` into `windows.rs`, `macos.rs`, `linux.rs`, and `fallback.rs` with platform-specific config/cache paths, reveal commands, terminal discovery, and external Diff/Merge/Editor presets, plus cross-host unit tests verifying macOS and Linux path/command/tool builders.
- [x] 4.2 Create Windows distribution assets: `installer/windows/package-portable.ps1` (producing `.zip`, `SHA256SUMS.txt`, and `latest.json`), `installer/windows/corallum.nsi` (免 UAC 当前用户 NSIS 安装/卸载脚本), `installer/windows/corallum.wxs` (WiX MSI 模板), and `installer/winget/` (Winget manifest 三件套模板).
- [x] 4.3 Create macOS (`installer/macos/bundle.sh`), Linux (`installer/linux/package.sh`), and cross-platform GitHub Actions Release CI (`.github/workflows/release.yml`).

## 5. UI Integration: Plugin Manager, Command Palette Plugins & Update Banner (`corallum-ui`)

- [x] 5.1 Wire `PluginHost` and `UpdateCheckOutcome` into `AppState` & `MainShell` (async startup update check when channel != `Disabled`, dismissible non-intrusive update banner in `MainShell`, and plugin event dispatch on repo open/commit/checkout).
- [x] 5.2 Add Plugin Manager section (list plugins with runtime/permission/status badges, Enable/Disable persisted to `config.toml`, Reload Plugins, Open Plugins Folder) and Update Channel / "Check for Updates" controls to `main_shell/settings_dialog.rs`, updating `i18n.rs` (`zh-CN` / `en-US`).
- [x] 5.3 Add **Plugins** as the 6th category in `main_shell/command_palette.rs` executing active plugin commands on a background thread, recording executions via `CliRunner::record_external` in the Command Log drawer, and surfacing returned notifications.

## 6. Final Verification & Documentation

- [x] 6.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and verify `cargo tree` keeps `corallum-platform`, `corallum-core`, `corallum-workspace`, and `corallum-plugin` free of `gpui` with zero `unsafe` code.
- [x] 6.2 Run `installer/windows/package-portable.ps1` locally to verify ZIP + `SHA256SUMS.txt` + `latest.json` output, perform Windows 11 GUI smoke test (Settings Plugin Manager + Update Checker + Command Palette plugin execution), and record results in `docs/m4-verification-notes.md`.
