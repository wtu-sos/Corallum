//! WinMerge-inspired lossless 3-way Diff3 merge engine built on `similar`.
//!
//! Features:
//! * Diff3 interval merging (`Base -> Ours`, `Base -> Theirs`) with false
//!   conflict elimination (`Ours == Theirs` auto-resolves as `AutoBothEqual`).
//! * Optional `ignore_whitespace` and `ignore_eol` (CRLF vs LF) comparison
//!   modes while strictly preserving the file's original line endings and
//!   trailing-newline flag on serialization.
//! * Ghost Line (`AlignedCell::Ghost`) projection producing a 1:1 row table
//!   across `Ours`, `Base`, and `Theirs` panes for synchronized scrolling.
//! * Token-level intra-line diff highlight ranges for modified/conflicting
//!   line pairs.
//! * Non-text conflict classification (`ModifyDelete`, `Binary`, `Submodule`).

use std::ops::Range;

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

use crate::gix_repo::{GixRepo, RepoError};
use crate::status::StatusEntry;

/// Maximum blob size read per conflict stage (4 MiB).
pub const MAX_MERGE_BLOB_BYTES: usize = 4 * 1024 * 1024;
/// Maximum line length eligible for intra-line word diffing.
const MAX_INTRALINE_CHARS: usize = 2048;

/// Detected dominant line ending of a text buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DominantEol {
    #[default]
    Lf,
    CrLf,
}

impl DominantEol {
    /// Raw separator bytes for serialization.
    pub fn as_str(self) -> &'static str {
        match self {
            DominantEol::Lf => "\n",
            DominantEol::CrLf => "\r\n",
        }
    }
}

/// Comparison normalization options applied *only* during diffing (never
/// mutating stored original lines or output line endings).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeCompareOptions {
    /// Collapse/ignore horizontal whitespace differences when comparing lines.
    pub ignore_whitespace: bool,
    /// Ignore CRLF vs LF differences when comparing lines.
    pub ignore_eol: bool,
}

/// High-level conflict category for a conflicted `StatusEntry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictKind {
    /// Standard 3-way text merge (`UU`, `AA`, etc.).
    Text,
    /// Modify/Delete conflict (`UD` or `DU`).
    ModifyDelete {
        /// `true` when Ours modified and Theirs deleted (`UD`).
        ours_modified: bool,
    },
    /// Binary conflict with byte sizes and optional OIDs.
    Binary {
        ours_bytes: Vec<u8>,
        theirs_bytes: Vec<u8>,
        ours_oid: Option<String>,
        theirs_oid: Option<String>,
    },
    /// Submodule pointer conflict (commit OIDs differ).
    Submodule {
        base_oid: Option<String>,
        ours_oid: Option<String>,
        theirs_oid: Option<String>,
    },
}

/// Resolution state chosen for a conflicting [`MergeBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockResolution {
    /// Not yet resolved by the user.
    #[default]
    Unresolved,
    /// Keep `Ours` lines.
    Ours,
    /// Keep `Theirs` lines.
    Theirs,
    /// Keep `Ours` followed by `Theirs`.
    BothOursFirst,
    /// Keep `Theirs` followed by `Ours`.
    BothTheirsFirst,
    /// Custom user-edited replacement lines.
    Custom(Vec<String>),
}

/// Classification of one merged interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeBlockKind {
    /// Identical across all 3 sides.
    Unchanged,
    /// Changed only in `Ours`.
    AutoOurs,
    /// Changed only in `Theirs`.
    AutoTheirs,
    /// Changed identically in both `Ours` and `Theirs` (false conflict eliminated).
    AutoBothEqual,
    /// True conflict requiring user resolution.
    Conflict,
}

/// One contiguous region of a 3-way merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeBlock {
    /// Block kind.
    pub kind: MergeBlockKind,
    /// Raw lines from `Base` (without trailing newline bytes).
    pub base_lines: Vec<String>,
    /// Raw lines from `Ours`.
    pub ours_lines: Vec<String>,
    /// Raw lines from `Theirs`.
    pub theirs_lines: Vec<String>,
    /// Resolution state (meaningful when `kind == MergeBlockKind::Conflict`).
    pub resolution: BlockResolution,
}

impl MergeBlock {
    /// Returns `true` when this block is a conflict still awaiting resolution.
    pub fn is_unresolved(&self) -> bool {
        self.kind == MergeBlockKind::Conflict && self.resolution == BlockResolution::Unresolved
    }

