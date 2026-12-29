## Context

Corallum has completed and archived M0–M3 (`corallum-platform`, `corallum-core`, `corallum-workspace`, `corallum-ui`, `corallum-app`; 24 main specs; `unsafe_code = "forbid"` enforced workspace-wide; zero `gpui` deps in non-UI crates).

M4 (`m4-plugins-and-distribution`) adds the two Post-1.0 pillars requested by the user:
1. **Dual-Runtime Plugin Ecosystem** (`corallum-plugin`): JSON-RPC 2.0 external process plugins + pure-Rust `wasmi` WASM sandbox plugins, backed by `CommandRegistry`, typed `EventBus`, declarative `plugin.toml` permissions, and Settings / Command Palette integration.
2. **Packaging, Non-Intrusive Update Checker & Cross-Platform Distribution**: `semver` `latest.json` update checker, first-class `macos.rs` / `linux.rs` adapters in `corallum-platform`, Windows Portable ZIP / NSIS / MSI / Winget assets, macOS/Linux bundle scripts, and GitHub Actions Release CI.

Hosting platform PR/CI integration and VS Code extension are intentionally out of scope for this change.

## Goals / Non-Goals

**Goals:**
- Keep plugin host logic strictly UI-agnostic in a dedicated crate `crates/corallum-plugin` (zero `gpui`, zero `unsafe` in our code).
- Support both external process plugins (any language over JSON-RPC 2.0 stdio with timeout & crash isolation) and single-file WASM sandbox plugins (`wasmi` with Fuel step metering).
- Provide a non-intrusive `semver` update checker supporting `stable` / `beta` / `disabled` channels and local/offline `file://` or HTTP(S) `latest.json` feeds.
- Elevate macOS and Linux in `corallum-platform` to dedicated tested modules and ship reproducible Windows/macOS/Linux installer/bundle assets and Release CI.

**Non-Goals:**
- GitHub / GitLab / Gerrit PR/CI badges or API integration.
- VS Code companion extension.
- Automatic silent binary self-replacement / code-signing certificate provisioning (handled by release operator / CI secrets).

## Decisions

### 1. Dedicated `corallum-plugin` Crate & Dependency Graph
- **Decision**: Add `crates/corallum-plugin` depending on `corallum-core`, `corallum-platform`, `serde`, `serde_json`, `toml`, `thiserror`, and `wasmi`. `corallum-ui` depends on `corallum-plugin`; `corallum-core` and `corallum-workspace` stay free of plugin runtime dependencies.
- **Rationale**: Keeps `corallum-core` lean and fast to test while letting `corallum-plugin` reuse `CliRunner` (`Read` mode for `run_git_read` permission) and `PlatformServices` (`configure_background_command` for windowless process plugins on Windows).

### 2. Pure-Rust `wasmi` vs `wasmtime` for WASM Sandbox
- **Decision**: Use **`wasmi`** (pure Rust WebAssembly interpreter) with `Config::consume_fuel(true)` and a default per-call budget of `1_000_000` fuel units.
- **ABI**: Minimal, language-agnostic linear-memory ABI so plugins can be written in Rust, C, Zig, AssemblyScript, or raw WAT:
  - Exports: `memory`, `corallum_execute() -> i32` (returns `0` on success, non-zero on error).
  - Host imports (`"corallum"` module):
    - `host_read_context(ptr: i32, max_len: i32) -> i32` (copies UTF-8 JSON context into guest memory; requires `ReadRepo` permission).
    - `host_write_result(ptr: i32, len: i32) -> i32` (reads UTF-8 JSON result `{ "notify": "...", "output": "..." }` from guest memory; `notify` requires `NotifyUi` permission).
    - `host_log(ptr: i32, len: i32)` (appends diagnostic line to plugin execution log).
- **Rationale**: `wasmi` compiles in seconds, adds minimal binary size, avoids Cranelift JIT complexity, supports deterministic Fuel termination for infinite loops, and works identically on Windows/macOS/Linux.

### 3. JSON-RPC 2.0 External Process Runtime
- **Decision**: Spawn `<plugin_dir>/<entry>` per request (or short-lived worker) with `stdin`/`stdout` piped and `PlatformServices::configure_background_command` (`CREATE_NO_WINDOW` on Windows). Send one newline-delimited JSON-RPC 2.0 request:
  ```json
  {"jsonrpc":"2.0","id":1,"method":"execute_command","params":{"command_id":"...","context":{...}}}
  ```
  Wait with a background reader thread + timeout (`DEFAULT_PLUGIN_TIMEOUT = 10s`). On timeout or non-zero exit / invalid JSON, terminate the process tree and transition the plugin to `PluginStatus::Faulted(reason)`.
- **Rationale**: Stateless-per-call JSON-RPC over stdio is trivial to implement in Python, Node.js, PowerShell, Rust, or Go, eliminates zombie background daemons, and makes crash/timeout isolation 100% deterministic.

### 4. Update Checker Feed Fetching (`corallum-workspace::update`)
- **Decision**: Implement `UpdateManifest` (`schema_version`, `stable`, `beta`) and `compare_release` using `semver = "1"` (already in `Cargo.lock`). For fetching the feed without adding heavy TLS stacks to `corallum-workspace`:
  - Support local file paths and `file://` URLs directly via `std::fs::read_to_string` (ideal for tests and air-gapped enterprise networks).
  - For `http://` / `https://` URLs, use a tiny `std` / `curl` (built into Windows 10/11, macOS, and Linux, invoked windowlessly via `PlatformServices::configure_background_command` with `--max-time 8 --silent --show-error --fail`) — zero extra TLS/async runtime crates in `corallum-workspace`!
- **Rationale**: Keeps `corallum-workspace` free of Tokio/OpenSSL/rustls compile overhead while supporting corporate proxies and HTTPS natively on all three OSes.

### 5. Cross-Platform `corallum-platform` Split & Installer Assets
- **Decision**:
  - Add `src/macos.rs` and `src/linux.rs` in `corallum-platform`, exposing pure `pub(crate)` / unit-tested command and path builders (`macos_config_dir`, `linux_config_dir`, `macos_terminal_command`, `linux_terminal_command`, `macos_tool_presets`, `linux_tool_presets`) so they are verified on Windows CI/dev machines as well as on macOS/Linux runners.
  - Keep all installer/packaging files under `installer/{windows,macos,linux,winget}/` and release automation in `.github/workflows/release.yml`.
  - Verify `installer/windows/package-portable.ps1` end-to-end locally against the built `corallum.exe`.

## Risks / Trade-offs

- **WAT/WASM test fixtures without requiring `wasm32-unknown-unknown` target installed**: In `corallum-plugin` unit/integration tests, construct valid minimal `.wasm` binaries using raw WebAssembly bytecode constants (or `wat` dev-dependency) so `cargo test --workspace` passes out-of-the-box without requiring `rustup target add wasm32-unknown-unknown`.
- **NSIS / WiX / DMG tools not installed on dev machine**: Validate `corallum.nsi`, `corallum.wxs`, Winget YAML, `bundle.sh`, `package.sh`, and `release.yml` syntax/structure carefully, and execute `package-portable.ps1` end-to-end locally on Windows 11.
- **Process plugin security**: Plugins run with user privileges when enabled; clearly display declared permissions in Settings and persist `disabled_plugins` so users stay in full control.
