//! User configuration persisted to `<config_dir>/config.toml`.
//!
//! Stores UI language, external tool presets/templates, and custom scripts with
//! safe per-argument placeholder expansion (never via shell concatenation).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Supported UI language identifier (`zh-CN` default, `en-US`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppLanguage {
    /// Simplified Chinese (default).
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    /// English (US).
    #[serde(rename = "en-US")]
    EnUs,
}

impl AppLanguage {
    /// BCP 47 tag.
    pub fn tag(self) -> &'static str {
        match self {
            AppLanguage::ZhCn => "zh-CN",
            AppLanguage::EnUs => "en-US",
        }
    }

    /// Display label in its native name.
    pub fn label(self) -> &'static str {
        match self {
            AppLanguage::ZhCn => "简体中文",
            AppLanguage::EnUs => "English",
        }
    }
}

/// Configured external tool entry (either a detected preset id or custom
/// executable + argument template).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ToolSetting {
    /// Preset identifier (e.g. `"vscode"`, `"bcompare"`, `"kdiff3"`, `"winmerge"`,
    /// `"p4merge"`, or `"custom"`).
    #[serde(default)]
    pub preset_id: String,
    /// Explicit executable path (overrides auto-detected preset when non-empty).
    #[serde(default)]
    pub program: String,
    /// Optional custom argument template (`$BASE`, `$LOCAL`, `$REMOTE`, `$MERGED`).
    #[serde(default)]
    pub args: Vec<String>,
}

/// User-defined custom script triggerable from menus and the Command Palette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomScript {
    /// Stable identifier.
    #[serde(default = "new_script_id")]
    pub id: String,
    /// Display name.
    pub name: String,
    /// Executable program name or path.
    pub command: String,
    /// Argument list supporting `{repo}`, `{branch}`, `{commit}`, `{file}`.
    #[serde(default)]
    pub args: Vec<String>,
    /// Show inside repository context menus.
    #[serde(default = "default_true")]
    pub show_in_menu: bool,
    /// Show inside `Ctrl+P` Command Palette.
    #[serde(default = "default_true")]
    pub show_in_palette: bool,
}

fn new_script_id() -> String {
    Uuid::new_v4().simple().to_string()[..8].to_string()
}

fn default_true() -> bool {
    true
}

/// Values substituted into [`CustomScript::args`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptContext {
    /// Active repository root path (`{repo}`).
    pub repo: String,
    /// Active branch name (`{branch}`).
    pub branch: String,
    /// Selected commit OID (`{commit}`).
    pub commit: String,
    /// Selected file path (`{file}`).
    pub file: String,
}

impl CustomScript {
    /// Expand placeholders per-argument without shell interpolation.
    pub fn expand_args(&self, ctx: &ScriptContext) -> Vec<String> {
        self.args
            .iter()
            .map(|arg| {
                arg.replace("{repo}", &ctx.repo)
                    .replace("{branch}", &ctx.branch)
                    .replace("{commit}", &ctx.commit)
                    .replace("{file}", &ctx.file)
            })
            .collect()
    }
}

/// Full document persisted to `<config_dir>/config.toml`.
/// Untracked file scan strategy passed to `git status --porcelain=v2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusUntrackedMode {
    /// Show every individual untracked file (`-uall`, default).
    #[default]
    All,
    /// Show untracked files and collapse untracked directories (`-unormal`, faster on large repos).
    Normal,
    /// Skip scanning untracked files (`-uno`, fastest).
    No,
}

impl StatusUntrackedMode {
    /// Corresponding Git CLI flag.
    pub fn git_flag(self) -> &'static str {
        match self {
            Self::All => "-uall",
            Self::Normal => "-unormal",
            Self::No => "-uno",
        }
    }
}

/// Visual color preset for the UI theme (`default` neutral vs `swiss_coral`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    /// Default neutral `gpui-component` theme colors.
    #[default]
    Default,
    /// Swiss Coral accent preset (`#E03E2D` light / `#F05242` dark).
    SwissCoral,
}

/// Default maximum number of repositories refreshed concurrently by full
/// (`RefreshScope::ALL`) refreshes.
pub const DEFAULT_REFRESH_MAX_CONCURRENCY: usize = 2;
/// Minimum allowed concurrent full-refresh repositories.
pub const MIN_REFRESH_MAX_CONCURRENCY: usize = 1;
/// Maximum allowed concurrent full-refresh repositories.
pub const MAX_REFRESH_MAX_CONCURRENCY: usize = 8;

