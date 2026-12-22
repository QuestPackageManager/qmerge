//! il2cpp's metadata v39 (Unity 6): reads `global-metadata.dat` and the tables
//! in `libil2cpp.so` that go with it, adds types, and writes both again.
//!
//! It knows nothing of mods, manifests or hooks, and works on any platform.

pub mod builder;
pub mod image;
pub mod layout;
pub mod metadata;
pub mod raw;

pub type Result<T, E = String> = std::result::Result<T, E>;
