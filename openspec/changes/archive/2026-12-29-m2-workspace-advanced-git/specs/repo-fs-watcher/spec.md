## RENAMED Requirements
- FROM: `### Requirement: Focus-aware refresh coalescing and single active watcher budget`
- TO: `### Requirement: Focus-aware refresh coalescing and bounded multi-repo watcher pool`

## MODIFIED Requirements

### Requirement: Focus-aware refresh coalescing and bounded multi-repo watcher pool
`corallum-workspace` SHALL provide a `WatcherPool` and `corallum-ui` SHALL use it to maintain dual-channel `RepoWatcher` instances for the currently active repository plus pinned repositories in the active Workspace, strictly capped at a configurable maximum (default `8` concurrent watchers). When the active repository or pinned set changes, `WatcherPool` SHALL reconcile watchers incrementally (keeping unchanged watchers alive and dropping removed ones). While all application windows are unfocused, incoming watcher events MUST be coalesced into per-repository pending `RefreshScope` masks and executed once when a window regains focus.

#### Scenario: WatcherPool enforces max watcher budget and reconciles incrementally
- **WHEN** a Workspace has 1 active repository and 10 pinned repositories and `WatcherPool` is reconciled with a cap of 8
- **THEN** `WatcherPool` SHALL watch the active repository plus the first 7 pinned repositories (total 8), keeping existing watchers uninterrupted when only the active tab switches among already-watched repositories

#### Scenario: Watcher events while unfocused coalesce into one refresh on focus
- **WHEN** multiple working tree modifications occur while the Corallum window is inactive and the user later refocuses the window
- **THEN** the window SHALL execute a single coalesced refresh covering the accumulated `RefreshScope` upon activation
