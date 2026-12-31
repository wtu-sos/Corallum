//! Process-wide admission control for full (`RefreshScope::ALL`) repository
//! refreshes.
//!
//! Opening or switching a workspace can request full refreshes for many
//! repositories at once. Running all of them concurrently (each spawning
//! `git status`, `git submodule status --recursive`, `for-each-ref`, gix
//! revwalks, …) saturates disk/CPU and freezes the UI. This scheduler limits
//! how many repositories may run a gated full refresh simultaneously and
//! supports prioritizing the currently active repository: other queued
//! refreshes wait until the prioritized repository finishes.

use std::collections::{HashSet, VecDeque};

use corallum_workspace::RefreshScope;
use gpui_kit::{AppContext, BorrowAppContext, Entity};

use crate::app_state::AppState;
use crate::repo_entity::RepoEntity;

/// Outcome of requesting a gated full refresh for a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullRefreshDecision {
    /// The caller should start the refresh immediately.
    StartNow {
        /// `true` when the repository already holds an active slot (the
        /// refresh is merged into the in-flight one).
        already_active: bool,
    },
    /// The repository was queued and will be started by the scheduler once a
    /// slot frees up (and any prioritized active refresh completes).
    Queued,
}

/// A queued full refresh waiting for a concurrency slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledRefresh {
    /// Normalized repository key.
    pub repo_key: String,
    /// Scope to refresh (merged when requested repeatedly while queued).
    pub scope: RefreshScope,
}

/// Global concurrency gate for full repository refreshes.
#[derive(Debug, Clone)]
pub struct RefreshScheduler {
    max_concurrency: usize,
    active: HashSet<String>,
    queue: VecDeque<ScheduledRefresh>,
    /// Repository key of the currently prioritized (active-tab) repository.
    /// While it is active, queued background refreshes are held back.
    priority_key: Option<String>,
}

impl Default for RefreshScheduler {
    fn default() -> Self {
        Self::new(2)
    }
}

impl RefreshScheduler {
    /// Create a scheduler limited to `max_concurrency` simultaneous full
    /// refreshes (minimum 1).
    pub fn new(max_concurrency: usize) -> Self {
        Self {
            max_concurrency: max_concurrency.max(1),
            active: HashSet::new(),
            queue: VecDeque::new(),
            priority_key: None,
        }
    }

    /// Current concurrency limit.
    pub fn max_concurrency(&self) -> usize {
        self.max_concurrency
    }

    /// Update the concurrency limit (minimum 1).
    pub fn set_max_concurrency(&mut self, max_concurrency: usize) {
        self.max_concurrency = max_concurrency.max(1);
    }

    /// Number of repositories currently holding a full-refresh slot.
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Number of repositories waiting in the queue.
    pub fn queued_count(&self) -> usize {
        self.queue.len()
    }

    /// Repository key currently prioritized, if any.
    pub fn priority_key(&self) -> Option<&str> {
        self.priority_key.as_deref()
    }

    /// Request a gated full refresh for `repo_key`.
    ///
    /// * `priority = true` marks the repository as the active-tab priority: it
    ///   starts immediately (even if background slots are full), is lifted out
    ///   of the queue if already queued, and holds back other queued refreshes
    ///   until it finishes.
    /// * `priority = false` starts immediately when capacity is available and
    ///   no other repository holds priority; otherwise it is queued.
    pub fn request_full(
        &mut self,
        repo_key: &str,
        scope: RefreshScope,
        priority: bool,
    ) -> FullRefreshDecision {
        if priority {
            self.priority_key = Some(repo_key.to_string());
            if self.active.contains(repo_key) {
                return FullRefreshDecision::StartNow {
                    already_active: true,
                };
            }
            let mut merged = scope;
            if let Some(pos) = self.queue.iter().position(|q| q.repo_key == repo_key)
                && let Some(existing) = self.queue.remove(pos)
            {
                merged |= existing.scope;
            }
            self.active.insert(repo_key.to_string());
            return FullRefreshDecision::StartNow {
                already_active: false,
            };
        }

        if self.active.contains(repo_key) {
            // The repository already holds a slot; merge the requested scope
            // into the running refresh. Caller runs the refresh directly.
            return FullRefreshDecision::StartNow {
                already_active: true,
            };
        }
        if let Some(existing) = self.queue.iter_mut().find(|q| q.repo_key == repo_key) {
            existing.scope |= scope;
            return FullRefreshDecision::Queued;
        }
        // Drop a stale priority marker whose repository is no longer active.
        if let Some(priority) = self.priority_key.clone()
            && !self.active.contains(&priority)
        {
            self.priority_key = None;
        }
        let held_by_priority = self
            .priority_key
            .as_deref()
            .is_some_and(|priority| priority != repo_key && self.active.contains(priority));
        if !held_by_priority && self.active.len() < self.max_concurrency {
            self.active.insert(repo_key.to_string());
            return FullRefreshDecision::StartNow {
                already_active: false,
            };
        }
        self.queue.push_back(ScheduledRefresh {
            repo_key: repo_key.to_string(),
            scope,
        });
        FullRefreshDecision::Queued
    }