    /// Resolve the lines contributed by this block to the final merged output.
    pub fn resolved_lines(&self) -> Vec<String> {
        match self.kind {
            MergeBlockKind::Unchanged
            | MergeBlockKind::AutoOurs
            | MergeBlockKind::AutoBothEqual => self.ours_lines.clone(),
            MergeBlockKind::AutoTheirs => self.theirs_lines.clone(),
            MergeBlockKind::Conflict => match &self.resolution {
                BlockResolution::Unresolved => {
                    let mut out =
                        Vec::with_capacity(self.ours_lines.len() + self.theirs_lines.len() + 3);
                    out.push("<<<<<<< OURS".to_string());
                    out.extend(self.ours_lines.iter().cloned());
                    out.push("=======".to_string());
                    out.extend(self.theirs_lines.iter().cloned());
                    out.push(">>>>>>> THEIRS".to_string());
                    out
                }
                BlockResolution::Ours => self.ours_lines.clone(),
                BlockResolution::Theirs => self.theirs_lines.clone(),
                BlockResolution::BothOursFirst => {
                    let mut out = self.ours_lines.clone();
                    out.extend(self.theirs_lines.iter().cloned());
                    out
                }
                BlockResolution::BothTheirsFirst => {
                    let mut out = self.theirs_lines.clone();
                    out.extend(self.ours_lines.iter().cloned());
                    out
                }
                BlockResolution::Custom(lines) => lines.clone(),
            },
        }
    }
}

/// One cell in a synchronized [`AlignedRow`] (WinMerge Ghost Line model).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlignedCell {
    /// Real source line.
    Line {
        /// 1-based line number in this side's buffer.
        lineno: usize,
        /// Line text without line-ending bytes.
        text: String,
        /// Byte ranges to highlight as intra-line word differences.
        highlights: Vec<Range<usize>>,
    },
    /// Virtual placeholder inserted so all three panes align 1:1 vertically.
    Ghost,
}

/// One synchronized visual row across `Ours`, `Base`, and `Theirs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignedRow {
    /// Index into [`MergeDocument::blocks`].
    pub block_index: usize,
    /// Kind of block this row belongs to.
    pub block_kind: MergeBlockKind,
    /// `Ours` cell (left pane).
    pub ours: AlignedCell,
    /// `Base` cell (middle pane).
    pub base: AlignedCell,
    /// `Theirs` cell (right pane).
    pub theirs: AlignedCell,
}

/// Complete 3-way merge session document.
#[derive(Debug, Clone)]
pub struct MergeDocument {
    /// Conflict classification.
    pub kind: ConflictKind,
    /// Original raw text buffers (for re-running diff when compare options change).
    pub base_raw: String,
    pub ours_raw: String,
    pub theirs_raw: String,
    /// Dominant line ending detected for lossless write-back.
    pub output_eol: DominantEol,
    /// Whether the final output should end with a trailing newline.
    pub trailing_newline: bool,
    /// Merged interval blocks.
    pub blocks: Vec<MergeBlock>,
    /// Synchronized aligned rows across all 3 panes.
    pub aligned_rows: Vec<AlignedRow>,
    /// Active comparison options.
    pub options: MergeCompareOptions,
}

impl MergeDocument {
    /// Build a 3-way text merge document from raw `Base`, `Ours`, and `Theirs`
    /// text strings (with token-level intra-line highlights).
    pub fn from_texts(base: &str, ours: &str, theirs: &str, options: MergeCompareOptions) -> Self {
        Self::from_texts_with_intraline(base, ours, theirs, options, true)
    }

    /// Build a 3-way text merge document, optionally skipping intra-line word
    /// diff computation when the caller does not render highlights.
    pub fn from_texts_with_intraline(
        base: &str,
        ours: &str,
        theirs: &str,
        options: MergeCompareOptions,
        compute_intraline: bool,
    ) -> Self {
        let output_eol = detect_dominant_eol(ours)
            .or_else(|| detect_dominant_eol(theirs))
            .or_else(|| detect_dominant_eol(base))
            .unwrap_or(DominantEol::Lf);
        let trailing_newline = ours.ends_with('\n') || theirs.ends_with('\n');

        let blocks = compute_merge_blocks(base, ours, theirs, options);
        let aligned_rows = build_aligned_rows(&blocks, options, compute_intraline);

        Self {
            kind: ConflictKind::Text,
            base_raw: base.to_string(),
            ours_raw: ours.to_string(),
            theirs_raw: theirs.to_string(),
            output_eol,
            trailing_newline,
            blocks,
            aligned_rows,
            options,
        }
    }

    /// Load a conflicted [`StatusEntry`] directly from `GixRepo` object IDs
    /// (zero `git show` subprocesses), computing intra-line highlights.
    pub fn from_status_entry(
        gix: &GixRepo,
        entry: &StatusEntry,
        options: MergeCompareOptions,
    ) -> Result<Self, RepoError> {
        Self::from_status_entry_inner(gix, entry, options, true)
    }

