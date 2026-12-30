//! Plugin host orchestration: manifest discovery, `CommandRegistry`, typed
//! `EventBus`, permission enforcement, and dual-runtime dispatch.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use corallum_platform::PlatformServices;
use serde::{Deserialize, Serialize};

use crate::manifest::{
    PluginCommandDescriptor, PluginEventKind, PluginManifest, PluginMountPoint, PluginPermission,
    PluginRuntimeKind,
};
use crate::process_runtime::{DEFAULT_PLUGIN_TIMEOUT, call_process_plugin};
use crate::ui::{PluginEffect, PluginUiView};
use crate::wasm_runtime::{DEFAULT_WASM_FUEL, WasmModuleCache, execute_wasm_file_cached};

/// Runtime status of one discovered plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    /// Loaded and ready to execute.
    Active,
    /// Explicitly disabled by the user in `config.toml`.
    Disabled,
    /// Failed to load, crashed, timed out, or exhausted fuel.
    Faulted(String),
}

impl PluginStatus {
    /// Short status badge text.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Disabled => "Disabled",
            Self::Faulted(_) => "Faulted",
        }
    }
}

/// Discovered plugin record tracked by [`PluginHost`].
#[derive(Debug, Clone)]
pub struct LoadedPlugin {
    pub dir: PathBuf,
    pub manifest: PluginManifest,
    pub status: PluginStatus,
}

/// Repository context passed to plugins on command/event invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContext {
    pub repo_path: String,
    pub branch: String,
    pub selected_commit: String,
    pub selected_file: String,
    #[serde(default)]
    pub event: Option<PluginEventKind>,
    /// Action identifier when a button inside a declarative UI dialog is clicked.
    #[serde(default)]
    pub action_id: Option<String>,
    /// Current form field values submitted alongside `action_id`.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

/// Structured result returned by a plugin invocation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginExecutionResult {
    /// Optional notification string shown in the UI banner.
    #[serde(default)]
    pub notify: Option<String>,
    /// Optional structured output payload.
    #[serde(default)]
    pub output: Option<String>,
    /// Diagnostic log lines emitted during execution.
    #[serde(default)]
    pub logs: Vec<String>,
    /// Optional declarative UI view rendered in an interactive host dialog.
    #[serde(default)]
    pub ui: Option<PluginUiView>,
    /// Optional structured side-effects applied by the host.
    #[serde(default)]
    pub effects: Vec<PluginEffect>,
}

/// Registered command contributed by an active plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredPluginCommand {
    pub plugin_id: String,
    pub command_id: String,
    pub title: String,
    pub category: String,
    pub mount: Vec<PluginMountPoint>,
}

/// Errors produced by [`PluginHost`].
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("plugin not found: {0}")]
    NotFound(String),
    #[error("plugin is not active: {0}")]
    NotActive(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("plugin timed out after {0:?}")]
    Timeout(Duration),
    #[error("wasm plugin exhausted fuel budget")]
    FuelExhausted,
    #[error("plugin runtime error: {0}")]
    Runtime(String),
}

/// Maintains all commands contributed by `Active` plugins.
#[derive(Debug, Default, Clone)]
pub struct CommandRegistry {
    commands: Vec<RegisteredPluginCommand>,
}

impl CommandRegistry {
    pub fn list(&self) -> &[RegisteredPluginCommand] {
        &self.commands
    }

    /// Return all active plugin commands mounted at `mount`.
    pub fn commands_for_mount(&self, mount: PluginMountPoint) -> Vec<RegisteredPluginCommand> {
        self.commands
            .iter()
            .filter(|cmd| cmd.mount.contains(&mount))
            .cloned()
            .collect()
    }

    pub fn rebuild(&mut self, plugins: &[LoadedPlugin]) {
        self.commands.clear();
        for p in plugins {
            if p.status != PluginStatus::Active {
                continue;
            }
            for cmd in &p.manifest.commands {
                self.commands.push(RegisteredPluginCommand {
                    plugin_id: p.manifest.id.clone(),
                    command_id: cmd.id.clone(),
                    title: cmd.title.clone(),
                    category: if cmd.category.is_empty() {
                        p.manifest.name.clone()
                    } else {
                        cmd.category.clone()
                    },
                    mount: cmd.mount.clone(),
                });
            }
        }
    }
}

