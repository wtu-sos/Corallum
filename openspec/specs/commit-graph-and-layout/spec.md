# commit-graph-and-layout Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Incremental commit graph lane layout engine
`simplegit-core` SHALL provide a UI-agnostic `GraphLayoutEngine` that incrementally assigns lane columns, semantic color indices, and connecting edges (pass-through, branch-out, merge-in, and octopus merge with 3+ parents) for incoming `CommitSummary` batches, producing `GraphRow` snapshots accessible in `O(1)` by row index.

#### Scenario: Linear and branched merge history produces valid lane topology
- **WHEN** `GraphLayoutEngine::push_batch` processes a topological commit batch containing a feature branch split and a 2-parent merge commit
- **THEN** the merge commit SHALL emit outgoing edges to both its first parent and second parent, active lanes SHALL converge back when the branch ancestor is reached, and every row SHALL record its `node_col`, `node_color`, and `max_col`

#### Scenario: Octopus merge with three parents assigns distinct parent edges
- **WHEN** `GraphLayoutEngine::push_batch` processes a commit with 3 parent OIDs
- **THEN** the resulting `GraphRow` SHALL contain edges connecting `node_col` to all 3 parent lanes without dropping any parent or panicking

#### Scenario: Incremental pagination continues seamlessly across batches
- **WHEN** a commit history is fed into `GraphLayoutEngine` in two consecutive batches of 10 commits
- **THEN** the produced `GraphRow` sequence SHALL be identical to feeding all 20 commits in a single batch

### Requirement: Virtualized custom-painted GPUI commit graph view
`simplegit-ui` SHALL render the commit history using a virtualized list paired with a custom GPUI lane canvas (`CommitGraphCanvas`) showing lane curves/lines, commit nodes (distinguishing ordinary commits, merge commits, and `HEAD`), reference badges (`HEAD`, local branches, remote branches, tags), short SHA, summary, author, and timestamp.

#### Scenario: Selecting a commit row updates the inspector pane
- **WHEN** the user clicks a commit row in the commit graph
- **THEN** that commit SHALL become selected in the active `RepoView` and asynchronously load its full details and changed files into the inspector pane

#### Scenario: Dirty working tree displays a synthetic top row
- **WHEN** the active repository has staged, unstaged, or untracked changes
- **THEN** the commit graph SHALL display a synthetic Working Tree row at the top showing pending change counts, and clicking it SHALL focus the working tree changes view

#### Scenario: Scrolling near the bottom loads the next commit page
- **WHEN** the user scrolls within a threshold of the bottom of a paginated commit graph that has more commits available
- **THEN** the view SHALL asynchronously fetch the next batch of commits and append their `GraphRow` entries without resetting scroll position

