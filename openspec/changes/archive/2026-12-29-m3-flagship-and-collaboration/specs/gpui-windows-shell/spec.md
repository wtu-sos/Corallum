## MODIFIED Requirements

### Requirement: Runnable Windows 11 GPUI and gpui-component desktop shell
`corallum-app` and `corallum-ui` SHALL build and launch on Windows 11 using `gpui` (DirectX 11 backend) and `gpui-component`, rendering a resizable desktop workbench with:
- A top header/tab bar (Workspace switcher, Repositories panel toggle, Workspace Dashboard & Cross-Repo Search entries, Repository Manager entry, Command Palette `Ctrl+P` trigger, Settings/i18n/Explorer-integration entry, open repository tabs, Fetch/Pull/Push/Refresh toolbar, external Reveal/Terminal actions, theme toggle, New Window);
- An optional collapsible left Workspace Repositories panel with live status badges;
- A resizable three-pane `RepoView` (left Branches/Tags/Stashes/Submodules/Remotes sidebar, center Commit Graph with filter bar / Working Tree Changes / Reflog / Statistics / Interactive Rebase / Built-in 3-Way Merge views + in-progress Operation & Bisect banner, right Commit Details with Signature badge / Diff Inspector with Hunk & Line staging / File History / Blame / File Tree views);
- A modal Command Palette overlay and global keyboard shortcuts;
- A collapsible bottom Command Log drawer.

#### Scenario: Launching the application displays the Repository Manager or initial repository workbench
- **WHEN** the user starts `corallum.exe` on Windows 11 without arguments (or with a valid local repository path argument)
- **THEN** the window SHALL open cleanly using the GPUI DX11 renderer showing either the Repository Manager / Recent view (when no repo argument is given and no prior tabs exist) or the three-pane `RepoView` for the requested repository alongside the restored Workspace Repositories panel and configured language/theme, with no console window popups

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
