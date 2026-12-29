## MODIFIED Requirements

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

## ADDED Requirements

### Requirement: Reference-to-commit badge index
`GixRepo` SHALL provide a `ref_badge_map` lookup aggregating all references (`HEAD` indicator, local branches, remote-tracking branches, and peeled tags) keyed by target commit OID so the commit graph can render reference badges for any commit row in `O(1)` time.

#### Scenario: Commit pointed to by HEAD, a branch, and a tag aggregates all badges
- **WHEN** `HEAD` is attached to `main` and an annotated tag `v1.0` also points to `main`'s tip commit
- **THEN** `ref_badge_map` for that commit OID SHALL contain the local branch `main` (marked as `HEAD`) and the tag `v1.0`
