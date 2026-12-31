//! Platform abstraction layer for Corallum.
//!
//! All operating-system specific behavior (config/cache directory lookup, path
//! normalization, and background subprocess flags) is isolated behind
//! [`PlatformServices`] so the rest of the workspace stays platform agnostic.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::WindowsPlatformServices;

pub mod linux;
pub mod macos;

#[cfg(target_os = "macos")]
pub use macos::MacOsPlatformServices;

#[cfg(target_os = "linux")]
pub use linux::LinuxPlatformServices;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod fallback;
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub use fallback::FallbackPlatformServices;

/// A terminal emulator executable discovered on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalProgram {
    /// Human-readable terminal name (e.g. `Windows Terminal`).
    pub name: String,
    /// Absolute path or executable name of the terminal program.
    pub program: PathBuf,
}

/// A verified Python interpreter executable discovered on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonInterpreter {
    /// Executable name or path (e.g. `py`, `python`, `python3`).
    pub program: PathBuf,
    /// Extra prefix arguments required before the script path (e.g. `["-3"]` for `py`).
    pub prefix_args: Vec<String>,
    /// Reported version line (e.g. `"Python 3.11.9"`).
    pub version: String,
}

/// Probe candidate `(program, prefix_args)` pairs by actually executing
/// `--version` windowlessly and accepting only exit code `0` with `"Python"`
/// in stdout/stderr (skipping Windows Microsoft Store placeholder stubs).
pub fn probe_python_candidates(
    platform: &(impl PlatformServices + ?Sized),
    candidates: &[(&str, &[&str])],
) -> Option<PythonInterpreter> {
    use std::process::Stdio;
    for &(program, prefix) in candidates {
        let mut command = Command::new(program);
        command
            .args(prefix)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform.configure_background_command(&mut command);
        let Ok(output) = command.output() else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let version = stdout
            .lines()
            .chain(stderr.lines())
            .map(str::trim)
            .find(|line| line.to_ascii_lowercase().contains("python"))
            .unwrap_or("")
            .to_string();
        if !version.is_empty() {
            return Some(PythonInterpreter {
                program: PathBuf::from(program),
                prefix_args: prefix.iter().map(|s| (*s).to_string()).collect(),
                version,
            });
        }
    }
    None
}

/// Kind of external developer tool discovered on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalToolKind {
    /// Text editor (e.g. VS Code, Cursor, Notepad++).
    Editor,
    /// 2-way diff viewer.
    Diff,
    /// 3-way merge conflict resolver.
    Merge,
}

/// An external Diff/Merge/Editor tool preset discovered on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalToolPreset {
    /// Stable identifier (e.g. `"vscode"`, `"bcompare"`, `"kdiff3"`, `"winmerge"`, `"p4merge"`).
    pub id: String,
    /// Display name (e.g. `"VS Code"`).
    pub name: String,
    /// Absolute path to the executable.
    pub program: PathBuf,
    /// Default argument template for diff (`$LOCAL`, `$REMOTE`).
    pub diff_args: Vec<String>,
    /// Default argument template for 3-way merge (`$BASE`, `$LOCAL`, `$REMOTE`, `$MERGED`).
    pub merge_args: Vec<String>,
    /// Whether this tool can be used as an editor / diff / merge tool.
    pub supports_editor: bool,
    pub supports_diff: bool,
    pub supports_merge: bool,
}

/// Expand `$BASE`, `$LOCAL`, `$REMOTE`, `$MERGED` placeholders inside a list
/// of command arguments without invoking a shell (preserving spaces and UTF-8).
pub fn expand_tool_args(
    template: &[String],
    base: Option<&Path>,
    local: Option<&Path>,
    remote: Option<&Path>,
    merged: Option<&Path>,
) -> Vec<String> {
    let replace = |arg: &str| -> String {
        let mut out = arg.to_string();
        if let Some(p) = base {
            out = out.replace("$BASE", &p.to_string_lossy());
        }
        if let Some(p) = local {
            out = out.replace("$LOCAL", &p.to_string_lossy());
        }
        if let Some(p) = remote {
            out = out.replace("$REMOTE", &p.to_string_lossy());
        }
        if let Some(p) = merged {
            out = out.replace("$MERGED", &p.to_string_lossy());
        }
        out
    };
    template.iter().map(|arg| replace(arg)).collect()
}

/// Errors returned by external platform actions.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// The target path does not exist on disk.
    #[error("path does not exist: {}", .0.display())]
    NotFound(PathBuf),
    /// No supported terminal emulator is available.
    #[error("no terminal emulator available: {0}")]
    Unavailable(String),
    /// Launching the external program failed.
    #[error("failed to launch {program}: {source}")]
    Launch {
        /// Name or path of the program that failed to start.
        program: String,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
}

/// Services that differ between operating systems.
pub trait PlatformServices: Send + Sync {
    /// Directory where user-visible configuration, `state.json` and workspace
    /// files are stored.
    fn config_dir(&self) -> PathBuf;

