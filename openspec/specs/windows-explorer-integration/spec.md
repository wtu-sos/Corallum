# windows-explorer-integration Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Zero-elevation Windows Explorer context-menu integration
`corallum-platform::PlatformServices` SHALL provide:
- `explorer_context_menu_installed() -> bool`
- `install_explorer_context_menu(exe_path: &Path) -> Result<(), PlatformError>`
- `uninstall_explorer_context_menu() -> Result<(), PlatformError>`

On Windows, installation MUST write exclusively under `HKCU\Software\Classes` (zero UAC elevation required) registering:
1. `HKCU\Software\Classes\Directory\shell\Corallum` (`"Open with Corallum"`, command `"<exe>" "%1"`)
2. `HKCU\Software\Classes\Directory\Background\shell\Corallum` (`"Open with Corallum"`, command `"<exe>" "%V"`)

Uninstallation MUST cleanly remove both keys without affecting unrelated registry entries. `corallum-ui` SHALL expose an Install / Uninstall toggle for Windows Explorer integration inside the Settings dialog.

#### Scenario: Installing and uninstalling HKCU Explorer context-menu entries succeeds without elevation
- **WHEN** `install_explorer_context_menu` and `uninstall_explorer_context_menu` are invoked (verified via testable registry-path builder / isolated HKCU test key)
- **THEN** the command values SHALL point to the quoted executable with `"%1"` / `"%V"`, `explorer_context_menu_installed` SHALL reflect the registered state accurately, and uninstall SHALL remove the keys cleanly

