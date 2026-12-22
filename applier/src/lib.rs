//! The mod that loads C# mods. It only sets up the crates that do the work.
//!
//! scotland2 loads it as an early mod: it calls [`setup`] before il2cpp starts,
//! and [`load`] once it has.

mod data_dirs;

use data_dirs::{EXEC_PATH, MOD_DATA_PATH};
use merge_loader::{Config, MOD_INIT_FNS};
use std::ffi::{CStr, c_char};
use tracing::info;

/// scotland2's `CModInfo`
#[repr(C)]
pub struct ModInfo {
    id: *const c_char,
    version: *const c_char,
    version_long: u64,
}

const fn c_str(text: &'static str) -> &'static CStr {
    match CStr::from_bytes_with_nul(text.as_bytes()) {
        Ok(text) => text,
        Err(_) => panic!("not a C string"),
    }
}

const ID: &CStr = c_str(concat!(env!("CARGO_PKG_NAME"), "\0"));
const VERSION: &CStr = c_str(concat!(env!("CARGO_PKG_VERSION"), "\0"));

/// # Safety
/// `info` is null, or can be written to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn setup(info: *mut ModInfo) {
    if let Some(info) = unsafe { info.as_mut() } {
        info.id = ID.as_ptr();
        info.version = VERSION.as_ptr();
        info.version_long = 0;
    }
    merge_log::init(env!("CARGO_PKG_NAME"));
    info!("merge applier is setting up");
    merge_xref::set_data_path(MOD_DATA_PATH.join("xref_gen.json"));
    merge_loader::install_hooks(Config {
        mod_data: MOD_DATA_PATH.clone(),
        exec: EXEC_PATH.clone(),
        natives: merge_csharp::natives(),
    });
}

fn call_plugin_loads() -> anyhow::Result<()> {
    info!("Calling mod initialization methods");
    for init_fn in MOD_INIT_FNS.get().unwrap() {
        unsafe { init_fn() }
    }
    info!("Initializaton complete");
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn load() {
    call_plugin_loads().unwrap();
}
