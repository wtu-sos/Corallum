# cross-platform-and-installers Specification

## Purpose
TBD - created by archiving change m4-plugins-and-distribution. Update Purpose after archive.
## Requirements
### Requirement: First-class macOS and Linux platform adapters in corallum-platform
`corallum-platform` SHALL split non-Windows support into dedicated `macos.rs` and `linux.rs` modules (retaining `fallback.rs` for other targets) implementing `PlatformServices`:
- **macOS (`macos.rs`)**: config under `~/Library/Application Support/Corallum`, cache under `~/Library/Caches/Corallum`, reveal via `open -R`, terminal discovery preferring `iTerm` / `Ghostty` / `WezTerm` / `Terminal.app`, external Diff/Merge discovery covering `VS Code`, `Beyond Compare`, `Kaleidoscope`, `P4Merge`, and `KDiff3`.
- **Linux (`linux.rs`)**: XDG config (`$XDG_CONFIG_HOME/corallum`) and cache (`$XDG_CACHE_HOME/corallum`), reveal via `xdg-open`, terminal discovery covering `$TERMINAL`, `alacritty`, `kitty`, `wezterm`, `gnome-terminal`, `konsole`, `x-terminal-emulator`, `xterm`, external Diff/Merge discovery covering `VS Code`, `Meld`, `KDiff3`, and `Beyond Compare`.
- Pure command/path builder helpers for Windows, macOS, and Linux MUST be unit-tested on every host OS.

#### Scenario: Platform command and path builders produce accurate macOS and Linux invocations
- **WHEN** unit tests invoke the macOS and Linux path/terminal/tool-preset builders
- **THEN** they SHALL produce exact expected config paths, argument vectors, and tool preset templates without requiring the target OS at test time

### Requirement: Windows installers (Portable ZIP, NSIS, MSI, Winget), macOS/Linux bundle scripts, and Release CI
The repository SHALL provide reproducible packaging and release distribution assets:
1. **Windows**:
   - `installer/windows/package-portable.ps1`: packages `corallum.exe`, `LICENSE`, and `README.md` into `dist/corallum-<version>-x86_64-windows-portable.zip` and generates `SHA256SUMS.txt` and `latest.json`.
   - `installer/windows/corallum.nsi`: NSIS current-user installer (`%LOCALAPPDATA%\Programs\Corallum`, no UAC required) with optional desktop shortcut, PATH registration, HKCU Explorer context-menu registration, and clean uninstaller.
   - `installer/windows/corallum.wxs`: WiX MSI template for enterprise/silent (`msiexec /qn`) deployment.
   - `installer/winget/`: Winget manifest templates (`version`, `installer`, `defaultLocale`).
2. **macOS & Linux**:
   - `installer/macos/bundle.sh`: builds `Corallum.app` bundle (`Info.plist`) and `.dmg` image.
   - `installer/linux/package.sh`: builds `.desktop` entry and `.tar.gz` / AppDir layout.
3. **Release CI**:
   - `.github/workflows/release.yml`: tagged release workflow building `windows-latest`, `macos-latest`, and `ubuntu-latest` artifacts with checksums and `latest.json`.

#### Scenario: Running Windows portable packaging script produces valid ZIP and SHA256SUMS
- **WHEN** `installer/windows/package-portable.ps1` is executed against a built `corallum.exe`
- **THEN** it SHALL output a non-empty `.zip` containing `corallum.exe`, `LICENSE`, and `README.md`, alongside a matching `SHA256SUMS.txt` and valid `latest.json`

