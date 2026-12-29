//! Windows implementation of [`PlatformServices`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use directories::ProjectDirs;

use crate::{
    ExternalToolPreset, PlatformError, PlatformServices, TerminalProgram, find_on_path,
    strip_extended_prefix,
};

/// `CREATE_NO_WINDOW` from the Win32 process creation flags.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Windows platform services.
#[derive(Debug, Clone)]
pub struct WindowsPlatformServices {
    config_dir: PathBuf,
    cache_dir: PathBuf,
}

impl Default for WindowsPlatformServices {
    fn default() -> Self {
        let dirs = ProjectDirs::from("", "", "Corallum");
        // `directories` 6 places project config under `<RoamingAppData>\Corallum\config`.
        // Corallum keeps `config.toml`, `state.json` and `workspaces\` directly
        // under `<RoamingAppData>\Corallum`, matching docs/architecture.md.
        let config_dir = dirs
            .as_ref()
            .map(|d| {
                let dir = d.config_dir();
                if dir.file_name().is_some_and(|name| name == "config") {
                    dir.parent()
                        .map_or_else(|| dir.to_path_buf(), Path::to_path_buf)
                } else {
                    dir.to_path_buf()
                }
            })
            .or_else(|| {
                std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Corallum"))
            })
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\Corallum"));
        let cache_dir = dirs
            .as_ref()
            .map(|d| d.cache_dir().to_path_buf())
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Corallum"))
            })
            .unwrap_or_else(|| config_dir.clone());
        Self {
            config_dir,
            cache_dir,
        }
    }
}