    /// Same as [`from_status_entry`](Self::from_status_entry), skipping
    /// intra-line word diff computation for faster UI loading when highlights
    /// are not displayed.
    pub fn from_status_entry_lite(
        gix: &GixRepo,
        entry: &StatusEntry,
        options: MergeCompareOptions,
    ) -> Result<Self, RepoError> {
        Self::from_status_entry_inner(gix, entry, options, false)
    }

    fn from_status_entry_inner(
        gix: &GixRepo,
        entry: &StatusEntry,
        options: MergeCompareOptions,
        compute_intraline: bool,
    ) -> Result<Self, RepoError> {
        let code = entry.code();
        if code == "UD" || code == "DU" {
            let ours_bytes = read_stage_opt(gix, entry.stage2_oid.as_deref())?;
            let theirs_bytes = read_stage_opt(gix, entry.stage3_oid.as_deref())?;
            let base_bytes = read_stage_opt(gix, entry.stage1_oid.as_deref())?;
            let mut doc = Self::from_texts_with_intraline(
                &String::from_utf8_lossy(&base_bytes),
                &String::from_utf8_lossy(&ours_bytes),
                &String::from_utf8_lossy(&theirs_bytes),
                options,
                compute_intraline,
            );
            doc.kind = ConflictKind::ModifyDelete {
                ours_modified: code == "UD",
            };
            return Ok(doc);
        }

        let base_bytes = read_stage_opt(gix, entry.stage1_oid.as_deref())?;
        let ours_bytes = read_stage_opt(gix, entry.stage2_oid.as_deref())?;
        let theirs_bytes = read_stage_opt(gix, entry.stage3_oid.as_deref())?;

        if is_binary(&base_bytes) || is_binary(&ours_bytes) || is_binary(&theirs_bytes) {
            return Ok(Self {
                kind: ConflictKind::Binary {
                    ours_bytes,
                    theirs_bytes,
                    ours_oid: entry.stage2_oid.clone(),
                    theirs_oid: entry.stage3_oid.clone(),
                },
                base_raw: String::new(),
                ours_raw: String::new(),
                theirs_raw: String::new(),
                output_eol: DominantEol::Lf,
                trailing_newline: false,
                blocks: Vec::new(),
                aligned_rows: Vec::new(),
                options,
            });
        }

        Ok(Self::from_texts_with_intraline(
            &String::from_utf8_lossy(&base_bytes),
            &String::from_utf8_lossy(&ours_bytes),
            &String::from_utf8_lossy(&theirs_bytes),
            options,
            compute_intraline,
        ))
    }

    /// Recompute blocks and Ghost Line rows with new comparison options.
    pub fn recompute(&mut self, options: MergeCompareOptions) {
        self.recompute_inner(options, true);
    }

    /// Same as [`recompute`](Self::recompute), skipping intra-line word diff
    /// computation.
    pub fn recompute_lite(&mut self, options: MergeCompareOptions) {
        self.recompute_inner(options, false);
    }

    fn recompute_inner(&mut self, options: MergeCompareOptions, compute_intraline: bool) {
        self.options = options;
        if self.kind == ConflictKind::Text {
            self.blocks =
                compute_merge_blocks(&self.base_raw, &self.ours_raw, &self.theirs_raw, options);
            self.aligned_rows = build_aligned_rows(&self.blocks, options, compute_intraline);
        }
    }

    /// Number of conflict blocks still unresolved.
    pub fn unresolved_count(&self) -> usize {
        self.blocks.iter().filter(|b| b.is_unresolved()).count()
    }

    /// Total number of conflict blocks (resolved or unresolved).
    pub fn total_conflict_count(&self) -> usize {
        self.blocks
            .iter()
            .filter(|b| b.kind == MergeBlockKind::Conflict)
            .count()
    }

    /// Indices of all `MergeBlock`s that are true conflicts.
    pub fn conflict_block_indices(&self) -> Vec<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.kind == MergeBlockKind::Conflict)
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Set the resolution for `block_index`.
    pub fn resolve_block(&mut self, block_index: usize, resolution: BlockResolution) -> bool {
        if let Some(block) = self.blocks.get_mut(block_index)
            && block.kind == MergeBlockKind::Conflict
        {
            block.resolution = resolution;
            true
        } else {
            false
        }
    }

    /// Serialize the merged output preserving exact `output_eol` and trailing
    /// newline flag.
    pub fn render_output(&self) -> String {
        let mut lines = Vec::new();
        for block in &self.blocks {
            lines.extend(block.resolved_lines());
        }
        if lines.is_empty() {
            return String::new();
        }
        let mut out = lines.join(self.output_eol.as_str());
        if self.trailing_newline {
            out.push_str(self.output_eol.as_str());
        }
        out
    }

    /// Find the first `aligned_rows` index belonging to `block_index`.
    pub fn first_row_of_block(&self, block_index: usize) -> Option<usize> {
        self.aligned_rows
            .iter()
            .position(|row| row.block_index == block_index)
    }
}

