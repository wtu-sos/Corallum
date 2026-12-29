//! Fallback [`PlatformServices`] implementation for non-Windows platforms.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{ExternalToolPreset, PlatformError, PlatformServices, TerminalProgram, find_on_path};

/// Minimal platform implementation for macOS / Linux.
#[derive(Debug, Clone)]
pub struct FallbackPlatformServices {
    config_dir: PathBuf,
    cache_dir: PathBuf,
}

impl Default for FallbackPlatformServices {
    fn default() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let config_dir = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")))
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("corallum");
        let cache_dir = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".cache")))
            .unwrap_or_else(|| PathBuf::from(".cache"))
            .join("corallum");
        Self {
            config_dir,
            cache_dir,
        }
    }
}

impl PlatformServices for FallbackPlatformServices {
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

    fn configure_background_command(&self, _command: &mut Command) {
        // No console windows on Unix-like systems.
    }

    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError> {
        if !path.exists() {
            return Err(PlatformError::NotFound(path.to_path_buf()));
        }
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = Command::new("open");
            command.arg("-R").arg(path);
            command
        };
        #[cfg(not(target_os = "macos"))]
        let mut command = {
            let dir = if path.is_dir() {
                path
            } else {
                path.parent().unwrap_or_else(|| Path::new("."))
            };
            let mut command = Command::new("xdg-open");
            command.arg(dir);
            command
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
            .spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch {
                program: "file manager".to_string(),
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
        for exe in [
            "x-terminal-emulator",
            "gnome-terminal",
            "konsole",
            "alacritty",
            "kitty",
            "wezterm",
            "xterm",
        ] {
            if let Some(found) = find_on_path(exe) {
                return Some(TerminalProgram {
                    name: exe.to_string(),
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
            PlatformError::Unavailable("no terminal emulator in PATH".to_string())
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
        let mut tools = Vec::new();
        if let Some(program) = find_on_path("code") {
            tools.push(ExternalToolPreset {
                id: "vscode".to_string(),
                name: "VS Code".to_string(),
                program,
                diff_args: vec![
                    "--wait".into(),
                    "--diff".into(),
                    "$LOCAL".into(),
                    "$REMOTE".into(),
                ],
                merge_args: vec![
                    "--wait".into(),
                    "--merge".into(),
                    "$REMOTE".into(),
                    "$LOCAL".into(),
                    "$BASE".into(),
                    "$MERGED".into(),
                ],
                supports_editor: true,
                supports_diff: true,
                supports_merge: true,
            });
        }
        tools
    }

    fn launch_external_detached(
        &self,
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<(), PlatformError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        command
            .spawn()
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
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        let status = command.status().map_err(|source| PlatformError::Launch {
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
            "Windows Explorer integration is only available on Windows".to_string(),
        ))
    }

    fn uninstall_explorer_context_menu(&self) -> Result<(), PlatformError> {
        Err(PlatformError::Unavailable(
            "Windows Explorer integration is only available on Windows".to_string(),
        ))
    }
}
