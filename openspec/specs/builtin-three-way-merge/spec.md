# builtin-three-way-merge Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Lossless 3-stage Diff3 merge engine with Ghost Lines and intra-line highlights
`corallum-core` SHALL provide a UI-agnostic 3-way merge engine (`corallum-core::merge3`) powered by `similar` that loads Base (`:1:`), Ours (`:2:`), and Theirs (`:3:`) content via `GixRepo` OID lookup (falling back to empty text when a stage is absent, such as `AA` both-added conflicts, or parsing conflict markers if index stages are unavailable). The engine SHALL:
1. Compute `Base -> Ours` and `Base -> Theirs` line diffs and merge intervals into `MergeBlock` variants (`Unchanged`, `AutoOurs`, `AutoTheirs`, `AutoBothEqual`, `Conflict`), automatically resolving overlapping identical edits (`Ours == Theirs`) as `AutoBothEqual` instead of false conflicts.
2. Support optional view-comparison flags `ignore_whitespace` and `ignore_eol` (CRLF vs LF) during diffing while strictly preserving the file's original line ending (`\r\n` vs `\n`) and trailing-newline presence when serializing the final merged output.
3. Project blocks into an aligned row table (`Vec<AlignedRow>`) inserting WinMerge-style `Ghost` placeholder cells whenever one side has fewer lines, so all three panes share a 1:1 row index for synchronized virtual scrolling.
4. Compute token-level intra-line highlight ranges (`Vec<Range<usize>>`) for modified/conflicting line pairs.
5. Support per-conflict-block resolution choices: `Unresolved`, `Ours`, `Theirs`, `BothOursFirst`, `BothTheirsFirst`, and `Custom(String)`.

#### Scenario: Non-overlapping changes and identical overlapping changes auto-merge cleanly
- **WHEN** `Base` has 5 lines, `Ours` edits line 1 and line 3, and `Theirs` edits line 3 identically and line 5 differently
- **THEN** `merge3` SHALL classify line 1 as `AutoOurs`, line 3 as `AutoBothEqual`, line 5 as `AutoTheirs`, report 0 unresolved conflicts, and produce the exact combined text

#### Scenario: Conflicting edits align with Ghost Lines and resolve per block while preserving CRLF
- **WHEN** a CRLF file has a 1-line `Base`, a 3-line `Ours` edit, and a 1-line `Theirs` edit in the same block
- **THEN** `AlignedRow` projection SHALL insert 2 `Ghost` placeholder cells on the `Base` and `Theirs` columns, compute intra-line highlights, and choosing `BothOursFirst` SHALL serialize the final text with `\r\n` line endings intact

#### Scenario: Ignore-EOL comparison suppresses CRLF-vs-LF false conflicts without corrupting output EOL
- **WHEN** `Ours` uses `\r\n` and `Theirs` uses `\n` on otherwise identical text and `ignore_eol` is enabled
- **THEN** `merge3` SHALL report zero conflicts and preserve the repository file's dominant line ending on serialization

### Requirement: Built-in 3-way conflict resolver UI (Layout A) with Location Pane and non-text conflict panels
`corallum-ui` SHALL provide a built-in `MergeConflictView` accessible for any conflicted file in `RepoView`:
1. **Layout A**: Top three synchronized panes (`Ours` | collapsible `Base` | `Theirs`) sharing a virtualized `AlignedRow` list with Ghost Line styling and intra-line highlights, a custom-painted right-hand **Location Pane** overview strip (coloring auto-merged and unresolved-conflict bands with click-to-jump), and a **bottom editable Merged Result** pane.
2. **Conflict controls**: Unresolved conflict counter, Previous/Next unresolved conflict navigation, ignore-whitespace & ignore-EOL toggles, Rebase semantic-inversion banner (explaining Ours/Theirs swap during rebase), per-conflict-block quick buttons (`Ours`, `Theirs`, `Both (Ours first)`, `Both (Theirs first)`), and a `Save & Mark Resolved` action that writes the file and runs `git add -- <path>` (blocking with a warning if unresolved blocks remain).
3. **Non-text conflict panels**:
   - **Modify/Delete (`UD`/`DU`)**: display the modified side's summary/diff and offer `Keep Modified (git add)` vs `Accept Delete (git rm)`.
   - **Binary conflicts**: display Ours/Theirs byte size, OID, and image preview when the file is a supported image format, offering `Keep Ours`, `Keep Theirs`, or `Open External Merge Tool`.
   - **Submodule pointer conflicts**: display Ours and Theirs target commit OIDs/summaries and allow choosing either pointer or opening the submodule.

#### Scenario: Resolving all text conflicts in MergeConflictView saves and stages the file
- **WHEN** the user opens a `UU` conflicted file in `MergeConflictView`, selects resolutions for every `Conflict` block, and clicks `Save & Mark Resolved`
- **THEN** the resolved content SHALL be written to the working tree, `git add -- <path>` SHALL run, and the file SHALL leave the `conflicted` partition

#### Scenario: Modify/Delete conflict displays dedicated two-button resolution panel
- **WHEN** a merge produces a `UD` or `DU` conflict and the user opens it in the built-in resolver
- **THEN** the UI SHALL present `Keep Modified` and `Accept Delete` actions rather than an empty text merge view

