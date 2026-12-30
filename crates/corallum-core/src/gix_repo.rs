//! Read-only repository access powered by `gix`.
//!
//! [`GixRepo`] wraps a `gix::ThreadSafeRepository` so it can be shared behind
//! an `Arc` across background threads. Each operation creates a cheap
//! thread-local repository handle via `to_thread_local()`.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::ops::RemoteInfo;

/// Default capacity of [`GixHandleCache`].
pub const DEFAULT_GIX_CACHE_CAPACITY: usize = 12;

/// Length (in hex characters) of abbreviated commit ids returned by this
/// module.
const SHORT_ID_LEN: usize = 7;

/// Errors produced by [`GixRepo`].
#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    /// The given path is not inside a Git repository.
    #[error("not a git repository: {}", .path.display())]
    NotARepository {
        /// The path that was probed.
        path: PathBuf,
    },
    /// A hexadecimal object id could not be parsed.
    #[error("invalid object id: {0}")]
    InvalidOid(String),
    /// An error reported by `gix`.
    #[error("git error: {0}")]
    Gix(String),
}

impl From<gix::Error> for RepoError {
    fn from(err: gix::Error) -> Self {
        RepoError::Gix(err.to_string())
    }
}

/// State of the repository `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HeadInfo {
    /// `HEAD` points to a local branch that exists.
    Branch {
        /// Short branch name (e.g. `main`).
        name: String,
        /// Hex object id of the branch tip commit.
        oid: String,
    },
    /// `HEAD` points directly at a commit (detached).
    Detached {
        /// Hex object id of the commit.
        oid: String,
    },
    /// `HEAD` points to a branch that has no commits yet (fresh repository).
    Unborn {
        /// Short name of the yet-to-be-created branch.
        name: String,
    },
}

impl HeadInfo {
    /// The commit id `HEAD` resolves to, if any.
    pub fn oid(&self) -> Option<&str> {
        match self {
            HeadInfo::Branch { oid, .. } | HeadInfo::Detached { oid } => Some(oid),
            HeadInfo::Unborn { .. } => None,
        }
    }

    /// A short human-readable display label.
    pub fn display_label(&self) -> String {
        match self {
            HeadInfo::Branch { name, .. } => format!("{name} (branch)"),
            HeadInfo::Detached { oid } => format!("{} (detached)", short_oid(oid)),
            HeadInfo::Unborn { name } => format!("{name} (unborn)"),
        }
    }
}

/// A single Git reference with its peeled target id (when resolvable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefInfo {
    /// Short name (without `refs/heads/`, `refs/remotes/` or `refs/tags/`).
    pub name: String,
    /// Hex object id the reference ultimately points to, if resolvable.
    pub target_oid: Option<String>,
}

/// All references grouped by kind, sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefListing {
    /// Local branches (`refs/heads/*`).
    pub local_branches: Vec<RefInfo>,
    /// Remote-tracking branches (`refs/remotes/*`).
    pub remote_branches: Vec<RefInfo>,
    /// Tags (`refs/tags/*`), peeled to their target object.
    pub tags: Vec<RefInfo>,
}

/// Summary row describing one commit in a history page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSummary {
    /// Full 40-character hex object id.
    pub id: String,
    /// Abbreviated id (first [`SHORT_ID_LEN`] hex characters).
    pub short_id: String,
    /// Parent commit ids in order (two or more for merge commits).
    pub parent_ids: Vec<String>,
    /// Author display name.
    pub author_name: String,
    /// Author email address.
    pub author_email: String,
    /// Author timestamp in seconds since the Unix epoch.
    pub author_timestamp: i64,
    /// First line of the commit message.
    pub summary: String,
}

/// Full details for a single commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDetail {
    /// Full 40-character hex object id.
    pub id: String,
    /// Abbreviated id.
    pub short_id: String,
    /// Parent commit ids in order.
    pub parent_ids: Vec<String>,
    /// Author display name.
    pub author_name: String,
    /// Author email address.
    pub author_email: String,
    /// Author timestamp in seconds since the Unix epoch.
    pub author_timestamp: i64,
    /// Committer display name.
    pub committer_name: String,
    /// Committer email address.
    pub committer_email: String,
    /// Committer timestamp in seconds since the Unix epoch.
    pub committer_timestamp: i64,
    /// Complete commit message body.
    pub message: String,
    /// First line of the commit message.
    pub summary: String,
}

/// Which starting tips a commit history walk should traverse from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalkScope {
    /// Start from `HEAD` only.
    #[default]
    HeadOnly,
    /// Start from all local branches, remote-tracking branches, peeled tags,
    /// and `HEAD`.
    AllRefs,
}