/// User configuration persisted to `<config_dir>/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    /// Active UI language.
    #[serde(default)]
    pub language: AppLanguage,
    /// Active color preset (`default` or `swiss_coral`).
    #[serde(default)]
    pub theme_preset: ThemePreset,
    /// Untracked file scan mode for `git status` (`all` default, `normal`, or `no`).
    #[serde(default)]
    pub status_untracked_mode: StatusUntrackedMode,
    /// Automatically stash tracked local changes before `git pull` (`--autostash`, default `true`).
    #[serde(default = "default_pull_autostash")]
    pub pull_autostash: bool,
    /// Preferred external editor.
    #[serde(default)]
    pub external_editor: ToolSetting,
    /// Preferred external terminal.
    #[serde(default)]
    pub external_terminal: ToolSetting,
    /// Preferred external 2-way diff tool.
    #[serde(default)]
    pub external_diff_tool: ToolSetting,
    /// Preferred external 3-way merge tool (defaults to built-in `"none"`).
    #[serde(default = "default_builtin_merge_tool")]
    pub external_merge_tool: ToolSetting,
    /// Custom user scripts.
    #[serde(default)]
    pub custom_scripts: Vec<CustomScript>,
    /// Plugin IDs explicitly disabled by the user.
    #[serde(default)]
    pub disabled_plugins: Vec<String>,
    /// Selected update check channel (`stable`, `beta`, or `disabled`).
    #[serde(default)]
    pub update_channel: crate::update::UpdateChannel,
    /// Optional custom `latest.json` update feed URL (supports HTTP(S) and `file://`).
    #[serde(default)]
    pub update_feed_url: String,
    /// Maximum concurrent threads for pre-commit hook scripts (default `4`).
    #[serde(default = "default_hook_concurrency")]
    pub pre_commit_max_concurrency: usize,
    /// Configured pre-commit hook scripts executed in parallel before Commit/Amend.
    #[serde(default)]
    pub pre_commit_hooks: Vec<crate::pre_commit::PreCommitHook>,
    /// Maximum matches retained per repository during cross-repo search (default `200`).
    #[serde(default = "default_cross_search_per_repo_cap")]
    pub cross_search_per_repo_cap: usize,
    /// Maximum number of repositories refreshed concurrently by full
    /// (`RefreshScope::ALL`) refreshes (default `2`, range `1..=8`).
    #[serde(default = "default_refresh_max_concurrency")]
    pub refresh_max_concurrency: usize,
    /// Optional custom directory for performance and runtime logs (empty = `<cache_dir>/logs`).
    #[serde(default)]
    pub log_dir: String,
    /// Log file naming & 100 MiB rotation mode (`append` or `pid_file`).
    #[serde(default)]
    pub log_mode: corallum_core::perf_log::LogFileMode,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: AppLanguage::default(),
            theme_preset: ThemePreset::default(),
            status_untracked_mode: StatusUntrackedMode::default(),
            pull_autostash: default_pull_autostash(),
            external_editor: ToolSetting::default(),
            external_terminal: ToolSetting::default(),
            external_diff_tool: ToolSetting::default(),
            external_merge_tool: default_builtin_merge_tool(),
            custom_scripts: Vec::new(),
            disabled_plugins: Vec::new(),
            update_channel: crate::update::UpdateChannel::default(),
            update_feed_url: String::new(),
            pre_commit_max_concurrency: default_hook_concurrency(),
            pre_commit_hooks: Vec::new(),
            cross_search_per_repo_cap: default_cross_search_per_repo_cap(),
            refresh_max_concurrency: default_refresh_max_concurrency(),
            log_dir: String::new(),
            log_mode: corallum_core::perf_log::LogFileMode::default(),
        }
    }
}

fn default_pull_autostash() -> bool {
    true
}

fn default_builtin_merge_tool() -> ToolSetting {
    ToolSetting {
        preset_id: "none".to_string(),
        program: String::new(),
        args: Vec::new(),
    }
}

fn default_hook_concurrency() -> usize {
    crate::pre_commit::DEFAULT_HOOK_CONCURRENCY
}

fn default_cross_search_per_repo_cap() -> usize {
    crate::cross_search::DEFAULT_PER_REPO_MATCH_CAP
}

fn default_refresh_max_concurrency() -> usize {
    DEFAULT_REFRESH_MAX_CONCURRENCY
}

