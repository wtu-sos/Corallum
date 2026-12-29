# cross-repo-search Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Parallel cancellable cross-repository code and commit search
`corallum-workspace` SHALL provide a `cross_search` module supporting two parallel search modes across all existing repositories in a `Workspace` with bounded concurrency (default max `4`) and `CancellationToken` support:
1. **Code Search (`cross_repo_grep`)**: invokes `git grep -n -I --no-color` (`CliMode::Read`, `--no-optional-locks`) per repository, returning `RepoGrepMatches { repo_path, display_name, matches: Vec<GrepMatch { file_path, line_number, line_text }>, truncated }` with a per-repository match cap to prevent memory spikes.
2. **Commit Message Search (`cross_repo_commit_search`)**: invokes `corallum-core::search::search_commits` per repository, returning grouped `RepoCommitMatches`.

`corallum-ui` SHALL provide a Cross-Repo Search view (accessible from the Workspace Dashboard / Command Palette) displaying results grouped by repository, where clicking a code match opens that repository tab (and can reveal/inspect the file) and clicking a commit match opens that repository tab and selects that commit.

#### Scenario: Cross-repo grep finds matches across multiple repositories and respects .gitignore
- **WHEN** `cross_repo_grep` searches 3 Workspace repositories for a needle string that exists in Repo A and Repo C (and only inside an ignored file in Repo B)
- **THEN** results SHALL group matching file paths and line numbers under Repo A and Repo C while skipping Repo B's ignored file

#### Scenario: Cross-repo commit search finds matching commits across repositories
- **WHEN** `cross_repo_commit_search` queries for `"fix: auth"` across a multi-repo Workspace
- **THEN** matching commits from each repository SHALL be returned grouped by repository path