/// A reference badge attached to a commit row in the commit graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefBadgeKind {
    /// Detached `HEAD` marker.
    Head,
    /// Local branch (`refs/heads/*`).
    LocalBranch,
    /// Remote-tracking branch (`refs/remotes/*`).
    RemoteBranch,
    /// Tag (`refs/tags/*`).
    Tag,
}

/// One reference badge pointing at a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefBadge {
    /// Short display name (e.g. `main`, `origin/main`, `v1.0`).
    pub name: String,
    /// Reference kind.
    pub kind: RefBadgeKind,
    /// `true` when this badge represents the currently checked-out `HEAD`
    /// (either a local branch or a detached `HEAD` badge).
    pub is_head: bool,
}

/// Map from commit OID (full hex) to the badges pointing at that commit.
pub type RefBadgeMap = HashMap<String, Vec<RefBadge>>;

/// Opaque position for resuming a paginated revwalk.
///
/// The cursor records the walk scope, the resolved starting tips, and the
/// number of commits already emitted. `GixRepo` caches the ordered commit id
/// sequence per `(scope, tips)` key so resuming a walk never re-runs the
/// revwalk or re-decodes earlier commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevwalkCursor {
    /// The walk scope this cursor belongs to.
    pub scope: WalkScope,
    /// Sorted, deduplicated starting tip OIDs (hex).
    pub tips: Vec<String>,
    /// Number of commits already emitted.
    pub offset: usize,
}

/// One page of commits returned by [`GixRepo::revwalk_page`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevwalkPage {
    /// Commits in this page (at most `page_size`).
    pub commits: Vec<CommitSummary>,
    /// Cursor to pass to the next call, or `None` when history is exhausted.
    pub next_cursor: Option<RevwalkCursor>,
}

/// Cached ordered commit ids (possibly a lazy prefix) for one `(scope, tips)`
/// walk.
struct WalkCacheEntry {
    scope: WalkScope,
    tips: Vec<String>,
    ids: Arc<Vec<gix::ObjectId>>,
    /// `true` when the entire reachable history has been collected.
    complete: bool,
}

/// Object cache size configured for thread-local revwalks so commits are not
/// decompressed twice during `ByCommitTime` traversal + summarization.
const REVWALK_OBJECT_CACHE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of cached walk id sequences kept per repository handle.
const WALK_CACHE_CAPACITY: usize = 4;

/// File fingerprint used to validate cached remote-tracking branch listings.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RefsFingerprint {
    packed_refs: Option<(Option<SystemTime>, u64)>,
    remotes_dir: Option<SystemTime>,
}

impl RefsFingerprint {
    fn compute(common_dir: &Path) -> Self {
        let packed_refs = std::fs::metadata(common_dir.join("packed-refs"))
            .ok()
            .map(|meta| (meta.modified().ok(), meta.len()));
        let remotes_dir = std::fs::metadata(common_dir.join("refs").join("remotes"))
            .ok()
            .and_then(|meta| meta.modified().ok());
        Self {
            packed_refs,
            remotes_dir,
        }
    }
}

/// Maximum number of cached commit changed-file lists per repository handle.
const COMMIT_CHANGES_CACHE_CAPACITY: usize = 64;

/// Thread-safe, read-only handle to a discovered Git repository.
pub struct GixRepo {
    repo: gix::ThreadSafeRepository,
    work_dir: Option<PathBuf>,
    git_dir: PathBuf,
    common_dir: PathBuf,
    walk_cache: Mutex<Vec<WalkCacheEntry>>,
    remote_refs_cache: Mutex<Option<(RefsFingerprint, Vec<RefInfo>)>>,
    tracking_cache: Mutex<HashMap<(String, String), (usize, usize)>>,
    commit_changes_cache: Mutex<Vec<(String, Vec<crate::diff::CommitFileChange>)>>,
}