/// Typed Event Bus broadcasting repository lifecycle events to subscribed
/// plugins.
#[derive(Debug, Default, Clone)]
pub struct EventBus {
    subscribers: Vec<(PluginEventKind, String)>,
}

impl EventBus {
    pub fn rebuild(&mut self, plugins: &[LoadedPlugin]) {
        self.subscribers.clear();
        for p in plugins {
            if p.status != PluginStatus::Active {
                continue;
            }
            for &event in &p.manifest.events {
                self.subscribers.push((event, p.manifest.id.clone()));
            }
        }
    }

    /// Return plugin IDs subscribed to `event`.
    pub fn subscribers_for(&self, event: PluginEventKind) -> Vec<String> {
        self.subscribers
            .iter()
            .filter(|(ev, _)| *ev == event)
            .map(|(_, id)| id.clone())
            .collect()
    }
}

/// Self-contained snapshot of a command invocation that can execute without
/// holding any lock on [`PluginHost`].
pub struct PreparedCommand {
    pub plugin_id: String,
    pub command_id: String,
    dir: PathBuf,
    entry: PathBuf,
    runtime: PluginRuntimeKind,
    permissions: Vec<PluginPermission>,
    timeout: Duration,
    wasm_fuel: u64,
    wasm_cache: Arc<WasmModuleCache>,
}

impl PreparedCommand {
    /// Whether the plugin manifest declared `permission`.
    pub fn has_permission(&self, permission: PluginPermission) -> bool {
        self.permissions.contains(&permission)
    }

    /// Execute the prepared command without holding [`PluginHost`]'s mutex.
    pub fn execute(
        &self,
        platform: &dyn PlatformServices,
        ctx: &PluginContext,
    ) -> Result<PluginExecutionResult, PluginError> {
        let result = match self.runtime {
            PluginRuntimeKind::Process => call_process_plugin(
                platform,
                &self.entry,
                &self.dir,
                "execute_command",
                &self.command_id,
                ctx,
                self.timeout,
            ),
            PluginRuntimeKind::Wasm => execute_wasm_file_cached(
                &self.entry,
                &self.permissions,
                ctx,
                self.wasm_fuel,
                &self.wasm_cache,
            ),
        }?;
        if let Some(view) = &result.ui {
            view.validate()
                .map_err(|err| PluginError::Runtime(err.to_string()))?;
        }
        Ok(result)
    }
}

/// Manages plugin discovery, enable/disable state, permissions, command
/// registration, event routing, and sandboxed/process execution.
pub struct PluginHost {
    plugins_dir: PathBuf,
    plugins: Vec<LoadedPlugin>,
    skipped_errors: Vec<(PathBuf, String)>,
    registry: CommandRegistry,
    event_bus: EventBus,
    timeout: Duration,
    wasm_fuel: u64,
    wasm_cache: Arc<WasmModuleCache>,
}

impl PluginHost {
    /// Discover plugins under `<plugins_dir>/*/plugin.toml`.
    pub fn discover(plugins_dir: PathBuf, disabled_ids: &[String]) -> Self {
        let mut host = Self {
            plugins_dir,
            plugins: Vec::new(),
            skipped_errors: Vec::new(),
            registry: CommandRegistry::default(),
            event_bus: EventBus::default(),
            timeout: DEFAULT_PLUGIN_TIMEOUT,
            wasm_fuel: DEFAULT_WASM_FUEL,
            wasm_cache: Arc::new(WasmModuleCache::new()),
        };
        host.reload(disabled_ids);
        host
    }

    /// Override per-call process timeout.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Override per-call WASM fuel limit.
    pub fn set_wasm_fuel(&mut self, fuel: u64) {
        self.wasm_fuel = fuel;
    }