impl PlatformServices for WindowsPlatformServices {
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
        let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
        strip_extended_prefix(&canonical)
    }

    fn repo_path_key(&self, path: &Path) -> String {
        let normalized = self.normalize_repo_path(path);
        normalized
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase()
    }

    fn configure_background_command(&self, command: &mut Command) {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError> {
        if !path.exists() {
            return Err(PlatformError::NotFound(path.to_path_buf()));
        }
        let (program, args) = explorer_invocation(path, path.is_dir());
        let mut command = Command::new(&program);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
            .spawn()
            .map(|_| ())
            .map_err(|source| PlatformError::Launch { program, source })
    }

    fn detect_terminal(&self) -> Option<TerminalProgram> {
        let candidates = [
            ("Windows Terminal", wt_candidates()),
            ("PowerShell 7", pwsh_candidates()),
            ("Windows PowerShell", powershell_candidates()),
        ];
        for (name, paths) in candidates {
            for path in paths {
                if path.is_file() {
                    return Some(TerminalProgram {
                        name: name.to_string(),
                        program: path,
                    });
                }
            }
        }
        None
    }

    fn open_in_terminal(&self, dir: &Path) -> Result<(), PlatformError> {
        if !dir.is_dir() {
            return Err(PlatformError::NotFound(dir.to_path_buf()));
        }
        let terminal = self.detect_terminal().ok_or_else(|| {
            PlatformError::Unavailable(
                "no supported terminal found (expected wt.exe, pwsh.exe, or powershell.exe)"
                    .to_string(),
            )
        })?;
        let mut command = terminal_command(&terminal, dir);
        command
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
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);

        // VS Code
        let mut vscode = Vec::new();
        if let Some(found) = find_on_path("code.cmd") {
            vscode.push(found);
        }
        if let Some(l) = &local {
            vscode.push(l.join(r"Programs\Microsoft VS Code\Code.exe"));
        }
        if let Some(p) = &pf {
            vscode.push(p.join(r"Microsoft VS Code\Code.exe"));
        }
        if let Some(program) = first_existing(&vscode) {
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

        // Beyond Compare
        let mut bcomp = Vec::new();
        if let Some(found) = find_on_path("BComp.exe") {
            bcomp.push(found);
        }
        for root in [&pf, &pf86].into_iter().flatten() {
            bcomp.push(root.join(r"Beyond Compare 5\BComp.exe"));
            bcomp.push(root.join(r"Beyond Compare 4\BComp.exe"));
        }
        if let Some(program) = first_existing(&bcomp) {
            tools.push(ExternalToolPreset {
                id: "bcompare".to_string(),
                name: "Beyond Compare".to_string(),
                program,
                diff_args: vec!["$LOCAL".into(), "$REMOTE".into()],
                merge_args: vec![
                    "$LOCAL".into(),
                    "$REMOTE".into(),
                    "$BASE".into(),
                    "$MERGED".into(),
                ],
                supports_editor: false,
                supports_diff: true,
                supports_merge: true,
            });
        }

        // KDiff3
        let mut kdiff3 = Vec::new();
        if let Some(found) = find_on_path("kdiff3.exe") {
            kdiff3.push(found);
        }
        for root in [&pf, &pf86].into_iter().flatten() {
            kdiff3.push(root.join(r"KDiff3\kdiff3.exe"));
        }
        if let Some(program) = first_existing(&kdiff3) {
            tools.push(ExternalToolPreset {
                id: "kdiff3".to_string(),
                name: "KDiff3".to_string(),
                program,
                diff_args: vec!["$LOCAL".into(), "$REMOTE".into()],
                merge_args: vec![
                    "$BASE".into(),
                    "$LOCAL".into(),
                    "$REMOTE".into(),
                    "-o".into(),
                    "$MERGED".into(),
                ],
                supports_editor: false,
                supports_diff: true,
                supports_merge: true,
            });
        }

        // WinMerge
        let mut winmerge = Vec::new();
        if let Some(found) = find_on_path("WinMergeU.exe") {
            winmerge.push(found);
        }
        for root in [&pf, &pf86].into_iter().flatten() {
            winmerge.push(root.join(r"WinMerge\WinMergeU.exe"));
        }
        if let Some(program) = first_existing(&winmerge) {
            tools.push(ExternalToolPreset {
                id: "winmerge".to_string(),
                name: "WinMerge".to_string(),
                program,
                diff_args: vec!["/e".into(), "/u".into(), "$LOCAL".into(), "$REMOTE".into()],
                merge_args: vec![
                    "/e".into(),
                    "/u".into(),
                    "/fm".into(),
                    "$LOCAL".into(),
                    "$BASE".into(),
                    "$REMOTE".into(),
                    "/o".into(),
                    "$MERGED".into(),
                ],
                supports_editor: false,
                supports_diff: true,
                supports_merge: true,
            });
        }

        // P4Merge
        let mut p4merge = Vec::new();
        if let Some(found) = find_on_path("p4merge.exe") {
            p4merge.push(found);
        }
        for root in [&pf, &pf86].into_iter().flatten() {
            p4merge.push(root.join(r"Perforce\p4merge.exe"));
        }
        if let Some(program) = first_existing(&p4merge) {
            tools.push(ExternalToolPreset {
                id: "p4merge".to_string(),
                name: "P4Merge".to_string(),
                program,
                diff_args: vec!["$LOCAL".into(), "$REMOTE".into()],
                merge_args: vec![
                    "$BASE".into(),
                    "$REMOTE".into(),
                    "$LOCAL".into(),
                    "$MERGED".into(),
                ],
                supports_editor: false,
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
}

fn first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

/// Build the command used to open `terminal` in `dir` (visible window).
fn terminal_command(terminal: &TerminalProgram, dir: &Path) -> Command {
    let mut command = Command::new(&terminal.program);
    let stem = terminal
        .program
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if stem == "wt" {
        command.arg("-d").arg(dir);
    } else {
        command.arg("-NoExit");
    }
    command.current_dir(dir);
    command
}

/// Build the `explorer.exe` invocation for revealing `path`.
fn explorer_invocation(path: &Path, is_dir: bool) -> (String, Vec<String>) {
    let explorer = std::env::var("SystemRoot")
        .map(|root| format!(r"{root}\explorer.exe"))
        .unwrap_or_else(|_| "explorer.exe".to_string());
    let target = path.display().to_string();
    let arg = if is_dir {
        target
    } else {
        format!("/select,{target}")
    };
    (explorer, vec![arg])
}

fn wt_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out.push(PathBuf::from(local).join(r"Microsoft\WindowsApps\wt.exe"));
    }
    if let Some(found) = find_on_path("wt.exe") {
        out.push(found);
    }
    out
}

fn pwsh_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        out.push(PathBuf::from(program_files).join(r"PowerShell\7\pwsh.exe"));
    }
    if let Some(found) = find_on_path("pwsh.exe") {
        out.push(found);
    }
    out
}

