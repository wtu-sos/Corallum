//! Team-shareable `.gitworkspace` (schema v1) import and export using relative
//! forward-slash paths anchored to the manifest file directory.

use std::path::{Component, Path, PathBuf};

use corallum_platform::lexical_normalize;
use serde::{Deserialize, Serialize};

use crate::{RepoEntry, RepoGroup, Workspace};

/// Current `.gitworkspace` schema version.
pub const GITWORKSPACE_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    GITWORKSPACE_SCHEMA_VERSION
}

/// Shareable `.gitworkspace` JSON document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorkspaceFile {
    /// Schema version (`1`).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Workspace display name.
    pub name: String,
    /// Optional accent color (e.g. `#4F8EF7`).
    #[serde(default)]
    pub color: Option<String>,
    /// Ordered repository groups.
    #[serde(default)]
    pub groups: Vec<GitWorkspaceGroup>,
    /// Repositories with relative (when possible) forward-slash paths.
    #[serde(default)]
    pub repos: Vec<GitWorkspaceRepo>,
}

/// Group definition inside a `.gitworkspace` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorkspaceGroup {
    /// Stable group id.
    pub id: String,
    /// Display name.
    pub name: String,
}

/// Repository definition inside a `.gitworkspace` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorkspaceRepo {
    /// Path relative to the `.gitworkspace` parent directory (forward slashes),
    /// or absolute fallback when spanning different Windows drives.
    pub path: String,
    /// Optional display alias.
    #[serde(default)]
    pub alias: Option<String>,
    /// Optional group id.
    #[serde(default)]
    pub group_id: Option<String>,
    /// Whether this repository is pinned by default.
    #[serde(default)]
    pub pinned: bool,
    /// Remote clone URL hint for missing repositories.
    #[serde(default)]
    pub remote_url_hint: Option<String>,
}

/// A repository referenced by an imported `.gitworkspace` whose local directory
/// does not exist yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingWorkspaceRepo {
    /// Raw path recorded in the `.gitworkspace` file (e.g. `./missing-sdk`).
    pub raw_path: String,
    /// Resolved local absolute path where the repo should be cloned.
    pub resolved_path: PathBuf,
    /// Optional display alias.
    pub alias: Option<String>,
    /// Clone URL hint from the manifest, if provided.
    pub remote_url_hint: Option<String>,
}

/// Result of importing a `.gitworkspace` file.
#[derive(Debug, Clone)]
pub struct ImportReport {
    /// Constructed workspace (with `source_file` set to the manifest path).
    pub workspace: Workspace,
    /// Entries whose resolved directories do not yet exist on disk.
    pub missing_repos: Vec<MissingWorkspaceRepo>,
}

