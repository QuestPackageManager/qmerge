use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Writes the qmerge manifest of a mod's library, for the qmod.

usage: qmerge-gen <library.so> [--out <directory>]

The manifest is <library>.json, or <library>.<assembly>.json for each if the
library adds types to several assemblies. The default directory is the current one.";

fn run(library: &Path, out: &Path) -> Result<(), String> {
    let show = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let bytes = std::fs::read(library).map_err(|e| show(library, e))?;
    let name = |part: Option<&std::ffi::OsStr>| Some(part?.to_str()?.to_string());
    let file_name = name(library.file_name()).ok_or("the library's name is not UTF-8")?;
    let stem = name(library.file_stem()).ok_or("the library's name is not UTF-8")?;
    let manifests = qmerge_gen::manifests(&bytes, &file_name)
        .map_err(|e| format!("{}: {e}", library.display()))?;
    std::fs::create_dir_all(out).map_err(|e| show(out, e))?;
    for manifest in &manifests {
        let path = out.join(match manifests.len() {
            1 => format!("{stem}.json"),
            _ => format!("{stem}.{}.json", manifest.added_assembly.name),
        });
        let mut json = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
        json.push('\n');
        std::fs::write(&path, json).map_err(|e| show(&path, e))?;
        println!(
            "{}: {} types",
            path.display(),
            manifest.added_type_defintions.len()
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let (mut library, mut out) = (None, PathBuf::from("."));
    while let Some(argument) = arguments.next() {
        if argument == "--out" {
            match arguments.next() {
                Some(directory) => out = directory.into(),
                None => library = None,
            }
        } else if library.is_some() || argument.to_string_lossy().starts_with('-') {
            library = None;
            break;
        } else {
            library = Some(PathBuf::from(argument));
        }
    }
    let Some(library) = library else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(&library, &out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qmerge-gen: {error}");
            ExitCode::FAILURE
        }
    }
}
