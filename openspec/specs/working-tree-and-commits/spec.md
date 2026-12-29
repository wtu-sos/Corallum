# working-tree-and-commits Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Structured porcelain v2 working tree status parsing
`corallum-core` SHALL execute `git status --porcelain=v2 -z -uall --branch` via `CliRunner` (`Read` mode) and parse the output into a `WorkingTreeStatus` structure containing current branch/upstream/ahead/behind metadata and partitioned lists of `staged`, `unstaged`, `untracked`, and `conflicted` entries, preserving UTF-8 paths and rename old/new paths verbatim. For unmerged (`u`) entries, `StatusEntry` SHALL also record the 3-stage object IDs (`stage1_oid` Base, `stage2_oid` Ours, `stage3_oid` Theirs) so the built-in 3-way conflict resolver can read blobs directly via `GixRepo`.

#### Scenario: File with both staged and unstaged changes appears in both partitions
- **WHEN** a tracked file is modified, staged, and modified again in the working tree (`MM` in porcelain v2)
- **THEN** `WorkingTreeStatus` SHALL list the file in both `staged` and `unstaged` with accurate status codes

#### Scenario: Renamed and Chinese-named files are parsed without corruption
- **WHEN** a repository contains a staged rename and an untracked file with Chinese characters and spaces in its name
- **THEN** `WorkingTreeStatus` SHALL record both `old_path` and `path` for the rename and preserve the exact UTF-8 untracked filename

#### Scenario: Unmerged entries record 3-stage Base/Ours/Theirs OIDs
- **WHEN** `WorkingTreeStatus::parse` parses a porcelain v2 `u UU ... <h1> <h2> <h3> <path>` record (or `AA` / `UD` / `DU` with zero OIDs for missing stages)
- **THEN** `StatusEntry` SHALL populate `stage1_oid`, `stage2_oid`, and `stage3_oid` (treating all-zero OIDs as `None`)

### Requirement: File-level stage, unstage, and discard operations
`corallum-core` SHALL provide file-level `stage_files`, `unstage_files`, `stage_all`, `unstage_all`, and `discard_files` operations serialized through `CliRunner` (`Write` mode), alongside conflict resolution helpers (`checkout_ours`, `checkout_theirs`, `mark_resolved` via `git add`, `accept_delete` via `git rm`). Unstaging in a repository with an unborn `HEAD` MUST fall back to `git rm --cached`, and discarding untracked files MUST verify the target path lies inside the repository workdir before removal. In `corallum-ui`, conflicted files in the Working Tree Changes panel SHALL expose quick actions to open the **Built-in 3-Way Resolver**, open the configured external Merge tool, accept Ours, accept Theirs, or mark resolved, and non-binary working-tree diffs SHALL link seamlessly to Hunk/Line-level staging controls.

#### Scenario: Staging and unstaging a file updates working tree partitions
- **WHEN** a modified or untracked file is staged via `stage_files` and subsequently unstaged via `unstage_files`
- **THEN** the file SHALL move into `staged` after staging and return to `unstaged` (or `untracked` in an unborn repository) after unstaging

#### Scenario: Discarding tracked modifications restores working tree content
- **WHEN** `discard_files` is called on a modified tracked file
- **THEN** the working tree file SHALL be restored to its index content and disappear from `unstaged`

#### Scenario: Discarding an untracked file refuses paths outside workdir
- **WHEN** `discard_files` is asked to discard a path escaping the repository root (such as `../outside.txt`)
- **THEN** the operation SHALL fail with a validation error without deleting any file outside the repository

#### Scenario: Resolving a conflicted file via built-in resolver, Ours, Theirs, or external merge tool clears conflict partition
- **WHEN** a repository has a conflicted file and the user resolves it via the built-in 3-way resolver, Accept Ours, Accept Theirs, or external merge tool + mark resolved
- **THEN** the file SHALL move out of `conflicted` into `staged` so the in-progress Merge/Rebase/Cherry-pick can continue

### Requirement: Commit and amend with message history
`corallum-core` SHALL provide `commit` and `commit_amend` (plus optional GPG/SSH signing `-S`) operations that pass commit messages via stdin (`git commit [-S] -F -` / `git commit --amend [-S] -F -`) to preserve multi-line UTF-8 text and special characters safely on Windows, and `corallum-ui` SHALL provide a working tree changes panel with Staged/Unstaged/Untracked lists, file-level action buttons (with confirmation before discard), Commit/Amend toggle (pre-filling HEAD message on Amend), GPG/SSH sign toggle, and a recent commit message history picker. When enabled pre-commit hooks are configured in `config.toml`, invoking Commit or Amend SHALL run those hooks in parallel first:
- If no enabled hooks are configured, commit SHALL proceed immediately with no extra dialog.
- If all enabled hooks pass, commit SHALL proceed immediately with **no confirmation dialog**.
- If any hook fails, times out, or is interrupted, commit SHALL be blocked and a **Pre-Commit Hook Failure Notification Dialog** SHALL display the failed hook name, exit code/reason, stdout/stderr summary, and status of all hooks, offering `返回编辑`, `重新检查`, and `跳过 Hook 本次直接提交` (the skip escape hatch logs an audit entry in the Command Log and proceeds directly to commit).
- While hooks run, the UI SHALL display live progress and a `取消` button to abort execution immediately.

#### Scenario: Creating a multi-line UTF-8 commit succeeds and clears staged changes
- **WHEN** the user stages one or more files, enters a multi-line Chinese/English commit message, and invokes Commit (with no failing hooks)
- **THEN** a new commit with that exact message SHALL become `HEAD`, the staged list SHALL become empty, the commit graph SHALL refresh, and the message SHALL be saved to recent commit message history

#### Scenario: Amending rewrites the HEAD commit message and content
- **WHEN** the user enables Amend in a repository with at least one commit, edits the pre-filled HEAD message or stages additional changes, and invokes Commit (passing any enabled hooks with `CORALLUM_AMEND=1`)
- **THEN** `HEAD` SHALL be replaced by the amended commit while keeping its parent unchanged

#### Scenario: Failing pre-commit hook blocks commit and allows retry or one-time skip
- **WHEN** a configured pre-commit hook exits non-zero during Commit or Amend
- **THEN** Corallum SHALL NOT create the commit, SHALL open the failure notification dialog showing the failure reason and output, and clicking `跳过 Hook 本次直接提交` SHALL log the skip event in the Command Log and execute the commit