impl GixRepo {
    /// Discover the Git repository containing `path`, searching parent
    /// directories upwards. Works for standard repositories, nested
    /// subdirectories, and linked worktrees.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self, RepoError> {
        let path = path.as_ref();
        let repo =
            gix::ThreadSafeRepository::discover(path).map_err(|_| RepoError::NotARepository {
                path: path.to_path_buf(),
            })?;
        let work_dir = repo
            .work_dir()
            .map(corallum_platform::strip_extended_prefix);
        let git_dir = corallum_platform::strip_extended_prefix(repo.git_dir());
        let common_dir = repo
            .common_dir
            .as_deref()
            .map(corallum_platform::strip_extended_prefix)
            .unwrap_or_else(|| git_dir.clone());
        Ok(Self {
            repo,
            work_dir,
            git_dir,
            common_dir,
            walk_cache: Mutex::new(Vec::new()),
            remote_refs_cache: Mutex::new(None),
            tracking_cache: Mutex::new(HashMap::new()),
            commit_changes_cache: Mutex::new(Vec::new()),
        })
    }

    /// The working tree root, or `None` for a bare repository.
    pub fn work_dir(&self) -> Option<&Path> {
        self.work_dir.as_deref()
    }

    /// The Git directory (e.g. `.git` or the worktree gitdir of a linked
    /// worktree).
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The common Git directory shared by linked worktrees (equals
    /// [`git_dir`](Self::git_dir) for standard repositories).
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// Report the current state of `HEAD`.
    pub fn head_info(&self) -> Result<HeadInfo, RepoError> {
        let _span = crate::perf_log::PerfSpan::start_threshold("gix", "head_info", 5.0);
        let repo = self.repo.to_thread_local();
        let head = repo.head()?;
        if head.is_unborn() {
            let name = head
                .referent_name()
                .map(|name| name.shorten().to_string())
                .unwrap_or_else(|| "HEAD".to_string());
            return Ok(HeadInfo::Unborn { name });
        }
        if head.is_detached() {
            let oid = head
                .id()
                .map(|id| id.detach().to_string())
                .ok_or_else(|| RepoError::Gix("detached HEAD has no target".to_string()))?;
            return Ok(HeadInfo::Detached { oid });
        }
        let name = head
            .referent_name()
            .map(|name| name.shorten().to_string())
            .ok_or_else(|| RepoError::Gix("symbolic HEAD has no referent name".to_string()))?;
        let oid = head
            .id()
            .map(|id| id.detach().to_string())
            .ok_or_else(|| RepoError::Gix("HEAD does not resolve to an object".to_string()))?;
        Ok(HeadInfo::Branch { name, oid })
    }

    /// Look up cached `(ahead, behind)` counts for a `(local_oid, upstream_oid)` pair.
    pub(crate) fn cached_tracking_ab(
        &self,
        local_oid: &str,
        upstream_oid: &str,
    ) -> Option<(usize, usize)> {
        self.tracking_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&(local_oid.to_string(), upstream_oid.to_string()))
            .copied()
    }

    /// Populate `(local_oid, upstream_oid) -> (ahead, behind)` entries after a
    /// `git for-each-ref %(upstream:track)` fallback so unchanged branches stay
    /// zero-subprocess on subsequent refreshes.
    pub fn record_branch_tracking_cache(
        &self,
        tracking: &HashMap<String, crate::ops::BranchTracking>,
    ) {
        let repo = self.repo.to_thread_local();
        let mut pairs = Vec::new();
        for (name, trk) in tracking {
            if trk.gone {
                continue;
            }
            let Some(upstream) = &trk.upstream else {
                continue;
            };
            let local_full = format!("refs/heads/{name}");
            let up_full = format!("refs/remotes/{upstream}");
            if let (Ok(Some(mut lr)), Ok(Some(mut ur))) = (
                repo.try_find_reference(local_full.as_str()),
                repo.try_find_reference(up_full.as_str()),
            ) && let (Ok(lid), Ok(uid)) = (lr.peel_to_id(), ur.peel_to_id())
            {
                pairs.push((
                    (lid.detach().to_string(), uid.detach().to_string()),
                    (trk.ahead, trk.behind),
                ));
            }
        }
        if pairs.is_empty() {
            return;
        }
        let mut cache = self
            .tracking_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if cache.len() > 256 {
            cache.clear();
        }
        for (k, v) in pairs {
            cache.insert(k, v);
        }
    }

    /// Retrieve cached changed-file entries for `commit_id` (LRU promoted).
    pub(crate) fn cached_commit_changes(
        &self,
        commit_id: &str,
    ) -> Option<Vec<crate::diff::CommitFileChange>> {
        let mut cache = self
            .commit_changes_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let idx = cache.iter().position(|(id, _)| id == commit_id)?;
        let entry = cache.remove(idx);
        let cloned = entry.1.clone();
        cache.push(entry);
        Some(cloned)
    }

    /// Store changed-file entries for `commit_id` in the bounded LRU cache.
    pub(crate) fn store_commit_changes(
        &self,
        commit_id: String,
        changes: Vec<crate::diff::CommitFileChange>,
    ) {
        let mut cache = self
            .commit_changes_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(idx) = cache.iter().position(|(id, _)| id == &commit_id) {
            cache.remove(idx);
        } else if cache.len() >= COMMIT_CHANGES_CACHE_CAPACITY {
            cache.remove(0);
        }
        cache.push((commit_id, changes));
    }

    /// Invalidate cached remote-tracking branch listings so the next
    /// [`list_refs`](Self::list_refs) call re-enumerates them.
    pub fn invalidate_refs_cache(&self) {
        let mut cache = self
            .remote_refs_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = None;
    }

    /// Resolve a single full reference name (e.g. `refs/heads/main`) to its
    /// target hex OID without enumerating all references.
    pub fn resolve_ref_oid(&self, full_ref_name: &str) -> Result<Option<String>, RepoError> {
        let repo = self.repo.to_thread_local();
        let Some(mut reference) = repo.try_find_reference(full_ref_name)? else {
            return Ok(None);
        };
        if let Some(id) = reference.try_id() {
            return Ok(Some(id.detach().to_string()));
        }
        Ok(reference
            .peel_to_id()
            .ok()
            .map(|id| id.detach().to_string()))
    }

    /// Check whether a commit object carries an embedded `gpgsig` header
    /// without spawning `git`.
    pub fn has_gpg_signature(&self, hex_oid: &str) -> Result<bool, RepoError> {
        let repo = self.repo.to_thread_local();
        let oid = gix::ObjectId::from_hex(hex_oid.as_bytes())
            .map_err(|_| RepoError::InvalidOid(hex_oid.to_string()))?;
        let commit = repo.find_commit(oid)?;
        let decoded = commit.decode()?;
        Ok(decoded.extra_headers().pgp_signature().is_some())
    }

    /// Read configured remotes directly from Git config via `gix` without
    /// spawning `git remote -v`.
    pub fn list_remotes(&self) -> Result<Vec<RemoteInfo>, RepoError> {
        let repo = self.repo.to_thread_local();
        let mut names: Vec<String> = repo
            .remote_names()
            .into_iter()
            .map(|name| name.to_string())
            .collect();
        names.sort();
        names.dedup();
        let mut remotes = Vec::with_capacity(names.len());
        for name in names {
            let Ok(remote) = repo.find_remote(name.as_str()) else {
                continue;
            };
            let fetch_url = remote
                .url(gix::remote::Direction::Fetch)
                .map(|url| url.to_bstring().to_string())
                .unwrap_or_default();
            let push_url = remote
                .url(gix::remote::Direction::Push)
                .map(|url| url.to_bstring().to_string())
                .unwrap_or_else(|| fetch_url.clone());
            if !fetch_url.is_empty() || !push_url.is_empty() {
                remotes.push(RemoteInfo {
                    name,
                    fetch_url,
                    push_url,
                });
            }
        }
        Ok(remotes)
    }

    /// List local branches, remote-tracking branches, and tags.
    pub fn list_refs(&self) -> Result<RefListing, RepoError> {
        let mut span = crate::perf_log::PerfSpan::start_threshold("gix", "list_refs", 5.0);
        let repo = self.repo.to_thread_local();
        let references = repo.references()?;
        let local_branches = collect_branch_refs(references.local_branches()?)?;

        let fingerprint = RefsFingerprint::compute(&self.common_dir);
        let cached_remote = {
            let cache = self
                .remote_refs_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache
                .as_ref()
                .filter(|(fp, _)| fp == &fingerprint)
                .map(|(_, refs)| refs.clone())
        };
        let (remote_branches, remote_cache_hit) = match cached_remote {
            Some(refs) => (refs, true),
            None => {
                let refs = collect_branch_refs(references.remote_branches()?)?;
                let mut cache = self
                    .remote_refs_cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *cache = Some((fingerprint, refs.clone()));
                (refs, false)
            }
        };

        let tags = collect_tag_refs(references.tags()?)?;
        span.set_detail(format!(
            "local={} remote={} tags={} remote_cache_hit={remote_cache_hit}",
            local_branches.len(),
            remote_branches.len(),
            tags.len()
        ));
        Ok(RefListing {
            local_branches,
            remote_branches,
            tags,
        })
    }

    /// Return one page of commits reachable from `HEAD` (when `cursor` is
    /// `None`) or resume from `cursor`.
    pub fn revwalk_page(
        &self,
        cursor: Option<&RevwalkCursor>,
        page_size: usize,
    ) -> Result<RevwalkPage, RepoError> {
        self.revwalk_page_scoped(WalkScope::HeadOnly, cursor, page_size)
    }

    /// Return one page of commits for `scope`, ordered newest-first
    /// (`gix::revision::walk::Sorting::ByCommitTime(NewestFirst)`).
    ///
    /// Lazily collects only enough commit ids for the requested page (plus one
    /// lookahead id to determine `next_cursor`) so opening massive repositories
    /// renders the first page without walking the entire history.
    pub fn revwalk_page_scoped(
        &self,
        scope: WalkScope,
        cursor: Option<&RevwalkCursor>,
        page_size: usize,
    ) -> Result<RevwalkPage, RepoError> {
        let page_size = page_size.max(1);
        let mut repo = self.repo.to_thread_local();
        repo.object_cache_size_if_unset(REVWALK_OBJECT_CACHE_BYTES);

        let (scope, tips, offset) = match cursor {
            Some(cursor) => (cursor.scope, cursor.tips.clone(), cursor.offset),
            None => {
                let tips = self.resolve_tips(&repo, scope)?;
                if tips.is_empty() {
                    return Ok(RevwalkPage {
                        commits: Vec::new(),
                        next_cursor: None,
                    });
                }
                (scope, tips, 0)
            }
        };
        if tips.is_empty() {
            return Ok(RevwalkPage {
                commits: Vec::new(),
                next_cursor: None,
            });
        }

        let needed = offset.saturating_add(page_size).saturating_add(1);
        let (ids, complete) = self.cached_walk_ids(&repo, scope, &tips, needed)?;
        self.page_from_ids(&repo, &ids, complete, scope, tips, offset, page_size)
    }

    /// Return one page of commits reachable from an explicit set of commit tip
    /// OIDs (sorted, deduplicated, and validated against the object database),
    /// ordered newest-first (`Sorting::ByCommitTime(NewestFirst)`).
    ///
    /// When `cursor` is provided, pagination resumes from the cursor's stored
    /// tips and offset regardless of `tips`.
    pub fn revwalk_page_for_tips(
        &self,
        tips: &[String],
        cursor: Option<&RevwalkCursor>,
        page_size: usize,
    ) -> Result<RevwalkPage, RepoError> {
        let page_size = page_size.max(1);
        let mut repo = self.repo.to_thread_local();
        repo.object_cache_size_if_unset(REVWALK_OBJECT_CACHE_BYTES);

        let (scope, tips, offset) = match cursor {
            Some(cursor) => (cursor.scope, cursor.tips.clone(), cursor.offset),
            None => {
                let normalized = normalize_commit_tips(&repo, tips.to_vec());
                if normalized.is_empty() {
                    return Ok(RevwalkPage {
                        commits: Vec::new(),
                        next_cursor: None,
                    });
                }
                (WalkScope::AllRefs, normalized, 0)
            }
        };
        if tips.is_empty() {
            return Ok(RevwalkPage {
                commits: Vec::new(),
                next_cursor: None,
            });
        }

        let needed = offset.saturating_add(page_size).saturating_add(1);
        let (ids, complete) = self.cached_walk_ids(&repo, scope, &tips, needed)?;
        self.page_from_ids(&repo, &ids, complete, scope, tips, offset, page_size)
    }

    #[allow(clippy::too_many_arguments)]
    fn page_from_ids(
        &self,
        repo: &gix::Repository,
        ids: &[gix::ObjectId],
        complete: bool,
        scope: WalkScope,
        tips: Vec<String>,
        offset: usize,
        page_size: usize,
    ) -> Result<RevwalkPage, RepoError> {
        if offset >= ids.len() {
            return Ok(RevwalkPage {
                commits: Vec::new(),
                next_cursor: None,
            });
        }
        let end = (offset + page_size).min(ids.len());
        let mut commits = Vec::with_capacity(end - offset);
        for oid in &ids[offset..end] {
            let commit = repo.find_commit(*oid)?;
            commits.push(summarize_commit(&commit)?);
        }
        let has_more = end < ids.len() || !complete;
        let next_cursor = if has_more {
            Some(RevwalkCursor {
                scope,
                tips,
                offset: end,
            })
        } else {
            None
        };
        Ok(RevwalkPage {
            commits,
            next_cursor,
        })
    }

    /// Aggregate all references (`HEAD`, local branches, remote branches and
    /// peeled tags) by target commit OID for fast commit graph badge lookup.
    pub fn ref_badge_map(&self) -> Result<RefBadgeMap, RepoError> {
        let listing = self.list_refs()?;
        let head = self.head_info()?;
        Ok(Self::ref_badge_map_from(&listing, &head))
    }

    /// Build a [`RefBadgeMap`] from an already-fetched [`RefListing`] and
    /// [`HeadInfo`], avoiding redundant reference enumeration.
    pub fn ref_badge_map_from(listing: &RefListing, head: &HeadInfo) -> RefBadgeMap {
        let mut map: RefBadgeMap = HashMap::new();

        let current_branch = match head {
            HeadInfo::Branch { name, .. } => Some(name.as_str()),
            _ => None,
        };

        // Order within a commit: HEAD-marked branch first, then other local
        // branches, remote branches, and tags.
        let mut local: Vec<&RefInfo> = listing.local_branches.iter().collect();
        local.sort_by(|a, b| {
            let a_is_head = current_branch == Some(a.name.as_str());
            let b_is_head = current_branch == Some(b.name.as_str());
            (!a_is_head, a.name.as_str()).cmp(&(!b_is_head, b.name.as_str()))
        });
        for info in local {
            if let Some(oid) = &info.target_oid {
                map.entry(oid.clone()).or_default().push(RefBadge {
                    name: info.name.clone(),
                    kind: RefBadgeKind::LocalBranch,
                    is_head: current_branch == Some(info.name.as_str()),
                });
            }
        }
        for info in &listing.remote_branches {
            if let Some(oid) = &info.target_oid {
                map.entry(oid.clone()).or_default().push(RefBadge {
                    name: info.name.clone(),
                    kind: RefBadgeKind::RemoteBranch,
                    is_head: false,
                });
            }
        }
        for info in &listing.tags {
            if let Some(oid) = &info.target_oid {
                map.entry(oid.clone()).or_default().push(RefBadge {
                    name: info.name.clone(),
                    kind: RefBadgeKind::Tag,
                    is_head: false,
                });
            }
        }
        if let HeadInfo::Detached { oid } = head {
            map.entry(oid.clone()).or_default().insert(
                0,
                RefBadge {
                    name: "HEAD".to_string(),
                    kind: RefBadgeKind::Head,
                    is_head: true,
                },
            );
        }
        map
    }

    /// Resolve the starting commit tips for `scope`.
    fn resolve_tips(
        &self,
        repo: &gix::Repository,
        scope: WalkScope,
    ) -> Result<Vec<String>, RepoError> {
        let mut tips: Vec<String> = Vec::new();
        match scope {
            WalkScope::HeadOnly => {
                let head = repo.head()?;
                if head.is_unborn() {
                    return Ok(Vec::new());
                }
                if let Some(id) = head.id() {
                    tips.push(id.detach().to_string());
                }
            }
            WalkScope::AllRefs => {
                let listing = self.list_refs()?;
                for info in listing
                    .local_branches
                    .iter()
                    .chain(listing.remote_branches.iter())
                    .chain(listing.tags.iter())
                {
                    if let Some(oid) = &info.target_oid {
                        tips.push(oid.clone());
                    }
                }
                // Include a detached HEAD (and HEAD generally) as a tip.
                let head = repo.head()?;
                if !head.is_unborn()
                    && let Some(id) = head.id()
                {
                    tips.push(id.detach().to_string());
                }
            }
        }
        Ok(normalize_commit_tips(repo, tips))
    }

    /// Get (or lazily compute and cache) at least `needed` ordered commit ids
    /// for `(scope, tips)` using `ByCommitTime(NewestFirst)` so large repos
    /// never walk the full history up front.
    fn cached_walk_ids(
        &self,
        repo: &gix::Repository,
        scope: WalkScope,
        tips: &[String],
        needed: usize,
    ) -> Result<(Arc<Vec<gix::ObjectId>>, bool), RepoError> {
        let mut span = crate::perf_log::PerfSpan::start_threshold("gix", "cached_walk_ids", 5.0);
        {
            let mut cache = self
                .walk_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(idx) = cache
                .iter()
                .position(|entry| entry.scope == scope && entry.tips == tips)
                && (cache[idx].complete || cache[idx].ids.len() >= needed)
            {
                let entry = cache.remove(idx);
                let ids = Arc::clone(&entry.ids);
                let complete = entry.complete;
                cache.push(entry);
                span.set_detail(format!(
                    "cache=hit scope={scope:?} tips={} ids={} complete={complete} needed={needed}",
                    tips.len(),
                    ids.len()
                ));
                return Ok((ids, complete));
            }
        }

        let mut tip_oids = Vec::with_capacity(tips.len());
        for tip in tips {
            let oid = gix::ObjectId::from_hex(tip.as_bytes())
                .map_err(|_| RepoError::InvalidOid(tip.clone()))?;
            tip_oids.push(oid);
        }
        let mut walk = repo
            .rev_walk(tip_oids)
            .sorting(gix::revision::walk::Sorting::ByCommitTime(
                gix::revision::walk::CommitTimeOrder::NewestFirst,
            ))
            .all()?;
        let mut ids = Vec::with_capacity(needed.min(4096));
        let mut complete = true;
        for item in walk.by_ref() {
            let info = item?;
            ids.push(info.id);
            if ids.len() >= needed {
                complete = false;
                break;
            }
        }
        let ids = Arc::new(ids);
        span.set_detail(format!(
            "cache=miss scope={scope:?} tips={} ids={} complete={complete} needed={needed}",
            tips.len(),
            ids.len()
        ));

        let mut cache = self
            .walk_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(idx) = cache
            .iter()
            .position(|entry| entry.scope == scope && entry.tips == tips)
        {
            cache.remove(idx);
        } else if cache.len() >= WALK_CACHE_CAPACITY {
            cache.remove(0);
        }
        cache.push(WalkCacheEntry {
            scope,
            tips: tips.to_vec(),
            ids: Arc::clone(&ids),
            complete,
        });
        Ok((ids, complete))
    }

    /// Stream up to `max_commits` author `(name, email, timestamp_secs)` tuples
    /// reachable from `HEAD` without populating `walk_cache`, traversing the
    /// full history, or decoding commit messages/parent lists.
    pub fn sample_head_authors(
        &self,
        max_commits: usize,
    ) -> Result<Vec<(String, String, i64)>, RepoError> {
        let cap = max_commits.max(1);
        let mut repo = self.repo.to_thread_local();
        repo.object_cache_size_if_unset(REVWALK_OBJECT_CACHE_BYTES);
        let head = repo.head()?;
        if head.is_unborn() {
            return Ok(Vec::new());
        }
        let Some(head_id) = head.id() else {
            return Ok(Vec::new());
        };
        let walk = repo
            .rev_walk([head_id.detach()])
            .sorting(gix::revision::walk::Sorting::ByCommitTime(
                gix::revision::walk::CommitTimeOrder::NewestFirst,
            ))
            .all()?;
        let mut out = Vec::new();
        for item in walk.take(cap) {
            let info = item?;
            let commit = repo.find_commit(info.id)?;
            let author = commit.author()?;
            out.push((
                author.name.to_string(),
                author.email.to_string(),
                author.time()?.seconds,
            ));
        }
        Ok(out)
    }

    /// Look up a single commit by full or abbreviated hex object id.
    pub fn get_commit(&self, id: &str) -> Result<CommitDetail, RepoError> {
        let repo = self.repo.to_thread_local();
        let oid = gix::ObjectId::from_hex(id.trim().as_bytes())
            .map_err(|_| RepoError::InvalidOid(id.to_string()))?;
        let commit = repo.find_commit(oid)?;
        describe_commit(&commit)
    }

    /// Read raw blob bytes for `hex_oid` directly from the object database
    /// (zero subprocesses), returning `(bytes, total_size, is_truncated)`.
    pub fn read_oid_blob(
        &self,
        hex_oid: &str,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, usize, bool), RepoError> {
        let repo = self.repo.to_thread_local();
        let oid = gix::ObjectId::from_hex(hex_oid.trim().as_bytes())
            .map_err(|_| RepoError::InvalidOid(hex_oid.to_string()))?;
        let object = repo.find_object(oid)?;
        let data = object.data.as_slice();
        let total = data.len();
        let truncated = total > max_bytes;
        Ok((data[..total.min(max_bytes)].to_vec(), total, truncated))
    }

    /// Borrow the underlying thread-safe `gix` handle for crate-internal
    /// readers (such as commit file tree and blob inspection).
    pub(crate) fn inner(&self) -> &gix::ThreadSafeRepository {
        &self.repo
    }
}

