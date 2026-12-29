//! Incremental commit graph lane layout engine.
//!
//! [`GraphLayoutEngine`] consumes commits in topological order (children
//! before parents) and assigns lane columns, colors and connecting edges for
//! each row. It is completely UI-agnostic and can be unit tested on synthetic
//! histories.
//!
//! For rendering, every [`GraphRow`] describes:
//!
//! * the node position (`node_col`, `node_color`);
//! * optional incoming edges (from the top boundary into the node), outgoing
//!   edges (from the node down to parent lanes) and pass-through vertical
//!   lanes;
//! * the maximum column touched by the row (`max_col`).

use crate::gix_repo::CommitSummary;

/// Number of distinct lane colors in the semantic palette.
pub const LANE_COLOR_COUNT: u8 = 8;

/// Direction/role of an edge within a graph row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    /// A vertical line that neither enters nor leaves the row's node.
    PassThrough,
    /// A line from the row's top boundary into the commit node.
    Incoming,
    /// A line from the commit node down to the row's bottom boundary.
    Outgoing,
}

/// One painted connection inside a commit graph row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphEdge {
    /// Column at the top boundary (for `Incoming` / `PassThrough`) or the node
    /// column (for `Outgoing`).
    pub from_col: u16,
    /// Column at the bottom boundary (for `Outgoing` / `PassThrough`) or the
    /// node column (for `Incoming`).
    pub to_col: u16,
    /// Role of the edge.
    pub kind: EdgeKind,
    /// Semantic lane color index in `0..LANE_COLOR_COUNT`.
    pub color: u8,
}

/// Layout snapshot for a single commit row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRow {
    /// Full commit id this row represents.
    pub commit_id: String,
    /// Lane column of the commit node.
    pub node_col: u16,
    /// Semantic color index of the commit node.
    pub node_color: u8,
    /// `true` when the commit has two or more parents.
    pub is_merge: bool,
    /// Edges drawn inside this row.
    pub edges: Vec<GraphEdge>,
    /// Highest lane column touched in this row.
    pub max_col: u16,
}

/// Incremental lane-layout engine for commit history graphs.
#[derive(Debug, Default)]
pub struct GraphLayoutEngine {
    /// For each lane column, the commit id the lane is currently waiting for.
    active_lanes: Vec<Option<String>>,
    /// Semantic color index assigned to each lane column.
    lane_colors: Vec<u8>,
    /// Completed layout rows in insertion order.
    rows: Vec<GraphRow>,
    /// Fallback color cursor when all palette colors are in use.
    next_round_robin: u8,
}

impl GraphLayoutEngine {
    /// Create an empty engine.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset all lanes and rows.
    pub fn clear(&mut self) {
        self.active_lanes.clear();
        self.lane_colors.clear();
        self.rows.clear();
        self.next_round_robin = 0;
    }

    /// Number of layout rows produced so far.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Returns `true` when no commits have been processed yet.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// All produced rows in insertion order.
    pub fn rows(&self) -> &[GraphRow] {
        &self.rows
    }

    /// `O(1)` access to a single produced row.
    pub fn row(&self, index: usize) -> Option<&GraphRow> {
        self.rows.get(index)
    }

    /// Number of lanes currently waiting for a future commit.
    pub fn active_lane_count(&self) -> usize {
        self.active_lanes
            .iter()
            .filter(|lane| lane.is_some())
            .count()
    }

    /// Process a batch of commits (in topological order) and return the range
    /// of newly produced row indices.
    pub fn push_batch(&mut self, commits: &[CommitSummary]) -> std::ops::Range<usize> {
        let start = self.rows.len();
        for commit in commits {
            self.push(commit);
        }
        start..self.rows.len()
    }

