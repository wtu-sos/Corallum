# repo-fs-watcher Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Dual-channel active repository filesystem watcher
`simplegit-workspace` SHALL provide a `RepoWatcher` backed by `notify` for the currently active repository using two distinct channels:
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

### Requirement: Focus-aware refresh coalescing and single active watcher budget
`simplegit-ui` SHALL attach at most one active `RepoWatcher` for the focused repository tab in M1 (switching the watcher cleanly when the user switches tabs). While the application window is unfocused, incoming watcher events MUST be coalesced into a pending `RefreshScope` mask and executed once when the window regains focus.

#### Scenario: Watcher events while unfocused coalesce into one refresh on focus
- **WHEN** multiple working tree modifications occur while the SimpleGit window is inactive and the user later refocuses the window
- **THEN** the window SHALL execute a single coalesced refresh covering the accumulated `RefreshScope` upon activation