fn read_stage_opt(gix: &GixRepo, oid: Option<&str>) -> Result<Vec<u8>, RepoError> {
    match oid {
        Some(hex) => {
            let (bytes, _, _) = gix.read_oid_blob(hex, MAX_MERGE_BLOB_BYTES)?;
            Ok(bytes)
        }
        None => Ok(Vec::new()),
    }
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(8192)].contains(&0)
}

fn detect_dominant_eol(text: &str) -> Option<DominantEol> {
    if text.contains("\r\n") {
        Some(DominantEol::CrLf)
    } else if text.contains('\n') {
        Some(DominantEol::Lf)
    } else {
        None
    }
}

/// Split text into raw lines without trailing `\r\n` or `\n`.
fn split_lines_raw(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n')
        .enumerate()
        .filter(|(idx, line)| {
            // Drop the trailing empty element produced by a terminating `\n`.
            !(*idx > 0
                && line.is_empty()
                && text.ends_with('\n')
                && *idx == text.matches('\n').count())
        })
        .map(|(_, line)| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect()
}

/// Normalize a single line for comparison according to `options`.
fn normalize_line(line: &str, options: MergeCompareOptions) -> String {
    let mut s = if options.ignore_eol {
        line.trim_end_matches('\r').to_string()
    } else {
        line.to_string()
    };
    if options.ignore_whitespace {
        s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    s
}

/// Normalize a slice of raw lines into comparable keys.
fn normalize_lines(lines: &[String], options: MergeCompareOptions) -> Vec<String> {
    lines.iter().map(|l| normalize_line(l, options)).collect()
}

#[derive(Debug, Clone)]
struct EditHunk {
    /// `[base_start..base_end]` in Base line indices.
    base_start: usize,
    base_end: usize,
    /// Ending index in Ours/Theirs line indices.
    side_end: usize,
}

fn collect_edit_hunks(base_norm: &[String], side_norm: &[String]) -> Vec<EditHunk> {
    let base_refs: Vec<&str> = base_norm.iter().map(String::as_str).collect();
    let side_refs: Vec<&str> = side_norm.iter().map(String::as_str).collect();
    let diff = TextDiff::from_slices(&base_refs, &side_refs);

    let mut hunks = Vec::new();
    for op in diff.ops() {
        if op.tag() == similar::DiffTag::Equal {
            continue;
        }
        let old = op.old_range();
        let new = op.new_range();
        hunks.push(EditHunk {
            base_start: old.start,
            base_end: old.end,
            side_end: new.end,
        });
    }
    hunks
}

/// Merge `Base -> Ours` and `Base -> Theirs` edits into contiguous
/// [`MergeBlock`]s using Diff3 interval clustering.
fn compute_merge_blocks(
    base_raw: &str,
    ours_raw: &str,
    theirs_raw: &str,
    options: MergeCompareOptions,
) -> Vec<MergeBlock> {
    let base = split_lines_raw(base_raw);
    let ours = split_lines_raw(ours_raw);
    let theirs = split_lines_raw(theirs_raw);

    let base_norm = normalize_lines(&base, options);
    let ours_norm = normalize_lines(&ours, options);
    let theirs_norm = normalize_lines(&theirs, options);

    // Special case: empty base (e.g. AA both-added conflict).
    if base.is_empty() {
        if ours_norm == theirs_norm {
            return vec![MergeBlock {
                kind: if ours.is_empty() {
                    MergeBlockKind::Unchanged
                } else {
                    MergeBlockKind::AutoBothEqual
                },
                base_lines: Vec::new(),
                ours_lines: ours,
                theirs_lines: theirs,
                resolution: BlockResolution::Unresolved,
            }];
        }
        return vec![MergeBlock {
            kind: MergeBlockKind::Conflict,
            base_lines: Vec::new(),
            ours_lines: ours,
            theirs_lines: theirs,
            resolution: BlockResolution::Unresolved,
        }];
    }

    let ours_hunks = collect_edit_hunks(&base_norm, &ours_norm);
    let theirs_hunks = collect_edit_hunks(&base_norm, &theirs_norm);

    let mut blocks = Vec::new();
    let mut base_pos = 0usize;
    let mut ours_pos = 0usize;
    let mut theirs_pos = 0usize;
    let mut oi = 0usize;
    let mut ti = 0usize;

    while oi < ours_hunks.len() || ti < theirs_hunks.len() {
        let next_start = match (ours_hunks.get(oi), theirs_hunks.get(ti)) {
            (Some(a), Some(b)) => a.base_start.min(b.base_start),
            (Some(a), None) => a.base_start,
            (None, Some(b)) => b.base_start,
            (None, None) => unreachable!(),
        };

        // Emit unchanged context leading up to the next edit cluster.
        if next_start > base_pos {
            let len = next_start - base_pos;
            blocks.push(MergeBlock {
                kind: MergeBlockKind::Unchanged,
                base_lines: base[base_pos..next_start].to_vec(),
                ours_lines: ours[ours_pos..ours_pos + len].to_vec(),
                theirs_lines: theirs[theirs_pos..theirs_pos + len].to_vec(),
                resolution: BlockResolution::Unresolved,
            });
            base_pos = next_start;
            ours_pos += len;
            theirs_pos += len;
        }

        // Grow cluster across any overlapping edits on either side.
        let cluster_base_start = base_pos;
        let mut cluster_base_end = base_pos;
        let mut has_ours = false;
        let mut has_theirs = false;
        let mut first_advance = true;

        loop {
            let mut advanced = false;
            if let Some(h) = ours_hunks.get(oi)
                && (h.base_start < cluster_base_end
                    || (first_advance && h.base_start == cluster_base_start)
                    || (h.base_start == cluster_base_end
                        && h.base_start == h.base_end
                        && !has_ours
                        && h.base_start == cluster_base_start))
            {
                cluster_base_end = cluster_base_end.max(h.base_end);
                has_ours = true;
                oi += 1;
                advanced = true;
            }
            if let Some(h) = theirs_hunks.get(ti)
                && (h.base_start < cluster_base_end
                    || (first_advance && h.base_start == cluster_base_start)
                    || (h.base_start == cluster_base_end
                        && h.base_start == h.base_end
                        && !has_theirs
                        && h.base_start == cluster_base_start))
            {
                cluster_base_end = cluster_base_end.max(h.base_end);
                has_theirs = true;
                ti += 1;
                advanced = true;
            }
            first_advance = false;
            if !advanced {
                break;
            }
        }

        let base_slice = &base[cluster_base_start..cluster_base_end];
        let ours_end = ours_pos_after(&ours_hunks[..oi], cluster_base_end, ours_pos, base_pos);
        let theirs_end =
            theirs_pos_after(&theirs_hunks[..ti], cluster_base_end, theirs_pos, base_pos);
        let ours_end = ours_end.min(ours.len());
        let theirs_end = theirs_end.min(theirs.len());

        let ours_slice = &ours[ours_pos..ours_end];
        let theirs_slice = &theirs[theirs_pos..theirs_end];

        let kind = match (has_ours, has_theirs) {
            (true, false) => MergeBlockKind::AutoOurs,
            (false, true) => MergeBlockKind::AutoTheirs,
            (true, true) => {
                if normalize_lines(ours_slice, options) == normalize_lines(theirs_slice, options) {
                    MergeBlockKind::AutoBothEqual
                } else {
                    MergeBlockKind::Conflict
                }
            }
            (false, false) => MergeBlockKind::Unchanged,
        };

        blocks.push(MergeBlock {
            kind,
            base_lines: base_slice.to_vec(),
            ours_lines: ours_slice.to_vec(),
            theirs_lines: theirs_slice.to_vec(),
            resolution: BlockResolution::Unresolved,
        });

        base_pos = cluster_base_end;
        ours_pos = ours_end;
        theirs_pos = theirs_end;
    }

    // Trailing unchanged lines.
    if base_pos < base.len() {
        let len = base.len() - base_pos;
        blocks.push(MergeBlock {
            kind: MergeBlockKind::Unchanged,
            base_lines: base[base_pos..].to_vec(),
            ours_lines: ours[ours_pos..(ours_pos + len).min(ours.len())].to_vec(),
            theirs_lines: theirs[theirs_pos..(theirs_pos + len).min(theirs.len())].to_vec(),
            resolution: BlockResolution::Unresolved,
        });
    }

    blocks
}

fn ours_pos_after(
    hunks: &[EditHunk],
    cluster_base_end: usize,
    current: usize,
    base_pos: usize,
) -> usize {
    if let Some(last) = hunks.last()
        && last.base_end >= base_pos
    {
        return last.side_end + cluster_base_end.saturating_sub(last.base_end);
    }
    current + cluster_base_end.saturating_sub(base_pos)
}

fn theirs_pos_after(
    hunks: &[EditHunk],
    cluster_base_end: usize,
    current: usize,
    base_pos: usize,
) -> usize {
    ours_pos_after(hunks, cluster_base_end, current, base_pos)
}

/// Project [`MergeBlock`]s into a 1:1 synchronized row table with WinMerge
/// Ghost Line placeholders and intra-line word highlight ranges.
fn build_aligned_rows(
    blocks: &[MergeBlock],
    _options: MergeCompareOptions,
    compute_intraline: bool,
) -> Vec<AlignedRow> {
    let mut rows = Vec::new();
    let mut ours_ln = 1usize;
    let mut base_ln = 1usize;
    let mut theirs_ln = 1usize;

    for (block_index, block) in blocks.iter().enumerate() {
        let max_len = block
            .ours_lines
            .len()
            .max(block.base_lines.len())
            .max(block.theirs_lines.len());
        for i in 0..max_len {
            let b_text = block.base_lines.get(i);
            let o_text = block.ours_lines.get(i);
            let t_text = block.theirs_lines.get(i);

            let (ours_hl, base_hl_ours) = if compute_intraline
                && block.kind != MergeBlockKind::Unchanged
                && let (Some(o), Some(b)) = (o_text, b_text)
            {
                intra_line_highlights(b, o)
            } else {
                (Vec::new(), Vec::new())
            };
            let (theirs_hl, _) = if compute_intraline
                && block.kind != MergeBlockKind::Unchanged
                && let (Some(t), Some(b)) = (t_text, b_text)
            {
                intra_line_highlights(b, t)
            } else if compute_intraline
                && block.kind == MergeBlockKind::Conflict
                && let (Some(t), Some(o)) = (t_text, o_text)
            {
                intra_line_highlights(o, t)
            } else {
                (Vec::new(), Vec::new())
            };

            let ours = match o_text {
                Some(text) => {
                    let cell = AlignedCell::Line {
                        lineno: ours_ln,
                        text: text.clone(),
                        highlights: ours_hl,
                    };
                    ours_ln += 1;
                    cell
                }
                None => AlignedCell::Ghost,
            };
            let base = match b_text {
                Some(text) => {
                    let cell = AlignedCell::Line {
                        lineno: base_ln,
                        text: text.clone(),
                        highlights: base_hl_ours,
                    };
                    base_ln += 1;
                    cell
                }
                None => AlignedCell::Ghost,
            };
            let theirs = match t_text {
                Some(text) => {
                    let cell = AlignedCell::Line {
                        lineno: theirs_ln,
                        text: text.clone(),
                        highlights: theirs_hl,
                    };
                    theirs_ln += 1;
                    cell
                }
                None => AlignedCell::Ghost,
            };

            rows.push(AlignedRow {
                block_index,
                block_kind: block.kind,
                ours,
                base,
                theirs,
            });
        }
    }
    rows
}

/// Compute token-level intra-line diff byte ranges returning
/// `(modified_ranges, base_ranges)`.
pub fn intra_line_highlights(base: &str, modified: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if base == modified
        || base.chars().count() > MAX_INTRALINE_CHARS
        || modified.chars().count() > MAX_INTRALINE_CHARS
    {
        return (Vec::new(), Vec::new());
    }
    let diff = TextDiff::from_words(base, modified);
    let mut base_ranges = Vec::new();
    let mut mod_ranges = Vec::new();
    let mut b_off = 0usize;
    let mut m_off = 0usize;
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                b_off += len;
                m_off += len;
            }
            ChangeTag::Delete => {
                base_ranges.push(b_off..b_off + len);
                b_off += len;
            }
            ChangeTag::Insert => {
                mod_ranges.push(m_off..m_off + len);
                m_off += len;
            }
        }
    }
    (mod_ranges, base_ranges)
}

