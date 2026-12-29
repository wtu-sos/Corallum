# lfs-signing-and-stats Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Git LFS inspection, tracking rules, sync, and file locks
`corallum-core` SHALL provide `corallum-core::lfs` wrapping `git lfs` via `CliRunner`:
- `detect_lfs(runner, repo_path) -> LfsStatus { installed, version, tracked_patterns, uses_lfs_in_attributes }`.
- `lfs_track(pattern)` / `lfs_untrack(pattern)` managing `.gitattributes` rules.
- `lfs_pull()`, `lfs_fetch()`, `lfs_prune()`.
- `lfs_locks()`, `lfs_lock(path)`, `lfs_unlock(path, force)`.

`corallum-ui` SHALL expose an LFS panel/dialog in `RepoView` showing installation status (with a clear hint when `.gitattributes` uses `filter=lfs` but `git-lfs` is missing), tracked patterns, sync buttons, and file locks.

#### Scenario: Detecting LFS status and parsing tracked patterns from .gitattributes
- **WHEN** a repository contains `.gitattributes` with `*.psd filter=lfs diff=lfs merge=lfs -text`
- **THEN** `detect_lfs` SHALL report `uses_lfs_in_attributes = true` and list `*.psd` in `tracked_patterns` regardless of whether remote LFS objects exist

### Requirement: GPG and SSH commit signing and signature verification badges
`corallum-core` SHALL provide:
- `commit_with_options(runner, repo_path, message, amend, sign: bool)` passing `-S` when `sign` is true.
- `commit_signature(runner, repo_path, commit_oid) -> CommitSignature { status: SignatureStatus::{Good, Bad, Unknown, Expired, Untrusted, None}, signer, key }` parsed from `git show -s --format=%G?%x1f%GS%x1f%GK <oid>`.

`corallum-ui` SHALL add a "Sign Commit (-S)" toggle in the Working Tree Commit Composer and display a signature status badge (verified / untrusted / bad) in Commit Details whenever a commit carries a signature.

#### Scenario: Parsing commit signature metadata distinguishes signed and unsigned commits
- **WHEN** `commit_signature` inspects an unsigned commit and a commit with simulated `%G?` output (`G`, `B`, `U`, `N`)
- **THEN** the parser SHALL accurately classify `Good`, `Bad`, `Untrusted`, and `None` along with signer and key metadata

### Requirement: Repository Statistics backed by GixRepo
`corallum-core` SHALL provide `corallum-core::stats::compute_repo_stats(gix_repo, max_commits)` traversing commit history directly in-process via `GixRepo` (zero `git.exe` spawns) and computing:
- `total_commits_sampled`
- `contributors`: top contributors sorted by commit count (`name`, `email`, `commits`)
- `commits_by_month`: chronological monthly buckets (`YYYY-MM`, `count`)
- `commits_by_hour`: 24-element hourly activity distribution (`0..24`)

`corallum-ui` SHALL provide a Repository Statistics view in `RepoView` rendering contributor rankings and lightweight custom bar charts for monthly trend and hourly activity.

#### Scenario: Computing repository statistics aggregates contributors, months, and hours
- **WHEN** `compute_repo_stats` runs on a repository with commits from two distinct authors across different timestamps
- **THEN** `contributors` SHALL rank authors by commit count, `commits_by_month` SHALL sum to `total_commits_sampled`, and `commits_by_hour` SHALL sum to `total_commits_sampled`

