# repo-fs-watcher Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Dual-channel active repository filesystem watcher
`corallum-workspace` SHALL provide a `RepoWatcher` backed by `notify` for the currently active repository using two distinct channels:
1. A Git metadata channel watching the resolved `gitdir` (`HEAD`, `index`, `packed-refs`, `MERGE_HEAD`, `REBASE_HEAD`, `CHERRY_PICK_HEAD`, and recursive `refs/`) with a short debounce (~100ms), ignoring `index.lock`, `objects/`, and `logs/`, emitting `RefreshScope::REFS | GRAPH | STATUS | STASH`.
2. A working tree channel watching `work_dir` with a longer debounce (~500ms) that pre-filters noisy build/artifact directories (`.git/`, `target/`, `node_modules/`, `Binaries/`, `Intermediate/`, `Saved/`, `DerivedDataCache/`, `dist/`, `build/`) before debouncing, emitting `RefreshScope::STATUS`.

#### Scenario: External git commit triggers metadata refresh promptly
- **WHEN** an external `git commit` is executed in the watched repository
- **THEN** `RepoWatcher` SHALL emit a refresh event including `REFS` and `GRAPH` within 500ms while ignoring transient `index.lock` writes

#### Scenario: Noisy build directory writes are ignored
- **WHEN** files are rapidly created or modified inside `<repo>/target/` or `<repo>/node_modules/`
- **THEN** `RepoWatcher` SHALL filter those paths before debouncing and MUST NOT emit spurious `STATUS` refresh storms

#### Scenario: Linked Git worktree resolves its real gitdir for metadata watching
- **WHEN** `RepoWatcher` is started on a linked Git worktree whose `.git` is a gitfile (`gitdir: ...`)
- **THEN** the metadata channel SHALL watch the resolved actual `gitdir` rather than failing on the `.git` file

### Requirement: Focus-aware refresh coalescing and bounded multi-repo watcher pool
`corallum-workspace` SHALL provide a `WatcherPool` and `corallum-ui` SHALL use it to maintain dual-channel `RepoWatcher` instances for the currently active repository plus pinned repositories in the active Workspace, strictly capped at a configurable maximum (default `8` concurrent watchers). When the active repository or pinned set changes, `WatcherPool` SHALL reconcile watchers incrementally (keeping unchanged watchers alive and dropping removed ones). While all application windows are unfocused, incoming watcher events MUST be coalesced into per-repository pending `RefreshScope` masks and executed once when a window regains focus.

#### Scenario: WatcherPool enforces max watcher budget and reconciles incrementally
- **WHEN** a Workspace has 1 active repository and 10 pinned repositories and `WatcherPool` is reconciled with a cap of 8
- **THEN** `WatcherPool` SHALL watch the active repository plus the first 7 pinned repositories (total 8), keeping existing watchers uninterrupted when only the active tab switches among already-watched repositories

#### Scenario: Watcher events while unfocused coalesce into one refresh on focus
- **WHEN** multiple working tree modifications occur while the Corallum window is inactive and the user later refocuses the window
- **THEN** the window SHALL execute a single coalesced refresh covering the accumulated `RefreshScope` upon activation

