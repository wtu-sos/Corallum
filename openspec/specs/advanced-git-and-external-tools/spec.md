# advanced-git-and-external-tools Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Advanced Git history and branch operations (Merge, Rebase, Cherry-pick, Revert, Reset, Reflog)
`corallum-core` SHALL provide serialized `CliRunner` (`Write` mode) operations for:
1. `merge(branch_or_oid, options)` supporting `--no-ff` and `--squash`.
2. `rebase(onto_ref)` (non-interactive rebase).
3. `cherry_pick(commit_oid)`.
4. `revert(commit_oid, mainline: Option<u32>)` (supporting `-m 1` for merge commits).
5. `reset(target_oid, mode: ResetMode::{Soft, Mixed, Hard})`.
6. `list_reflog(limit)` parsing `git reflog --format=...` into structured `ReflogEntry { selector, oid, short_oid, action, message, timestamp }` items, enabling checkout, branch creation, or reset recovery from any entry.

`corallum-ui` SHALL expose these operations from the Commit Graph / Sidebar context actions and a Reflog view, requiring an explicit destructive confirmation dialog before `Reset --hard`.

#### Scenario: Merge, Cherry-pick, Revert, and Reset execute cleanly on test repositories
- **WHEN** `merge`, `cherry_pick`, `revert`, and `reset` (Soft/Mixed/Hard) are executed sequentially against temporary repositories
- **THEN** `HEAD`, index, and working tree SHALL match Git's exact semantics for each mode

#### Scenario: Reflog lists prior HEAD movements and recovers a reset commit
- **WHEN** a branch is hard-reset back one commit and `list_reflog` is queried
- **THEN** the previous commit OID SHALL appear in the returned `ReflogEntry` list and creating a branch or resetting to that OID SHALL recover the commit

### Requirement: In-progress operation state detection and recovery banner
`corallum-core` SHALL provide `detect_operation_state(git_dir: &Path) -> Option<RepoOperationInfo>` detecting `Merging` (`MERGE_HEAD`), `Rebasing` (`rebase-merge/` or `rebase-apply/` with step `msgnum`/`end` or `next`/`last` when present; standalone `REBASE_HEAD` alone SHALL NOT be treated as an active rebase), `CherryPicking` (`CHERRY_PICK_HEAD`), `Reverting` (`REVERT_HEAD`), and `Bisecting` (`BISECT_LOG`), alongside `continue_operation`, `skip_operation`, and `abort_operation` helpers. `corallum-ui` SHALL display a prominent top operation banner in `RepoView` whenever an in-progress operation is active, showing operation type, step progress (if rebasing), conflict count, and `Continue` / `Skip` / `Abort` buttons.

#### Scenario: Conflicting merge or rebase activates the operation banner and supports Abort/Continue
- **WHEN** a `merge` or `rebase` pauses due to a conflict
- **THEN** `detect_operation_state` SHALL return the corresponding `RepoOperationState`, the UI SHALL display the operation banner with conflict count, and invoking `abort_operation` SHALL cleanly restore the pre-operation state and dismiss the banner

### Requirement: External Diff and Merge tool auto-detection and conflict launch
`corallum-platform` SHALL auto-detect installed Windows Diff/Merge tools (`VS Code`, `Beyond Compare`, `KDiff3`, `WinMerge`, `P4Merge`) and support user-configured custom command templates with `$LOCAL`, `$REMOTE`, `$BASE`, and `$MERGED` placeholders. `corallum-core` and `corallum-ui` SHALL allow launching the configured external Diff tool on any changed file and launching the configured external Merge tool on any conflicted (`Unmerged`) file by materializing `:1:` (Base), `:2:` (Ours), and `:3:` (Theirs) temporary files, awaiting tool exit, checking whether conflict markers remain, and refreshing repository status (offering to mark the file resolved via `git add`).

#### Scenario: Auto-detecting external tools and expanding custom merge command templates
- **WHEN** `PlatformServices::detect_external_tools` runs on Windows or a custom merge template is expanded with `$BASE`, `$LOCAL`, `$REMOTE`, `$MERGED`
- **THEN** installed tools on `PATH` or standard install paths SHALL be discovered accurately and placeholder expansion SHALL preserve paths containing spaces and UTF-8 characters

#### Scenario: Launching external merge tool on a conflicted file detects resolution after exit
- **WHEN** a conflicted file is opened in a configured external merge tool (or mock tool in integration tests) that writes the resolved content to `$MERGED` and exits with code 0
- **THEN** Corallum SHALL clean up temporary stage files, verify conflict markers are gone, and allow/perform `git add` so the file leaves the `conflicted` partition

