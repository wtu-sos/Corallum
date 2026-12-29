# plugin-manager-ui Specification

## Purpose
TBD - created by archiving change m4-plugins-and-distribution. Update Purpose after archive.
## Requirements
### Requirement: Plugin Manager UI, config persistence, and Command Log auditing
`corallum-workspace::ConfigStore` (`config.toml`) SHALL persist `disabled_plugins: Vec<String>` (plugin IDs explicitly disabled by the user). `corallum-ui` SHALL wire `PluginHost` into `AppState` and expose a Plugin Manager section in Settings displaying:
- Each discovered plugin's name, version, runtime badge (`WASM` / `Process`), declared permission chips, and status (`Active` / `Disabled` / `Faulted` with last error).
- Per-plugin Enable / Disable toggle (persisted to `config.toml`).
- `Reload Plugins` button to rescan `<config_dir>/plugins/` at runtime and `Open Plugins Folder` button via `PlatformServices::reveal_in_file_manager`.
- Every plugin command execution SHALL be audited in `CliRunner` (`record_external`) so it appears in the bottom Command Log drawer, and any returned notification message SHALL surface in the active view's notice banner.

#### Scenario: Disabling a plugin persists to config.toml and removes its commands
- **WHEN** the user disables plugin `demo-lint` in Settings and reloads `ConfigStore`
- **THEN** `disabled_plugins` SHALL contain `"demo-lint"`, the plugin status SHALL change to `Disabled`, and its commands SHALL no longer appear in the Command Palette

