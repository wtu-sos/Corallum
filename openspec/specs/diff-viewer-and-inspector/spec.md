# diff-viewer-and-inspector Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Unified diff retrieval, parsing, binary detection, and large-file protection
`simplegit-core` SHALL provide a UI-agnostic diff service (`simplegit-core::diff`) that retrieves and parses unified diffs for unstaged changes, staged changes (`--cached`), untracked files (synthesized added diff), and commit-vs-parent diffs (plus commit changed-file lists with add/delete stats). The parser MUST preserve exact line endings (`\r\n`, `\n`, or missing trailing newline), detect binary files, and guard files exceeding configurable size/line thresholds (default 2 MB or 20,000 lines) by marking `is_truncated: true` unless explicitly overridden.

#### Scenario: Parsing a unified diff preserves hunks, line numbers, and CRLF line endings
- **WHEN** `simplegit-core::diff` parses a unified diff from a file containing CRLF line endings and multiple hunks
- **THEN** the resulting `FileDiff` SHALL contain each `DiffHunk` with accurate old/new line numbers and each `DiffLine` SHALL retain its exact original line-ending metadata

#### Scenario: Binary files and oversized diffs are handled safely without UI freeze
- **WHEN** a diff is requested for a binary file or a text file exceeding the truncation threshold
- **THEN** the service SHALL report `is_binary: true` for binary files and `is_truncated: true` with bounded preview content for oversized files until the caller requests a forced full load

#### Scenario: Commit diff lists all changed files including root commits
- **WHEN** the diff service inspects a regular commit, a merge commit, or a root commit with zero parents
- **THEN** it SHALL return the accurate list of changed files and their unified patches without failing on the root commit case

### Requirement: Commit details and syntax-highlighted Unified/Split diff inspector UI
`simplegit-ui` SHALL provide a right-hand inspector pane displaying selected commit metadata (full message, full SHA, author/committer, parent OIDs, changed file list) and a virtualized Diff Viewer (powered by `gpui-component` `Diff` with `syntect` syntax highlighting) supporting runtime toggle between `Unified` and `Split` (side-by-side) modes, inline word-level change highlights, and clear banners for binary or truncated files (with a "Load Full Diff" action for truncated files).

#### Scenario: Toggling between Unified and Split diff modes updates presentation immediately
- **WHEN** the user views a text file diff in the inspector and toggles between Unified and Side-by-Side (`Split`) mode
- **THEN** the Diff Viewer SHALL re-render the current file in the chosen layout with syntax highlighting and inline word-level highlights preserved

#### Scenario: Selecting a file from a commit or working tree loads its diff asynchronously
- **WHEN** the user selects a changed file in either commit details or working tree status
- **THEN** the Diff Viewer SHALL load the file's diff on a background thread and discard stale responses if the user quickly selects another file before the previous load finishes

