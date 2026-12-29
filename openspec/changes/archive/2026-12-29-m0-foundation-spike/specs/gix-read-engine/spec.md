## ADDED Requirements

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
`GixRepo` SHALL support paginated commit history traversal returning `CommitSummary` records (full OID, short OID, parent OIDs, author name/email, commit timestamp, first-line summary) and single-commit metadata lookup by OID.

#### Scenario: Paginating commits across multiple pages without duplicates or gaps
- **WHEN** a repository has 25 commits and the caller requests pages of size 10 until exhausted
- **THEN** `GixRepo` SHALL return pages of 10, 10, and 5 commits whose union matches all 25 reachable commits with no duplicates and accurate parent OIDs (including merge commits with 2 parents)

#### Scenario: Single commit inspection returns full message and parent list
- **WHEN** `GixRepo::get_commit` is called with a valid commit OID
- **THEN** it SHALL return the commit's full message body, author, committer, timestamp, and parent OIDs