    /// Process a single commit and append one [`GraphRow`].
    pub fn push(&mut self, commit: &CommitSummary) -> &GraphRow {
        // 1. Lanes already waiting for this commit.
        let matching: Vec<usize> = self
            .active_lanes
            .iter()
            .enumerate()
            .filter_map(|(index, lane)| {
                (lane.as_deref() == Some(commit.id.as_str())).then_some(index)
            })
            .collect();

        // 2. Pass-through lanes: lanes that do not point at this commit carry
        //    straight through the row untouched. Computed before mutating
        //    `active_lanes` so we never need to clone it.
        let mut edges: Vec<GraphEdge> = Vec::new();
        for (col, lane) in self.active_lanes.iter().enumerate() {
            if let Some(expected) = lane
                && expected != &commit.id
            {
                edges.push(GraphEdge {
                    from_col: col as u16,
                    to_col: col as u16,
                    kind: EdgeKind::PassThrough,
                    color: self.lane_colors[col],
                });
            }
        }

        // 3. Node column: leftmost waiting lane, or a fresh lane for a new tip
        //    (initial commit / branch tip not yet known).
        let node_col = if let Some(&first) = matching.first() {
            first
        } else {
            let slot = self.allocate_lane_slot();
            let color = self.next_color();
            self.lane_colors[slot] = color;
            slot
        };
        let node_color = self.lane_colors[node_col];

        // 4. Consume every lane that was waiting for this commit and draw
        //    incoming edges converging into the node.
        for &col in &matching {
            self.active_lanes[col] = None;
        }
        for &col in &matching {
            edges.push(GraphEdge {
                from_col: col as u16,
                to_col: node_col as u16,
                kind: EdgeKind::Incoming,
                color: self.lane_colors[col],
            });
        }

        // 5. Assign parents to lanes and draw outgoing edges.
        for (parent_index, parent) in commit.parent_ids.iter().enumerate() {
            if let Some(target) = self
                .active_lanes
                .iter()
                .position(|lane| lane.as_deref() == Some(parent.as_str()))
            {
                // Parent already has a lane: merge into it.
                edges.push(GraphEdge {
                    from_col: node_col as u16,
                    to_col: target as u16,
                    kind: EdgeKind::Outgoing,
                    color: self.lane_colors[target],
                });
            } else if parent_index == 0 {
                // First parent continues in the node's own lane and color.
                self.active_lanes[node_col] = Some(parent.clone());
                edges.push(GraphEdge {
                    from_col: node_col as u16,
                    to_col: node_col as u16,
                    kind: EdgeKind::Outgoing,
                    color: node_color,
                });
            } else {
                // Additional merge parents get a fresh (or recycled) lane.
                let slot = self.allocate_lane_slot();
                let color = self.next_color();
                self.lane_colors[slot] = color;
                self.active_lanes[slot] = Some(parent.clone());
                edges.push(GraphEdge {
                    from_col: node_col as u16,
                    to_col: slot as u16,
                    kind: EdgeKind::Outgoing,
                    color,
                });
            }
        }

        let max_col = edges
            .iter()
            .map(|edge| edge.from_col.max(edge.to_col))
            .max()
            .map_or(node_col as u16, |max| max.max(node_col as u16));

        self.rows.push(GraphRow {
            commit_id: commit.id.clone(),
            node_col: node_col as u16,
            node_color,
            is_merge: commit.parent_ids.len() > 1,
            edges,
            max_col,
        });
        self.rows.last().expect("row was just pushed")
    }

    /// Find the leftmost inactive lane slot, or append a new one.
    fn allocate_lane_slot(&mut self) -> usize {
        if let Some(index) = self.active_lanes.iter().position(Option::is_none) {
            return index;
        }
        self.active_lanes.push(None);
        self.lane_colors.push(0);
        self.active_lanes.len() - 1
    }

