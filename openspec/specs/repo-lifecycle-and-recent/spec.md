# repo-lifecycle-and-recent Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Repository open, init, and cancellable clone with progress
`simplegit-core` SHALL provide `init_repo` and `clone_repo` (invoking `git clone --progress` with streaming stderr progress reporting and `CancellationToken` support), and `simplegit-ui` SHALL allow users to open a local repository via native directory picker (`App::prompt_for_paths`) or path input, initialize a new repository, or clone a remote URL while viewing live progress and cancelling if desired.

#### Scenario: Initializing a fresh repository and opening it in a tab
- **WHEN** the user invokes Init on an empty directory
- **THEN** `init_repo` SHALL create a valid Git repository and the UI SHALL open it in a new repository tab with unborn `HEAD` state

#### Scenario: Cloning a repository reports progress and supports cancellation
- **WHEN** the user starts `clone_repo` from a valid repository URL into a new target directory
- **THEN** progress updates SHALL stream to the caller and upon completion the cloned repository SHALL open cleanly; if cancelled via `CancellationToken`, the `git clone` subprocess SHALL terminate promptly

### Requirement: Persistent Recent Repositories manager
`simplegit-workspace` SHALL provide `RecentReposStore` persisted atomically to `<config_dir>/state.json`, recording opened repository paths, pin status, optional alias, last-opened timestamp, and per-repository recent commit message history. It SHALL support fuzzy/substring search, pinning, sorting by most-recently-opened or name, pruning missing paths, and graceful fallback when `state.json` is absent or corrupted.

#### Scenario: Recent repositories persist across restarts and recover from corrupted JSON
- **WHEN** repositories are opened, pinned, and saved to `state.json`
- **THEN** reloading `RecentReposStore` from disk SHALL restore the exact entries, pin order, and commit message history; if `state.json` contains invalid JSON, loading SHALL fall back to an empty store without panicking

#### Scenario: Pruning removes missing repository paths while keeping valid ones
- **WHEN** a recorded recent repository directory has been deleted from disk and the user triggers prune
- **THEN** the deleted path SHALL be removed from `RecentReposStore` while existing repositories remain intact

### Requirement: Shared RepoRegistry, RepoEntity, and scoped incremental refresh
`simplegit-ui` SHALL maintain a global `RepoRegistry` keyed by `PlatformServices::repo_path_key` holding weak handles to `RepoEntity`. Multiple tabs or windows opening the same repository MUST share one `RepoEntity` (sharing cached Git data and serialized writes) while keeping independent `RepoView` UI state, and refreshes MUST accept a `RefreshScope` bitmask (`STATUS`, `REFS`, `GRAPH`, `STASH`) to reload only affected domains and drop out-of-order stale async results via generation numbers.

#### Scenario: Opening the same repository in a second window shares live state
- **WHEN** repository A is open in Window 1 and Window 2 and the user creates a commit in Window 1
- **THEN** the shared `RepoEntity` SHALL refresh `STATUS | REFS | GRAPH` and Window 2 SHALL display the new commit without losing Window 2's independent diff mode or draft input

### Requirement: Platform external reveal and terminal launch
`simplegit-platform::PlatformServices` SHALL provide `reveal_in_file_manager(path)` and `open_in_terminal(dir)` operations. On Windows, `reveal_in_file_manager` MUST open Explorer (selecting the file when given a file path) and `open_in_terminal` MUST detect an installed terminal (`wt.exe` → `pwsh.exe` → `powershell.exe`) and launch it in `dir` visibly.

#### Scenario: Detecting an available Windows terminal executable
- **WHEN** `PlatformServices::detect_terminal` is invoked on Windows 11
- **THEN** it SHALL resolve at least one valid installed terminal executable (preferring Windows Terminal when present, falling back to PowerShell)