/// Errors produced by `.gitworkspace` import/export.
#[derive(Debug, thiserror::Error)]
pub enum GitWorkspaceError {
    /// File-system error.
    #[error("failed to access .gitworkspace file: {0}")]
    Io(#[from] std::io::Error),
    /// JSON parse or serialization error.
    #[error("invalid .gitworkspace JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Unsupported future schema version.
    #[error("unsupported .gitworkspace schema_version: {0}")]
    UnsupportedVersion(u32),
}

/// Build the serializable [`GitWorkspaceFile`] relative to `manifest_path`.
pub fn build_gitworkspace(workspace: &Workspace, manifest_path: &Path) -> GitWorkspaceFile {
    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let groups = workspace
        .groups
        .iter()
        .map(|g| GitWorkspaceGroup {
            id: g.id.clone(),
            name: g.name.clone(),
        })
        .collect();
    let repos = workspace
        .repos
        .iter()
        .map(|repo| GitWorkspaceRepo {
            path: make_relative_forward_slash(&repo.path, base_dir),
            alias: repo.alias.clone(),
            group_id: repo.group_id.clone(),
            pinned: repo.pinned,
            remote_url_hint: repo.remote_url_hint.clone(),
        })
        .collect();
    GitWorkspaceFile {
        schema_version: GITWORKSPACE_SCHEMA_VERSION,
        name: workspace.name.clone(),
        color: workspace.color.clone(),
        groups,
        repos,
    }
}

/// Export `workspace` to a `.gitworkspace` file at `manifest_path`.
pub fn export_gitworkspace(
    workspace: &Workspace,
    manifest_path: &Path,
) -> Result<(), GitWorkspaceError> {
    if let Some(parent) = manifest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = build_gitworkspace(workspace, manifest_path);
    let json = serde_json::to_string_pretty(&file)?;
    std::fs::write(manifest_path, json)?;
    Ok(())
}

/// Import a `.gitworkspace` file from `manifest_path`, resolving relative paths
/// against its parent directory and flagging missing directories.
pub fn import_gitworkspace(manifest_path: &Path) -> Result<ImportReport, GitWorkspaceError> {
    let text = std::fs::read_to_string(manifest_path)?;
    let parsed: GitWorkspaceFile = serde_json::from_str(&text)?;
    import_gitworkspace_model(parsed, manifest_path)
}

/// Convert an already-parsed [`GitWorkspaceFile`] relative to `manifest_path`.
pub fn import_gitworkspace_model(
    parsed: GitWorkspaceFile,
    manifest_path: &Path,
) -> Result<ImportReport, GitWorkspaceError> {
    if parsed.schema_version > GITWORKSPACE_SCHEMA_VERSION {
        return Err(GitWorkspaceError::UnsupportedVersion(parsed.schema_version));
    }
    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut workspace = Workspace::new(parsed.name);
    workspace.color = parsed.color;
    workspace.source_file = Some(manifest_path.to_path_buf());
    workspace.groups = parsed
        .groups
        .into_iter()
        .map(|g| RepoGroup {
            id: g.id,
            name: g.name,
            collapsed: false,
        })
        .collect();

    let mut missing_repos = Vec::new();
    for entry in parsed.repos {
        let candidate = PathBuf::from(&entry.path);
        let resolved = lexical_normalize(&candidate, base_dir);
        if !resolved.is_dir() {
            missing_repos.push(MissingWorkspaceRepo {
                raw_path: entry.path.clone(),
                resolved_path: resolved.clone(),
                alias: entry.alias.clone(),
                remote_url_hint: entry.remote_url_hint.clone(),
            });
        }
        workspace.repos.push(RepoEntry {
            path: resolved,
            alias: entry.alias,
            pinned: entry.pinned,
            group_id: entry.group_id,
            remote_url_hint: entry.remote_url_hint,
            last_opened: None,
        });
    }

    Ok(ImportReport {
        workspace,
        missing_repos,
    })
}

/// Compute a relative forward-slash path from `base` to `target` when both
/// share the same root/drive prefix; otherwise return the normalized absolute
/// path using forward slashes.
pub fn make_relative_forward_slash(target: &Path, base: &Path) -> String {
    let target_norm = lexical_normalize(target, base);
    let base_norm = lexical_normalize(base, base);
    let target_parts: Vec<Component<'_>> = target_norm.components().collect();
    let base_parts: Vec<Component<'_>> = base_norm.components().collect();

    // Check matching root/prefix (case-insensitive for Windows drive letters).
    let same_prefix = match (target_parts.first(), base_parts.first()) {
        (Some(Component::Prefix(a)), Some(Component::Prefix(b))) => a
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        (Some(Component::RootDir), Some(Component::RootDir)) => true,
        _ => false,
    };
    if !same_prefix {
        return target_norm.to_string_lossy().replace('\\', "/");
    }

    let mut common = 0usize;
    while common < target_parts.len() && common < base_parts.len() {
        let eq = match (target_parts[common], base_parts[common]) {
            (Component::Normal(a), Component::Normal(b)) => {
                #[cfg(windows)]
                {
                    a.to_string_lossy()
                        .eq_ignore_ascii_case(&b.to_string_lossy())
                }
                #[cfg(not(windows))]
                {
                    a == b
                }
            }
            (a, b) => a
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        };
        if !eq {
            break;
        }
        common += 1;
    }

    let mut segments = Vec::new();
    let ups = base_parts.len().saturating_sub(common);
    for _ in 0..ups {
        segments.push("..".to_string());
    }
    for part in &target_parts[common..] {
        segments.push(part.as_os_str().to_string_lossy().into_owned());
    }
    if segments.is_empty() {
        return ".".to_string();
    }
    let joined = segments.join("/");
    if ups == 0 {
        format!("./{joined}")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_export_and_cross_drive_fallback() {
        #[cfg(windows)]
        {
            assert_eq!(
                make_relative_forward_slash(Path::new(r"D:\team\client"), Path::new(r"D:\team")),
                "./client"
            );
            assert_eq!(
                make_relative_forward_slash(Path::new(r"D:\shared-tools"), Path::new(r"D:\team")),
                "../shared-tools"
            );
            assert_eq!(
                make_relative_forward_slash(Path::new(r"D:\team"), Path::new(r"D:\team")),
                "."
            );
            assert_eq!(
                make_relative_forward_slash(Path::new(r"E:\other\repo"), Path::new(r"D:\team")),
                "E:/other/repo"
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                make_relative_forward_slash(Path::new("/team/client"), Path::new("/team")),
                "./client"
            );
            assert_eq!(
                make_relative_forward_slash(Path::new("/shared-tools"), Path::new("/team")),
                "../shared-tools"
            );
            assert_eq!(
                make_relative_forward_slash(Path::new("/team"), Path::new("/team")),
                "."
            );
        }
    }

    #[test]
    fn export_and_import_resolve_relative_paths_and_flag_missing_repos() {
        let dir_a = tempfile::tempdir().expect("dir_a");
        let client_a = dir_a.path().join("client");
        let server_a = dir_a.path().join("server");
        std::fs::create_dir_all(&client_a).unwrap();
        std::fs::create_dir_all(&server_a).unwrap();

        let mut ws = Workspace::new("GameProject");
        ws.color = Some("#4F8EF7".to_string());
        ws.groups.push(RepoGroup {
            id: "core".to_string(),
            name: "核心".to_string(),
            collapsed: false,
        });
        ws.repos.push(RepoEntry {
            path: client_a,
            alias: Some("Client".to_string()),
            pinned: true,
            group_id: Some("core".to_string()),
            remote_url_hint: Some("https://example.com/client.git".to_string()),
            last_opened: None,
        });
        ws.repos.push(RepoEntry {
            path: server_a,
            alias: None,
            pinned: false,
            group_id: Some("core".to_string()),
            remote_url_hint: Some("https://example.com/server.git".to_string()),
            last_opened: None,
        });

        let manifest_a = dir_a.path().join("game.gitworkspace");
        export_gitworkspace(&ws, &manifest_a).expect("export");
        let raw = std::fs::read_to_string(&manifest_a).unwrap();
        let parsed: GitWorkspaceFile = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.repos[0].path, "./client");
        assert_eq!(parsed.repos[1].path, "./server");

        // Import from a different directory where only `client` exists.
        let dir_b = tempfile::tempdir().expect("dir_b");
        std::fs::create_dir_all(dir_b.path().join("client")).unwrap();
        let manifest_b = dir_b.path().join("game.gitworkspace");
        std::fs::write(&manifest_b, raw).unwrap();

        let report = import_gitworkspace(&manifest_b).expect("import");
        assert_eq!(report.workspace.name, "GameProject");
        assert_eq!(report.workspace.source_file, Some(manifest_b));
        assert_eq!(report.workspace.repos.len(), 2);
        assert_eq!(report.missing_repos.len(), 1);
        assert_eq!(report.missing_repos[0].raw_path, "./server");
        assert_eq!(
            report.missing_repos[0].remote_url_hint.as_deref(),
            Some("https://example.com/server.git")
        );
        assert!(report.missing_repos[0].resolved_path.ends_with("server"));
    }
}