    /// Pick the smallest palette color not used by any currently active lane.
    fn next_color(&mut self) -> u8 {
        for candidate in 0..LANE_COLOR_COUNT {
            let in_use = self.lane_colors.iter().enumerate().any(|(index, color)| {
                self.active_lanes.get(index).is_some_and(Option::is_some) && *color == candidate
            });
            if !in_use {
                return candidate;
            }
        }
        self.next_round_robin = (self.next_round_robin + 1) % LANE_COLOR_COUNT;
        self.next_round_robin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &[&str]) -> CommitSummary {
        CommitSummary {
            id: id.to_string(),
            short_id: id.chars().take(7).collect(),
            parent_ids: parents.iter().map(|parent| parent.to_string()).collect(),
            author_name: "Test".to_string(),
            author_email: "test@example.com".to_string(),
            author_timestamp: 0,
            summary: format!("commit {id}"),
        }
    }

    fn edge(from_col: u16, to_col: u16, kind: EdgeKind, color: u8) -> GraphEdge {
        GraphEdge {
            from_col,
            to_col,
            kind,
            color,
        }
    }

    #[test]
    fn linear_history_stays_in_single_lane() {
        let mut engine = GraphLayoutEngine::new();
        let commits = vec![
            commit("c3", &["c2"]),
            commit("c2", &["c1"]),
            commit("c1", &[]),
        ];
        let range = engine.push_batch(&commits);
        assert_eq!(range, 0..3);
        assert_eq!(engine.len(), 3);

        let r0 = engine.row(0).unwrap();
        assert_eq!((r0.node_col, r0.max_col, r0.is_merge), (0, 0, false));
        assert_eq!(r0.edges, vec![edge(0, 0, EdgeKind::Outgoing, 0)]);

        let r1 = engine.row(1).unwrap();
        assert_eq!((r1.node_col, r1.max_col), (0, 0));
        assert_eq!(r1.node_color, 0);
        assert_eq!(
            r1.edges,
            vec![
                edge(0, 0, EdgeKind::Incoming, 0),
                edge(0, 0, EdgeKind::Outgoing, 0),
            ]
        );

        let r2 = engine.row(2).unwrap();
        assert_eq!((r2.node_col, r2.max_col), (0, 0));
        assert_eq!(r2.edges, vec![edge(0, 0, EdgeKind::Incoming, 0)]);
        assert_eq!(engine.active_lane_count(), 0);
    }

    #[test]
    fn branch_split_and_merge_converge_back_to_single_lane() {
        let mut engine = GraphLayoutEngine::new();
        let commits = vec![
            commit("M", &["A", "B"]),
            commit("A", &["Base"]),
            commit("B", &["Base"]),
            commit("Base", &[]),
        ];
        engine.push_batch(&commits);

        let merge = engine.row(0).unwrap();
        assert!(merge.is_merge);
        assert_eq!((merge.node_col, merge.max_col), (0, 1));
        assert_eq!(
            merge.edges,
            vec![
                edge(0, 0, EdgeKind::Outgoing, 0),
                edge(0, 1, EdgeKind::Outgoing, 1),
            ]
        );

        let branch_a = engine.row(1).unwrap();
        assert_eq!(
            branch_a.edges,
            vec![
                edge(1, 1, EdgeKind::PassThrough, 1),
                edge(0, 0, EdgeKind::Incoming, 0),
                edge(0, 0, EdgeKind::Outgoing, 0),
            ]
        );

        let branch_b = engine.row(2).unwrap();
        assert_eq!((branch_b.node_col, branch_b.node_color), (1, 1));
        assert_eq!(
            branch_b.edges,
            vec![
                edge(0, 0, EdgeKind::PassThrough, 0),
                edge(1, 1, EdgeKind::Incoming, 1),
                edge(1, 0, EdgeKind::Outgoing, 0),
            ],
            "second branch merges back into the base lane"
        );

        let base = engine.row(3).unwrap();
        assert_eq!((base.node_col, base.max_col), (0, 0));
        assert_eq!(base.edges, vec![edge(0, 0, EdgeKind::Incoming, 0)]);
        assert_eq!(engine.active_lane_count(), 0, "all lanes closed at root");
    }

