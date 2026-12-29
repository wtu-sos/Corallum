# branches-tags-stashes-remotes Specification

## Purpose
TBD - created by archiving change m1-daily-driver-mvp. Update Purpose after archive.
## Requirements
### Requirement: Branch and tag lifecycle operations
`simplegit-core` SHALL provide `create_branch`, `checkout_branch`, `rename_branch`, `delete_branch` (safe `-d` and explicit force `-D`), `create_tag` (lightweight or annotated), and `delete_tag` operations executed via `CliRunner` (`Write` mode).

#### Scenario: Creating, switching, renaming, and deleting a local branch
- **WHEN** a user creates branch `feature/a` from `HEAD`, checks it out, renames it to `feature/b`, switches back to `main`, and deletes `feature/b`
- **THEN** each operation SHALL succeed through `CliRunner`, `GixRepo::head_info` and `list_refs` SHALL reflect every transition accurately, and deleting an unmerged branch without force SHALL fail cleanly with Git's diagnostic message

#### Scenario: Creating and deleting lightweight and annotated tags
- **WHEN** a user creates an annotated tag `v0.1.0` on a commit and later deletes it
- **THEN** `v0.1.0` SHALL appear in `RefListing::tags` peeled to that commit and disappear after deletion

### Requirement: Basic stash lifecycle operations
`simplegit-core` SHALL provide `list_stashes`, `stash_push` (with optional message and include-untracked flag), `stash_apply`, `stash_pop`, and `stash_drop` operations via `CliRunner`.

#### Scenario: Pushing, listing, and popping a stash restores working changes
- **WHEN** a repository has modified tracked files and the user runs `stash_push` with a message, inspects `list_stashes`, and runs `stash_pop`
- **THEN** the working tree SHALL become clean after push, `list_stashes` SHALL contain the entry with its index and message, and `stash_pop` SHALL restore the modifications and remove the stash entry

### Requirement: Remote fetch, pull, and push synchronization
`simplegit-core` SHALL provide `list_remotes`, `fetch`, `pull`, and `push` (including `--set-upstream` when pushing a branch without an upstream) via `CliRunner` with streaming progress support and preservation of native Git Credential Manager and SSH Agent environment variables.

#### Scenario: Fetching, pulling, and pushing against a local bare remote
- **WHEN** a repository is configured with a local bare `origin` remote and the user pushes a new commit on `main`, creates a commit from a second clone, and runs `fetch` followed by `pull`
- **THEN** `push` SHALL update `origin/main`, `fetch` SHALL advance `refs/remotes/origin/main` without modifying `HEAD`, and `pull` SHALL bring the remote commit into local `main`

#### Scenario: Remote operation failures surface Git diagnostics
- **WHEN** `push` is rejected due to non-fast-forward or missing upstream
- **THEN** `CliRunner` SHALL return the structured stderr diagnostic and `simplegit-ui` SHALL display the failure clearly with access to the full Command Log record

### Requirement: Left repository navigation sidebar
`simplegit-ui` SHALL display a collapsible left repository sidebar grouping Local Branches (highlighting `HEAD`), Remote Branches, Tags, Stashes, and Remotes, with actions for creating/switching/renaming/deleting branches, creating/deleting tags, managing stashes, and triggering Fetch / Pull / Push from the toolbar (requiring explicit confirmation before destructive actions such as force-delete branch, delete tag, or drop stash).

#### Scenario: Switching branches from the sidebar updates HEAD and graph
- **WHEN** the user activates checkout on a local branch in the left sidebar
- **THEN** the repository SHALL switch to that branch and refresh `REFS`, `GRAPH`, and `STATUS` views automatically