fn powershell_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(root) = std::env::var_os("SystemRoot") {
        out.push(PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    }
    if let Some(found) = find_on_path("powershell.exe") {
        out.push(found);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_and_cache_dirs_point_at_corallum() {
        let platform = WindowsPlatformServices::default();
        assert_eq!(
            platform.config_dir().file_name(),
            Some(std::ffi::OsStr::new("Corallum"))
        );
        assert!(platform.config_dir().is_absolute());
        assert!(platform.cache_dir().is_absolute());
        assert!(
            platform.cache_dir().to_string_lossy().contains("Corallum"),
            "cache dir should live under a Corallum folder, got {}",
            platform.cache_dir().display()
        );
    }

    #[test]
    fn path_key_is_case_and_separator_insensitive() {
        let platform = WindowsPlatformServices::default();
        let a = platform.repo_path_key(Path::new(r"D:\git\Corallum"));
        let b = platform.repo_path_key(Path::new("d:/GIT/corallum"));
        assert_eq!(a, b);
        assert_eq!(a, r"d:\git\corallum");
    }

    #[test]
    fn normalize_strips_extended_prefix_for_existing_dir() {
        let platform = WindowsPlatformServices::default();
        let dir = std::env::temp_dir();
        let canonical = std::fs::canonicalize(&dir).expect("temp dir exists");
        let normalized = platform.normalize_repo_path(&canonical);
        assert!(
            !normalized.to_string_lossy().starts_with(r"\\?\"),
            "expected extended prefix to be stripped, got {}",
            normalized.display()
        );
    }

    #[test]
    fn detects_a_valid_terminal_executable() {
        let platform = WindowsPlatformServices::default();
        let terminal = platform
            .detect_terminal()
            .expect("Windows 11 should have at least one of wt / pwsh / powershell");
        assert!(
            terminal.program.is_file(),
            "detected terminal should exist on disk: {}",
            terminal.program.display()
        );
        assert!(!terminal.name.is_empty());
    }

    #[test]
    fn terminal_command_uses_directory_cwd_and_expected_args() {
        let dir = Path::new(r"D:\work\repo");

        let wt = TerminalProgram {
            name: "Windows Terminal".to_string(),
            program: PathBuf::from(r"C:\Users\dev\wt.exe"),
        };
        let command = terminal_command(&wt, dir);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["-d", r"D:\work\repo"]);
        assert_eq!(command.get_current_dir(), Some(dir));

        let powershell = TerminalProgram {
            name: "Windows PowerShell".to_string(),
            program: PathBuf::from(r"C:\Windows\powershell.exe"),
        };
        let command = terminal_command(&powershell, dir);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["-NoExit"]);
        assert_eq!(command.get_current_dir(), Some(dir));
    }

    #[test]
    fn explorer_invocation_selects_files_and_opens_directories() {
        let file = Path::new(r"D:\work\repo\a.txt");
        let (program, args) = explorer_invocation(file, false);
        assert!(program.to_ascii_lowercase().ends_with("explorer.exe"));
        assert_eq!(args, vec![r"/select,D:\work\repo\a.txt".to_string()]);

        let dir = Path::new(r"D:\work\repo");
        let (_, args) = explorer_invocation(dir, true);
        assert_eq!(args, vec![r"D:\work\repo".to_string()]);
    }

    #[test]
    fn reveal_and_terminal_reject_missing_paths() {
        let platform = WindowsPlatformServices::default();
        let missing = std::env::temp_dir().join("corallum-definitely-missing-path-xyz");
        assert!(matches!(
            platform.reveal_in_file_manager(&missing),
            Err(PlatformError::NotFound(_))
        ));
        assert!(matches!(
            platform.open_in_terminal(&missing),
            Err(PlatformError::NotFound(_))
        ));
    }
}
