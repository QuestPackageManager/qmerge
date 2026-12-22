//! Links with the library of paper's mod, which is not a part of this one. The
//! linker of Android has to find its name in the mod.

// See Cargo.toml
use bindgen as _;
use quest_build_helper::qpm;
use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let restored = qpm::restore(Path::new(&manifest), true)
        .unwrap_or_else(|err| panic!("could not get paper with qpm2: {err}"));
    let libraries = restored.join("extern/libs");
    println!("cargo:rustc-link-search=native={}", libraries.display());
    println!("cargo:rustc-link-lib=dylib=paper2_scotland2");
}
