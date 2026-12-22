#[cfg(feature = "adb")]
mod adb;
mod cli;
#[cfg(feature = "package")]
mod package;

use color_eyre::Result;

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    cli::run()
}