impl AppConfig {
    /// Effective concurrent full-refresh repository limit (`1..=8`).
    pub fn effective_refresh_max_concurrency(&self) -> usize {
        if self.refresh_max_concurrency == 0 {
            DEFAULT_REFRESH_MAX_CONCURRENCY
        } else {
            self.refresh_max_concurrency
                .clamp(MIN_REFRESH_MAX_CONCURRENCY, MAX_REFRESH_MAX_CONCURRENCY)
        }
    }

    /// Effective per-repository match limit for cross-repo search (`10..=5000`).
    pub fn effective_cross_search_per_repo_cap(&self) -> usize {
        if self.cross_search_per_repo_cap == 0 {
            crate::cross_search::DEFAULT_PER_REPO_MATCH_CAP
        } else {
            self.cross_search_per_repo_cap.clamp(10, 5000)
        }
    }

    /// Resolved log directory (custom `log_dir` when non-empty, else `<cache_dir>/logs`).
    pub fn resolved_log_dir(&self, platform: &dyn corallum_platform::PlatformServices) -> PathBuf {
        let trimmed = self.log_dir.trim();
        if trimmed.is_empty() {
            platform.cache_dir().join("logs")
        } else {
            PathBuf::from(trimmed)
        }
    }
}

/// Errors produced when persisting `config.toml`.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// File-system error.
    #[error("config I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// TOML serialization error.
    #[error("config TOML error: {0}")]
    Toml(#[from] toml::ser::Error),
}

/// Manages `<config_dir>/config.toml`.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    file_path: PathBuf,
    config: AppConfig,
}

/// Filename storing an optional custom `config.toml` directory pointer.
const CONFIG_DIR_POINTER_FILE: &str = "config-dir.txt";

/// Default directory for `config.toml`: the directory containing the running
/// executable (falling back to `platform.config_dir()` if unavailable).
pub fn default_executable_config_dir(
    platform: &dyn corallum_platform::PlatformServices,
) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| platform.config_dir())
}

fn pointer_candidates(platform: &dyn corallum_platform::PlatformServices) -> Vec<PathBuf> {
    let exe_dir = default_executable_config_dir(platform);
    let fallback = platform.config_dir();
    if exe_dir == fallback {
        vec![exe_dir.join(CONFIG_DIR_POINTER_FILE)]
    } else {
        vec![
            exe_dir.join(CONFIG_DIR_POINTER_FILE),
            fallback.join(CONFIG_DIR_POINTER_FILE),
        ]
    }
}

