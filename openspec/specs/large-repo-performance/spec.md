# large-repo-performance Specification

## Purpose
Performance and responsiveness guarantees for large Git repositories with thousands of remote branches, empty `.gitmodules`, and frequent UI refreshes.

## Requirements

### Requirement: Empty `.gitmodules` avoids spawning `git submodule`
When refreshing submodules for a repository, the system SHALL parse `.gitmodules` before invoking `git submodule status --recursive`. If `.gitmodules` is missing or defines zero `[submodule "..."]` entries with a `path`, the system SHALL return an empty submodule list immediately without spawning a Git subprocess.

#### Scenario: Repository with empty `.gitmodules`
- **WHEN** `list_submodules` is called on a repository whose `.gitmodules` file exists but contains no `[submodule "..."]` path definitions
- **THEN** the system returns `Ok(Vec::new())` without executing `git submodule status`

#### Scenario: Repository with configured submodules
- **WHEN** `list_submodules` is called on a repository whose `.gitmodules` defines one or more submodules
- **THEN** the system executes `git submodule status --recursive` and returns the parsed `SubmoduleInfo` entries with URLs from `.gitmodules`

### Requirement: Zero-subprocess local readers for remotes, stashes, and unsigned commits
The system SHALL read repository remotes, stash entries, and commit GPG signature presence directly from local Git metadata without spawning `git.exe` during routine refresh and commit selection.

#### Scenario: Reading remotes via `gix`
- **WHEN** `GixRepo::list_remotes` is called on a repository with configured remotes (including distinct `fetch` and `push` URLs)
- **THEN** the system returns sorted `RemoteInfo` entries matching `git remote -v` without spawning a Git subprocess

#### Scenario: Reading stashes from reflog
- **WHEN** `list_stashes_fast` is called on a repository (or linked worktree) with entries in `<common_dir>/logs/refs/stash`
- **THEN** the system returns `StashEntry` items ordered newest-first (`index = 0` for the newest stash) with exact UTF-8 messages, or an empty list when the stash reflog does not exist, without spawning a Git subprocess

#### Scenario: Skipping signature verification subprocess for unsigned commits
- **WHEN** a user selects a commit whose raw Git commit object has no `gpgsig` header
- **THEN** `GixRepo::has_gpg_signature` returns `Ok(false)` and `RepoView::select_commit` skips invoking `git` signature verification

### Requirement: Phased multi-lane repository refresh
`RepoEntity` SHALL execute repository refreshes across independent concurrent lanes (`Graph`, `Status`, and `Meta`) with per-lane `in_flight`, `pending`, and `generation` tracking so the commit graph renders without waiting for slower status or metadata operations.

#### Scenario: Commit graph renders before status and metadata complete
- **WHEN** a repository is opened and `RefreshScope::ALL` is requested
- **THEN** the `Graph` lane (`HEAD` + revwalk), `Status` lane (`status` + operation state), and `Meta` lane (`refs`, `remotes`, `stashes`, `submodules`) run concurrently and each applies its results to `RepoEntity` as soon as it completes

#### Scenario: Branch filter change does not wait on working-tree status
- **WHEN** the user toggles a sidebar branch filter button (`Pin`, `Filter Only`, `Show/Hide`, `Current Branch`, or `All Commits`)
- **THEN** only the `Graph` lane is refreshed (or no Git refresh for `Pin`), and stale in-flight graph snapshots from an earlier generation or filter key are discarded

### Requirement: Fast ref enumeration without unnecessary object peels
`GixRepo::list_refs` SHALL resolve local and remote branch references using direct object IDs (`try_id`) whenever available, falling back to `peel_to_id` only for symbolic references and tags, and SHALL support caching remote branch listings against unchanged `packed-refs` metadata with explicit invalidation.

#### Scenario: Branch enumeration avoids peeling direct refs
- **WHEN** `GixRepo::list_refs` runs on a repository with local branches, remote branches (including symbolic `origin/HEAD`), lightweight tags, and annotated tags
- **THEN** all local and remote branches resolve to their target commit OIDs via direct IDs (with symbolic refs peeled) and annotated tags peel to their target commit OIDs

#### Scenario: Remote branch cache invalidates on ref mutation
- **WHEN** `GixRepo::invalidate_refs_cache` is called or `packed-refs` metadata changes
- **THEN** the subsequent `GixRepo::list_refs` call re-enumerates remote branches and reflects newly added, updated, or deleted refs

### Requirement: Cached and virtualized sidebar branch tree
`RepoView`'s left sidebar SHALL cache its flattened row model (`SidebarRow`) across unrelated repaints and render its body using `v_virtual_list` so large ref counts do not degrade frame times.

#### Scenario: Collapsed remotes skip scanning remote branch entries
- **WHEN** the `Remotes` section or a remote root node is collapsed and the sidebar filter box is empty
- **THEN** sidebar row construction does not iterate, clone, or group that remote's branch entries

#### Scenario: Expanded large remote list renders via virtual list
- **WHEN** a user expands a remote containing thousands of branches
- **THEN** the sidebar renders only the visible viewport slice via `v_virtual_list` while preserving row selection, context menus, and the three Fork-style branch filter buttons (`Pin`, `Filter Only`, `Show/Hide`)
