//! Built-in Git Flow workflow implemented purely via [`CliRunner`] (zero
//! dependency on external `git-flow` shell scripts).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliRequest, CliRunner};
use crate::ops::OpsError;

/// Branch naming prefixes used by Git Flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFlowConfig {
    pub main_branch: String,
    pub develop_branch: String,
    pub feature_prefix: String,
    pub release_prefix: String,
    pub hotfix_prefix: String,
    pub tag_prefix: String,
}

impl Default for GitFlowConfig {
    fn default() -> Self {
        Self {
            main_branch: "main".to_string(),
            develop_branch: "develop".to_string(),
            feature_prefix: "feature/".to_string(),
            release_prefix: "release/".to_string(),
            hotfix_prefix: "hotfix/".to_string(),
            tag_prefix: String::new(),
        }
    }
}

/// Read configured `gitflow.*` settings from Git config, falling back to
/// defaults.
pub fn read_git_flow_config(runner: &CliRunner, repo_path: &Path) -> GitFlowConfig {
    let get = |key: &str, default: &str| -> String {
        runner
            .run(CliRequest::read(
                repo_path.to_path_buf(),
                ["config", "--get", key],
            ))
            .ok()
            .map(|o| o.stdout.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default.to_string())
    };
    let d = GitFlowConfig::default();
    GitFlowConfig {
        main_branch: get("gitflow.branch.master", &d.main_branch),
        develop_branch: get("gitflow.branch.develop", &d.develop_branch),
        feature_prefix: get("gitflow.prefix.feature", &d.feature_prefix),
        release_prefix: get("gitflow.prefix.release", &d.release_prefix),
        hotfix_prefix: get("gitflow.prefix.hotfix", &d.hotfix_prefix),
        tag_prefix: get("gitflow.prefix.versiontag", &d.tag_prefix),
    }
}

/// Initialize Git Flow config and ensure the `develop` branch exists.
pub fn git_flow_init(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
) -> Result<(), OpsError> {
    for (k, v) in [
        ("gitflow.branch.master", cfg.main_branch.as_str()),
        ("gitflow.branch.develop", cfg.develop_branch.as_str()),
        ("gitflow.prefix.feature", cfg.feature_prefix.as_str()),
        ("gitflow.prefix.release", cfg.release_prefix.as_str()),
        ("gitflow.prefix.hotfix", cfg.hotfix_prefix.as_str()),
        ("gitflow.prefix.versiontag", cfg.tag_prefix.as_str()),
    ] {
        runner.run(CliRequest::write(repo_path.to_path_buf(), ["config", k, v]))?;
    }
    let dev_exists = runner
        .run(CliRequest::read(
            repo_path.to_path_buf(),
            [
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{}", cfg.develop_branch),
            ],
        ))
        .is_ok();
    if !dev_exists {
        runner.run(CliRequest::write(
            repo_path.to_path_buf(),
            ["branch", &cfg.develop_branch, &cfg.main_branch],
        ))?;
    }
    Ok(())
}

/// Start a feature branch from `develop`.
pub fn feature_start(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    name: &str,
) -> Result<String, OpsError> {
    let branch = format!("{}{}", cfg.feature_prefix, name.trim());
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", "-b", &branch, &cfg.develop_branch],
    ))?;
    Ok(branch)
}

/// Finish a feature branch: merge `--no-ff` into `develop` and delete it.
pub fn feature_finish(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    name: &str,
) -> Result<(), OpsError> {
    let branch = format!("{}{}", cfg.feature_prefix, name.trim());
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", &cfg.develop_branch],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["merge", "--no-ff", "--no-edit", &branch],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["branch", "-d", &branch],
    ))?;
    Ok(())
}

/// Start a release branch from `develop`.
pub fn release_start(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    version: &str,
) -> Result<String, OpsError> {
    let branch = format!("{}{}", cfg.release_prefix, version.trim());
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", "-b", &branch, &cfg.develop_branch],
    ))?;
    Ok(branch)
}

/// Finish a release branch: merge into `main`, tag, back-merge into `develop`,
/// and delete the release branch.
pub fn release_finish(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    version: &str,
) -> Result<(), OpsError> {
    finish_version_branch(runner, repo_path, cfg, &cfg.release_prefix, version)
}

/// Start a hotfix branch from `main`.
pub fn hotfix_start(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    version: &str,
) -> Result<String, OpsError> {
    let branch = format!("{}{}", cfg.hotfix_prefix, version.trim());
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", "-b", &branch, &cfg.main_branch],
    ))?;
    Ok(branch)
}

/// Finish a hotfix branch: merge into `main`, tag, back-merge into `develop`,
/// and delete the hotfix branch.
pub fn hotfix_finish(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    version: &str,
) -> Result<(), OpsError> {
    finish_version_branch(runner, repo_path, cfg, &cfg.hotfix_prefix, version)
}

fn finish_version_branch(
    runner: &CliRunner,
    repo_path: &Path,
    cfg: &GitFlowConfig,
    prefix: &str,
    version: &str,
) -> Result<(), OpsError> {
    let ver = version.trim();
    let branch = format!("{prefix}{ver}");
    let tag = format!("{}{ver}", cfg.tag_prefix);

    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", &cfg.main_branch],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["merge", "--no-ff", "--no-edit", &branch],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["tag", "-a", &tag, "-m", &format!("Release {tag}")],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", &cfg.develop_branch],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["merge", "--no-ff", "--no-edit", &branch],
    ))?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["branch", "-d", &branch],
    ))?;
    Ok(())
}
