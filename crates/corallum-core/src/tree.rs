//! Commit File Tree browser and blob preview powered directly by [`GixRepo`]
//! (zero `git.exe` subprocesses).

use serde::{Deserialize, Serialize};

use crate::gix_repo::{GixRepo, RepoError};

/// Default maximum blob bytes loaded for preview (2 MiB).
pub const DEFAULT_MAX_BLOB_BYTES: usize = 2 * 1024 * 1024;
/// Default maximum entries returned by [`search_tree_entries`].
pub const DEFAULT_MAX_SEARCH_RESULTS: usize = 200;
/// Default maximum tree entries visited during a single recursive search.
pub const DEFAULT_MAX_SEARCH_ENTRIES: usize = 50_000;

/// Result of a recursive file tree search inside a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeSearchResult {
    /// Matching files and directories.
    pub entries: Vec<TreeEntry>,
    /// `true` when stopped early due to `max_results` or `max_entries`.
    pub truncated: bool,
}

/// Entry kind inside a Git tree object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeEntryKind {
    /// Subdirectory (`tree`).
    Directory,
    /// Regular or executable file (`blob`).
    File,
    /// Symbolic link.
    Symlink,
    /// Git submodule (`commit`).
    Submodule,
}

/// One entry in a commit's directory tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    /// File or directory name (not full path).
    pub name: String,
    /// Repository-relative path using forward slashes.
    pub path: String,
    /// Entry kind.
    pub kind: TreeEntryKind,
    /// Hex object id.
    pub oid: String,
    /// Blob size in bytes (only for files/symlinks).
    pub size: Option<u64>,
}

/// Result of reading a blob from a commit tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobPreview {
    /// Repository-relative path.
    pub path: String,
    /// Total blob size in bytes.
    pub total_size: usize,
    /// `true` when NUL bytes were detected in the inspected prefix.
    pub is_binary: bool,
    /// `true` when content exceeded `max_bytes` and was truncated.
    pub is_truncated: bool,
    /// Raw bytes (up to `max_bytes`).
    pub bytes: Vec<u8>,
}