/// Bounded LRU cache of hot [`GixRepo`] handles keyed by normalized repository
/// path key (e.g. `PlatformServices::repo_path_key`).
pub struct GixHandleCache {
    capacity: usize,
    state: Mutex<LruCacheState>,
}

struct LruCacheState {
    order: VecDeque<String>,
    entries: HashMap<String, Arc<GixRepo>>,
}

impl Default for GixHandleCache {
    fn default() -> Self {
        Self::new(DEFAULT_GIX_CACHE_CAPACITY)
    }
}

impl GixHandleCache {
    /// Create a cache holding at most `capacity` hot handles (minimum 1).
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            state: Mutex::new(LruCacheState {
                order: VecDeque::new(),
                entries: HashMap::new(),
            }),
        }
    }

    /// Configured maximum number of cached handles.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of handles currently cached.
    pub fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .len()
    }

    /// Returns `true` when no handles are cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Check whether `key` is currently cached without changing LRU order.
    pub fn contains_key(&self, key: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .contains_key(key)
    }

    /// Return the cached handle for `key` (promoting it to most-recently-used),
    /// or discover and insert a fresh handle for `path`.
    pub fn get_or_open(&self, key: &str, path: &Path) -> Result<Arc<GixRepo>, RepoError> {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(existing) = state.entries.get(key).cloned() {
                promote(&mut state.order, key);
                return Ok(existing);
            }
        }

        let opened = Arc::new(GixRepo::discover(path)?);
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = state.entries.get(key).cloned() {
            promote(&mut state.order, key);
            return Ok(existing);
        }
        state.entries.insert(key.to_string(), Arc::clone(&opened));
        state.order.push_back(key.to_string());
        while state.entries.len() > self.capacity {
            if let Some(oldest) = state.order.pop_front() {
                state.entries.remove(&oldest);
            } else {
                break;
            }
        }
        Ok(opened)
    }

    /// Evict a specific handle from the cache, returning whether it was cached.
    pub fn evict(&self, key: &str) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.order.retain(|existing| existing != key);
        state.entries.remove(key).is_some()
    }

    /// Remove all cached handles.
    pub fn clear(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.order.clear();
        state.entries.clear();
    }
}

