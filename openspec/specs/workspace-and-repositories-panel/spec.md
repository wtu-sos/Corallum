# workspace-and-repositories-panel Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Persistent named Workspace CRUD and grouping
`corallum-workspace` SHALL provide `WorkspaceStore` backed by `<config_dir>/workspaces/<uuid>.json` (atomic temp-file + rename writes) to create, list, rename, recolor, delete, and persist named `Workspace` records. Each `Workspace` SHALL support ordered `RepoGroup`s (create, rename, delete, collapse/expand) and `RepoEntry` items (add, remove, update alias, toggle pin, assign to group, update `remote_url_hint`, reorder). `AppPersistedState` (`state.json`) SHALL persist `active_workspace_id` and `repositories_panel_visible` while remaining backward-compatible with M1 `state.json` files lacking those fields.

#### Scenario: Creating, grouping, and reloading a Workspace persists all metadata
- **WHEN** a `Workspace` with a color accent, two `RepoGroup`s (one collapsed), and three `RepoEntry` items (with alias, pin, and group assignment) is saved via `WorkspaceStore` and reloaded from disk
- **THEN** all fields, group ordering, collapsed flags, and repository entries SHALL round-trip identically

#### Scenario: Corrupted workspace JSON file is skipped without failing store load
- **WHEN** `<config_dir>/workspaces/` contains one valid workspace file and one corrupted JSON file
- **THEN** `WorkspaceStore::load` SHALL load the valid workspace, skip the corrupted file without panicking, and report the skipped path

#### Scenario: Deleting a RepoGroup unassigns member repositories without removing them
- **WHEN** a `RepoGroup` containing two repositories is deleted from a `Workspace`
- **THEN** the group SHALL be removed and both `RepoEntry` items SHALL remain in the workspace with `group_id = None`

### Requirement: Shareable .gitworkspace import and export with relative paths
`corallum-workspace` SHALL provide `export_gitworkspace` and `import_gitworkspace` supporting the versioned `.gitworkspace` JSON format (`schema_version: 1`). Exporting SHALL store repository paths relative to the `.gitworkspace` file's parent directory whenever both paths share the same drive/root (falling back to absolute path across drives), preserving workspace name, color, groups, aliases, pin flags, and `remote_url_hint`. Importing SHALL resolve relative paths against the `.gitworkspace` file's parent directory into normalized local paths, record `source_file`, and report which repository paths do not yet exist locally alongside their `remote_url_hint`.

#### Scenario: Exporting and importing a .gitworkspace file resolves relative paths across machines
- **WHEN** a workspace with repositories under `D:\team\client` and `D:\team\server` is exported to `D:\team\game.gitworkspace` and later imported from `E:\work\game.gitworkspace`
- **THEN** the exported JSON SHALL record `./client` and `./server` (with forward slashes), and importing from `E:\work\game.gitworkspace` SHALL resolve them to `E:\work\client` and `E:\work\server`

#### Scenario: Importing a .gitworkspace flags missing local repositories for clone
- **WHEN** a `.gitworkspace` file references `./missing-sdk` with `remote_url_hint: "https://example.com/sdk.git"` and that directory does not exist on disk
- **THEN** `import_gitworkspace` SHALL still create/update the `Workspace` entry and report `./missing-sdk` as missing with its clone URL hint so the UI can offer one-click Clone

### Requirement: Workspace Repositories panel with grouping, search, and live badges
`corallum-ui` SHALL render a collapsible left Repositories panel inside `MainShell` listing repositories belonging to the active `Workspace` (or Recent Repositories when no Workspace is active). The panel SHALL display:
1. A search/filter input matching repository alias, folder name, or path.
2. Collapsible `RepoGroup` sections plus an ungrouped section, with pinned repositories visually marked and sorted first.
3. Live `RepoBadgeSummary` indicators per repository: current branch name (or short SHA when detached), dirty indicator (`● <count>`), staged count, upstream ahead/behind (`⇡<n>` / `⇣<n>`), conflict or in-progress operation warning badge, and missing-directory indicator.
4. Per-row actions to open/focus the repository in a tab, open it in a new window, toggle pin, or (for missing directories with `remote_url_hint`) trigger one-click Clone directly into the expected path.

#### Scenario: Filtering and selecting a repository in the Repositories panel
- **WHEN** the user types a substring into the Repositories panel search box and clicks a matching repository row
- **THEN** the list SHALL filter in real time and clicking the row SHALL open or focus that repository's tab in `MainShell`

#### Scenario: Missing repository row offers one-click Clone
- **WHEN** a repository entry in the active Workspace points to a non-existent local path and has a `remote_url_hint`
- **THEN** the Repositories panel SHALL show a missing badge and a Clone action that invokes `ops::clone_repo` into that path with progress feedback and refreshes the entry upon completion

