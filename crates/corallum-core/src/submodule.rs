//! Git submodule inspection and management helpers.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};
use crate::ops::OpsError;

/// Status of one submodule entry reported by `git submodule status --recursive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmoduleState {
    /// Checked out at the recorded commit.
    Clean,
    /// Not initialized yet (`-` prefix).
    Uninitialized,
    /// Checked out at a different commit (`+` prefix).
    Modified,
    /// Merge conflict (`U` prefix).
    Conflict,
}

impl SubmoduleState {
    /// Short display label.
    pub fn label(self) -> &'static str {
        match self {
            SubmoduleState::Clean => "干净",
            SubmoduleState::Uninitialized => "未初始化",
            SubmoduleState::Modified => "指针变化",
            SubmoduleState::Conflict => "冲突",
        }
    }
}

/// Metadata for a single Git submodule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmoduleInfo {
    /// Submodule name from `.gitmodules` (defaults to path).
    pub name: String,
    /// Repository-relative path.
    pub path: String,
    /// Configured URL from `.gitmodules`, if any.
    pub url: Option<String>,
    /// Recorded or checked-out commit OID.
    pub oid: String,
    /// Current state.
    pub state: SubmoduleState,
}

/// Fast zero-subprocess preview of configured submodules parsed directly from
/// `.gitmodules` (OIDs are empty and state defaults to `Clean` until the
/// background `git submodule status --recursive` pass finishes).
pub fn list_submodules_from_gitmodules(repo_path: &Path) -> Vec<SubmoduleInfo> {
    let url_map = parse_gitmodules_urls(&read_gitmodules(repo_path).unwrap_or_default());
    let mut out: Vec<SubmoduleInfo> = url_map
        .into_iter()
        .map(|(path, (name, url))| SubmoduleInfo {
            name,
            path,
            url,
            oid: String::new(),
            state: SubmoduleState::Clean,
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// List submodules by combining `git submodule status --recursive` and
/// `.gitmodules`.
pub fn list_submodules(
    runner: &CliRunner,
    repo_path: &Path,
) -> Result<Vec<SubmoduleInfo>, CliError> {
    let url_map = parse_gitmodules_urls(&read_gitmodules(repo_path).unwrap_or_default());
    if url_map.is_empty() {
        return Ok(Vec::new());
    }
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["submodule", "status", "--recursive"],
    ))?;
    Ok(parse_submodule_status(&output.stdout, &url_map))
}

fn parse_submodule_status(
    raw: &str,
    url_map: &HashMap<String, (String, Option<String>)>,
) -> Vec<SubmoduleInfo> {
    raw.lines()
        .filter_map(|line| {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.len() < 2 {
                return None;
            }
            let (prefix, rest) = trimmed.split_at(1);
            let state = match prefix {
                "-" => SubmoduleState::Uninitialized,
                "+" => SubmoduleState::Modified,
                "U" => SubmoduleState::Conflict,
                _ => SubmoduleState::Clean,
            };
            let mut parts = rest.split_whitespace();
            let oid = parts.next()?.to_string();
            let path = parts.next()?.to_string();
            let (name, url) = url_map
                .get(&path)
                .cloned()
                .unwrap_or_else(|| (path.clone(), None));
            Some(SubmoduleInfo {
                name,
                path,
                url,
                oid,
                state,
            })
        })
        .collect()
}

fn parse_gitmodules_urls(content: &str) -> HashMap<String, (String, Option<String>)> {
    let mut map = HashMap::new();
    let mut current_name: Option<String> = None;
    let mut current_path: Option<String> = None;
    let mut current_url: Option<String> = None;

    let flush = |map: &mut HashMap<String, (String, Option<String>)>,
                 name: &mut Option<String>,
                 path: &mut Option<String>,
                 url: &mut Option<String>| {
        if let Some(p) = path.take() {
            let n = name.take().unwrap_or_else(|| p.clone());
            map.insert(p, (n, url.take()));
        } else {
            *name = None;
            *url = None;
        }
    };

    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("[submodule \"") {
            flush(
                &mut map,
                &mut current_name,
                &mut current_path,
                &mut current_url,
            );
            current_name = rest.strip_suffix("\"]").map(str::to_string);
        } else if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if key == "path" {
                current_path = Some(val.to_string());
            } else if key == "url" {
                current_url = Some(val.to_string());
            }
        }
    }
    flush(
        &mut map,
        &mut current_name,
        &mut current_path,
        &mut current_url,
    );
    map
}