impl BlobPreview {
    /// Decode preview bytes as UTF-8 (lossy) for display.
    pub fn as_text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// List sorted entries (directories first, then files) inside `dir_path` of
/// `commit_oid` (`""` or `"."` lists the repository root).
pub fn list_tree_entries(
    gix_repo: &GixRepo,
    commit_oid: &str,
    dir_path: &str,
) -> Result<Vec<TreeEntry>, RepoError> {
    let repo = gix_repo.inner().to_thread_local();
    let oid = gix::ObjectId::from_hex(commit_oid.trim().as_bytes())
        .map_err(|_| RepoError::InvalidOid(commit_oid.to_string()))?;
    let commit = repo.find_commit(oid)?;
    let root_tree = commit.tree()?;

    let clean_dir = dir_path.trim().trim_matches('/').replace('\\', "/");
    let target_tree = if clean_dir.is_empty() || clean_dir == "." {
        root_tree
    } else {
        let entry = root_tree
            .lookup_entry_by_path(clean_dir.as_str())?
            .ok_or_else(|| RepoError::Gix(format!("path not found in tree: {clean_dir}")))?;
        let obj = entry.object()?;
        obj.into_tree()
    };

    let mut entries = Vec::new();
    for item in target_tree.iter() {
        let entry = item?;
        let name = entry.filename().to_string();
        let path = if clean_dir.is_empty() || clean_dir == "." {
            name.clone()
        } else {
            format!("{clean_dir}/{name}")
        };
        let mode = entry.mode();
        let kind = if mode.is_tree() {
            TreeEntryKind::Directory
        } else if mode.is_link() {
            TreeEntryKind::Symlink
        } else if mode.is_commit() {
            TreeEntryKind::Submodule
        } else {
            TreeEntryKind::File
        };
        let size = if matches!(kind, TreeEntryKind::File | TreeEntryKind::Symlink) {
            repo.find_header(entry.object_id()).ok().map(|h| h.size())
        } else {
            None
        };
        entries.push(TreeEntry {
            name,
            path,
            kind,
            oid: entry.object_id().to_string(),
            size,
        });
    }

    entries.sort_by(|a, b| {
        let a_dir = a.kind == TreeEntryKind::Directory;
        let b_dir = b.kind == TreeEntryKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Recursively search entries under `dir_path` inside `commit_oid` using a
/// case-insensitive substring match against each entry's path relative to
/// `dir_path` (matching both directories and files).
///
/// Stops early once `max_results` matches are found or `max_entries` tree
/// entries have been inspected, setting [`TreeSearchResult::truncated`] to
/// `true` when bounded.
pub fn search_tree_entries(
    gix_repo: &GixRepo,
    commit_oid: &str,
    dir_path: &str,
    query: &str,
    max_results: usize,
    max_entries: usize,
) -> Result<TreeSearchResult, RepoError> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        let entries = list_tree_entries(gix_repo, commit_oid, dir_path)?;
        return Ok(TreeSearchResult {
            entries,
            truncated: false,
        });
    }

    let repo = gix_repo.inner().to_thread_local();
    let oid = gix::ObjectId::from_hex(commit_oid.trim().as_bytes())
        .map_err(|_| RepoError::InvalidOid(commit_oid.to_string()))?;
    let commit = repo.find_commit(oid)?;
    let root_tree = commit.tree()?;

    let clean_dir = dir_path.trim().trim_matches('/').replace('\\', "/");
    let start_tree_id = if clean_dir.is_empty() || clean_dir == "." {
        root_tree.id
    } else {
        let entry = root_tree
            .lookup_entry_by_path(clean_dir.as_str())?
            .ok_or_else(|| RepoError::Gix(format!("path not found in tree: {clean_dir}")))?;
        let obj = entry.object()?;
        obj.into_tree().id
    };
    let base_prefix = if clean_dir == "." {
        ""
    } else {
        clean_dir.as_str()
    };

    let mut stack = vec![(String::new(), start_tree_id)];
    let mut matches = Vec::new();
    let mut visited = 0usize;
    let mut truncated = false;

    'walk: while let Some((rel_dir, tree_id)) = stack.pop() {
        let tree_obj = repo.find_tree(tree_id)?;
        for item in tree_obj.iter() {
            if visited >= max_entries {
                truncated = true;
                break 'walk;
            }
            visited += 1;

            let entry = item?;
            let name = entry.filename().to_string();
            let rel_path = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            let mode = entry.mode();
            let kind = if mode.is_tree() {
                TreeEntryKind::Directory
            } else if mode.is_link() {
                TreeEntryKind::Symlink
            } else if mode.is_commit() {
                TreeEntryKind::Submodule
            } else {
                TreeEntryKind::File
            };

            if rel_path.to_lowercase().contains(&needle) {
                if matches.len() >= max_results {
                    truncated = true;
                    break 'walk;
                }
                let full_path = if base_prefix.is_empty() {
                    rel_path.clone()
                } else {
                    format!("{base_prefix}/{rel_path}")
                };
                let size = if matches!(kind, TreeEntryKind::File | TreeEntryKind::Symlink) {
                    repo.find_header(entry.object_id()).ok().map(|h| h.size())
                } else {
                    None
                };
                matches.push(TreeEntry {
                    name,
                    path: full_path,
                    kind,
                    oid: entry.object_id().to_string(),
                    size,
                });
            }

            if kind == TreeEntryKind::Directory {
                stack.push((rel_path, entry.object_id()));
            }
        }
    }

    matches.sort_by(|a, b| {
        let a_name_hit = a.name.to_lowercase().contains(&needle);
        let b_name_hit = b.name.to_lowercase().contains(&needle);
        let a_dir = a.kind == TreeEntryKind::Directory;
        let b_dir = b.kind == TreeEntryKind::Directory;
        b_name_hit
            .cmp(&a_name_hit)
            .then_with(|| b_dir.cmp(&a_dir))
            .then_with(|| a.path.len().cmp(&b.path.len()))
            .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
    });

    Ok(TreeSearchResult {
        entries: matches,
        truncated,
    })
}

/// Read up to `max_bytes` of a blob at `file_path` inside `commit_oid`.
pub fn read_blob(
    gix_repo: &GixRepo,
    commit_oid: &str,
    file_path: &str,
    max_bytes: usize,
) -> Result<BlobPreview, RepoError> {
    let repo = gix_repo.inner().to_thread_local();
    let oid = gix::ObjectId::from_hex(commit_oid.trim().as_bytes())
        .map_err(|_| RepoError::InvalidOid(commit_oid.to_string()))?;
    let commit = repo.find_commit(oid)?;
    let root_tree = commit.tree()?;
    let clean_path = file_path.trim().trim_matches('/').replace('\\', "/");
    let entry = root_tree
        .lookup_entry_by_path(clean_path.as_str())?
        .ok_or_else(|| RepoError::Gix(format!("file not found in tree: {clean_path}")))?;
    let obj = entry.object()?;
    let data = obj.data.as_slice();
    let total_size = data.len();
    let is_truncated = total_size > max_bytes;
    let slice = &data[..total_size.min(max_bytes)];
    let is_binary = slice[..slice.len().min(8192)].contains(&0);
    Ok(BlobPreview {
        path: clean_path,
        total_size,
        is_binary,
        is_truncated,
        bytes: slice.to_vec(),
    })
}

/// Default maximum image size loaded for visual image diff (10 MiB).
pub const DEFAULT_MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Which pair of revisions an image diff compares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageDiffSource {
    /// File inside a commit compared against its first parent.
    Commit { commit_id: String, path: String },
    /// Staged index version compared against `HEAD`.
    Staged(String),
    /// Working-tree file compared against the index.
    Unstaged(String),
    /// Newly added untracked file (after-only).
    Untracked(String),
}

/// Decoded metadata and raw bytes for one side of an image diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageVersion {
    /// Raw encoded image bytes.
    pub bytes: Vec<u8>,
    /// File size in bytes.
    pub byte_len: usize,
    /// Pixel `(width, height)` parsed from the header when recognized.
    pub dimensions: Option<(u32, u32)>,
}

