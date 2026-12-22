use clap::{Parser, Subcommand};
use color_eyre::eyre::{Result, WrapErr};

#[cfg(feature = "adb")]
use crate::adb;
#[cfg(feature = "package")]
use crate::package;
use merge_project::config::Config;

#[derive(Parser)]
#[clap(version)]
struct Cli {
    #[clap(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    #[cfg(feature = "csharp")]
    /// Compile mod in working directory
    Build {
        #[clap(long)]
        regen_cpp: Option<String>,
    },
    #[cfg(feature = "adb")]
    /// Upload the generated mod files
    Upload,
    #[cfg(feature = "package")]
    /// Package the plugin into a qmod file
    Package,
    #[cfg(feature = "adb")]
    /// Upload your mod and start the game, and begin logging to `test.log`
    Run,
    /// Setup an application with the given id
    Setup { id: String },
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();

    let mut config = Config::load().context("error loading configuration")?;

    match cli.command {
        #[cfg(feature = "csharp")]
        Commands::Build { regen_cpp } => merge_csharp_build::build(regen_cpp, &mut config)?,
        #[cfg(feature = "adb")]
        Commands::Upload => adb::upload(&mut config)?,
        #[cfg(feature = "package")]
        Commands::Package => package::build_package(&mut config)?,
        #[cfg(feature = "adb")]
        Commands::Run => {
            adb::upload(&mut config)?;
            adb::start_and_log(&mut config)?;
        }
        Commands::Setup { id } => config.setup_app(&id)?,
    }

    Ok(())
}
