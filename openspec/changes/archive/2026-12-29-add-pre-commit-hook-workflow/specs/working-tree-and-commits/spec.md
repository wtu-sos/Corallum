## MODIFIED Requirements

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
