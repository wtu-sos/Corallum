## MODIFIED Requirements

### Requirement: File-level stage, unstage, and discard operations
`corallum-core` SHALL provide file-level `stage_files`, `unstage_files`, `stage_all`, `unstage_all`, and `discard_files` operations serialized through `CliRunner` (`Write` mode), alongside conflict resolution helpers (`checkout_ours`, `checkout_theirs`, `mark_resolved` via `git add`). Unstaging in a repository with an unborn `HEAD` MUST fall back to `git rm --cached`, and discarding untracked files MUST verify the target path lies inside the repository workdir before removal. In `corallum-ui`, conflicted files in the Working Tree Changes panel SHALL expose quick actions to open the configured external Merge tool, accept Ours, accept Theirs, or mark resolved, and non-binary working-tree diffs SHALL link seamlessly to Hunk/Line-level staging controls.

#### Scenario: Staging and unstaging a file updates working tree partitions
- **WHEN** a modified or untracked file is staged via `stage_files` and subsequently unstaged via `unstage_files`
- **THEN** the file SHALL move into `staged` after staging and return to `unstaged` (or `untracked` in an unborn repository) after unstaging

#### Scenario: Discarding tracked modifications restores working tree content
- **WHEN** `discard_files` is called on a modified tracked file
- **THEN** the working tree file SHALL be restored to its index content and disappear from `unstaged`

#### Scenario: Discarding an untracked file refuses paths outside workdir
- **WHEN** `discard_files` is asked to discard a path escaping the repository root (such as `../outside.txt`)
- **THEN** the operation SHALL fail with a validation error without deleting any file outside the repository

#### Scenario: Resolving a conflicted file via Ours, Theirs, or external merge tool clears conflict partition
- **WHEN** a repository has a conflicted file and the user invokes Accept Ours, Accept Theirs, or resolves it via the external merge tool and marks resolved
- **THEN** the file SHALL move out of `conflicted` into `staged` so the in-progress Merge/Rebase/Cherry-pick can continue
