# gpui-windows-shell Specification

## Purpose
TBD - created by archiving change m0-foundation-spike. Update Purpose after archive.
## Requirements
### Requirement: Runnable Windows 11 GPUI and gpui-component desktop shell
`corallum-app` and `corallum-ui` SHALL build and launch on Windows 11 using `gpui` (DirectX 11 backend) and `gpui-component`, rendering a resizable desktop workbench with:
- A top header/tab bar (Workspace switcher, Repositories panel toggle, Workspace Dashboard & Cross-Repo Search entries, Repository Manager entry, Command Palette `Ctrl+P` trigger, Settings/i18n/Plugins/Updates/Explorer-integration entry, open repository tabs, Fetch/Pull/Push/Refresh toolbar, external Reveal/Terminal actions, theme toggle, New Window);
- An optional dismissible non-intrusive update-available banner when `UpdateChecker` detects a newer release;
- An optional collapsible left Workspace Repositories panel with live status badges;
- A resizable three-pane `RepoView` (left Branches/Tags/Stashes/Submodules/Remotes sidebar, center Commit Graph with filter bar / Working Tree Changes / Reflog / Statistics / Interactive Rebase / Built-in 3-Way Merge views + in-progress Operation & Bisect banner, right Commit Details with Signature badge / Diff Inspector with Hunk & Line staging / File History / Blame / File Tree views);
- A modal Command Palette overlay and global keyboard shortcuts;
- A collapsible bottom Command Log drawer.

#### Scenario: Launching the application displays the Repository Manager or initial repository workbench
- **WHEN** the user starts `corallum.exe` on Windows 11 without arguments (or with a valid local repository path argument)
- **THEN** the window SHALL open cleanly using the GPUI DX11 renderer showing either the Repository Manager / Recent view (when no repo argument is given and no prior tabs exist) or the three-pane `RepoView` for the requested repository alongside the restored Workspace Repositories panel and configured language/theme, with no console window popups

### Requirement: Multi-tab and multi-window lifecycle verification
The shell SHALL allow users to open, switch between, and close multiple repository tabs with preserved per-tab `RepoView` state (selected commit/file, active mode, diff mode, draft commit message), and spawn/close additional independent GPUI windows without crashing the remaining windows. Multiple tabs or windows displaying the same repository MUST share a single `RepoEntity` via `RepoRegistry`.

#### Scenario: Switching tabs preserves per-tab RepoView state
- **WHEN** the user drafts a commit message or selects a commit in Tab A, switches to Tab B, and switches back to Tab A
- **THEN** Tab A SHALL retain its draft commit message, selected commit/file, and view mode

#### Scenario: Opening and closing a secondary window keeps the primary window responsive
- **WHEN** the user triggers "New Window" (or "Open in New Window" for a repository) and subsequently closes the secondary window
- **THEN** the secondary window SHALL close cleanly while the primary window remains open, interactive, and synchronized with any commits made before closing

### Requirement: Theme switching, HiDPI CJK/monospace rendering, and Windows IME verification
The shell SHALL support runtime Light/Dark theme toggling via `gpui-component`, display mixed Chinese, English, and monospace commit SHA text cleanly across Windows HiDPI scaling factors, and include a text input area that accepts Windows Chinese IME composition and commitment.

#### Scenario: Toggling theme updates all shell surfaces immediately
- **WHEN** the user clicks the Light/Dark theme toggle button
- **THEN** all `gpui-component` controls and shell surfaces SHALL immediately repaint with the selected theme palette

#### Scenario: Entering Chinese text via Windows IME commits into input field
- **WHEN** the user activates a Windows Chinese IME in the shell's repository/search input field and commits composed characters
- **THEN** the committed Chinese characters SHALL appear accurately in the input field without dropped or duplicated characters

### Requirement: End-to-end repository read and CLI log display in shell
The shell SHALL include a collapsible bottom Command Log drawer that subscribes to `CliRunner` and displays executed `CommandRecord` entries (mode badge, full command arguments, exit code, elapsed duration, stdout/stderr preview), supporting one-click copy of the executed command and an error-only filter toggle.

#### Scenario: Executing Git operations populates the collapsible Command Log drawer
- **WHEN** the user loads a repository, stages a file, or triggers Fetch/Pull/Push (whether succeeding or failing)
- **THEN** the bottom Command Log drawer SHALL record each `CommandRecord` in reverse chronological order, allow filtering to failed commands only, and allow copying a command line to the clipboard

### Requirement: Headless CLI pre-dispatch hook for future Git editor IPC
`corallum-app` SHALL inspect CLI arguments before initializing GPUI so that invoking `corallum.exe --git-editor-ipc ...` handles the headless IPC helper mode directly and exits without creating a GUI window:
- When invoked with valid `--git-editor-ipc <endpoint> --token <token> --kind <sequence|commit-msg> <file_path>`, it SHALL connect to the main Corallum process's local loopback IPC server, send the request, wait for `OK` or `ABORT`, and exit with code `0` (on `OK`) or `1` (on `ABORT` / error).
- When invoked with missing or invalid IPC arguments (e.g. bare `corallum.exe --git-editor-ipc`), it SHALL bypass GPUI initialization, print a clear usage/error message to stderr, and exit immediately with a non-zero exit code.

#### Scenario: Invoking --git-editor-ipc with valid endpoint relays file path and exits with host decision
- **WHEN** `corallum.exe --git-editor-ipc 127.0.0.1:<port> --token <token> --kind sequence <todo_file>` is executed against a running IPC server
- **THEN** the process SHALL bypass GPUI initialization, transmit the authenticated request, and exit with code `0` on `OK` or `1` on `ABORT`

#### Scenario: Invoking --git-editor-ipc without required arguments exits non-zero without starting GPUI
- **WHEN** `corallum.exe --git-editor-ipc` is executed with missing arguments
- **THEN** the process SHALL bypass GPUI initialization, print a clear error message to stderr, and exit immediately with a non-zero exit code

