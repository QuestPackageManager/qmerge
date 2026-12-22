//! The Rust side of C# mods: the functions that their compiled code links with
//! (`include/merge/codegen.h`), and the native methods of QMergeCore.

pub mod codegen_api;
mod natives;
#[cfg(target_arch = "aarch64")]
mod prestub;

pub use natives::natives;
