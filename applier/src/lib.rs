//! The mod that loads C# mods. It only sets up the crates that do the work.

mod data_dirs;
mod setup;

use data_dirs::{EXEC_PATH, MOD_DATA_PATH};
use merge_loader::{Config, MOD_INIT_FNS};
use tracing::info;

#[unsafe(no_mangle)]
pub extern "C" fn setup() {
    setup::setup(env!("CARGO_PKG_NAME"));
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
