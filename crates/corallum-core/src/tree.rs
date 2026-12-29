//! Commit File Tree browser and blob preview powered directly by [`GixRepo`]
//! (zero `git.exe` subprocesses).

use serde::{Deserialize, Serialize};

use crate::gix_repo::{GixRepo, RepoError};

/// Default maximum blob bytes loaded for preview (2 MiB).
pub const DEFAULT_MAX_BLOB_BYTES: usize = 2 * 1024 * 1024;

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
