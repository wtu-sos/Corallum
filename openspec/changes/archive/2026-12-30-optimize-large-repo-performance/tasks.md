## 1. Zero-Subprocess Core Readers & Fast Ref Enumeration (`corallum-core`)

- [x] 1.1 Update `crates/corallum-core/src/submodule.rs` (`list_submodules`) to parse `.gitmodules` via `parse_gitmodules_urls` first and return `Ok(Vec::new())` immediately without spawning `git submodule status --recursive` when no submodules are configured
- [x] 1.2 Add `GixRepo::list_remotes` in `crates/corallum-core/src/gix_repo.rs` reading remotes (`fetch_url` and `push_url` with fetch fallback) directly from `gix` config without spawning `git remote -v`
- [x] 1.3 Add `list_stashes_fast(common_dir: &Path)` in `crates/corallum-core/src/ops.rs` reading `<common_dir>/logs/refs/stash` newest-first (`stash@{0..N}`) without spawning `git stash list`
- [x] 1.4 Add `GixRepo::has_gpg_signature(&self, oid: &str)` and `GixRepo::resolve_ref_oid(&self, full_ref_name: &str)` in `crates/corallum-core/src/gix_repo.rs` so unsigned commits skip `git` signature verification and single-branch filters resolve tips directly
- [x] 1.5 Optimize `GixRepo::list_refs` in `crates/corallum-core/src/gix_repo.rs`: use `reference.try_id()` for local/remote branches (peeling only symbolic refs and tags) and cache remote branch listings keyed by `packed-refs` + `refs/remotes` fingerprint with `GixRepo::invalidate_refs_cache()`
- [x] 1.6 Add unit and integration tests in `crates/corallum-core/tests/` verifying empty `.gitmodules` skip, `GixRepo::list_remotes`, `list_stashes_fast`, `has_gpg_signature`, direct-OID `list_refs`, and remote ref cache invalidation

## 2. Phased Multi-Lane Refresh & Unsigned Commit Fast Path (`corallum-ui`)

- [x] 2.1 Refactor `crates/corallum-ui/src/repo_entity.rs` from a single serial `compute_refresh` into three independent concurrent lanes (`Graph`, `Status`, `Meta`) with per-lane `in_flight`, `pending`, and `generation`, plus `refs_revision` and `meta_revision` counters
- [x] 2.2 Wire `Meta` lane to use `GixRepo::list_remotes`, `ops::list_stashes_fast(&common_dir)`, and fast `list_submodules`, and call `gix.invalidate_refs_cache()` on `RefreshScope::REFS` refreshes triggered by local write ops or `GitMetadata` watcher events
- [x] 2.3 Wire `Graph` lane to resolve `HeadOnly` / `OnlyBranch` / `extra_visible` tips directly via `GixRepo::resolve_ref_oid` when `refs` is not yet loaded so the initial commit graph renders without waiting for `list_refs` or `status`
- [x] 2.4 Update `RepoView::select_commit` in `crates/corallum-ui/src/repo_view.rs` to check `gix.has_gpg_signature(&oid)` before calling `ops::commit_signature`

## 3. Cached & Virtualized Sidebar (`corallum-ui`)

- [x] 3.1 Introduce a flattened `SidebarRow` model and cache (`SidebarCacheKey`, `Rc<Vec<SidebarRow>>`, `Rc<Vec<Size<Pixels>>>`) on `RepoView` keyed by `refs_revision`, `meta_revision`, `loaded_once`, `filter_query`, section/folder collapse state, and `graph_filter`
- [x] 3.2 Skip iterating, cloning, or grouping collapsed remote branches when `filter_query` is empty (emitting only remote root headers from `repo.remotes`)
- [x] 3.3 Replace the sidebar's unvirtualized `v_flex()` list in `crates/corallum-ui/src/repo_view/sidebar.rs` with `v_virtual_list` + `vertical_scrollbar`, preserving all right-click context menus (`ContextMenuExt`), pinned branch group, and the 3 Fork-style filter buttons (`Pin`, `Filter Only`, `Show/Hide`)

## 4. Verification & Benchmark

- [x] 4.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo build --bin corallum`
- [x] 4.2 Run the compiled binary against the real `NeoX` repository, inspect `perf.log` before vs. after timings (initial commit graph latency, `list_submodules`, `list_refs`, `list_remotes`, `list_stashes`, `render_sidebar`), and confirm zero errors or regressions