    /// Release the slot held by `repo_key` and clear its priority marker.
    pub fn release(&mut self, repo_key: &str) {
        self.active.remove(repo_key);
        if self.priority_key.as_deref() == Some(repo_key) {
            self.priority_key = None;
        }
    }

    /// Remove active slots whose entities are no longer alive.
    pub fn prune_dead(&mut self, alive: impl Fn(&str) -> bool) -> usize {
        let before = self.active.len();
        self.active.retain(|key| alive(key));
        let removed = before - self.active.len();
        if let Some(priority) = self.priority_key.clone()
            && !self.active.contains(&priority)
            && !self.queue.iter().any(|q| q.repo_key == priority)
        {
            self.priority_key = None;
        }
        removed
    }

    /// Pop the next repository that may start now, reserving its slot.
    ///
    /// Returns `None` while the prioritized repository is active (holding back
    /// queued background refreshes), when the concurrency limit is reached, or
    /// when the queue is empty. Dead queue entries (entities dropped before
    /// starting) are skipped.
    pub fn take_startable(&mut self, alive: impl Fn(&str) -> bool) -> Option<ScheduledRefresh> {
        loop {
            if let Some(priority) = self.priority_key.clone() {
                if self.active.contains(&priority) {
                    return None;
                }
                if let Some(pos) = self.queue.iter().position(|q| q.repo_key == priority) {
                    let item = self.queue.remove(pos)?;
                    if !alive(&item.repo_key) {
                        continue;
                    }
                    self.active.insert(item.repo_key.clone());
                    return Some(item);
                }
                self.priority_key = None;
            }
            if self.active.len() >= self.max_concurrency {
                return None;
            }
            match self.queue.front() {
                Some(front) if !alive(&front.repo_key) => {
                    self.queue.pop_front();
                    continue;
                }
                None => return None,
                Some(_) => {}
            }
            let item = self.queue.pop_front()?;
            if self.active.contains(&item.repo_key) {
                continue;
            }
            self.active.insert(item.repo_key.clone());
            return Some(item);
        }
    }
}

/// Release `repo_key`'s gated full-refresh slot and start queued refreshes up
/// to the concurrency limit.
pub fn release_refresh_slot<C>(cx: &mut C, repo_key: &str)
where
    C: AppContext + BorrowAppContext,
{
    cx.update_global::<AppState, _>(|state, _| {
        state.refresh_scheduler.release(repo_key);
    });
    pump_refresh_scheduler(cx);
}

/// Abort/release `repo_key`'s slot when its entity was dropped mid-refresh,
/// then pump queued refreshes.
pub fn abort_refresh_slot<C>(cx: &mut C, repo_key: &str)
where
    C: AppContext + BorrowAppContext,
{
    cx.update_global::<AppState, _>(|state, _| {
        state.refresh_scheduler.release(repo_key);
    });
    pump_refresh_scheduler(cx);
}

