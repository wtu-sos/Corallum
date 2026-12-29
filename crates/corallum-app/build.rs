//! Build script for `corallum-app`.
//!
//! Raises the default Windows MSVC main-thread stack from 1 MiB to 8 MiB so
//! deep unoptimized GPUI / `gpui-component` debug element trees never overflow
//! the main thread stack during layout and painting.

fn main() {
    #[cfg(all(target_os = "windows", target_env = "msvc"))]
    {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }
}
