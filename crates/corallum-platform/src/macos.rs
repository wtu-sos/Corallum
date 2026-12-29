//! macOS [`PlatformServices`] implementation and cross-host testable helpers.

use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
use crate::{ExternalToolPreset, PlatformError, PlatformServices, TerminalProgram, find_on_path};

/// Compute the standard macOS configuration directory (`~/Library/Application Support/Corallum`).
pub fn macos_config_dir(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("Corallum")
}

/// Compute the standard macOS cache directory (`~/Library/Caches/Corallum`).
pub fn macos_cache_dir(home: &Path) -> PathBuf {
    home.join("Library").join("Caches").join("Corallum")
}

/// Build the `open` invocation arguments for revealing `path` in Finder.
pub fn macos_reveal_args(path: &Path) -> Vec<String> {
    vec!["-R".to_string(), path.display().to_string()]
}

/// Preferred macOS terminal emulator names in priority order.
pub const MACOS_TERMINALS: &[&str] = &["iTerm", "Ghostty", "WezTerm", "Terminal"];

/// Known macOS external Diff/Merge/Editor app bundle paths `(id, name, path)`.
pub const MACOS_TOOL_BUNDLES: &[(&str, &str, &str)] = &[
    (
        "vscode",
        "VS Code",
        "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
    ),
    (
        "bcompare",
        "Beyond Compare",
        "/Applications/Beyond Compare.app/Contents/MacOS/bcomp",
    ),
    (
        "kaleidoscope",
        "Kaleidoscope",
        "/Applications/Kaleidoscope.app/Contents/MacOS/ksdiff",
    ),
    (
        "p4merge",
        "P4Merge",
        "/Applications/p4merge.app/Contents/MacOS/p4merge",
    ),
    (
        "kdiff3",
        "KDiff3",
        "/Applications/kdiff3.app/Contents/MacOS/kdiff3",
    ),
];

/// macOS platform services.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone)]
pub struct MacOsPlatformServices {
    config_dir: PathBuf,
    cache_dir: PathBuf,
}

#[cfg(target_os = "macos")]
impl Default for MacOsPlatformServices {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            config_dir: macos_config_dir(&home),
            cache_dir: macos_cache_dir(&home),
        }
    }
}

#[cfg(target_os = "macos")]
impl PlatformServices for MacOsPlatformServices {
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
        Command::new("open")
            .args(macos_reveal_args(path))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch {
                program: "open".to_string(),
                source,
            })
    }

    fn detect_terminal(&self) -> Option<TerminalProgram> {
        for name in MACOS_TERMINALS {
            let app = PathBuf::from(format!("/Applications/{name}.app"));
            if app.is_dir() {
                return Some(TerminalProgram {
                    name: (*name).to_string(),
                    program: PathBuf::from("open"),
                });
            }
        }
        Some(TerminalProgram {
            name: "Terminal".to_string(),
            program: PathBuf::from("open"),
        })
    }

    fn open_in_terminal(&self, dir: &Path) -> Result<(), PlatformError> {
        if !dir.is_dir() {
            return Err(PlatformError::NotFound(dir.to_path_buf()));
        }
        let terminal = self.detect_terminal().ok_or_else(|| {
            PlatformError::Unavailable("no macOS terminal application detected".to_string())
        })?;
        Command::new(&terminal.program)
            .args(["-a", &terminal.name])
            .arg(dir)
            .stdin(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch {
                program: terminal.name,
                source,
            })
    }

    fn detect_external_tools(&self) -> Vec<ExternalToolPreset> {
        let mut out = Vec::new();
        for &(id, name, path) in MACOS_TOOL_BUNDLES {
            let program = PathBuf::from(path);
            let resolved = if program.is_file() {
                Some(program)
            } else if id == "vscode" {
                find_on_path("code")
            } else {
                None
            };
            if let Some(exe) = resolved {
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
                    program: exe,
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
    fn macos_paths_and_reveal_args_match_conventions() {
        let home = Path::new("/Users/dev");
        assert_eq!(
            macos_config_dir(home),
            PathBuf::from("/Users/dev/Library/Application Support/Corallum")
        );
        assert_eq!(
            macos_cache_dir(home),
            PathBuf::from("/Users/dev/Library/Caches/Corallum")
        );
        assert_eq!(
            macos_reveal_args(Path::new("/Users/dev/repo/main.rs")),
            vec!["-R", "/Users/dev/repo/main.rs"]
        );
        assert!(MACOS_TERMINALS.contains(&"iTerm"));
        assert!(
            MACOS_TOOL_BUNDLES
                .iter()
                .any(|(id, _, _)| *id == "kaleidoscope")
        );
    }
}
