use std::path::PathBuf;
use std::process::Command;

/// The mod's library, built the same as this test. Where cargo puts it differs
/// between versions, and an old one may be somewhere else, so ask.
pub fn path() -> PathBuf {
    let mut cargo = Command::new(env!("CARGO"));
    cargo.args(["build", "--lib", "--message-format=json", "--manifest-path"]);
    cargo.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    let output = cargo.output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let mut files = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|message| message["target"]["name"] == "test_mod")
        .flat_map(|message| message["filenames"].as_array().cloned().unwrap_or_default())
        .collect::<Vec<_>>()
        .into_iter()
        .map(|file| PathBuf::from(file.as_str().unwrap()));
    files
        .find(|file| file.extension().is_some_and(|e| e == "so"))
        .expect("a cdylib")
}

pub fn manifests() -> Vec<merge_data::MergeModData> {
    let library = std::fs::read(path()).unwrap();
    qmerge_gen::manifests(&library, "libtest_mod.so").unwrap()
}
