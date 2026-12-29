## Context

Corallum has completed M0–M2 across its 5-crate Cargo workspace (`corallum-platform`, `corallum-core`, `corallum-workspace`, `corallum-ui`, `corallum-app`, 112 passing tests, zero `gpui` deps in the 3 core/workspace crates, `unsafe_code = "forbid"` enforced workspace-wide).

M3 delivers Corallum's flagship differentiators and multi-repo collaboration tier in one unified change (`m3-flagship-and-collaboration`):
1. **Built-in 3-Way Conflict Resolver** (Layout A: top 3 panes + Location Pane + bottom editable result, incorporating WinMerge-inspired Ghost Lines, false-conflict elimination, intra-line word highlights, ignore-whitespace/EOL modes, and non-text conflict panels).
2. **Visual Interactive Rebase** (zero-`unsafe` local loopback TCP + random token IPC activating `--git-editor-ipc`, `git-rebase-todo` parser/serializer, `InteractiveRebaseView`, `reword`/`squash` callbacks).
3. **Workspace Dashboard, Batch Fetch/Pull All & Cross-Repo Search** (`git grep` + commit search).
4. **Long-Tail Git Extensions Parity**: Bisect wizard banner, built-in Git Flow, Git LFS, GPG/SSH signing & verification badges, `GixRepo` Repository Statistics, and zero-elevation HKCU Windows Explorer context-menu integration.

## Goals / Non-Goals

**Goals:**
- Resolve multi-file text and non-text (`UD`/`DU`, Binary, Submodule) conflicts completely inside Corallum without requiring external tools.
- Execute complex interactive rebases (reorder + squash + fixup + reword + edit + exec/break + mid-rebase conflict recovery) visually without ever spawning a console window or shell script.
- Monitor and synchronize 20+ repository Workspaces smoothly via Dashboard health overview, bounded-concurrency Batch Fetch/Pull All (with retry), and parallel Cross-Repo Search.
- Maintain `unsafe_code = "forbid"` and zero `gpui` dependencies in `corallum-platform`, `corallum-core`, and `corallum-workspace`.

**Non-Goals:**
- Plugin host (WASM / JSON-RPC), GitHub/GitLab PR/CI integration, VS Code extension, and MSI/NSIS/Winget installers (deferred to M4).

## Decisions

### 1. Built-in 3-Way Merge Engine (`corallum-core::merge3`) using `similar`
- **Decision**: Promote `similar = "2"` (already locked in `Cargo.lock` as `2.7.0`) into `corallum-core` to power both line-level Diff3 interval merging (`Base -> Ours`, `Base -> Theirs`) and token-level intra-line word highlights.
- **Data source**: Extend `StatusEntry` in `corallum-core::status` to store `stage1_oid`, `stage2_oid`, `stage3_oid` from porcelain v2 `u` records (`h1`, `h2`, `h3`, treating all-zero OIDs as `None`), and add `GixRepo::read_oid_blob(&self, hex_oid: &str, max_bytes)` to read all 3 stages directly from Git's object database in-process.
- **WinMerge-inspired alignment & EOL semantics**:
  - Normalize line views according to `MergeCompareOptions { ignore_whitespace, ignore_eol }` **only during diff comparison**, while keeping raw line text and original line endings (`\r\n` vs `\n` and trailing-newline flag) for final output serialization.
  - Overlapping edits where `Ours == Theirs` (under current compare options) auto-resolve as `MergeBlock::AutoBothEqual`.
  - Project `Vec<MergeBlock>` into `Vec<AlignedRow>` where each row holds `(ours: AlignedCell, base: AlignedCell, theirs: AlignedCell, block_idx, is_conflict)` and shorter sides emit `AlignedCell::Ghost`. All three top panes render from the same `v_virtual_list` row range for guaranteed 1:1 synchronized scrolling.
  - Render a 16px custom-painted GPUI `canvas` **Location Pane** mapping every `MergeBlock` to proportional vertical bands (auto-merged vs unresolved conflict) with click-to-jump.
- **UI Layout**: **Layout A** — top 3 synchronized panes (`Ours` | collapsible `Base` | `Theirs`) + Location Pane + bottom editable Merged Result (`TextareaState` synced with block resolutions and editable directly for manual tweaks). During `RepoOperationState::Rebasing`, show an explicit banner clarifying Git's Ours/Theirs semantic inversion.
- **Rationale**: Reusing `similar` avoids adding another diff crate while keeping zero `unsafe`; reading stage blobs via `GixRepo` eliminates 3 subprocesses per conflicted file.

### 2. Self-Callback IPC (`corallum-core::ipc`) via Loopback TCP + Random Token
- **Decision**: Implement `IpcServer` / `ipc_client_send` in `corallum-core::ipc` using standard-library `std::net::TcpListener::bind("127.0.0.1:0")` + a 256-bit random hex token (generated via `uuid::Uuid::new_v4()` pairs — zero new crates, zero `unsafe`). Protocol is newline-delimited JSON:
  - Client → Server: `{"token":"...","kind":"sequence"|"commit_msg","file_path":"..."}\n`
  - Server → Client: `{"decision":"ok"}\n` or `{"decision":"abort"}\n`