/// Before/after pair loaded for visual image diffing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageDiffPair {
    /// Repository-relative path.
    pub path: String,
    /// Previous image version (`None` for newly added files).
    pub before: Option<ImageVersion>,
    /// Current image version (`None` for deleted files).
    pub after: Option<ImageVersion>,
}

/// Return `true` when `path` has a raster image extension supported by GPUI's
/// built-in image decoder (PNG, JPEG, GIF, WebP, BMP, ICO, SVG).
pub fn is_supported_image(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".webp")
        || lower.ends_with(".bmp")
        || lower.ends_with(".ico")
        || lower.ends_with(".svg")
}

/// Parse pixel `(width, height)` from PNG, GIF, BMP, or JPEG headers without
/// external image-decoding dependencies.
pub fn image_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + IHDR chunk length (4) + "IHDR" (4) + width (4 BE) + height (4 BE)
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((w, h));
    }
    // GIF: "GIF87a" / "GIF89a" + width (2 LE) + height (2 LE)
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return Some((w, h));
    }
    // BMP: "BM" + header; DIB BITMAPINFOHEADER width (4 LE @ 18), height (4 LE @ 22)
    if bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    // JPEG: scan SOF0..SOF3 / SOF5..SOF7 / SOF9..SOF11 / SOF13..SOF15 markers.
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
            if len < 2 || i + 2 + len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && len >= 7 {
                let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    // WebP VP8X / VP8L / VP8
    if bytes.len() >= 30 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        if &bytes[12..16] == b"VP8X" {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            return Some((w, h));
        }
        if &bytes[12..16] == b"VP8L" && bytes.len() >= 25 && bytes[20] == 0x2F {
            let b0 = bytes[21] as u32;
            let b1 = bytes[22] as u32;
            let b2 = bytes[23] as u32;
            let b3 = bytes[24] as u32;
            let w = 1 + (b0 | ((b1 & 0x3F) << 8));
            let h = 1 + (((b1 >> 6) | (b2 << 2) | ((b3 & 0x0F) << 10)) & 0x3FFF);
            return Some((w, h));
        }
        if &bytes[12..16] == b"VP8 " && bytes.len() >= 30 {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            return Some((w, h));
        }
    }
    None
}

