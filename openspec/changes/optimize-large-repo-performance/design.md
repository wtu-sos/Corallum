## Context

Instrumentation added in `corallum-core::perf_log` captured concrete refresh and UI timings on `NeoX` (23 local branches, 7,208 remote branches, 104 tags, 62 stashes, empty `.gitmodules`):
- Total serial `compute_refresh`: `2,497.4ms`
  - `list_submodules`: `1,403.1ms` (spawning Windows `git submodule status --recursive` shell script for 0 submodules)
  - `list_refs`: `541.3ms` (peeling all 7,208 remote branches + tags via object database)
  - `status`: `262.5ms`
  - `list_stashes`: `162.1ms` (`git stash list`)
  - `list_remotes`: `110.3ms` (`git remote -v`)
  - `revwalk`: `10.8ms` (current branch, 200 commits)
- `render_sidebar`: `6.2ms` per frame even while `origin` is collapsed (cloning + lowercasing + grouping all 7,208 remote branches on every `cx.notify()`).
- `select_commit`: runs `commit_changed_files` (`143.9ms`) followed serially by `commit_signature` (`git log -1 --format=%G?...`) even when commits have no GPG/SSH signature.

The workspace enforces `unsafe_code = "forbid"`, zero `gpui` dependencies in `corallum-core`/`corallum-workspace`/`corallum-platform`/`corallum-plugin`, and uses `gpui-kit` (`v_virtual_list`).

## Goals / Non-Goals

**Goals:**
- Reduce time-to-first-commit-graph on large repositories from `~2.5s` to `< 50ms` by decoupling graph revwalk from status, refs, stashes, and submodules.
- Eliminate unnecessary `git.exe` subprocesses for empty `.gitmodules`, `list_remotes`, `list_stashes`, and unsigned commit signature checks.
- Cut `list_refs` latency on repositories with thousands of remote branches via direct-OID reads and fingerprint-based caching.
- Keep `render_sidebar` under `~1ms` per frame whether remotes are collapsed or expanded (7,000+ rows) via cached flattened rows + `v_virtual_list`.

