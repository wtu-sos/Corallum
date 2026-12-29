//! Linux [`PlatformServices`] implementation and cross-host testable helpers.

use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
use crate::{ExternalToolPreset, PlatformError, PlatformServices, TerminalProgram, find_on_path};

/// Compute the Linux XDG config directory (`$XDG_CONFIG_HOME/corallum` or
/// `$HOME/.config/corallum`).
pub fn linux_config_dir(xdg_config: Option<&Path>, home: &Path) -> PathBuf {
    xdg_config
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".config"))
        .join("corallum")
}

/// Compute the Linux XDG cache directory (`$XDG_CACHE_HOME/corallum` or
/// `$HOME/.cache/corallum`).
pub fn linux_cache_dir(xdg_cache: Option<&Path>, home: &Path) -> PathBuf {
    xdg_cache
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".cache"))
        .join("corallum")
}

/// Preferred Linux terminal executables in priority order.
pub const LINUX_TERMINALS: &[&str] = &[
    "alacritty",
    "kitty",
    "wezterm",
    "gnome-terminal",
    "konsole",
    "x-terminal-emulator",
    "xterm",
];

/// Preferred Linux external Diff/Merge executables `(id, name, exe)`.
pub const LINUX_TOOLS: &[(&str, &str, &str)] = &[
    ("vscode", "VS Code", "code"),
    ("meld", "Meld", "meld"),
    ("kdiff3", "KDiff3", "kdiff3"),
    ("bcompare", "Beyond Compare", "bcompare"),
];

/// Linux platform services.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct LinuxPlatformServices {
    config_dir: PathBuf,
    cache_dir: PathBuf,
}

#[cfg(target_os = "linux")]
impl Default for LinuxPlatformServices {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let xdg_cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let xdg_cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
        Self {
            config_dir: linux_config_dir(xdg_cfg.as_deref(), &home),
            cache_dir: linux_cache_dir(xdg_cache.as_deref(), &home),
        }
    }
}

#[cfg(target_os = "linux")]
impl PlatformServices for LinuxPlatformServices {
    fn config_dir(&self) -> PathBuf {
        self.config_dir.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.cache_dir.clone()
    }

    fn normalize_repo_path(&self, path: &Path) -> PathBuf {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };
        std::fs::canonicalize(&absolute).unwrap_or(absolute)
    }

    fn repo_path_key(&self, path: &Path) -> String {
        self.normalize_repo_path(path)
            .to_string_lossy()
            .into_owned()
    }

    fn configure_background_command(&self, _command: &mut Command) {}

    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError> {
        if !path.exists() {
            return Err(PlatformError::NotFound(path.to_path_buf()));
        }
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or_else(|| Path::new("."))
        };
        Command::new("xdg-open")
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch {
                program: "xdg-open".to_string(),
                source,
            })
    }

    fn detect_terminal(&self) -> Option<TerminalProgram> {
        if let Some(term) = std::env::var_os("TERMINAL") {
            let path = PathBuf::from(term);
            if path.is_file() {
                return Some(TerminalProgram {
                    name: path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "terminal".to_string()),
                    program: path,
                });
            }
        }
        for exe in LINUX_TERMINALS {
            if let Some(found) = find_on_path(exe) {
                return Some(TerminalProgram {
                    name: (*exe).to_string(),
                    program: found,
                });
            }
        }
        None
    }

    fn open_in_terminal(&self, dir: &Path) -> Result<(), PlatformError> {
        if !dir.is_dir() {
            return Err(PlatformError::NotFound(dir.to_path_buf()));
        }
        let terminal = self.detect_terminal().ok_or_else(|| {
            PlatformError::Unavailable("no supported terminal emulator found in PATH".to_string())
        })?;
        Command::new(&terminal.program)
            .current_dir(dir)
            .stdin(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch {
                program: terminal.program.display().to_string(),
                source,
            })
    }

    fn detect_external_tools(&self) -> Vec<ExternalToolPreset> {
        let mut out = Vec::new();
        for &(id, name, exe) in LINUX_TOOLS {
            if let Some(program) = find_on_path(exe) {
                let (diff_args, merge_args, supports_editor) = match id {
                    "vscode" => (
                        vec![
                            "--wait".into(),
                            "--diff".into(),
                            "$LOCAL".into(),
                            "$REMOTE".into(),
                        ],
                        vec![
                            "--wait".into(),
                            "--merge".into(),
                            "$REMOTE".into(),
                            "$LOCAL".into(),
                            "$BASE".into(),
                            "$MERGED".into(),
                        ],
                        true,
                    ),
                    _ => (
                        vec!["$LOCAL".into(), "$REMOTE".into()],
                        vec![
                            "$BASE".into(),
                            "$LOCAL".into(),
                            "$REMOTE".into(),
                            "$MERGED".into(),
                        ],
                        false,
                    ),
                };
                out.push(ExternalToolPreset {
                    id: id.to_string(),
                    name: name.to_string(),
                    program,
                    diff_args,
                    merge_args,
                    supports_editor,
                    supports_diff: true,
                    supports_merge: true,
                });
            }
        }
        out
    }

    fn launch_external_detached(
        &self,
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<(), PlatformError> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch {
                program: program.display().to_string(),
                source,
            })
    }

    fn run_external_wait(
        &self,
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<Option<i32>, PlatformError> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let status = cmd.status().map_err(|source| PlatformError::Launch {
            program: program.display().to_string(),
            source,
        })?;
        Ok(status.code())
    }

    fn explorer_context_menu_installed(&self) -> bool {
        false
    }

    fn install_explorer_context_menu(&self, _exe_path: &Path) -> Result<(), PlatformError> {
        Err(PlatformError::Unavailable(
            "Explorer context menu is Windows-only".to_string(),
        ))
    }

    fn uninstall_explorer_context_menu(&self) -> Result<(), PlatformError> {
        Err(PlatformError::Unavailable(
            "Explorer context menu is Windows-only".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_xdg_paths_and_tool_lists_match_conventions() {
        let home = Path::new("/home/dev");
        assert_eq!(
            linux_config_dir(None, home),
            PathBuf::from("/home/dev/.config/corallum")
        );
        assert_eq!(
            linux_config_dir(Some(Path::new("/opt/xdg")), home),
            PathBuf::from("/opt/xdg/corallum")
        );
        assert_eq!(
            linux_cache_dir(None, home),
            PathBuf::from("/home/dev/.cache/corallum")
        );
        assert!(LINUX_TERMINALS.contains(&"alacritty"));
        assert!(LINUX_TOOLS.iter().any(|(id, _, _)| *id == "meld"));
    }
}
