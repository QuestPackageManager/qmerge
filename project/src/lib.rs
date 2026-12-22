//! The configuration of qmerge, and the `QMerge.toml` of a mod.

pub mod config;
pub mod manifest;

use std::path::PathBuf;

pub fn platform_executable(path: &mut PathBuf) {
    #[cfg(target_os = "windows")]
    path.set_extension("exe");
    #[cfg(not(target_os = "windows"))]
    path.set_extension("");
}
