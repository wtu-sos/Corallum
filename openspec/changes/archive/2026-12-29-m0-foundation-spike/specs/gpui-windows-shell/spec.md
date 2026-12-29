## ADDED Requirements

### Requirement: Runnable Windows 11 GPUI and gpui-component desktop shell
`simplegit-app` and `simplegit-ui` SHALL build and launch on Windows 11 using `gpui` (DirectX 11 backend) and `gpui-component`, rendering a resizable desktop window with top tab bar, theme controls, and an interactive smoke-test workspace.

#### Scenario: Launching the application displays the main shell window
- **WHEN** the user starts `simplegit.exe` on Windows 11
- **THEN** a desktop window SHALL open cleanly using the GPUI DX11 renderer without panics or console window popups in GUI mode

### Requirement: Multi-tab and multi-window lifecycle verification
The shell SHALL allow users to open, switch between, and close multiple tabs with preserved per-tab UI state, and spawn/close additional independent GPUI windows without crashing the remaining windows.

#### Scenario: Switching tabs preserves per-tab state
- **WHEN** the user edits input text or opens a repository in Tab A, switches to Tab B, and switches back to Tab A
- **THEN** Tab A SHALL retain its previous input text and loaded repository view state

#### Scenario: Opening and closing a secondary window keeps the primary window responsive
- **WHEN** the user triggers "New Window" from the shell and subsequently closes the secondary window
- **THEN** the secondary window SHALL close cleanly while the primary window remains open and interactive

### Requirement: Theme switching, HiDPI CJK/monospace rendering, and Windows IME verification
The shell SHALL support runtime Light/Dark theme toggling via `gpui-component`, display mixed Chinese, English, and monospace commit SHA text cleanly across Windows HiDPI scaling factors, and include a text input area that accepts Windows Chinese IME composition and commitment.

#### Scenario: Toggling theme updates all shell surfaces immediately
- **WHEN** the user clicks the Light/Dark theme toggle button
- **THEN** all `gpui-component` controls and shell surfaces SHALL immediately repaint with the selected theme palette

#### Scenario: Entering Chinese text via Windows IME commits into input field
- **WHEN** the user activates a Windows Chinese IME in the shell's repository/search input field and commits composed characters
- **THEN** the committed Chinese characters SHALL appear accurately in the input field without dropped or duplicated characters

### Requirement: End-to-end repository read and CLI log display in shell
The shell SHALL allow loading a local Git repository path (via command-line argument or UI path input), execute `GixRepo` to display HEAD/branch info and the first page of commit summaries, and trigger a read-only `CliRunner` command (`git status --porcelain=v2`) whose `CommandRecord` is visible in an inline log view.

#### Scenario: Opening a valid local Git repository populates commits and command log
- **WHEN** the user supplies a valid local Git repository path in the shell and clicks Load (or passes the path as a CLI argument on launch)
- **THEN** the shell SHALL asynchronously load and render the repository's HEAD info, first page of `CommitSummary` rows from `GixRepo`, and the recorded `CommandRecord` (args, duration, exit code) from `CliRunner` without blocking UI interaction

### Requirement: Headless CLI pre-dispatch hook for future Git editor IPC
`simplegit-app` SHALL inspect CLI arguments before initializing GPUI so that invoking `simplegit.exe --git-editor-ipc ...` handles the helper mode directly and exits without creating a GUI window.

#### Scenario: Invoking reserved IPC flag exits without starting GPUI
- **WHEN** `simplegit.exe --git-editor-ipc` is executed from a terminal
- **THEN** the process SHALL bypass GPUI initialization, print a clear stub status message to stderr, and exit immediately with a non-zero exit code indicating M3 IPC is not yet enabled