- **Invocation**: `start_interactive_rebase` launches `git rebase -i [--rebase-merges] <base>` via `CliRunner` with `GIT_SEQUENCE_EDITOR` and `GIT_EDITOR` pointing to forward-slash quoted `"C:/.../corallum.exe" --git-editor-ipc 127.0.0.1:<port> --token <token> --kind sequence|commit-msg`.
- **Lifecycle safety**: When `InteractiveRebaseView` is closed/dropped or the user clicks Cancel, the server replies `abort` to any waiting client so `git.exe` never hangs as a zombie process.
- **Rationale**: 100% compatible with `unsafe_code = "forbid"`, works identically on Windows/macOS/Linux, immune to Windows Named Pipe ACL/escaping quirks, and trivially testable end-to-end in `cargo test`.

### 3. Workspace Dashboard, Batch Ops & Cross-Repo Search (`corallum-workspace`)
- **Decision**:
  - `corallum-workspace::batch`: bounded worker pool (`max_concurrency = 4`) executing `ops::fetch` / `ops::pull` (with optional `--ff-only`), streaming per-repo progress via `mpsc` and returning `BatchReport` so the UI can retry only failed entries.
  - `corallum-workspace::cross_search`: bounded worker pool (`max_concurrency = 4`) executing `git grep -n -I --no-color` (`CliMode::Read`, `--no-optional-locks`, capped at 200 matches per repo) and `search::search_commits`, cancellable via `CancellationToken`.
  - **Dashboard & Search in `MainShell`**: Add top-level view modes in `MainShell` (`Dashboard`, `CrossSearch`, `Manager`, or active `RepoTab`) so users switch between Workspace-level views and single-repo tabs without losing any tab state.

### 4. Bisect, Git Flow, LFS, Signing & Repository Statistics
- **Decision**:
  - **Bisect** (`corallum-core::bisect`): wraps `git bisect start/good/bad/skip/reset` and parses `.git/BISECT_LOG` / command output for remaining steps; `RepoView` extends its top Operation Banner with dedicated `Good` / `Bad` / `Skip` / `Reset` buttons when `RepoOperationState::Bisecting` is active.
  - **Git Flow** (`corallum-core::git_flow`): pure `CliRunner` implementation reading/writing `git config gitflow.*`, avoiding any dependency on external `git-flow` scripts on Windows.
  - **Git LFS** (`corallum-core::lfs`): probes `git lfs version`, parses `.gitattributes` for `filter=lfs` patterns, wraps `track`/`untrack`/`pull`/`fetch`/`prune`/`locks`/`lock`/`unlock`.
  - **GPG/SSH Signing**: extend `ops::commit` / `ops::commit_amend` with `commit_with_options(..., sign: bool)` (`-S`) and add `ops::commit_signature` parsing `git show -s --format=%G?%x1f%GS%x1f%GK`.
  - **Stats** (`corallum-core::stats`): pure `GixRepo` walk (default cap 5,000 commits for fast < 200ms computation) computing contributors, monthly buckets, and 24-hour distribution; rendered in `RepoView` with clean GPUI flex bar charts.

### 5. Zero-Elevation Windows Explorer Context Menu (`corallum-platform`)
- **Decision**: Add `windows-registry = "0.6"` (already in `Cargo.lock`) as a `[target.'cfg(windows)'.dependencies]` entry in `corallum-platform/Cargo.toml`. Register under `HKCU\Software\Classes\Directory\shell\Corallum` and `HKCU\Software\Classes\Directory\Background\shell\Corallum` (plus `Icon` pointing to `corallum.exe`). Non-Windows fallback returns `PlatformError::Unavailable`.

## Risks / Trade-offs

- **Custom env vars in `CliRunner`**: `CliRunner` currently passes fixed env (`GIT_TERMINAL_PROMPT=0`). Interactive rebase needs per-request `env_vars: Vec<(String, String)>` on `CliRequest` (for `GIT_SEQUENCE_EDITOR` / `GIT_EDITOR`). → Add `CliRequest::with_env(key, val)` cleanly in Task 1.1.
- **Large conflicted files in `MergeConflictView`**: Virtualize the top 3-pane `AlignedRow` list with `v_virtual_list` and cap intra-line word diff on lines > 2,048 chars to prevent UI lag.
- **Interactive rebase integration test in headless `cargo test`**: Testing `git rebase -i` requires an executable helper binary. → In `corallum-core` integration tests, test `IpcServer` + `ipc_client_send` + `rebase_todo` directly, AND test full `git rebase -i` using `corallum.exe --git-editor-ipc` (or a tiny mock invocation) in `corallum-app` / end-to-end verification.
- **HKCU registry mutation during automated tests**: Unit tests must NOT pollute the developer's real `Directory\shell\Corallum` key. → Keep pure command-string builders unit-tested and test actual registry read/write/delete against an isolated `HKCU\Software\CorallumTest\<uuid>` subkey cleaned up on drop.
