# history-blame-tree-and-search Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Commit graph advanced search and filtering
`corallum-core` SHALL provide a filtered commit query (`search_commits`) supporting combinations of message keyword (`--grep`), author (`--author`), file/directory path filter, date range (`--since` / `--until`), and scope (`HeadOnly` vs `AllRefs`) executed via `CliRunner` (`Read` mode) with pagination and `CancellationToken`/generation cancellation. `corallum-ui` SHALL render a filter bar above the Commit Graph allowing users to toggle branch scope and enter search/author/path/date filters, feeding results into `GraphLayoutEngine` and discarding stale results when filters change.

#### Scenario: Filtering commit history by keyword, author, and path returns matching commits
- **WHEN** `search_commits` is queried with `grep = "fix"`, `author = "Alice"`, and `path = "src/main.rs"`
- **THEN** only commits matching all specified criteria SHALL be returned in topological/date order without mutating the unfiltered `gix` revwalk cache

#### Scenario: Rapidly changing filter text cancels stale queries
- **WHEN** the user types a new filter query in the Commit Graph filter bar while a previous search is still running
- **THEN** the previous search's result SHALL be discarded via generation check so only the latest filter result renders

### Requirement: Cross-rename File History and drillable Blame
`corallum-core` SHALL provide:
1. `file_history(repo_path, path, limit)` invoking `git log --follow -M --name-status` to return chronological commit entries tracking a file across renames (recording the path at each commit so per-commit diffs load accurately).
2. `file_blame(repo_path, path, rev: Option<&str>)` invoking `git blame --porcelain` to parse per-line commit OID, author, timestamp, summary, original line number, and previous commit/filename (`previous <oid> <path>`).

`corallum-ui` SHALL allow opening File History and Blame for any file (from Commit Inspector, File Tree, or Working Tree), viewing per-commit diffs in File History, and in Blame view clicking a line to jump to that commit in the graph or drilling down into the parent revision (`previous` commit) to trace older authorship.

#### Scenario: File history follows a file across a rename
- **WHEN** a file `old.txt` is modified, renamed to `new.txt`, and modified again, and `file_history` is queried for `new.txt`
- **THEN** the returned history SHALL include commits both before and after the rename with each entry recording the path valid at that commit

#### Scenario: Blame attributes lines to commits and supports drilling to parent revision
- **WHEN** `file_blame` is executed on a multi-commit file
- **THEN** each line SHALL be attributed to its exact commit OID and author, and invoking `file_blame` again with a line's `previous` commit OID SHALL return the older attribution prior to that change

### Requirement: Commit File Tree browser backed by gix
`corallum-core` SHALL provide `list_tree_entries(commit_oid, dir_path)` and `read_blob(commit_oid, file_path, max_bytes)` backed directly by `GixRepo` (`gix` object database, zero `git.exe` spawns) returning sorted directories and files with modes, sizes, binary detection, and truncation flags. `corallum-ui` SHALL provide a File Tree tab inside the Commit Inspector allowing users to browse any commit's repository tree, preview text files (with truncation protection), save a snapshot copy, or open the file in the configured external editor / reveal in Explorer (for current working-tree paths).

#### Scenario: Browsing a historical commit's tree and reading a deleted file blob
- **WHEN** a file existed in commit `C1` and was deleted in `HEAD`, and `list_tree_entries(C1)` + `read_blob(C1, path)` are called
- **THEN** `GixRepo` SHALL list the directory entries of `C1` and return the exact historical blob content without modifying the working tree

