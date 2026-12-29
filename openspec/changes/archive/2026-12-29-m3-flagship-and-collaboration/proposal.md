## Why

M2 established Corallum as a Fork-grade daily driver with named Workspaces, hunk/line staging, advanced Git operations, and external merge tool integration. To deliver Corallum's flagship differentiators and achieve ~95% coverage of Git Extensions' core capabilities (per `docs/roadmap.md` M3), users need a built-in lossless 3-way conflict resolver (inspired by WinMerge's alignment/EOL ergonomics in a top-3-pane + bottom-result layout), a visual interactive Rebase editor powered by self-callback IPC (`--git-editor-ipc`), Workspace-level Dashboard/batch synchronization/cross-repo search, and long-tail Git workflows (Bisect, Git Flow, Git LFS, GPG/SSH signing, Repository Statistics, and zero-elevation Windows Explorer context-menu integration).

## What Changes

- **Built-in 3-Way Conflict Resolver (`corallum-core`, `corallum-ui`)**:
  - Extend `StatusEntry` to retain `porcelain=v2` 3-stage OIDs (`h1` Base, `h2` Ours, `h3` Theirs) and conflict subtype (`UU`, `AA`, `UD`, `DU`, `DD`), reading blobs in-process via `GixRepo`.
  - Implement `corallum-core::merge3` using `similar`: Diff3 interval merging with false-conflict elimination (`Ours == Theirs`), WinMerge-style Ghost Line row alignment, intra-line word-level diff highlights, and optional ignore-whitespace / ignore-EOL view modes while preserving exact original line endings on write-back.
  - Render Layout A (**top 3 panes**: `Ours | Base [collapsible] | Theirs` with synchronized virtualized scrolling + custom-painted **Location Pane** overview strip, **bottom editable Merged Result** pane), one-click conflict block resolution (`Ours` / `Theirs` / `Both Ours-First` / `Both Theirs-First` / manual edit), rebase Ours/Theirs semantic-inversion warning, unresolved-conflict navigation, and Save + `git add` guard.
  - Dedicated non-text conflict panels for Modify/Delete (`UD`/`DU`), Binary conflicts (size/hash/image preview + Ours/Theirs/external tool), and Submodule pointer conflicts.
- **Visual Interactive Rebase (`corallum-core`, `corallum-app`, `corallum-ui`)**:
  - Implement zero-`unsafe` local loopback IPC (`127.0.0.1:0` + one-time random token) and activate the reserved `corallum.exe --git-editor-ipc` helper mode (bypassing GPUI, forwarding `sequence` / `commit-msg` file paths to the main GUI, exiting `0` on OK / `1` on Abort).
  - Implement `corallum-core::rebase_todo` parser/serializer (`pick`, `reword`, `edit`, `squash`, `fixup`, `drop`, `exec`, `break`).
  - Render `InteractiveRebaseView` with commit reordering, action switching, `exec`/`break` insertion, linked commit diff preview, `reword`/`squash` commit-message prompt, safe cancellation, and mid-rebase conflict handoff to the Operation Banner + built-in 3-way merge resolver.
- **Workspace Dashboard, Batch Ops & Cross-Repo Search (`corallum-workspace`, `corallum-ui`)**:
  - Add a **Workspace Dashboard** tab summarizing every repository in the active Workspace (branch, dirty, staged, ahead/behind, conflicts, stash, recent commit) with health warnings (behind remote, conflicted, detached HEAD, stale stashes) and one-click jump.
  - Add **Batch Fetch All** & **Batch Pull All** (with `--ff-only` option, bounded concurrency ≤ 4), producing a per-repository outcome report with one-click retry for failed repos.
  - Add **Cross-Repo Search** executing parallel `git grep -n -I` code search and cross-repo commit message search (cancellable, bounded concurrency), grouped by repository with jump-to-repo/file/commit.
- **Git Extensions Long-Tail Capabilities (`corallum-core`, `corallum-platform`, `corallum-ui`)**:
  - **Bisect Wizard Banner**: `start`, `good`, `bad`, `skip`, `reset`, displaying remaining-steps estimate inside the top operation banner.
  - **Git Flow**: built-in configurable prefixes (`feature/`, `release/`, `hotfix/`) and Start / Finish workflows via `CliRunner` (no external `git-flow` binary required).
  - **Git LFS**: `git-lfs` detection, `.gitattributes` track/untrack rules, `pull`/`fetch`/`prune`, file locks listing/lock/unlock, and missing-LFS notice.
  - **GPG / SSH Signing**: sign-commit toggle (`-S`) in the commit composer and signature verification badges (`%G?` / `%GS`) in Commit Details.
  - **Repository Statistics**: `GixRepo`-powered commit trend, contributor leaderboard, and active-hours breakdown with lightweight custom-painted bar charts.
  - **Windows Explorer Context Menu**: zero-elevation `HKCU\Software\Classes\...` install/uninstall via `windows-registry` in Settings ("Open with Corallum").

## Capabilities

### New Capabilities
- `builtin-three-way-merge`: Index 3-stage blob reading, `similar`-based Diff3 merge engine with Ghost Lines / intra-line highlights / ignore-whitespace & EOL preservation, Layout A UI (top 3 panes + Location Pane + bottom editable result), and Modify-Delete / Binary / Submodule conflict panels.
- `visual-interactive-rebase`: Local loopback TCP + token IPC, `--git-editor-ipc` headless helper activation, `git-rebase-todo` parser/serializer, and `InteractiveRebaseView` with `reword`/`squash` commit-message callbacks.
- `workspace-dashboard-and-batch`: Workspace health overview Dashboard tab and bounded-concurrency Batch Fetch/Pull All with per-repo report and retry.
- `cross-repo-search`: Parallel cancellable cross-repository `git grep` code search and commit-message search with grouped navigation.
- `bisect-and-git-flow`: Visual Bisect wizard banner (`start`/`good`/`bad`/`skip`/`reset`) and built-in Git Flow (`feature`/`release`/`hotfix` start & finish).
- `lfs-signing-and-stats`: Git LFS management (rules, pull/fetch/prune, locks), GPG/SSH commit signing & verification badges, and `GixRepo`-backed Repository Statistics charts.
- `windows-explorer-integration`: Zero-elevation HKCU Windows Explorer context-menu registration and removal via `windows-registry`.

### Modified Capabilities
- `working-tree-and-commits`: Extend `StatusEntry` with 3-stage conflict OIDs (`h1`/`h2`/`h3`), add built-in 3-way resolver entry for conflicted files, and add GPG/SSH commit signing option (`-S`).
- `gpui-windows-shell`: Add Workspace Dashboard & Cross-Repo Search entries in `MainShell`, Explorer integration toggle in Settings, and upgrade `--git-editor-ipc` from M0 stub to active headless IPC helper.

## Impact

- **`Cargo.toml` / dependencies**: Promote `similar = "2"` (already in `Cargo.lock`) into `corallum-core`, and `windows-registry = "0.6"` (already in `Cargo.lock`) into `corallum-platform` (Windows-only target dep). Zero `unsafe` code; `unsafe_code = "forbid"` remains enforced workspace-wide.
- **`corallum-platform`**: Add HKCU Explorer context-menu install/uninstall/status methods on `PlatformServices`.
- **`corallum-core`**: New modules `merge3.rs`, `ipc.rs`, `rebase_todo.rs`, `bisect.rs`, `git_flow.rs`, `lfs.rs`, `stats.rs`; extend `status.rs` (`h1`/`h2`/`h3`), `gix_repo.rs` (`read_oid_blob`), `ops.rs` (`commit_signed` / signature verification).
- **`corallum-workspace`**: New modules `batch.rs` (Fetch/Pull All + retry) and `cross_search.rs` (parallel `git grep` + commit search).
- **`corallum-ui`**: New views `merge_view.rs`, `interactive_rebase.rs`, `dashboard.rs`, `cross_search_view.rs`, `stats_view.rs`, `lfs_view.rs`, plus Bisect banner, Git Flow dialogs, signing badge/toggle, and Settings Explorer toggle.
- **`corallum-app`**: Activate `--git-editor-ipc <endpoint> --token <token> --kind <kind> <file>` client path while keeping missing/invalid flag invocation exiting non-zero without initializing GPUI.
