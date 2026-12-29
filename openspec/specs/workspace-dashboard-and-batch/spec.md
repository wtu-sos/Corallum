# workspace-dashboard-and-batch Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Workspace health overview Dashboard tab
`corallum-ui` SHALL provide a `Workspace Dashboard` view accessible from `MainShell`'s header/tab bar displaying every repository in the active `Workspace` (or Recent Repositories when no Workspace is active) in one scannable overview:
- Repository name/alias, group, current branch (or detached HEAD indicator), dirty/staged counts, upstream ahead/behind (`⇡`/`⇣`), conflict/in-progress operation state, stash count, and last checked time.
- Explicit **Health Hints** highlighting repositories that have conflicts, are behind upstream, are in detached `HEAD`, or have accumulated stashes (`>= 3`).
- Clicking any repository row/card SHALL open or focus that repository's tab immediately.

#### Scenario: Dashboard aggregates badges and highlights unhealthy repositories
- **WHEN** the active Workspace contains repositories with behind commits, conflicts, detached HEAD, and stashes and the user opens the Dashboard
- **THEN** the Dashboard SHALL display all repositories with accurate badges and surface the corresponding health hints without blocking the UI thread

### Requirement: Bounded-concurrency Batch Fetch All and Pull All with retry report
`corallum-workspace` SHALL provide `batch_fetch_all` and `batch_pull_all(ff_only: bool)` executing `ops::fetch` / `ops::pull` across a list of Workspace repositories with bounded concurrency (default max `4`) and cooperative cancellation (`CancellationToken`). Each call SHALL return a `BatchReport` listing per-repository `BatchRepoResult { repo_path, display_name, ok, duration_ms, error }`. `corallum-ui` SHALL expose `Fetch All` and `Pull All` (with `--ff-only` toggle) inside the Workspace Dashboard, stream progress, display the per-repo success/failure summary, and provide a one-click `Retry Failed` action targeting only failed repositories.

#### Scenario: Batch Fetch All runs across multiple repositories and isolates failures
- **WHEN** `batch_fetch_all` runs on 3 repositories where 2 have valid remotes and 1 has an unreachable remote URL
- **THEN** the 2 valid repositories SHALL succeed, the 1 invalid repository SHALL be recorded as failed with its stderr reason in `BatchReport`, and concurrency SHALL never exceed the configured cap