    #[test]
    fn octopus_merge_connects_all_three_parents() {
        let mut engine = GraphLayoutEngine::new();
        let commits = vec![
            commit("O", &["P1", "P2", "P3"]),
            commit("P1", &["Root"]),
            commit("P2", &["Root"]),
            commit("P3", &["Root"]),
            commit("Root", &[]),
        ];
        engine.push_batch(&commits);

        let octopus = engine.row(0).unwrap();
        assert!(octopus.is_merge);
        assert_eq!(octopus.max_col, 2, "three parent lanes: 0, 1, 2");
        let outgoing: Vec<u16> = octopus
            .edges
            .iter()
            .filter(|edge| edge.kind == EdgeKind::Outgoing)
            .map(|edge| edge.to_col)
            .collect();
        assert_eq!(outgoing, vec![0, 1, 2]);
        for parent_index in 1..4 {
            let row = engine.row(parent_index).unwrap();
            assert_eq!(
                row.edges
                    .iter()
                    .filter(|edge| edge.kind == EdgeKind::Incoming)
                    .count(),
                1,
                "each parent row receives one incoming edge"
            );
        }
        let root = engine.row(4).unwrap();
        assert_eq!((root.node_col, root.max_col), (0, 0));
        assert_eq!(engine.active_lane_count(), 0);
    }

    #[test]
    fn orphan_branch_without_common_ancestor_reuses_freed_lane() {
        let mut engine = GraphLayoutEngine::new();
        let commits = vec![
            commit("main-2", &["main-1"]),
            commit("main-1", &[]),
            commit("orphan-2", &["orphan-1"]),
            commit("orphan-1", &[]),
        ];
        engine.push_batch(&commits);

        let orphan_tip = engine.row(2).unwrap();
        assert_eq!(
            (orphan_tip.node_col, orphan_tip.max_col),
            (0, 0),
            "orphan tip starts in the recycled lane 0"
        );
        assert_eq!(orphan_tip.edges, vec![edge(0, 0, EdgeKind::Outgoing, 0)]);
        let orphan_root = engine.row(3).unwrap();
        assert_eq!(orphan_root.edges, vec![edge(0, 0, EdgeKind::Incoming, 0)]);
        assert_eq!(engine.active_lane_count(), 0);
    }

    fn branching_fixture() -> Vec<CommitSummary> {
        vec![
            commit("c12", &["c11", "side-2"]),
            commit("c11", &["c10"]),
            commit("side-2", &["side-1"]),
            commit("c10", &["c9"]),
            commit("side-1", &["c7"]),
            commit("c9", &["c8"]),
            commit("c8", &["c7"]),
            commit("c7", &["c6", "other-1"]),
            commit("other-1", &["c4"]),
            commit("c6", &["c5"]),
            commit("c5", &["c4"]),
            commit("c4", &["c3"]),
            commit("c3", &["c2"]),
            commit("c2", &["c1"]),
            commit("c1", &[]),
        ]
    }

    #[test]
    fn incremental_batches_match_single_batch_layout() {
        let commits = branching_fixture();

        let mut whole = GraphLayoutEngine::new();
        whole.push_batch(&commits);

        let mut chunked = GraphLayoutEngine::new();
        chunked.push_batch(&commits[..4]);
        chunked.push_batch(&commits[4..9]);
        chunked.push_batch(&commits[9..]);

        assert_eq!(chunked.rows(), whole.rows());
        assert_eq!(chunked.active_lane_count(), whole.active_lane_count());
        assert_eq!(whole.active_lane_count(), 0);
        for row in whole.rows() {
            for edge in &row.edges {
                assert!(edge.color < LANE_COLOR_COUNT);
                assert!(edge.from_col <= row.max_col && edge.to_col <= row.max_col);
            }
            assert!(row.node_col <= row.max_col);
        }
    }
}
