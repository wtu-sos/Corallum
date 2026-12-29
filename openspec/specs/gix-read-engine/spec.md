# gix-read-engine Specification

## Purpose
TBD - created by archiving change m0-foundation-spike. Update Purpose after archive.
## Requirements
### Requirement: Repository discovery and thread-safe handle creation
`simplegit-core` SHALL provide a `GixRepo` read engine backed by `gix::ThreadSafeRepository` that discovers and opens standard Git repositories and Git worktrees from either the repository root or any nested subdirectory.

#### Scenario: Opening a standard repository from a subdirectory
- **WHEN** `GixRepo::discover` is given a nested subdirectory inside a valid Git repository
- **THEN** it SHALL resolve the repository workdir root and return an initialized `GixRepo` handle

#### Scenario: Opening a non-repository directory fails cleanly
- **WHEN** `GixRepo::discover` is given a directory that is not inside any Git repository
- **THEN** it SHALL return a typed `RepoError::NotARepository` error

### Requirement: HEAD and reference enumeration
`GixRepo` SHALL enumerate repository references (local branches, remote-tracking branches, tags) and report the current `HEAD` state (attached branch name, detached commit OID, or unborn branch in an empty repository).

#### Scenario: Enumerating branches and tags in a populated repository
- **WHEN** `GixRepo::list_refs` and `GixRepo::head_info` are called on a repository with local branches, tags, and an attached `HEAD`
- **THEN** it SHALL return the current branch name and all created branches and tags with their target commit OIDs

#### Scenario: Handling an empty repository with unborn HEAD
- **WHEN** `GixRepo::head_info` and paginated revwalk are called on a freshly initialized repository with zero commits
- **THEN** `head_info` SHALL report an unborn branch state and revwalk SHALL return an empty commit page without error

### Requirement: Paginated commit revwalk and single-commit inspection
`GixRepo` SHALL support paginated commit history traversal for both `WalkScope::HeadOnly` (starting from `HEAD`) and `WalkScope::AllRefs` (starting from all local branches, remote-tracking branches, and peeled tags, falling back cleanly when empty), returning `CommitSummary` records (full OID, short OID, parent OIDs, author name/email, commit timestamp, first-line summary) and single-commit metadata lookup by OID. Multi-page walks MUST avoid redundant O(N) prefix rescanning across deep pages when traversing from an active walk session or cached OID sequence.

#### Scenario: Paginating commits across multiple pages without duplicates or gaps
- **WHEN** a repository has 25 commits and the caller requests pages of size 10 until exhausted
- **THEN** `GixRepo` SHALL return pages of 10, 10, and 5 commits whose union matches all 25 reachable commits with no duplicates and accurate parent OIDs (including merge commits with 2 parents)

#### Scenario: AllRefs walk includes commits on non-HEAD branches
- **WHEN** a repository has an unmerged branch `feature/unmerged` with commits not reachable from `HEAD` and the caller walks with `WalkScope::AllRefs`
- **THEN** the returned pages SHALL include commits from both `HEAD` and `feature/unmerged` without duplicates

#### Scenario: Single commit inspection returns full message and parent list
- **WHEN** `GixRepo::get_commit` is called with a valid commit OID
- **THEN** it SHALL return the commit's full message body, author, committer, timestamp, and parent OIDs

### Requirement: Reference-to-commit badge index
`GixRepo` SHALL provide a `ref_badge_map` lookup aggregating all references (`HEAD` indicator, local branches, remote-tracking branches, and peeled tags) keyed by target commit OID so the commit graph can render reference badges for any commit row in `O(1)` time.

#### Scenario: Commit pointed to by HEAD, a branch, and a tag aggregates all badges
- **WHEN** `HEAD` is attached to `main` and an annotated tag `v1.0` also points to `main`'s tip commit
- **THEN** `ref_badge_map` for that commit OID SHALL contain the local branch `main` (marked as `HEAD`) and the tag `v1.0`