/// Start queued full refreshes while capacity is available and no prioritized
/// repository is holding them back.
pub fn pump_refresh_scheduler<C>(cx: &mut C)
where
    C: AppContext + BorrowAppContext,
{
    loop {
        let next =
            cx.update_global::<AppState, Option<(Entity<RepoEntity>, RefreshScope)>>(|state, _| {
                let AppState {
                    config,
                    refresh_scheduler,
                    registry,
                    ..
                } = state;
                let max = config.config().effective_refresh_max_concurrency();
                refresh_scheduler.set_max_concurrency(max);
                let alive = |key: &str| registry.get(key).and_then(|w| w.upgrade()).is_some();
                refresh_scheduler.prune_dead(alive);
                let item = refresh_scheduler.take_startable(alive)?;
                let repo = registry.get(&item.repo_key).and_then(|w| w.upgrade())?;
                Some((repo, item.scope))
            });
        let Some((repo, scope)) = next else {
            break;
        };
        cx.update_entity(&repo, |repo, cx| {
            repo.begin_scheduled_refresh(scope, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: RefreshScope = RefreshScope::ALL;

    #[test]
    fn enforces_concurrency_limit_and_fifo_order() {
        let mut s = RefreshScheduler::new(2);
        assert_eq!(
            s.request_full("a", ALL, false),
            FullRefreshDecision::StartNow {
                already_active: false
            }
        );
        assert_eq!(
            s.request_full("b", ALL, false),
            FullRefreshDecision::StartNow {
                already_active: false
            }
        );
        assert_eq!(s.request_full("c", ALL, false), FullRefreshDecision::Queued);
        assert_eq!(s.request_full("d", ALL, false), FullRefreshDecision::Queued);
        assert_eq!(s.active_count(), 2);
        assert_eq!(s.queued_count(), 2);
        assert!(s.take_startable(|_| true).is_none());

        s.release("a");
        assert_eq!(
            s.take_startable(|_| true).map(|r| r.repo_key),
            Some("c".to_string())
        );
        assert_eq!(s.active_count(), 2);
        assert!(s.take_startable(|_| true).is_none());

        s.release("b");
        assert_eq!(
            s.take_startable(|_| true).map(|r| r.repo_key),
            Some("d".to_string())
        );
        assert_eq!(s.active_count(), 2);
        assert_eq!(s.queued_count(), 0);
    }

    #[test]
    fn priority_repo_starts_immediately_and_holds_others() {
        let mut s = RefreshScheduler::new(2);
        assert_eq!(
            s.request_full("active", ALL, true),
            FullRefreshDecision::StartNow {
                already_active: false
            }
        );
        // Background requests are queued even though a slot is free, because
        // the prioritized repository has not finished yet.
        assert_eq!(
            s.request_full("other1", ALL, false),
            FullRefreshDecision::Queued
        );
        assert_eq!(
            s.request_full("other2", ALL, false),
            FullRefreshDecision::Queued
        );
        assert!(s.take_startable(|_| true).is_none());

        s.release("active");
        let first = s.take_startable(|_| true).expect("other1 starts");
        let second = s.take_startable(|_| true).expect("other2 starts");
        assert_eq!(first.repo_key, "other1");
        assert_eq!(second.repo_key, "other2");
        assert!(s.take_startable(|_| true).is_none());
    }

    #[test]
    fn priority_lifts_queued_repo_and_preempts_full_slots() {
        let mut s = RefreshScheduler::new(1);
        assert_eq!(
            s.request_full("a", ALL, false),
            FullRefreshDecision::StartNow {
                already_active: false
            }
        );
        assert_eq!(s.request_full("b", ALL, false), FullRefreshDecision::Queued);
        assert_eq!(s.request_full("c", ALL, false), FullRefreshDecision::Queued);

        // Switching to c prioritizes it and removes it from the queue.
        assert_eq!(
            s.request_full("c", ALL, true),
            FullRefreshDecision::StartNow {
                already_active: false
            }
        );
        assert_eq!(s.queued_count(), 1);
        assert_eq!(s.priority_key(), Some("c"));

        // Releasing the previously active repo must not start b while c runs.
        s.release("a");
        assert!(s.take_startable(|_| true).is_none());

        // Once c finishes, b is the next to start.
        s.release("c");
        assert_eq!(
            s.take_startable(|_| true).map(|r| r.repo_key),
            Some("b".to_string())
        );
    }

    #[test]
    fn queued_scope_requests_merge_without_duplicating() {
        let mut s = RefreshScheduler::new(1);
        let _ = s.request_full("a", ALL, false);
        let status = RefreshScope::STATUS;
        let refs = RefreshScope::REFS;
        assert_eq!(
            s.request_full("b", status, false),
            FullRefreshDecision::Queued
        );
        assert_eq!(
            s.request_full("b", refs, false),
            FullRefreshDecision::Queued
        );
        assert_eq!(s.queued_count(), 1);

        s.release("a");
        let next = s.take_startable(|_| true).expect("b starts");
        assert_eq!(next.repo_key, "b");
        assert!(next.scope.contains(status));
        assert!(next.scope.contains(refs));
    }

    #[test]
    fn active_repo_merges_scope_without_new_slot() {
        let mut s = RefreshScheduler::new(1);
        let _ = s.request_full("a", ALL, false);
        assert_eq!(
            s.request_full("a", RefreshScope::STATUS, false),
            FullRefreshDecision::StartNow {
                already_active: true
            }
        );
        assert_eq!(s.active_count(), 1);
        assert_eq!(s.queued_count(), 0);
    }

    #[test]
    fn dead_queue_entries_are_skipped() {
        let mut s = RefreshScheduler::new(1);
        let _ = s.request_full("a", ALL, false);
        let _ = s.request_full("dead", ALL, false);
        let _ = s.request_full("live", ALL, false);
        s.release("a");
        let next = s.take_startable(|key| key != "dead").expect("live starts");
        assert_eq!(next.repo_key, "live");
        assert_eq!(s.queued_count(), 0);
    }

    #[test]
    fn prune_dead_frees_slots_and_clears_stale_priority() {
        let mut s = RefreshScheduler::new(1);
        let _ = s.request_full("a", ALL, true);
        let removed = s.prune_dead(|_| false);
        assert_eq!(removed, 1);
        assert_eq!(s.active_count(), 0);
        assert_eq!(s.priority_key(), None);
        assert_eq!(
            s.request_full("b", ALL, false),
            FullRefreshDecision::StartNow {
                already_active: false
            }
        );
    }
}
