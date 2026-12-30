//! Declarative `plugin.toml` manifest model and parser.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Supported plugin execution runtimes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginRuntimeKind {
    /// External executable speaking newline-delimited JSON-RPC 2.0 over stdio.
    Process,
    /// Sandboxed WebAssembly module executed by `wasmi` with Fuel metering.
    Wasm,
}

impl PluginRuntimeKind {
    /// Short badge label for Settings UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Process => "Process",
            Self::Wasm => "WASM",
        }
    }
}

/// Declarative capability permissions requested by a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginPermission {
    /// Read repository metadata (path, branch, selected commit/file).
    ReadRepo,
    /// Execute read-only Git CLI commands (`CliRunner`, `CommandMode::Read`).
    RunGitRead,
    /// Emit UI status notifications.
    NotifyUi,
    /// Mutate repository state (must be explicitly declared).
    WriteRepo,
}

impl PluginPermission {
    /// Short human-readable badge label.
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadRepo => "read_repo",
            Self::RunGitRead => "run_git_read",
            Self::NotifyUi => "notify_ui",
            Self::WriteRepo => "write_repo",
        }
    }
}

/// Repository lifecycle events a plugin may subscribe to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginEventKind {
    AppStarted,
    RepoOpened,
    CommitCreated,
    BranchCheckedOut,
    RefsChanged,
    OperationFailed,
}

/// UI extension mount points where a plugin command can be surfaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginMountPoint {
    /// Always available inside `Ctrl+P` Command Palette.
    CommandPalette,
    /// Shown as a compact button in the repository toolbar.
    Toolbar,
    /// Shown in the commit graph right-click context menu.
    CommitMenu,
    /// Shown in the sidebar branch right-click context menu.
    BranchMenu,
    /// Shown in the working-tree changed file right-click context menu.
    FileMenu,
    /// Shown as a custom tab inside the right-hand Inspector pane.
    InspectorTab,
}

/// One command contributed by a plugin to the Command Palette and menus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommandDescriptor {
    /// Command identifier (scoped under plugin id in `CommandRegistry`).
    pub id: String,
    /// Display title shown in the Command Palette and menus.
    pub title: String,
    /// Optional category hint.
    #[serde(default)]
    pub category: String,
    /// Optional context condition (`"always"`, `"repo_open"`, etc.).
    #[serde(default)]
    pub when_clause: String,
    /// Optional UI mount points (`toolbar`, `commit_menu`, `branch_menu`, `file_menu`).
    #[serde(default)]
    pub mount: Vec<PluginMountPoint>,
}

/// Parsed `plugin.toml` manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Unique stable plugin identifier (e.g. `"demo-lint"`).
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Short description.
    #[serde(default)]
    pub description: String,
    /// Execution runtime (`process` or `wasm`).
    pub runtime: PluginRuntimeKind,
    /// Relative path to executable or `.wasm` module inside the plugin dir.
    pub entry: String,
    /// Declared permission allowlist.
    #[serde(default)]
    pub permissions: Vec<PluginPermission>,
    /// Contributed commands.
    #[serde(default)]
    pub commands: Vec<PluginCommandDescriptor>,
    /// Subscribed lifecycle events.
    #[serde(default)]
    pub events: Vec<PluginEventKind>,
}

impl PluginManifest {
    /// Parse a `plugin.toml` string and validate required fields.
    pub fn parse_toml(raw: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(raw)?;
        if manifest.id.trim().is_empty() {
            return Err(ManifestError::Invalid("plugin id cannot be empty".into()));
        }
        if manifest.name.trim().is_empty() {
            return Err(ManifestError::Invalid("plugin name cannot be empty".into()));
        }
        if manifest.entry.trim().is_empty() {
            return Err(ManifestError::Invalid(
                "plugin entry path cannot be empty".into(),
            ));
        }
        Ok(manifest)
    }

    /// Resolve the absolute entry binary / WASM path under `plugin_dir`.
    pub fn resolve_entry(&self, plugin_dir: &Path) -> PathBuf {
        plugin_dir.join(&self.entry)
    }

    /// Check whether this manifest grants `permission`.
    pub fn has_permission(&self, permission: PluginPermission) -> bool {
        self.permissions.contains(&permission)
    }
}

/// Errors produced when reading or validating a `plugin.toml` manifest.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("manifest I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid plugin.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("invalid manifest: {0}")]
    Invalid(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_wasm_and_process_manifests() {
        let raw = r#"
id = "demo-lint"
name = "Demo Lint"
version = "0.1.0"
description = "Checks commit messages"
runtime = "wasm"
entry = "plugin.wasm"
permissions = ["read_repo", "notify_ui"]
events = ["commit_created"]

[[commands]]
id = "check"
title = "Check Commit Message"
category = "Quality"
"#;
        let m = PluginManifest::parse_toml(raw).expect("valid manifest");
        assert_eq!(m.id, "demo-lint");
        assert_eq!(m.runtime, PluginRuntimeKind::Wasm);
        assert!(m.has_permission(PluginPermission::ReadRepo));
        assert!(m.has_permission(PluginPermission::NotifyUi));
        assert!(!m.has_permission(PluginPermission::WriteRepo));
        assert_eq!(m.commands.len(), 1);
        assert_eq!(m.events, vec![PluginEventKind::CommitCreated]);
    }

    #[test]
    fn rejects_malformed_or_incomplete_manifest() {
        assert!(PluginManifest::parse_toml("[[[broken").is_err());
        let missing_entry = r#"
id = "empty"
name = "Empty"
version = "0.1.0"
runtime = "process"
entry = ""
"#;
        assert!(PluginManifest::parse_toml(missing_entry).is_err());
    }
}
