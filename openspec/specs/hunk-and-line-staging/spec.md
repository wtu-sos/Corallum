# hunk-and-line-staging Specification

## Purpose
TBD - created by archiving change m2-workspace-advanced-git. Update Purpose after archive.
## Requirements
### Requirement: Pure-Rust Hunk and Line-level unified patch synthesis and execution
`corallum-core` SHALL provide a UI-agnostic partial staging module (`corallum-core::patch`) supporting Hunk-level and arbitrary selected-line (single, contiguous range, or discontinuous set) Stage, Unstage, and Discard operations. The module SHALL:
1. Synthesize minimal valid unified patches with recomputed `@@ -old_start,old_count +new_start,new_count @@` hunk headers:
   - For Stage (`git apply --cached --unidiff-zero --whitespace=nowarn -`): keep selected `+`/`-` lines, drop unselected `+` lines, and convert unselected `-` lines to context (`' '`) lines.
   - For Unstage (`git apply --cached --reverse --unidiff-zero --whitespace=nowarn -`): synthesize the reverse hunk/line selection against the index.
   - For Discard (`git apply --reverse --unidiff-zero --whitespace=nowarn -`): synthesize the reverse hunk/line selection against the working tree.
2. Preserve exact per-line endings (`\r\n` vs `\n`) and `\ No newline at end of file` markers attached to their preceding line.
3. Handle untracked files by running `git add -N -- <path>` (intent-to-add) before applying the staged partial patch, and automatically running `git reset -- <path>` when unstaging removes all staged lines of an intent-to-add file.
4. Reject partial operations cleanly with a descriptive error on binary files, symlinks, or mode-only changes (`100644 -> 100755`).

#### Scenario: Staging a single hunk or subset of lines leaves unselected changes unstaged
- **WHEN** a tracked file has two modified hunks (or multiple added/removed lines in one hunk) and the caller stages only one hunk or a subset of lines
- **THEN** only the selected changes SHALL appear in `git diff --cached` while the remaining changes stay in `git diff` (unstaged)

#### Scenario: Partial staging preserves CRLF and missing trailing newline without corrupt patch
- **WHEN** a file with CRLF line endings and no trailing newline on the final line is partially staged and subsequently partially unstaged
- **THEN** `git apply` SHALL succeed without `corrupt patch` errors and preserve exact CRLF endings and trailing-newline absence

#### Scenario: Partial staging of an untracked file uses intent-to-add and cleans up on full unstage
- **WHEN** the user stages 2 lines of a 5-line untracked file
- **THEN** `corallum-core::patch` SHALL run `git add -N`, stage only those 2 lines in the index while keeping all 5 lines in the working tree, and if all staged lines are later unstaged, restore the file to untracked state

#### Scenario: Binary and mode-only diffs reject line-level staging
- **WHEN** partial staging is requested on a binary file or a mode-only change
- **THEN** the operation SHALL fail with a clear non-text/unsupported error without modifying the index or working tree

### Requirement: Interactive Hunk and Line staging controls in Diff Inspector
`corallum-ui` SHALL expose Hunk-level action buttons (`Stage Hunk` / `Unstage Hunk` / `Discard Hunk`) and line selection (click, Shift-click range, Ctrl-click toggle) with `Stage Selected Lines` / `Unstage Selected Lines` / `Discard Selected Lines` actions whenever viewing a working-tree (unstaged, staged, or untracked) text diff. Discard actions SHALL require confirmation, and binary or mode-only diffs SHALL disable partial controls with an explanatory hint.

#### Scenario: Clicking Stage Hunk in Diff Inspector updates working tree partitions
- **WHEN** the user opens an unstaged text file with two hunks in the Diff Inspector and clicks "Stage Hunk" on the first hunk
- **THEN** the first hunk SHALL move to Staged, the Diff Inspector SHALL refresh to show only the remaining unstaged hunk, and the file SHALL appear in both Staged and Unstaged partitions