fn wrap_image_version(bytes: Vec<u8>, max_bytes: usize) -> Result<ImageVersion, RepoError> {
    if bytes.len() > max_bytes {
        return Err(RepoError::Gix(format!(
            "image exceeds {} MiB preview limit ({} bytes)",
            max_bytes / (1024 * 1024),
            bytes.len()
        )));
    }
    let byte_len = bytes.len();
    let dimensions = image_dimensions_from_bytes(&bytes);
    Ok(ImageVersion {
        bytes,
        byte_len,
        dimensions,
    })
}

fn read_tree_blob_opt(
    repo: &gix::Repository,
    commit_oid: gix::ObjectId,
    clean_path: &str,
    max_bytes: usize,
) -> Result<Option<ImageVersion>, RepoError> {
    let commit = repo.find_commit(commit_oid)?;
    let root_tree = commit.tree()?;
    let Some(entry) = root_tree.lookup_entry_by_path(clean_path)? else {
        return Ok(None);
    };
    let obj = entry.object()?;
    if obj.kind != gix::object::Kind::Blob {
        return Ok(None);
    }
    wrap_image_version(obj.data.to_vec(), max_bytes).map(Some)
}

fn read_index_blob_opt(
    runner: &crate::cli::CliRunner,
    work_root: &std::path::Path,
    repo: &gix::Repository,
    clean_path: &str,
    max_bytes: usize,
) -> Result<Option<ImageVersion>, RepoError> {
    let output = runner
        .run(crate::cli::CliRequest::read(
            work_root.to_path_buf(),
            ["ls-files", "-s", "--", clean_path],
        ))
        .map_err(|err| RepoError::Gix(err.to_string()))?;
    // Format: "<mode> <oid> <stage>\t<path>"
    let Some(oid_hex) = output.stdout.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let _mode = parts.next()?;
        let oid = parts.next()?;
        let stage = parts.next()?;
        (stage == "0").then_some(oid)
    }) else {
        return Ok(None);
    };
    let oid = gix::ObjectId::from_hex(oid_hex.as_bytes())
        .map_err(|_| RepoError::InvalidOid(oid_hex.to_string()))?;
    let obj = repo.find_object(oid)?;
    if obj.kind != gix::object::Kind::Blob {
        return Ok(None);
    }
    wrap_image_version(obj.data.to_vec(), max_bytes).map(Some)
}

fn read_worktree_image_opt(
    work_root: &std::path::Path,
    clean_path: &str,
    max_bytes: usize,
) -> Result<Option<ImageVersion>, RepoError> {
    let target = work_root.join(clean_path);
    if !target.is_file() {
        return Ok(None);
    }
    let meta = std::fs::metadata(&target).map_err(|err| RepoError::Gix(err.to_string()))?;
    if meta.len() as usize > max_bytes {
        return Err(RepoError::Gix(format!(
            "image exceeds {} MiB preview limit ({} bytes)",
            max_bytes / (1024 * 1024),
            meta.len()
        )));
    }
    let bytes = std::fs::read(&target).map_err(|err| RepoError::Gix(err.to_string()))?;
    wrap_image_version(bytes, max_bytes).map(Some)
}