fn promote(order: &mut VecDeque<String>, key: &str) {
    if order.back().is_some_and(|back| back == key) {
        return;
    }
    order.retain(|existing| existing != key);
    order.push_back(key.to_string());
}

/// Enumerate branch refs preferring direct OIDs (`try_id`) and peeling only
/// symbolic references (e.g. `origin/HEAD`) to avoid thousands of unnecessary
/// object-database lookups on remote-heavy repositories.
fn collect_branch_refs<'repo>(
    iter: impl Iterator<Item = gix::Result<gix::Reference<'repo>>>,
) -> Result<Vec<RefInfo>, RepoError> {
    let mut out = Vec::new();
    for item in iter {
        let mut reference = item?;
        let name = reference.name().shorten().to_string();
        let target_oid = match reference.try_id() {
            Some(id) => Some(id.detach().to_string()),
            None => reference
                .peel_to_id()
                .ok()
                .map(|id| id.detach().to_string()),
        };
        out.push(RefInfo { name, target_oid });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Enumerate tag refs, peeling annotated tag objects to their target commit.
fn collect_tag_refs<'repo>(
    iter: impl Iterator<Item = gix::Result<gix::Reference<'repo>>>,
) -> Result<Vec<RefInfo>, RepoError> {
    let mut out = Vec::new();
    for item in iter {
        let mut reference = item?;
        let name = reference.name().shorten().to_string();
        let target_oid = reference
            .peel_to_id()
            .ok()
            .map(|id| id.detach().to_string());
        out.push(RefInfo { name, target_oid });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Keep only tips that resolve to commits (tags may point to blobs)
/// and sort/dedupe for a deterministic cache key and walk.
fn normalize_commit_tips(repo: &gix::Repository, mut tips: Vec<String>) -> Vec<String> {
    // Deduplicate before probing the object database so refs sharing the same
    // commit only trigger one lookup.
    tips.sort();
    tips.dedup();
    tips.retain(|hex| {
        gix::ObjectId::from_hex(hex.as_bytes())
            .ok()
            .is_some_and(|oid| repo.find_commit(oid).is_ok())
    });
    tips
}

fn short_oid(id: &str) -> String {
    id.chars().take(SHORT_ID_LEN).collect()
}

fn first_line(message: &str) -> String {
    message
        .lines()
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_string()
}

fn summarize_commit(commit: &gix::Commit<'_>) -> Result<CommitSummary, RepoError> {
    let id = commit.id().detach().to_string();
    let author = commit.author()?;
    let author_timestamp = author.time()?.seconds;
    let message = commit.message_raw()?.to_string();
    Ok(CommitSummary {
        short_id: short_oid(&id),
        parent_ids: commit
            .parent_ids()
            .map(|parent| parent.detach().to_string())
            .collect(),
        author_name: author.name.to_string(),
        author_email: author.email.to_string(),
        author_timestamp,
        summary: first_line(&message),
        id,
    })
}

fn describe_commit(commit: &gix::Commit<'_>) -> Result<CommitDetail, RepoError> {
    let id = commit.id().detach().to_string();
    let author = commit.author()?;
    let committer = commit.committer()?;
    let message = commit.message_raw()?.to_string();
    Ok(CommitDetail {
        short_id: short_oid(&id),
        parent_ids: commit
            .parent_ids()
            .map(|parent| parent.detach().to_string())
            .collect(),
        author_name: author.name.to_string(),
        author_email: author.email.to_string(),
        author_timestamp: author.time()?.seconds,
        committer_name: committer.name.to_string(),
        committer_email: committer.email.to_string(),
        committer_timestamp: committer.time()?.seconds,
        summary: first_line(&message),
        message,
        id,
    })
}