    /// Directory scanned for plugins.
    pub fn plugins_dir(&self) -> &Path {
        &self.plugins_dir
    }

    /// All discovered plugins.
    pub fn plugins(&self) -> &[LoadedPlugin] {
        &self.plugins
    }

    /// Malformed manifests skipped during the last scan.
    pub fn skipped_errors(&self) -> &[(PathBuf, String)] {
        &self.skipped_errors
    }

    /// Command registry populated by active plugins.
    pub fn command_registry(&self) -> &CommandRegistry {
        &self.registry
    }

    /// Event bus populated by active plugins.
    pub fn event_bus(&self) -> &EventBus {
        &self.event_bus
    }

    /// Snapshot [`PreparedCommand`]s for all active plugins subscribed to `event`.
    pub fn prepare_event_subscribers(&self, event: PluginEventKind) -> Vec<PreparedCommand> {
        let mut out = Vec::new();
        for plugin_id in self.event_bus.subscribers_for(event) {
            if let Some(p) = self
                .plugins
                .iter()
                .find(|p| p.manifest.id == plugin_id && p.status == PluginStatus::Active)
            {
                let cmd_id = p
                    .manifest
                    .commands
                    .first()
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| "on_event".to_string());
                out.push(PreparedCommand {
                    plugin_id: p.manifest.id.clone(),
                    command_id: cmd_id,
                    dir: p.dir.clone(),
                    entry: p.manifest.resolve_entry(&p.dir),
                    runtime: p.manifest.runtime,
                    permissions: p.manifest.permissions.clone(),
                    timeout: self.timeout,
                    wasm_fuel: self.wasm_fuel,
                    wasm_cache: Arc::clone(&self.wasm_cache),
                });
            }
        }
        out
    }

    /// Rescan `plugins_dir` and rebuild command registry + event bus.
    pub fn reload(&mut self, disabled_ids: &[String]) {
        self.plugins.clear();
        self.skipped_errors.clear();
        self.wasm_cache.clear();
        let disabled: HashSet<&str> = disabled_ids.iter().map(String::as_str).collect();

        if let Ok(entries) = std::fs::read_dir(&self.plugins_dir) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                let manifest_path = dir.join("plugin.toml");
                if !manifest_path.is_file() {
                    continue;
                }
                let raw = match std::fs::read_to_string(&manifest_path) {
                    Ok(s) => s,
                    Err(err) => {
                        self.skipped_errors.push((manifest_path, err.to_string()));
                        continue;
                    }
                };
                match PluginManifest::parse_toml(&raw) {
                    Ok(manifest) => {
                        let status = if disabled.contains(manifest.id.as_str()) {
                            PluginStatus::Disabled
                        } else {
                            PluginStatus::Active
                        };
                        self.plugins.push(LoadedPlugin {
                            dir,
                            manifest,
                            status,
                        });
                    }
                    Err(err) => {
                        self.skipped_errors.push((manifest_path, err.to_string()));
                    }
                }
            }
        }
        self.plugins.sort_by_key(|p| p.manifest.name.to_lowercase());
        self.registry.rebuild(&self.plugins);
        self.event_bus.rebuild(&self.plugins);
    }

    /// Update a plugin's enabled/disabled status and rebuild registries.
    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        if let Some(p) = self.plugins.iter_mut().find(|p| p.manifest.id == plugin_id) {
            p.status = if enabled {
                PluginStatus::Active
            } else {
                PluginStatus::Disabled
            };
        }
        self.registry.rebuild(&self.plugins);
        self.event_bus.rebuild(&self.plugins);
    }

    /// Verify that `plugin_id` declares `permission`.
    pub fn check_permission(
        &self,
        plugin_id: &str,
        permission: PluginPermission,
    ) -> Result<(), PluginError> {
        let plugin = self
            .plugins
            .iter()
            .find(|p| p.manifest.id == plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.to_string()))?;
        if plugin.manifest.has_permission(permission) {
            Ok(())
        } else {
            Err(PluginError::PermissionDenied(format!(
                "plugin '{}' does not declare permission '{}'",
                plugin_id,
                permission.label()
            )))
        }
    }

    /// Mark a plugin `Faulted` after a runtime failure and refresh registries.
    pub fn mark_faulted(&mut self, plugin_id: &str, reason: String) {
        if let Some(p) = self.plugins.iter_mut().find(|p| p.manifest.id == plugin_id) {
            p.status = PluginStatus::Faulted(reason);
        }
        self.registry.rebuild(&self.plugins);
        self.event_bus.rebuild(&self.plugins);
    }

    /// Prepare a command snapshot so callers can drop any lock on
    /// [`PluginHost`] before running slow external or WASM code.
    pub fn prepare_command(
        &self,
        plugin_id: &str,
        command_id: &str,
    ) -> Result<PreparedCommand, PluginError> {
        let plugin = self
            .plugins
            .iter()
            .find(|p| p.manifest.id == plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.to_string()))?;
        if plugin.status != PluginStatus::Active {
            return Err(PluginError::NotActive(plugin_id.to_string()));
        }
        Ok(PreparedCommand {
            plugin_id: plugin_id.to_string(),
            command_id: command_id.to_string(),
            dir: plugin.dir.clone(),
            entry: plugin.manifest.resolve_entry(&plugin.dir),
            runtime: plugin.manifest.runtime,
            permissions: plugin.manifest.permissions.clone(),
            timeout: self.timeout,
            wasm_fuel: self.wasm_fuel,
            wasm_cache: Arc::clone(&self.wasm_cache),
        })
    }

    /// Execute a command on an active plugin (dispatched via `wasmi` or
    /// JSON-RPC 2.0 stdio), marking the plugin `Faulted` on crash/timeout/fuel
    /// exhaustion.
    pub fn execute_command(
        &mut self,
        platform: &Arc<dyn PlatformServices>,
        plugin_id: &str,
        command_id: &str,
        ctx: &PluginContext,
    ) -> Result<PluginExecutionResult, PluginError> {
        let prepared = self.prepare_command(plugin_id, command_id)?;
        let outcome = prepared.execute(&**platform, ctx);
        if let Err(ref err) = outcome {
            self.mark_faulted(plugin_id, err.to_string());
        }
        outcome
    }
}

