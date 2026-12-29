//! Bitmask describing which repository domains need to be refreshed.

use std::ops::{BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

/// Domains of a repository's cached state that can be refreshed independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct RefreshScope(u8);

impl RefreshScope {
    /// Empty scope.
    pub const NONE: Self = Self(0);
    /// Working tree status (staged / unstaged / untracked / conflicted).
    pub const STATUS: Self = Self(1 << 0);
    /// References (branches, remote branches, tags, HEAD).
    pub const REFS: Self = Self(1 << 1);
    /// Commit graph history / badge map.
    pub const GRAPH: Self = Self(1 << 2);
    /// Stash list.
    pub const STASH: Self = Self(1 << 3);
    /// In-progress repository operation state (merge/rebase/cherry-pick/etc.).
    pub const OPERATION_STATE: Self = Self(1 << 4);
    /// Submodule listing / status.
    pub const SUBMODULES: Self = Self(1 << 5);
    /// All domains.
    pub const ALL: Self = Self(0b11_1111);

    /// Raw bit representation.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Construct from raw bits, dropping unknown bits.
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & 0b11_1111)
    }

    /// Returns `true` when no domain is selected.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` when every domain in `other` is present in `self`.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Union of two scopes.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Intersection of two scopes.
    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Insert all domains from `other` into `self`.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl BitOr for RefreshScope {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl BitOrAssign for RefreshScope {
    fn bitor_assign(&mut self, rhs: Self) {
        self.insert(rhs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmask_union_contains_and_intersect() {
        let mut scope = RefreshScope::STATUS | RefreshScope::REFS;
        assert!(scope.contains(RefreshScope::STATUS));
        assert!(scope.contains(RefreshScope::REFS));
        assert!(!scope.contains(RefreshScope::GRAPH));
        assert!(!scope.contains(RefreshScope::ALL));

        scope.insert(
            RefreshScope::GRAPH
                | RefreshScope::STASH
                | RefreshScope::OPERATION_STATE
                | RefreshScope::SUBMODULES,
        );
        assert_eq!(scope, RefreshScope::ALL);

        let subset = scope.intersect(RefreshScope::STATUS | RefreshScope::GRAPH);
        assert_eq!(
            subset.bits(),
            (RefreshScope::STATUS | RefreshScope::GRAPH).bits()
        );
        assert!(RefreshScope::NONE.is_empty());
        assert_eq!(RefreshScope::from_bits_truncate(0xFF), RefreshScope::ALL);
    }
}