    /// Directory for disposable caches.
    fn cache_dir(&self) -> PathBuf;

    /// Return an absolute, normalized path for display and for passing to
    /// `git.exe` (on Windows this strips the `\\?\` extended-length prefix).
    fn normalize_repo_path(&self, path: &Path) -> PathBuf;

    /// Return a canonical lookup key for `path`, suitable for maps and
    /// per-repository locks. On Windows this is case-insensitive and uses
    /// backslash separators.
    fn repo_path_key(&self, path: &Path) -> String;

    /// Apply platform-specific flags so that the command runs without showing
    /// a console window (and in its own background process group).
    fn configure_background_command(&self, command: &mut Command);

    /// Reveal `path` in the operating system file manager, selecting the item
    /// when `path` is a file.
    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError>;

    /// Detect the preferred installed terminal emulator, if any.
    fn detect_terminal(&self) -> Option<TerminalProgram>;

    /// Open a visible terminal window with `dir` as its working directory.
    fn open_in_terminal(&self, dir: &Path) -> Result<(), PlatformError>;

    /// Discover installed external Editor/Diff/Merge tools on this machine.
    fn detect_external_tools(&self) -> Vec<ExternalToolPreset>;

    /// Launch an external tool detached (does not block waiting for exit).
    fn launch_external_detached(
        &self,
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<(), PlatformError>;

    /// Launch an external tool and block until it exits, returning its exit code.
    fn run_external_wait(
        &self,
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<Option<i32>, PlatformError>;

    /// Whether the zero-elevation Explorer context menu is registered.
    fn explorer_context_menu_installed(&self) -> bool;

    /// Register "Open with Corallum" under HKCU Explorer context menus (zero elevation).
    fn install_explorer_context_menu(&self, exe_path: &Path) -> Result<(), PlatformError>;

    /// Remove Corallum's HKCU Explorer context menu entries.
    fn uninstall_explorer_context_menu(&self) -> Result<(), PlatformError>;

    /// Detect a working Python interpreter (skipping OS placeholder stubs such
    /// as Windows' Microsoft Store `python3.exe` alias).
    fn detect_python(&self) -> Option<PythonInterpreter>
    where
        Self: Sized,
    {
        #[cfg(windows)]
        const CANDIDATES: &[(&str, &[&str])] =
            &[("py", &["-3"]), ("python", &[]), ("python3", &[])];
        #[cfg(not(windows))]
        const CANDIDATES: &[(&str, &[&str])] = &[("python3", &[]), ("python", &[])];
        probe_python_candidates(self, CANDIDATES)
    }
}

/// Convenience helper invoking platform Python detection through a trait object.
pub fn detect_python_for(platform: &dyn PlatformServices) -> Option<PythonInterpreter> {
    struct DynPlatform<'a>(&'a dyn PlatformServices);
    impl PlatformServices for DynPlatform<'_> {
        fn config_dir(&self) -> PathBuf {
            self.0.config_dir()
        }
        fn cache_dir(&self) -> PathBuf {
            self.0.cache_dir()
        }
        fn normalize_repo_path(&self, path: &Path) -> PathBuf {
            self.0.normalize_repo_path(path)
        }
        fn repo_path_key(&self, path: &Path) -> String {
            self.0.repo_path_key(path)
        }
        fn configure_background_command(&self, cmd: &mut Command) {
            self.0.configure_background_command(cmd);
        }
        fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError> {
            self.0.reveal_in_file_manager(path)
        }
        fn detect_terminal(&self) -> Option<TerminalProgram> {
            self.0.detect_terminal()
        }
        fn open_in_terminal(&self, dir: &Path) -> Result<(), PlatformError> {
            self.0.open_in_terminal(dir)
        }
        fn detect_external_tools(&self) -> Vec<ExternalToolPreset> {
            self.0.detect_external_tools()
        }
        fn launch_external_detached(
            &self,
            p: &Path,
            a: &[String],
            c: Option<&Path>,
        ) -> Result<(), PlatformError> {
            self.0.launch_external_detached(p, a, c)
        }
        fn run_external_wait(
            &self,
            p: &Path,
            a: &[String],
            c: Option<&Path>,
        ) -> Result<Option<i32>, PlatformError> {
            self.0.run_external_wait(p, a, c)
        }
        fn explorer_context_menu_installed(&self) -> bool {
            self.0.explorer_context_menu_installed()
        }
        fn install_explorer_context_menu(&self, exe: &Path) -> Result<(), PlatformError> {
            self.0.install_explorer_context_menu(exe)
        }
        fn uninstall_explorer_context_menu(&self) -> Result<(), PlatformError> {
            self.0.uninstall_explorer_context_menu()
        }
    }
    DynPlatform(platform).detect_python()
}