/// Re-export helper so callers don't need extra imports for descriptors.
pub type _KeepCmdDesc = PluginCommandDescriptor;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_isolates_corrupted_manifests_and_enforces_permissions() {
        let dir = tempfile::tempdir().expect("temp plugins dir");
        let good_dir = dir.path().join("good");
        let bad_dir = dir.path().join("bad");
        std::fs::create_dir_all(&good_dir).unwrap();
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(
            good_dir.join("plugin.toml"),
            r#"
id = "good-plugin"
name = "Good Plugin"
version = "1.0.0"
runtime = "process"
entry = "run.cmd"
permissions = ["read_repo"]
events = ["repo_opened"]

[[commands]]
id = "hello"
title = "Say Hello"
"#,
        )
        .unwrap();
        std::fs::write(bad_dir.join("plugin.toml"), "[[[invalid toml").unwrap();

        let mut host = PluginHost::discover(dir.path().to_path_buf(), &[]);
        assert_eq!(host.plugins().len(), 1);
        assert_eq!(host.skipped_errors().len(), 1);
        assert_eq!(host.command_registry().list().len(), 1);
        assert_eq!(
            host.event_bus()
                .subscribers_for(PluginEventKind::RepoOpened),
            vec!["good-plugin"]
        );

        assert!(
            host.check_permission("good-plugin", PluginPermission::ReadRepo)
                .is_ok()
        );
        assert!(matches!(
            host.check_permission("good-plugin", PluginPermission::WriteRepo),
            Err(PluginError::PermissionDenied(_))
        ));

        host.set_enabled("good-plugin", false);
        assert!(host.command_registry().list().is_empty());
        assert!(
            host.event_bus()
                .subscribers_for(PluginEventKind::RepoOpened)
                .is_empty()
        );
    }
}