/// Load before/after image bytes and header dimensions for `source` directly
/// via `gix` and the working tree (resolving index blob OID via `git ls-files -s`
/// so binary bytes never pass through text stdio).
pub fn load_image_diff_pair(
    runner: &crate::cli::CliRunner,
    gix_repo: &GixRepo,
    work_root: &std::path::Path,
    source: &ImageDiffSource,
    max_bytes: usize,
) -> Result<ImageDiffPair, RepoError> {
    let repo = gix_repo.inner().to_thread_local();
    match source {
        ImageDiffSource::Commit { commit_id, path } => {
            let clean_path = path.trim().trim_matches('/').replace('\\', "/");
            let oid = gix::ObjectId::from_hex(commit_id.trim().as_bytes())
                .map_err(|_| RepoError::InvalidOid(commit_id.clone()))?;
            let commit = repo.find_commit(oid)?;
            let parent_oid = commit.parent_ids().next().map(|id| id.detach());
            let before = match parent_oid {
                Some(pid) => read_tree_blob_opt(&repo, pid, &clean_path, max_bytes)?,
                None => None,
            };
            let after = read_tree_blob_opt(&repo, oid, &clean_path, max_bytes)?;
            Ok(ImageDiffPair {
                path: clean_path,
                before,
                after,
            })
        }
        ImageDiffSource::Staged(path) => {
            let clean_path = path.trim().trim_matches('/').replace('\\', "/");
            let head_oid = repo.head_id().ok().map(|id| id.detach());
            let before = match head_oid {
                Some(hid) => read_tree_blob_opt(&repo, hid, &clean_path, max_bytes)?,
                None => None,
            };
            let after = read_index_blob_opt(runner, work_root, &repo, &clean_path, max_bytes)?;
            Ok(ImageDiffPair {
                path: clean_path,
                before,
                after,
            })
        }
        ImageDiffSource::Unstaged(path) => {
            let clean_path = path.trim().trim_matches('/').replace('\\', "/");
            let before = read_index_blob_opt(runner, work_root, &repo, &clean_path, max_bytes)?;
            let after = read_worktree_image_opt(work_root, &clean_path, max_bytes)?;
            Ok(ImageDiffPair {
                path: clean_path,
                before,
                after,
            })
        }
        ImageDiffSource::Untracked(path) => {
            let clean_path = path.trim().trim_matches('/').replace('\\', "/");
            let after = read_worktree_image_opt(work_root, &clean_path, max_bytes)?;
            Ok(ImageDiffPair {
                path: clean_path,
                before: None,
                after,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_extension_and_dimension_parsers_cover_all_formats() {
        for ext in [
            "a.png", "a.JPG", "a.jpeg", "a.gif", "a.webp", "a.bmp", "a.ico", "a.svg",
        ] {
            assert!(is_supported_image(ext), "expected supported: {ext}");
        }
        assert!(!is_supported_image("README.md"));

        // PNG 32x16
        let mut png = vec![0u8; 24];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[12..16].copy_from_slice(b"IHDR");
        png[16..20].copy_from_slice(&32u32.to_be_bytes());
        png[20..24].copy_from_slice(&16u32.to_be_bytes());
        assert_eq!(image_dimensions_from_bytes(&png), Some((32, 16)));

        // GIF89a 10x20
        let mut gif = vec![0u8; 10];
        gif[..6].copy_from_slice(b"GIF89a");
        gif[6..8].copy_from_slice(&10u16.to_le_bytes());
        gif[8..10].copy_from_slice(&20u16.to_le_bytes());
        assert_eq!(image_dimensions_from_bytes(&gif), Some((10, 20)));

        // BMP 64x-48 (top-down negative height)
        let mut bmp = vec![0u8; 26];
        bmp[..2].copy_from_slice(b"BM");
        bmp[18..22].copy_from_slice(&64i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-48i32).to_le_bytes());
        assert_eq!(image_dimensions_from_bytes(&bmp), Some((64, 48)));

        // JPEG SOF0 100x50
        let jpg = vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, // APP0 skipped
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 50, 0x00, 100, 0x03, 0x01, 0x11, 0x00,
        ];
        assert_eq!(image_dimensions_from_bytes(&jpg), Some((100, 50)));

        // WebP VP8X 128x96
        let mut webp_x = vec![0u8; 30];
        webp_x[..4].copy_from_slice(b"RIFF");
        webp_x[8..16].copy_from_slice(b"WEBPVP8X");
        webp_x[24..27].copy_from_slice(&127u32.to_le_bytes()[..3]);
        webp_x[27..30].copy_from_slice(&95u32.to_le_bytes()[..3]);
        assert_eq!(image_dimensions_from_bytes(&webp_x), Some((128, 96)));

        // WebP VP8L 16x16
        let mut webp_l = vec![0u8; 30];
        webp_l[..4].copy_from_slice(b"RIFF");
        webp_l[8..16].copy_from_slice(b"WEBPVP8L");
        webp_l[20] = 0x2F;
        webp_l[21] = 15; // w = 16
        webp_l[22] = 0xC0; // top 2 bits -> h = 15 (with b2>>6 = 3)
        webp_l[23] = 0x03; // h = 1 + (3 | (3<<2)) = 16
        assert_eq!(image_dimensions_from_bytes(&webp_l), Some((16, 16)));

        // WebP VP8 lossy 80x40
        let mut webp = vec![0u8; 30];
        webp[..4].copy_from_slice(b"RIFF");
        webp[8..16].copy_from_slice(b"WEBPVP8 ");
        webp[26..28].copy_from_slice(&80u16.to_le_bytes());
        webp[28..30].copy_from_slice(&40u16.to_le_bytes());
        assert_eq!(image_dimensions_from_bytes(&webp), Some((80, 40)));

        assert_eq!(image_dimensions_from_bytes(b"not an image"), None);
        assert_eq!(image_dimensions_from_bytes(b"\x89PNG\r\n\x1a\n"), None);
        let mut zero_bmp = vec![0u8; 26];
        zero_bmp[..2].copy_from_slice(b"BM");
        assert_eq!(image_dimensions_from_bytes(&zero_bmp), None);
        assert_eq!(
            image_dimensions_from_bytes(&[
                0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00
            ]),
            None
        );
    }

    #[test]
    fn tree_listing_search_and_blob_preview_handle_errors_and_truncation() {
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
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/data.txt"), "hello world\n").unwrap();
        std::fs::write(dir.path().join("sub/bin.dat"), [0u8, 1, 2, 3]).unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);

        let head = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(dir.path())
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let gix = GixRepo::discover(dir.path()).expect("open gix");

        assert!(list_tree_entries(&gix, "not-an-oid", "").is_err());
        assert!(list_tree_entries(&gix, &head, "missing-dir").is_err());
        let sub_entries = list_tree_entries(&gix, &head, "sub").expect("sub entries");
        assert_eq!(sub_entries.len(), 2);

        // Empty search delegates to list_tree_entries.
        let empty_q = search_tree_entries(&gix, &head, "", "  ", 10, 100).expect("empty query");
        assert!(!empty_q.truncated);
        assert_eq!(empty_q.entries.len(), 1);

        // Truncated by max_entries and by max_results (case-insensitive query).
        let trunc = search_tree_entries(&gix, &head, "", "data", 10, 1).expect("max_entries");
        assert!(trunc.truncated);
        let ci_trunc = search_tree_entries(&gix, &head, "", "SUB/", 1, 100).expect("max_results");
        assert!(ci_trunc.truncated);
        assert_eq!(ci_trunc.entries.len(), 1);

        // Blob truncation and binary detection.
        let text_preview = read_blob(&gix, &head, "sub/data.txt", 5).expect("read truncated");
        assert!(text_preview.is_truncated);
        assert!(!text_preview.is_binary);
        assert_eq!(text_preview.as_text(), "hello");

        let bin_preview = read_blob(&gix, &head, "sub/bin.dat", 64).expect("read bin");
        assert!(bin_preview.is_binary);
        assert!(!bin_preview.is_truncated);

        assert!(read_blob(&gix, &head, "sub/missing.txt", 64).is_err());
    }
}