/// Create the platform implementation for the current operating system.
pub fn default_platform() -> Arc<dyn PlatformServices> {
    #[cfg(windows)]
    {
        Arc::new(WindowsPlatformServices::default())
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(MacOsPlatformServices::default())
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(LinuxPlatformServices::default())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Arc::new(FallbackPlatformServices::default())
    }
}

/// Look up an executable by name in the `PATH` environment variable.
pub fn find_on_path(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Strip a Windows extended-length path prefix (`\\?\`) when the path can be
/// represented as an ordinary path.
///
/// * `\\?\D:\work\repo` becomes `D:\work\repo`
/// * `\\?\UNC\server\share\repo` becomes `\\server\share\repo`
///
/// Paths without an extended-length prefix are returned unchanged. This helper
/// is a no-op on non-Windows platforms where `\\?\` is not a special prefix.
pub fn strip_extended_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.as_os_str().to_string_lossy();
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            // Only simplify verbatim disk paths (e.g. `D:\...`). Other device
            // paths (like `\\?\Volume{...}`) must keep their prefix.
            let bytes = rest.as_bytes();
            if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return PathBuf::from(rest);
            }
        }
    }
    path.to_path_buf()
}

/// Lexically normalize a path without touching the file system: makes it
/// absolute against `base` (when relative) and resolves `.` / `..` segments.
pub fn lexical_normalize(path: &Path, base: &Path) -> PathBuf {
    use std::path::Component;

    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    };

    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn strips_verbatim_disk_prefix() {
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\D:\git\Corallum")),
            PathBuf::from(r"D:\git\Corallum")
        );
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\C:\Users\dev\repo\target\app.exe")),
            PathBuf::from(r"C:\Users\dev\repo\target\app.exe")
        );
    }

    #[cfg(windows)]
    #[test]
    fn strips_verbatim_unc_prefix() {
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\UNC\server\share\repo")),
            PathBuf::from(r"\\server\share\repo")
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn strip_extended_prefix_is_noop_on_non_windows() {
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\D:\git\Corallum")),
            PathBuf::from(r"\\?\D:\git\Corallum")
        );
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\UNC\server\share\repo")),
            PathBuf::from(r"\\?\UNC\server\share\repo")
        );
    }

    #[test]
    fn keeps_plain_paths_and_device_paths_unchanged() {
        assert_eq!(
            strip_extended_prefix(Path::new(r"D:\git\Corallum")),
            PathBuf::from(r"D:\git\Corallum")
        );
        assert_eq!(
            strip_extended_prefix(Path::new(r"\\?\Volume{1234}\repo")),
            PathBuf::from(r"\\?\Volume{1234}\repo")
        );
    }

    #[test]
    fn lexical_normalize_resolves_relative_segments() {
        #[cfg(windows)]
        {
            let base = Path::new(r"D:\work");
            assert_eq!(
                lexical_normalize(Path::new(r"..\other\repo\."), base),
                PathBuf::from(r"D:\other\repo")
            );
            assert_eq!(
                lexical_normalize(Path::new(r"D:\a\b\..\c"), base),
                PathBuf::from(r"D:\a\c")
            );
        }
        #[cfg(not(windows))]
        {
            let base = Path::new("/work");
            assert_eq!(
                lexical_normalize(Path::new("../other/repo/."), base),
                PathBuf::from("/other/repo")
            );
            assert_eq!(
                lexical_normalize(Path::new("/a/b/../c"), base),
                PathBuf::from("/a/c")
            );
        }
    }

    #[test]
    fn expand_tool_args_preserves_spaces_and_utf8() {
        let tpl = vec![
            "--wait".to_string(),
            "--merge".to_string(),
            "$REMOTE".to_string(),
            "$LOCAL".to_string(),
            "$BASE".to_string(),
            "$MERGED".to_string(),
        ];
        let expanded = expand_tool_args(
            &tpl,
            Some(Path::new(r"D:\my repo\base 文件.txt")),
            Some(Path::new(r"D:\my repo\ours.txt")),
            Some(Path::new(r"D:\my repo\theirs.txt")),
            Some(Path::new(r"D:\my repo\merged.txt")),
        );
        assert_eq!(expanded[2], r"D:\my repo\theirs.txt");
        assert_eq!(expanded[3], r"D:\my repo\ours.txt");
        assert_eq!(expanded[4], r"D:\my repo\base 文件.txt");
        assert_eq!(expanded[5], r"D:\my repo\merged.txt");
    }

    #[test]
    fn probe_python_skips_failing_stub_and_detects_real_python() {
        let platform = default_platform();
        // Leading nonexistent executable simulates a broken stub.
        let found = probe_python_candidates(
            &*platform,
            &[
                ("corallum-no-such-python-stub", &[]),
                ("py", &["-3"]),
                ("python", &[]),
                ("python3", &[]),
            ],
        );
        if let Some(py) = found {
            assert!(
                py.version.to_ascii_lowercase().contains("python"),
                "unexpected version line: {}",
                py.version
            );
        }
    }
}
