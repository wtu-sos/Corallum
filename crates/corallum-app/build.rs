//! Build script for `corallum-app`.
//!
//! * Raises the default Windows MSVC main-thread stack from 1 MiB to 8 MiB so
//!   deep unoptimized GPUI / `gpui-component` debug element trees never
//!   overflow the main thread stack during layout and painting.
//! * Compiles `assets/icon.ico` into a Windows resource (ID `1`) so the EXE,
//!   taskbar button, and GPUI window titlebar display Corallum's coral-reef
//!   icon (GPUI's Windows backend calls `LoadImageW` with resource ID `1`).

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    #[cfg(all(target_os = "windows", target_env = "msvc"))]
    {
        println!("cargo:rustc-link-arg=/STACK:8388608");
        embed_windows_icon();
    }
}

#[cfg(all(target_os = "windows", target_env = "msvc"))]
fn embed_windows_icon() {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    let manifest_dir = match std::env::var_os("CARGO_MANIFEST_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => return,
    };
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("assets")
        .join("icon.ico");
    let ico_canonical = match std::fs::canonicalize(&ico_path) {
        Ok(p) => p,
        Err(err) => {
            println!(
                "cargo:warning=corallum icon not found at {}: {err}",
                ico_path.display()
            );
            return;
        }
    };
    // Strip Windows extended-length prefix (`\\?\`) because `rc.exe` does not
    // accept verbatim paths inside `.rc` script strings.
    let ico_str = ico_canonical.to_string_lossy();
    let ico_clean = ico_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&ico_str)
        .replace('\\', "/");

    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=rc.exe not found; skipping Windows icon embedding");
        return;
    };

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc_file = out_dir.join("corallum.rc");
    let res_file = out_dir.join("corallum.res");
    let rc_contents = format!("1 ICON \"{ico_clean}\"\n");
    if let Err(err) = std::fs::write(&rc_file, rc_contents) {
        println!("cargo:warning=failed to write {}: {err}", rc_file.display());
        return;
    }

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status();
    match status {
        Ok(st) if st.success() && Path::new(&res_file).is_file() => {
            println!("cargo:rustc-link-arg={}", res_file.display());
        }
        Ok(st) => {
            println!("cargo:warning=rc.exe exited with {st}; skipping Windows icon embedding");
        }
        Err(err) => {
            println!(
                "cargo:warning=failed to run rc.exe ({}): {err}",
                rc_exe.display()
            );
        }
    }
}

#[cfg(all(target_os = "windows", target_env = "msvc"))]
fn find_rc_exe() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    use std::process::Command;

    if let Ok(out) = Command::new("where").arg("rc.exe").output()
        && out.status.success()
        && let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next()
    {
        let p = PathBuf::from(first.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    // Fall back to the newest installed Windows 10/11 SDK x64 `rc.exe`.
    let kits_bin = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(&kits_bin).ok()?;
    let mut versions: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.starts_with("10."))
        .collect();
    versions.sort_by(|a, b| b.cmp(a));
    for ver in versions {
        let candidate = kits_bin.join(ver).join("x64").join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
