# background-polling-and-lru Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Staggered background repository polling with mtime pre-check
`corallum-workspace` SHALL provide a `PollingScheduler` that periodically computes `RepoBadgeSummary` (branch, dirty/staged counts, ahead/behind, stash count, conflict flag, and in-progress operation state) for inactive, unpinned Workspace repositories. The scheduler SHALL:
1. Enforce a bounded concurrency limit (default max `2` simultaneous probes).
2. Perform a lightweight filesystem metadata (`mtime`/size) pre-check on `.git/HEAD`, `.git/index`, `.git/packed-refs`, `.git/logs/refs/stash`, and operation-state markers (`MERGE_HEAD`, `REBASE_HEAD`, `rebase-merge`, `rebase-apply`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`) before spawning `git.exe`, skipping `git status` when metadata is unchanged and the full-refresh fallback interval has not elapsed.
3. Run all background `git` commands with `CliMode::Read` (`--no-optional-locks`) so background polling NEVER blocks or races with user or IDE Git write operations.
4. Support clean stop/shutdown when switching Workspaces or closing the application.

#### Scenario: Unchanged metadata skips spawning git status on subsequent polls
- **WHEN** `PollingScheduler` has already probed an inactive repository and neither `.git/HEAD`, `.git/index`, nor operation markers changed within the full-refresh window
- **THEN** the next poll tick SHALL skip executing `git status` and retain the cached `RepoBadgeSummary`

#### Scenario: External modification updates badge summary under bounded concurrency
- **WHEN** 10 inactive repositories are registered in `PollingScheduler` with max concurrency 2 and one repository has an external commit or dirty file
- **THEN** at most 2 probe tasks SHALL run simultaneously, and the modified repository's `RepoBadgeSummary` SHALL update with the new branch/dirty/ahead-behind state

### Requirement: Bounded LRU cache for hot gix repository handles
`corallum-core` SHALL provide a bounded `GixHandleCache` (default capacity `12`) that caches opened `Arc<GixRepo>` handles keyed by normalized repository path. Accessing a cached handle SHALL promote it to most-recently-used; exceeding capacity SHALL evict the least-recently-used handle while transparently reopening on demand if accessed again later.

#### Scenario: Opening more repositories than cache capacity evicts LRU entries
- **WHEN** 15 distinct repositories are accessed through `GixHandleCache` with capacity 12
- **THEN** the cache SHALL retain at most 12 entries, evicting the 3 least-recently-used handles, and subsequently requesting an evicted repository SHALL transparently reopen and re-cache it