**Non-Goals:**
- Replacing `git status --porcelain=v2` with a pure-`gix` working-tree status engine (Git's index/fsmonitor/ignore semantics remain authoritative for `STATUS`).
- Replacing `git diff` for commit file diffs or hunk diffs.
- Changing user-facing Git behavior, branch filter semantics, or sidebar context menu actions.

## Decisions

### 1. Three Independent Refresh Lanes in `RepoEntity`
Replace the single `(refreshing, pending_scope, generation)` state machine with three independent lanes:
- **Graph lane** (`RefreshScope::GRAPH`): resolves `HEAD` + active `GraphBranchFilter` tips and runs `revwalk`. When a single-branch or custom filter references specific ref names, resolves those individual ref names directly via `gix::Repository::try_find_reference` instead of waiting for full `list_refs`.
- **Status lane** (`RefreshScope::STATUS | RefreshScope::OPERATION_STATE`): runs `git status --porcelain=v2` and `detect_operation_state`.
- **Meta lane** (`RefreshScope::REFS | RefreshScope::STASH | RefreshScope::SUBMODULES`): runs `head_info`, `list_refs`, `ref_badge_map_from`, `list_remotes` (via `gix`), `list_stashes` (via reflog), and `list_submodules` (skipping subprocess when `.gitmodules` has no entries).

Each lane has its own `in_flight: bool`, `pending: RefreshScope`, and `generation: u64` so bursts coalesce per lane, stale async results are discarded per lane, and `RepoEntity::refreshing()` reports whether any lane is active while `loaded_once` becomes `true` as soon as the first lane finishes.

*Alternative considered*: Spawning 6 separate tasks per refresh. Rejected because `REFS` + `badges` + `head` share a single `gix` thread-local handle and keeping 3 coarse lanes avoids unnecessary task-scheduling churn and `cx.notify()` storms.

### 2. Zero-Subprocess Local Readers in `corallum-core`
- **Submodules (`submodule.rs`)**: Read `.gitmodules` and run `parse_gitmodules_urls(&content)` first. If the resulting map is empty, return `Ok(Vec::new())` immediately without spawning `git submodule status --recursive`.
- **Remotes (`gix_repo.rs`)**: Add `GixRepo::list_remotes(&self) -> Result<Vec<RemoteInfo>, RepoError>` reading `remote.<name>.url` and `remote.<name>.pushurl` from `gix`'s config snapshot (`repo.remote_names()` + `repo.find_remote(name)`), sorted deterministically by name, falling back `push_url` to `fetch_url` just like `git remote -v`. Keep `ops::list_remotes` intact for CLI compatibility/tests.
- **Stashes (`gix_repo.rs` or `ops.rs`)**: Add `list_stashes_fast(common_dir: &Path) -> Result<Vec<StashEntry>, OpsError>` reading `<common_dir>/logs/refs/stash`. Each valid reflog line has the format `<old> <new> <identity>\t<message>`; reversing the lines assigns `stash@{0}` to the newest entry (last line in file). If the file does not exist, return `Ok(Vec::new())`.
- **Commit signature pre-check (`gix_repo.rs`)**: Add `GixRepo::has_gpg_signature(&self, oid: &str) -> Result<bool, RepoError>` checking `commit.decode()?.extra_headers().pgp_signature().is_some()`. In `RepoView::select_commit`, skip spawning `ops::commit_signature` (returning `None` / `Unsigned`) when `has_gpg_signature` returns `false`.

### 3. Direct-OID `collect_refs` & `RefListing` Fingerprint Cache
- In `gix_repo.rs`, split `collect_refs` into `collect_branch_refs` (prefer `reference.try_id()` directly; only call `peel_to_id()` when `try_id()` returns `None`, i.e., symbolic refs like `origin/HEAD`) and `collect_tag_refs` (call `peel_to_id()` so annotated tags resolve to their target commit OID).
- Cache `(RefsFingerprint, Arc<RefListing>)` inside `GixRepo` protected by a `Mutex`. `RefsFingerprint` captures `(mtime, len)` of `<common_dir>/packed-refs`, `<common_dir>/refs/heads`, `<common_dir>/refs/remotes`, and `<common_dir>/refs/tags` (plus loose ref file counts/mtimes or invalidation on local write ops). Wait: because nested directories under `refs/heads/feature/...` can change without updating the top-level `refs/heads` mtime on Windows NTFS, cache **only `remote_branches`** when `packed-refs` + `refs/remotes` fingerprint matches, OR provide an explicit `GixRepo::invalidate_refs_cache()` called on local write/fetch/pull/checkout ops and `GitMetadata` watcher events!
- Using explicit invalidation on `GitMetadata` watcher events and local ref-mutating ops (plus `packed-refs` mtime/len check as a safety net) guarantees zero stale refs even on nested NTFS directories while avoiding redundant 7,208-ref walks on unrelated refreshes.

### 4. Cached Flattened Sidebar + `v_virtual_list` Virtualization
- Track `refs_revision: u64` and `meta_revision: u64` on `RepoEntity` (bumped only when refs/head/stashes/submodules actually update, not on working-tree status or commit-page loads).
- Define `SidebarRow` enum in `repo_view/sidebar.rs` representing every displayable row: `SectionHeader`, `PinnedHeader`, `LocalFolder`, `LocalBranch`, `RemoteRoot`, `RemoteFolder`, `RemoteBranch`, `Tag`, `Stash`, `Submodule`, `EmptyHint`.
- Cache `(SidebarCacheKey, Rc<Vec<SidebarRow>>, Rc<Vec<Size<Pixels>>>)` on `RepoView` where `SidebarCacheKey` hashes/compares `(refs_revision, meta_revision, loaded_once, filter_query, section_open_flags, collapsed/expanded_folders_rev, graph_filter_rev)`.
- When `remote_branches` section or a specific remote root is collapsed (and `filter_query` is empty), do **not** iterate or group the 7,208 remote branches at all — emit only the `RemoteRoot` header row(s) from `repo.remotes`.
- Render the cached `SidebarRow` list via `v_virtual_list` with fixed row heights (`24px` item rows, `26px` section headers) and `.vertical_scrollbar(&self.sidebar_scroll_handle)`. Each visible row builds its exact existing `ContextMenuExt` and 3 Fork-style buttons on demand.

## Risks / Trade-offs

- **[Risk] Stale ref cache on nested `refs/heads/a/b` changes on NTFS** → Mitigation: Always scan `local_branches` and `tags` (typically < 200 entries, < 2ms with `try_id()`), and invalidate the `remote_branches` cache on `packed-refs` `(mtime, len)` change, `refs/remotes` change, watcher `GitMetadata` events, and any local fetch/pull/push/remote op.
- **[Risk] `gix` `list_remotes` edge cases (`insteadOf`, global `~/.gitconfig` remotes, missing `pushurl`)** → Mitigation: Use `gix::Repository`'s merged config snapshot (which includes global + local gitconfig), match `RemoteInfo { name, fetch_url, push_url }` semantics, and cover with integration tests against a real `git remote add` / `set-url --push` repo.
- **[Risk] `logs/refs/stash` parsing edge cases (empty lines, multiline or UTF-8 messages, linked worktrees)** → Mitigation: Always read from `common_dir.join("logs/refs/stash")` (works for linked worktrees), parse strictly after the first `\t`, and cover with unit + integration tests comparing `list_stashes_fast` against `ops::list_stashes`.
- **[Risk] `v_virtual_list` in sidebar breaking fixed height or context menu popups** → Mitigation: Use uniform compact heights (`24px` rows, `26px` section headers) matching current row heights, keep distinct `ElementId`s per row, and verify `ContextMenuExt` and the 3 Fork filter buttons work identically inside virtualized rows.
