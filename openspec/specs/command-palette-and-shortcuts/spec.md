# command-palette-and-shortcuts Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Global Command Palette with fuzzy search
`corallum-ui` SHALL provide a modal Command Palette triggered by `Ctrl+P` (or `Ctrl+Shift+P` or a header button) and dismissed by `Escape` or backdrop click. It SHALL provide deterministic fuzzy/subsequence ranking across five item categories:
1. **Repositories**: all repositories in the active Workspace plus Recent Repositories (selecting opens/focuses the repo tab).
2. **Workspaces**: all named Workspaces (selecting switches the active Workspace).
3. **Branches**: local and remote branches of the currently active repository (selecting checks out the branch).
4. **Actions**: core workbench commands (Open Repository Manager, Toggle Repositories Panel, Toggle Theme, New Window, Create Workspace, Import/Export `.gitworkspace`, Refresh, Fetch, Pull, Push, Switch to Commit Graph / Working Tree Changes, Open Reflog, Open Settings, Toggle Command Log).
5. **Custom Scripts**: user-configured custom scripts from `config.toml` (selecting executes the script with resolved repository context).

The palette SHALL support keyboard navigation (`ArrowUp`, `ArrowDown`, `Enter`, `Escape`) as well as mouse click selection.

#### Scenario: Fuzzy searching and opening a repository via Command Palette
- **WHEN** the user presses `Ctrl+P`, types a partial fuzzy query matching a repository alias or path, and presses `Enter`
- **THEN** the Command Palette SHALL rank the matching repository at the top, open or focus its tab on `Enter`, and close the modal

#### Scenario: Executing a workbench action or custom script from Command Palette
- **WHEN** the user opens the Command Palette, filters for an action or configured custom script, and presses `Enter`
- **THEN** the corresponding action or script SHALL execute immediately and the Command Palette SHALL dismiss

### Requirement: Keyboard shortcuts for tab and workspace navigation
`corallum-ui` SHALL bind global window keyboard shortcuts in `MainShell`:
- `Ctrl+P` / `Ctrl+Shift+P`: toggle Command Palette;
- `Ctrl+Tab` / `Ctrl+Shift+Tab`: cycle forward/backward through open repository tabs;
- `Alt+1` through `Alt+9`: activate the 1st through 9th open repository tab (ignoring out-of-range indices).

#### Scenario: Switching tabs with Alt+N and Ctrl+Tab
- **WHEN** three repository tabs are open and the user presses `Alt+2` followed by `Ctrl+Tab`
- **THEN** `MainShell` SHALL activate Tab 2 on `Alt+2` and advance to Tab 3 on `Ctrl+Tab` without losing per-tab `RepoView` state

