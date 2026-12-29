# visual-interactive-rebase Specification

## Purpose
TBD - created by archiving change m3-flagship-and-collaboration. Update Purpose after archive.
## Requirements
### Requirement: Loopback TCP self-callback IPC and git-rebase-todo parser
`corallum-core` SHALL provide:
1. A zero-`unsafe` local IPC module (`corallum-core::ipc`) using `std::net::TcpListener` bound to `127.0.0.1:0` with a per-session random 256-bit hex authentication token. The server SHALL accept JSON requests `{ token, kind: "sequence" | "commit_msg", file_path }`, reject mismatched tokens immediately, deliver valid requests to the host callback, and reply `OK` or `ABORT`.
2. A `corallum-core::rebase_todo` module that parses and serializes `git-rebase-todo` files preserving comments and supporting `pick`, `reword`, `edit`, `squash`, `fixup`, `drop`, `exec`, and `break` instructions.
3. An `start_interactive_rebase(runner, repo_path, base_oid, rebase_merges, exe_path, ipc_endpoint, token)` helper invoking `git rebase -i [--rebase-merges] <base_oid>` with `GIT_SEQUENCE_EDITOR` and `GIT_EDITOR` set to forward-slash quoted `corallum.exe --git-editor-ipc <endpoint> --token <token> --kind ...`.

#### Scenario: IPC server authenticates helper callback and rejects wrong token
- **WHEN** the IPC server is started with token `T` and a client connects with token `WRONG` followed by a client with token `T`
- **THEN** the `WRONG` connection SHALL be rejected without invoking the editor handler, and the valid `T` connection SHALL deliver its `file_path` and receive the host's `OK` or `ABORT` decision

#### Scenario: Rebase todo parser and serializer round-trip all instructions
- **WHEN** a `git-rebase-todo` containing `pick`, `reword`, `edit`, `squash`, `fixup`, `drop`, `exec`, `break`, and comment lines is parsed, reordered, modified, and serialized
- **THEN** the output SHALL be valid Git todo syntax accepted by `git rebase -i`

### Requirement: Visual Interactive Rebase UI with reword/squash callbacks and conflict handoff
`corallum-ui` SHALL provide an `InteractiveRebaseView` triggered from any ancestor commit in `RepoView`:
1. Displays the parsed todo list with commit short SHA, summary, action selector (`pick` / `reword` / `edit` / `squash` / `fixup` / `drop`), reorder controls (move up/down and drag-or-button reorder), `Insert exec` / `Insert break`, and linked commit Diff preview on selection.
2. Clicking `Start Rebase` writes the edited todo file and replies `OK` over IPC; clicking `Cancel` replies `ABORT` so the helper exits with code `1` and `git rebase -i` aborts cleanly without mutating the repository.
3. When `git.exe` invokes `GIT_EDITOR` (`kind = commit_msg`) during `reword` or `squash`, `corallum-ui` SHALL display a commit-message editor dialog pre-filled with the file content, write back the edited message on save, and reply `OK`.
4. If the rebase pauses on a conflict, `RepoView`'s Operation Banner SHALL take over with `Open Built-in 3-Way Resolver`, `Continue`, `Skip`, and `Abort`.

#### Scenario: Visual interactive rebase reorders, squashes, and rewords commits end-to-end
- **WHEN** a repository has 3 commits above a base, an interactive rebase is driven through the IPC server marking commit 2 as `squash` and commit 3 as `reword`, and both callbacks reply `OK` with updated files
- **THEN** `git rebase -i` SHALL complete with exit code 0, producing the squashed and reworded commit history

#### Scenario: Cancelling interactive rebase leaves repository untouched
- **WHEN** the user cancels `InteractiveRebaseView` (IPC replies `ABORT`)
- **THEN** the helper process SHALL exit non-zero and `HEAD` and the working tree SHALL remain identical to before the rebase started