fn resolve_config_dir_from(candidates: &[PathBuf], fallback: PathBuf) -> PathBuf {
    for candidate in candidates {
        if let Ok(text) = std::fs::read_to_string(candidate) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    fallback
}

fn has_custom_config_dir_in(candidates: &[PathBuf]) -> bool {
    for candidate in candidates {
        if let Ok(text) = std::fs::read_to_string(candidate)
            && !text.trim().is_empty()
        {
            return true;
        }
    }
    false
}

/// Resolve the active directory containing `config.toml`.
///
/// Uses the custom directory recorded in `config-dir.txt` when present and
/// non-empty; otherwise defaults to the executable's directory.
pub fn resolve_app_config_dir(platform: &dyn corallum_platform::PlatformServices) -> PathBuf {
    resolve_config_dir_from(
        &pointer_candidates(platform),
        default_executable_config_dir(platform),
    )
}

/// Return `true` when the user has overridden the default config directory.
pub fn has_custom_config_dir(platform: &dyn corallum_platform::PlatformServices) -> bool {
    has_custom_config_dir_in(&pointer_candidates(platform))
}

/// Persist or clear the custom `config.toml` directory override pointer and
/// return the resulting active config directory.
pub fn save_custom_config_dir(
    platform: &dyn corallum_platform::PlatformServices,
    custom_dir: Option<&Path>,
) -> Result<PathBuf, ConfigError> {
    let candidates = pointer_candidates(platform);
    match custom_dir {
        Some(dir) if !dir.as_os_str().is_empty() => {
            let text = dir.display().to_string();
            let mut last_err = None;
            for candidate in &candidates {
                if let Some(parent) = candidate.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(candidate, text.as_bytes()) {
                    Ok(()) => return Ok(dir.to_path_buf()),
                    Err(err) => last_err = Some(err),
                }
            }
            Err(ConfigError::Io(last_err.unwrap_or_else(|| {
                std::io::Error::other("no writable pointer path")
            })))
        }
        _ => {
            for candidate in &candidates {
                if candidate.exists() {
                    let _ = std::fs::remove_file(candidate);
                }
            }
            Ok(default_executable_config_dir(platform))
        }
    }
}

impl ConfigStore {
    /// Load `<config_dir>/config.toml`, falling back to defaults when missing
    /// or corrupted.
    pub fn load(config_dir: &Path) -> Self {
        Self::load_from_file(config_dir.join("config.toml"))
    }

    /// Load `<config_dir>/config.toml` and write out a default configuration
    /// file immediately if it does not exist yet.
    pub fn load_or_create_default(config_dir: &Path) -> Self {
        let file_path = config_dir.join("config.toml");
        let existed = file_path.is_file();
        let store = Self::load_from_file(file_path);
        if !existed {
            let _ = store.save();
        }
        store
    }

    /// Move this store's backing file to `<new_dir>/config.toml` and save the
    /// current configuration there immediately.
    pub fn relocate(&mut self, new_dir: &Path) -> Result<(), ConfigError> {
        self.file_path = new_dir.join("config.toml");
        self.save()
    }

    /// Load from an explicit TOML path.
    pub fn load_from_file(file_path: PathBuf) -> Self {
        let config = std::fs::read_to_string(&file_path)
            .ok()
            .and_then(|text| toml::from_str::<AppConfig>(&text).ok())
            .unwrap_or_default();
        Self { file_path, config }
    }

    /// Path to `config.toml`.
    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// Borrow current configuration.
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Mutably borrow current configuration.
    pub fn config_mut(&mut self) -> &mut AppConfig {
        &mut self.config
    }

    /// Atomically write `config.toml`.
    pub fn save(&self) -> Result<(), ConfigError> {
        if let Some(parent) = self.file_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(&self.config)?;
        let temp = self
            .file_path
            .with_file_name(format!("config.toml.tmp-{}", std::process::id()));
        std::fs::write(&temp, body)?;
        std::fs::rename(&temp, &self.file_path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_store_round_trips_toml_and_expands_script_placeholders() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = ConfigStore::load(dir.path());
        assert_eq!(store.config().language, AppLanguage::ZhCn);

        store.config_mut().language = AppLanguage::EnUs;
        store.config_mut().external_merge_tool = ToolSetting {
            preset_id: "vscode".to_string(),
            program: String::new(),
            args: Vec::new(),
        };
        store.config_mut().custom_scripts.push(CustomScript {
            id: "open-log".to_string(),
            name: "Inspect Commit".to_string(),
            command: "echo".to_string(),
            args: vec![
                "--repo".to_string(),
                "{repo}".to_string(),
                "--commit".to_string(),
                "{commit}".to_string(),
                "--branch".to_string(),
                "{branch}".to_string(),
                "--file".to_string(),
                "{file}".to_string(),
            ],
            show_in_menu: true,
            show_in_palette: true,
        });
        store.save().expect("save config.toml");

        let reloaded = ConfigStore::load(dir.path());
        assert_eq!(reloaded.config().language, AppLanguage::EnUs);
        assert_eq!(reloaded.config().external_merge_tool.preset_id, "vscode");
        assert_eq!(reloaded.config().custom_scripts.len(), 1);

        let expanded = reloaded.config().custom_scripts[0].expand_args(&ScriptContext {
            repo: r"D:\my repo\app".to_string(),
            branch: "feature/x".to_string(),
            commit: "abc1234".to_string(),
            file: "src/a b.rs".to_string(),
        });
        assert_eq!(
            expanded,
            vec![
                "--repo",
                r"D:\my repo\app",
                "--commit",
                "abc1234",
                "--branch",
                "feature/x",
                "--file",
                "src/a b.rs",
            ]
        );
    }

    #[test]
    fn corrupted_config_falls_back_to_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("config.toml"), "[[[invalid toml").unwrap();
        let store = ConfigStore::load(dir.path());
        assert_eq!(store.config().language, AppLanguage::ZhCn);
        assert!(store.config().pull_autostash);
        assert_eq!(store.config().external_merge_tool.preset_id, "none");
        assert!(store.config().custom_scripts.is_empty());
    }

    #[test]
    fn pull_autostash_defaults_true_and_round_trips() {
        assert!(AppConfig::default().pull_autostash);
        assert_eq!(AppConfig::default().external_merge_tool.preset_id, "none");

        let dir = tempfile::tempdir().expect("temp dir");
        // Legacy config without pull_autostash or external_merge_tool should use defaults.
        std::fs::write(dir.path().join("config.toml"), "language = \"zh_cn\"\n").unwrap();
        let mut store = ConfigStore::load(dir.path());
        assert!(store.config().pull_autostash);
        assert_eq!(store.config().external_merge_tool.preset_id, "none");

        store.config_mut().pull_autostash = false;
        store.save().expect("save");
        let reloaded = ConfigStore::load(dir.path());
        assert!(!reloaded.config().pull_autostash);
    }

    #[test]
    fn refresh_max_concurrency_defaults_and_clamps() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.refresh_max_concurrency, DEFAULT_REFRESH_MAX_CONCURRENCY);
        assert_eq!(cfg.effective_refresh_max_concurrency(), 2);

        let dir = tempfile::tempdir().expect("temp dir");
        // Legacy config without refresh_max_concurrency uses the default.
        std::fs::write(dir.path().join("config.toml"), "language = \"zh_cn\"\n").unwrap();
        let mut store = ConfigStore::load(dir.path());
        assert_eq!(store.config().refresh_max_concurrency, 2);

        store.config_mut().refresh_max_concurrency = 3;
        store.save().expect("save");
        let reloaded = ConfigStore::load(dir.path());
        assert_eq!(reloaded.config().refresh_max_concurrency, 3);
        assert_eq!(reloaded.config().effective_refresh_max_concurrency(), 3);

        let mut clamped = AppConfig {
            refresh_max_concurrency: 0,
            ..AppConfig::default()
        };
        assert_eq!(clamped.effective_refresh_max_concurrency(), 2);
        clamped.refresh_max_concurrency = 99;
        assert_eq!(
            clamped.effective_refresh_max_concurrency(),
            MAX_REFRESH_MAX_CONCURRENCY
        );
    }

    #[test]
    fn cross_search_cap_log_dir_load_or_create_and_relocate_work() {
        let dir = tempfile::tempdir().expect("temp dir");
        let relocated_dir = tempfile::tempdir().expect("relocated dir");
        let platform = corallum_platform::default_platform();

        let mut cfg = AppConfig {
            cross_search_per_repo_cap: 0,
            ..AppConfig::default()
        };
        assert_eq!(
            cfg.effective_cross_search_per_repo_cap(),
            crate::cross_search::DEFAULT_PER_REPO_MATCH_CAP
        );
        cfg.cross_search_per_repo_cap = 3;
        assert_eq!(cfg.effective_cross_search_per_repo_cap(), 10);
        cfg.cross_search_per_repo_cap = 9999;
        assert_eq!(cfg.effective_cross_search_per_repo_cap(), 5000);
        cfg.cross_search_per_repo_cap = 250;
        assert_eq!(cfg.effective_cross_search_per_repo_cap(), 250);

        assert_eq!(
            cfg.resolved_log_dir(platform.as_ref()),
            platform.cache_dir().join("logs")
        );
        cfg.log_dir = "  custom/logs  ".to_string();
        assert_eq!(
            cfg.resolved_log_dir(platform.as_ref()),
            PathBuf::from("custom/logs")
        );

        let mut store = ConfigStore::load_or_create_default(dir.path());
        assert!(store.file_path().is_file());
        store.config_mut().log_dir = "D:/logs".to_string();
        store.relocate(relocated_dir.path()).expect("relocate");
        assert_eq!(store.file_path(), relocated_dir.path().join("config.toml"));
        assert!(store.file_path().is_file());
        assert_eq!(
            ConfigStore::load(relocated_dir.path()).config().log_dir,
            "D:/logs"
        );

        // Isolated pointer-file resolution checks (never touches host config).
        let exe_dir = default_executable_config_dir(platform.as_ref());
        assert!(exe_dir.is_absolute());
        let ptr = dir.path().join(CONFIG_DIR_POINTER_FILE);
        assert!(!has_custom_config_dir_in(std::slice::from_ref(&ptr)));
        assert_eq!(
            resolve_config_dir_from(std::slice::from_ref(&ptr), dir.path().to_path_buf()),
            dir.path()
        );
        std::fs::write(&ptr, "   \n").unwrap();
        assert!(!has_custom_config_dir_in(std::slice::from_ref(&ptr)));
        std::fs::write(&ptr, "  D:/custom-cfg  \n").unwrap();
        assert!(has_custom_config_dir_in(std::slice::from_ref(&ptr)));
        assert_eq!(
            resolve_config_dir_from(std::slice::from_ref(&ptr), dir.path().to_path_buf()),
            PathBuf::from("D:/custom-cfg")
        );
    }
}