/// Classification of a single row in a side-by-side 2-way diff (used for
/// Modify/Delete conflicts so the user can inspect every change against `Base`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwoWayRowKind {
    Unchanged,
    Added,
    Removed,
    Modified,
}

/// One aligned row comparing `Base` (left) and the surviving modified side (right).
#[derive(Debug, Clone)]
pub struct TwoWayDiffRow {
    pub kind: TwoWayRowKind,
    pub base: AlignedCell,
    pub modified: AlignedCell,
}

/// Build an aligned side-by-side 2-way diff with word-level intra-line
/// highlights and `(added_lines, removed_lines)` counts.
pub fn build_two_way_diff_rows(
    base: &str,
    modified: &str,
    options: MergeCompareOptions,
) -> (Vec<TwoWayDiffRow>, usize, usize) {
    let base_raw = split_lines_raw(base);
    let mod_raw = split_lines_raw(modified);
    let base_norm = normalize_lines(&base_raw, options);
    let mod_norm = normalize_lines(&mod_raw, options);
    let base_refs: Vec<&str> = base_norm.iter().map(String::as_str).collect();
    let mod_refs: Vec<&str> = mod_norm.iter().map(String::as_str).collect();

    let diff = TextDiff::from_slices(&base_refs, &mod_refs);
    let mut rows = Vec::new();
    let mut base_ln = 1usize;
    let mut mod_ln = 1usize;
    let mut added = 0usize;
    let mut removed = 0usize;

    for op in diff.ops() {
        match op.tag() {
            similar::DiffTag::Equal => {
                let len = op.old_range().len();
                for k in 0..len {
                    let b_idx = op.old_range().start + k;
                    let m_idx = op.new_range().start + k;
                    rows.push(TwoWayDiffRow {
                        kind: TwoWayRowKind::Unchanged,
                        base: AlignedCell::Line {
                            lineno: base_ln,
                            text: base_raw[b_idx].clone(),
                            highlights: Vec::new(),
                        },
                        modified: AlignedCell::Line {
                            lineno: mod_ln,
                            text: mod_raw[m_idx].clone(),
                            highlights: Vec::new(),
                        },
                    });
                    base_ln += 1;
                    mod_ln += 1;
                }
            }
            similar::DiffTag::Delete => {
                for b_idx in op.old_range() {
                    rows.push(TwoWayDiffRow {
                        kind: TwoWayRowKind::Removed,
                        base: AlignedCell::Line {
                            lineno: base_ln,
                            text: base_raw[b_idx].clone(),
                            highlights: Vec::new(),
                        },
                        modified: AlignedCell::Ghost,
                    });
                    base_ln += 1;
                    removed += 1;
                }
            }
            similar::DiffTag::Insert => {
                for m_idx in op.new_range() {
                    rows.push(TwoWayDiffRow {
                        kind: TwoWayRowKind::Added,
                        base: AlignedCell::Ghost,
                        modified: AlignedCell::Line {
                            lineno: mod_ln,
                            text: mod_raw[m_idx].clone(),
                            highlights: Vec::new(),
                        },
                    });
                    mod_ln += 1;
                    added += 1;
                }
            }
            similar::DiffTag::Replace => {
                let old_len = op.old_range().len();
                let new_len = op.new_range().len();
                let max_len = old_len.max(new_len);
                for k in 0..max_len {
                    let b_opt = (k < old_len).then(|| &base_raw[op.old_range().start + k]);
                    let m_opt = (k < new_len).then(|| &mod_raw[op.new_range().start + k]);
                    let (mod_hl, base_hl) = match (b_opt, m_opt) {
                        (Some(b), Some(m)) => intra_line_highlights(b, m),
                        _ => (Vec::new(), Vec::new()),
                    };
                    let kind = match (b_opt, m_opt) {
                        (Some(_), Some(_)) => TwoWayRowKind::Modified,
                        (Some(_), None) => TwoWayRowKind::Removed,
                        (None, Some(_)) => TwoWayRowKind::Added,
                        (None, None) => continue,
                    };
                    let base_cell = match b_opt {
                        Some(text) => {
                            let c = AlignedCell::Line {
                                lineno: base_ln,
                                text: text.clone(),
                                highlights: base_hl,
                            };
                            base_ln += 1;
                            removed += 1;
                            c
                        }
                        None => AlignedCell::Ghost,
                    };
                    let mod_cell = match m_opt {
                        Some(text) => {
                            let c = AlignedCell::Line {
                                lineno: mod_ln,
                                text: text.clone(),
                                highlights: mod_hl,
                            };
                            mod_ln += 1;
                            added += 1;
                            c
                        }
                        None => AlignedCell::Ghost,
                    };
                    rows.push(TwoWayDiffRow {
                        kind,
                        base: base_cell,
                        modified: mod_cell,
                    });
                }
            }
        }
    }

    (rows, added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_two_way_diff_rows_covers_equal_added_removed_and_modified() {
        let base = "keep\nold value\nremoved\n";
        let modified = "keep\nnew value\nadded1\nadded2\n";
        let (rows, added, removed) =
            build_two_way_diff_rows(base, modified, MergeCompareOptions::default());

        assert_eq!(added, 3);
        assert_eq!(removed, 2);
        assert_eq!(rows[0].kind, TwoWayRowKind::Unchanged);
        assert_eq!(rows[1].kind, TwoWayRowKind::Modified);
        if let (
            AlignedCell::Line {
                highlights: b_hl, ..
            },
            AlignedCell::Line {
                highlights: m_hl, ..
            },
        ) = (&rows[1].base, &rows[1].modified)
        {
            assert!(!b_hl.is_empty());
            assert!(!m_hl.is_empty());
        } else {
            panic!("expected paired modified lines");
        }
        assert!(rows.iter().any(|r| r.kind == TwoWayRowKind::Added));

        // Pure delete case
        let (del_rows, del_added, del_removed) =
            build_two_way_diff_rows("a\nb\n", "", MergeCompareOptions::default());
        assert_eq!(del_added, 0);
        assert_eq!(del_removed, 2);
        assert!(del_rows.iter().all(|r| r.kind == TwoWayRowKind::Removed));

        // Pure insert case (missing base)
        let (add_rows, add_added, add_removed) =
            build_two_way_diff_rows("", "x\ny\n", MergeCompareOptions::default());
        assert_eq!(add_added, 2);
        assert_eq!(add_removed, 0);
        assert!(add_rows.iter().all(|r| r.kind == TwoWayRowKind::Added));

        // ignore_whitespace and ignore_eol treat formatting-only edits as unchanged.
        let (ws_rows, ws_added, ws_removed) = build_two_way_diff_rows(
            "a  b\r\nc\r\n",
            "a b\nc\n",
            MergeCompareOptions {
                ignore_whitespace: true,
                ignore_eol: true,
            },
        );
        assert_eq!(ws_added, 0);
        assert_eq!(ws_removed, 0);
        assert!(ws_rows.iter().all(|r| r.kind == TwoWayRowKind::Unchanged));
    }

    #[test]
    fn resolve_block_supports_all_resolutions_and_recompute() {
        let mut doc = MergeDocument::from_texts(
            "head\nbase\ntail\r\n",
            "head\nours\ntail\r\n",
            "head\ntheirs\ntail\r\n",
            MergeCompareOptions::default(),
        );
        let conflicts = doc.conflict_block_indices();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(doc.unresolved_count(), 1);

        let idx = conflicts[0];
        doc.resolve_block(idx, BlockResolution::Ours);
        assert_eq!(doc.unresolved_count(), 0);
        assert!(doc.render_output().contains("ours"));

        doc.resolve_block(idx, BlockResolution::Theirs);
        assert!(doc.render_output().contains("theirs"));

        doc.resolve_block(idx, BlockResolution::BothOursFirst);
        let out_ot = doc.render_output();
        assert!(out_ot.find("ours").unwrap() < out_ot.find("theirs").unwrap());

        doc.resolve_block(idx, BlockResolution::BothTheirsFirst);
        let out_to = doc.render_output();
        assert!(out_to.find("theirs").unwrap() < out_to.find("ours").unwrap());

        doc.recompute_lite(MergeCompareOptions {
            ignore_eol: true,
            ignore_whitespace: true,
        });
        assert!(doc.options.ignore_eol);
        assert!(doc.options.ignore_whitespace);
        assert_eq!(doc.unresolved_count(), 1);
        doc.recompute(MergeCompareOptions::default());
        assert!(!doc.options.ignore_eol);
    }

    #[test]
    fn from_status_entry_lite_handles_binary_and_text_paths() {
        let dir = tempfile::tempdir().expect("temp repo");
        let run = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .output()
                .expect("git");
            assert!(out.status.success());
        };
        run(&["init"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "T"]);
        std::fs::write(dir.path().join("bin.dat"), [0u8, 1, 2, 3]).unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "base"]);
        run(&["checkout", "-b", "side"]);
        std::fs::write(dir.path().join("bin.dat"), [0u8, 9, 9, 9]).unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "side"]);
        run(&["checkout", "-"]);
        std::fs::write(dir.path().join("bin.dat"), [0u8, 5, 5, 5]).unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "main"]);
        let merge_out = std::process::Command::new("git")
            .args(["merge", "side"])
            .current_dir(dir.path())
            .output()
            .expect("git merge");
        assert!(
            !merge_out.status.success(),
            "expected binary merge conflict"
        );

        let runner = crate::cli::CliRunner::new(corallum_platform::default_platform());
        let st = crate::status::status(&runner, dir.path()).expect("status");
        let entry = st
            .conflicted
            .iter()
            .find(|e| e.path == "bin.dat")
            .expect("conflict entry");
        let gix = GixRepo::discover(dir.path()).expect("open gix");
        let doc =
            MergeDocument::from_status_entry_lite(&gix, entry, MergeCompareOptions::default())
                .expect("load binary conflict");
        assert!(matches!(doc.kind, ConflictKind::Binary { .. }));
    }
}
