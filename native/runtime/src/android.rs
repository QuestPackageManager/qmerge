//! What scotland2 calls, and the hook.

use crate::{Result, add_types, log, memory};
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// scotland2's `CModInfo`
#[repr(C)]
pub struct ModInfo {
    id: *const c_char,
    version: *const c_char,
    version_long: u64,
}

type LoadMetadataFile = unsafe extern "C" fn(*const c_char) -> *const u8;

static ORIGINAL: OnceLock<LoadMetadataFile> = OnceLock::new();

/// # Safety
/// Only scotland2 calls it, before il2cpp starts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn setup(info: *mut ModInfo) {
    const VERSION: &CStr =
        match CStr::from_bytes_with_nul(concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes()) {
            Ok(version) => version,
            Err(_) => unreachable!(),
        };
    if let Some(info) = unsafe { info.as_mut() } {
        info.id = c"qmerge".as_ptr();
        info.version = VERSION.as_ptr();
        info.version_long = 0;
    }
    std::panic::set_hook(Box::new(|panic| log::error(&panic.to_string())));
    match unsafe { install() } {
        Ok(()) => log::info("waiting for il2cpp to start"),
        Err(error) => log::error(&format!("no types will be created: {error}")),
    }
}

unsafe fn install() -> Result<()> {
    let image = memory::loaded_image("libil2cpp.so").ok_or("libil2cpp.so is not loaded")?;
    unsafe {
        let function = image.load_metadata_file()?;
        let original = memory::hook(function, load_metadata_file as *const c_void)?;
        let original = std::mem::transmute::<*const c_void, LoadMetadataFile>(original);
        ORIGINAL
            .set(original)
            .map_err(|_| "setup was called twice")?;
    }
    Ok(())
}

unsafe extern "C" fn load_metadata_file(name: *const c_char) -> *const u8 {
    let original = unsafe { ORIGINAL.get().expect("set before the hook runs")(name) };
    if original.is_null() {
        return original;
    }
    let result = memory::loaded_image("libil2cpp.so")
        .ok_or_else(|| "libil2cpp.so is not loaded".to_owned())
        .and_then(|image| unsafe { add_types(original, &image, &manifests()) });
    match result {
        Ok(changed) => changed.unwrap_or(original),
        Err(error) => {
            log::error(&format!("no types were created: {error}"));
            original
        }
    }
}

/// Where scotland2 takes the mods from: `/sdcard/ModData/<game>/Modloader`.
fn modloader_directory() -> Option<PathBuf> {
    let library = memory::loaded_library("libsl2.so")?;
    let function = library.symbol(c"modloader_get_source_path");
    if function.is_null() {
        return None;
    }
    type GetPath = unsafe extern "C" fn() -> *const c_char;
    let path = unsafe { std::mem::transmute::<*mut c_void, GetPath>(function)() };
    if path.is_null() {
        return None;
    }
    let path = unsafe { CStr::from_ptr(path) };
    let path = Path::new(path.to_str().ok()?);
    // Its documentation says that this is the modloader's own file
    let directory = if path.is_file() { path.parent()? } else { path };
    Some(directory.to_owned())
}

fn default_directory() -> Option<PathBuf> {
    let command = std::fs::read("/proc/self/cmdline").ok()?;
    let game = command.split(|&b| b == 0).next()?;
    let game = std::str::from_utf8(game).ok()?;
    Some(format!("/sdcard/ModData/{game}/Modloader").into())
}

/// All JSON files next to mods, in a fixed order.
fn manifests() -> Vec<(String, String)> {
    let Some(root) = modloader_directory().or_else(default_directory) else {
        log::error("cannot find the directory of the mods");
        return Vec::new();
    };
    let mut paths = Vec::new();
    for directory in ["libs", "early_mods", "mods"] {
        let entries = std::fs::read_dir(root.join(directory));
        paths.extend(entries.into_iter().flatten().flatten().map(|e| e.path()));
    }
    paths.retain(|path| path.extension().is_some_and(|e| e == "json"));
    paths.sort();
    let read = |path: PathBuf| match std::fs::read_to_string(&path) {
        Ok(text) => Some((path.display().to_string(), text)),
        Err(error) => {
            log::error(&format!("{}: {error}", path.display()));
            None
        }
    };
    paths.into_iter().filter_map(read).collect()
}
