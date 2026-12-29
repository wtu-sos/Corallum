## 1. Core Extensions: 3-Stage Status, Gix OID Blob Read & Per-Request Env (`corallum-core`)

- [x] 1.1 Extend `CliRequest` with optional `env_vars: Vec<(String, String)>` (`with_env`) in `corallum-core::cli`, and extend `StatusEntry` in `corallum-core::status` to parse and store `stage1_oid`, `stage2_oid`, `stage3_oid` from porcelain v2 `u` records (treating all-zero OIDs as `None`), plus unit tests.
- [x] 1.2 Add `GixRepo::read_oid_blob(&self, hex_oid: &str, max_bytes: usize)` in `corallum-core::gix_repo` and `accept_delete` (`git rm -- <path>`) in `corallum-core::advanced_ops`, plus tests.

## 2. Built-in 3-Way Merge Engine (`corallum-core::merge3`)

- [x] 2.1 Add `similar` workspace dependency to `corallum-core` and implement `corallum-core::merge3`: 3-stage loading via `GixRepo` (with fallback for missing stages / `AA` / `UD` / `DU`), Diff3 interval merging with `AutoBothEqual` false-conflict elimination, `ignore_whitespace` & `ignore_eol` comparison options with lossless original-EOL serialization, Ghost Line `AlignedRow` projection, token-level intra-line highlight ranges, and per-block resolution state machine.
- [x] 2.2 Add comprehensive unit & integration tests (`crates/corallum-core/tests/merge3.rs`) covering auto-merge, identical overlapping edits, multi-block conflicts, Ghost Line alignment counts, intra-line highlights, CRLF preservation, `ignore_eol` / `ignore_whitespace`, and `AA` / `UD` / `DU` conflict classification.

## 3. Loopback IPC, Rebase Todo Engine & `--git-editor-ipc` Helper (`corallum-core` & `corallum-app`)

- [x] 3.1 Implement `corallum-core::ipc` (zero-`unsafe` `127.0.0.1:0` `TcpListener` + 256-bit random token auth + JSON request/response `OK`/`ABORT` + clean shutdown) and `corallum-core::rebase_todo` (`pick`/`reword`/`edit`/`squash`/`fixup`/`drop`/`exec`/`break` parser & serializer + `start_interactive_rebase` helper), with unit/integration tests.
- [x] 3.2 Activate `--git-editor-ipc <endpoint> --token <token> --kind <sequence|commit-msg> <file_path>` headless client path in `crates/corallum-app/src/main.rs` (keeping missing/invalid args exiting non-zero without initializing GPUI) and verify end-to-end `git rebase -i` (squash + reword + abort) using the compiled `corallum.exe` helper.

## 4. Workspace Batch Operations & Cross-Repo Search (`corallum-workspace`)

- [x] 4.1 Implement `corallum-workspace::batch` (`batch_fetch_all`, `batch_pull_all(ff_only)`, bounded concurrency ≤ 4, `CancellationToken`, streaming progress, `BatchReport` with per-repo errors and retry helper) with integration tests against local bare remotes + an unreachable remote.
- [x] 4.2 Implement `corallum-workspace::cross_search` (`cross_repo_grep` via `git grep -n -I --no-color` with `--no-optional-locks` and per-repo cap, plus `cross_repo_commit_search`, bounded concurrency ≤ 4, `CancellationToken`) with multi-repo integration tests.

## 5. Long-Tail Core Modules & Windows Explorer Integration (`corallum-core` & `corallum-platform`)

- [x] 5.1 Implement `corallum-core::bisect` (`bisect_start`, `bisect_good`, `bisect_bad`, `bisect_skip`, `bisect_reset`, `bisect_status`) and `corallum-core::git_flow` (`GitFlowConfig`, `git_flow_init`, feature/release/hotfix start & finish) with integration tests.
- [x] 5.2 Implement `corallum-core::lfs` (`detect_lfs`, `.gitattributes` pattern parsing, `lfs_track`/`untrack`/`pull`/`fetch`/`prune`/`locks`/`lock`/`unlock`), GPG/SSH signing (`commit_with_options(..., sign)` + `commit_signature` parser), and `corallum-core::stats` (`GixRepo` commit trend, contributor leaderboard, 24-hour activity distribution) with unit/integration tests.
- [x] 5.3 Add `windows-registry` (Windows target dep) to `corallum-platform` and implement `explorer_context_menu_installed`, `install_explorer_context_menu`, and `uninstall_explorer_context_menu` under `HKCU\Software\Classes` (zero elevation), with unit tests using an isolated HKCU test key.

## 6. UI: Built-in 3-Way Conflict Resolver & Visual Interactive Rebase (`corallum-ui`)

- [x] 6.1 Implement `corallum-ui::repo_view::merge_view` (Layout A: top 3 synchronized virtualized panes `Ours | collapsible Base | Theirs` with Ghost Lines & intra-line highlights, custom-painted Location Pane overview strip with click-to-jump, bottom editable Merged Result, conflict navigation, ignore-whitespace/EOL toggles, Rebase Ours/Theirs inversion notice, Save & `git add` guard, and dedicated Modify-Delete / Binary / Submodule conflict panels) and wire "内置三方解决器" into Working Tree Changes & Operation Banner.
- [x] 6.2 Implement `corallum-ui::repo_view::interactive_rebase` (`InteractiveRebaseView`: reorder commits, switch `pick`/`reword`/`edit`/`squash`/`fixup`/`drop`, insert `exec`/`break`, linked commit diff preview, `Start Rebase` / `Cancel` via `IpcServer`, `reword`/`squash` commit-message dialog callback, and mid-rebase conflict handoff) and add "交互式 Rebase" action on ancestor commits in Commit Inspector.

## 7. UI: Workspace Dashboard, Batch Ops, Cross-Repo Search & Long-Tail Views (`corallum-ui`)

- [x] 7.1 Implement `corallum-ui::main_shell::dashboard` (Workspace Health Overview tab with badges, health hints for behind/conflicts/detached/stale stashes, click-to-open, `Fetch All` / `Pull All` with `--ff-only` toggle, progress, outcome report, and `Retry Failed`) and `corallum-ui::main_shell::cross_search_view` (parallel code grep + commit search grouped by repo with click-to-jump), wired into `MainShell` header and Command Palette.
- [x] 7.2 Implement Bisect wizard controls (`Good` / `Bad` / `Skip` / `Reset` + Start Bisect) in `RepoView`'s Operation Banner and Git Flow dialog (Init + Start/Finish Feature, Release, Hotfix).
- [x] 7.3 Implement LFS dialog/view (status, missing-LFS hint, track/untrack, pull/fetch/prune, locks), Commit Composer GPG/SSH sign toggle (`-S`) + Commit Details signature badge, `RepoView` Statistics tab (`stats_view.rs` with contributor list & monthly/hourly bar charts), and Settings dialog Windows Explorer context-menu Install/Uninstall toggle (updating `i18n` `zh-CN`/`en-US` tables).

## 8. Final Verification & Documentation

- [x] 8.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and verify `cargo tree` keeps `corallum-platform`, `corallum-core`, and `corallum-workspace` free of `gpui` and zero `unsafe` code.
- [x] 8.2 Perform Windows 11 GUI & CLI end-to-end verification (built-in 3-way conflict resolver on UU + UD conflicts, `--git-editor-ipc` interactive rebase with squash + reword + abort, Workspace Dashboard + Batch Fetch All + Cross-Repo Search, Bisect / Git Flow / LFS / Stats views, Settings Explorer toggle) and record results in `docs/m3-verification-notes.md`.