/// Update (and optionally initialize/recurse) submodules.
pub fn submodule_update(
    runner: &CliRunner,
    repo_path: &Path,
    path: Option<&str>,
    init: bool,
    recursive: bool,
) -> Result<(), CliError> {
    let mut args = vec!["submodule".to_string(), "update".to_string()];
    if init {
        args.push("--init".to_string());
    }
    if recursive {
        args.push("--recursive".to_string());
    }
    if let Some(p) = path {
        args.push("--".to_string());
        args.push(p.to_string());
    }
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Sync submodule URLs from `.gitmodules`.
pub fn submodule_sync(
    runner: &CliRunner,
    repo_path: &Path,
    path: Option<&str>,
) -> Result<(), CliError> {
    let mut args = vec!["submodule".to_string(), "sync".to_string()];
    if let Some(p) = path {
        args.push("--".to_string());
        args.push(p.to_string());
    }
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Read `.gitmodules` if present.
pub fn read_gitmodules(repo_path: &Path) -> Result<String, OpsError> {
    let path = repo_path.join(".gitmodules");
    if !path.is_file() {
        return Ok(String::new());
    }
    std::fs::read_to_string(&path).map_err(|source| OpsError::Io { path, source })
}

/// Write `.gitmodules` content.
pub fn write_gitmodules(repo_path: &Path, content: &str) -> Result<(), OpsError> {
    let path = repo_path.join(".gitmodules");
    std::fs::write(&path, content).map_err(|source| OpsError::Io { path, source })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submodule_state_labels_and_gitmodules_parsing_cover_all_variants() {
        assert_eq!(SubmoduleState::Clean.label(), "干净");
        assert_eq!(SubmoduleState::Uninitialized.label(), "未初始化");
        assert_eq!(SubmoduleState::Modified.label(), "指针变化");
        assert_eq!(SubmoduleState::Conflict.label(), "冲突");

        let dir = tempfile::tempdir().expect("temp repo");
        assert!(read_gitmodules(dir.path()).expect("empty").is_empty());
        assert!(list_submodules_from_gitmodules(dir.path()).is_empty());

        let content = "\
[submodule \"orphan\"]
\turl = https://example.com/orphan.git
[submodule \"b-lib\"]
\tpath = libs/b
\turl = https://example.com/b.git
[submodule \"a-lib\"]
\tpath = libs/a
";
        write_gitmodules(dir.path(), content).expect("write");
        assert_eq!(read_gitmodules(dir.path()).expect("read"), content);

        let preview = list_submodules_from_gitmodules(dir.path());
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].path, "libs/a");
        assert_eq!(preview[0].name, "a-lib");
        assert_eq!(preview[0].url, None);
        assert_eq!(preview[1].path, "libs/b");
        assert_eq!(preview[1].url.as_deref(), Some("https://example.com/b.git"));

        let url_map = parse_gitmodules_urls(content);
        let parsed = parse_submodule_status(
            " abc1111 libs/a\n-def2222 libs/b\n+1112222 extra\nU3334444 conflict\nx\n",
            &url_map,
        );
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].state, SubmoduleState::Clean);
        assert_eq!(parsed[1].state, SubmoduleState::Uninitialized);
        assert_eq!(parsed[2].state, SubmoduleState::Modified);
        assert_eq!(parsed[2].name, "extra");
        assert_eq!(parsed[3].state, SubmoduleState::Conflict);

        let runner = CliRunner::new(corallum_platform::default_platform());
        assert!(matches!(
            submodule_update(&runner, dir.path(), Some("libs/a"), true, true),
            Err(CliError::CommandFailed { .. })
        ));
        assert!(matches!(
            submodule_sync(&runner, dir.path(), Some("libs/a")),
            Err(CliError::CommandFailed { .. })
        ));
        let (_, records) = runner.recent_records(10, false);
        let has_tail = |tail: &[&str]| {
            records.iter().any(|r| {
                let args: Vec<&str> = r.args.iter().map(String::as_str).collect();
                args.ends_with(tail)
            })
        };
        assert!(has_tail(&[
            "submodule",
            "update",
            "--init",
            "--recursive",
            "--",
            "libs/a",
        ]));
        assert!(has_tail(&["submodule", "sync", "--", "libs/a"]));
    }
}
