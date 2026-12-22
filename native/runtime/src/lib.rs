//! qmerge's runtime: adds the types of mods to il2cpp's metadata, so that C#
//! sees them as its own.
//!
//! ```text
//!   setup            il2cpp starts                       first scene
//!   ──┬─────────────────┬───────────────────────────────────┬──────────> time
//!     │                 │                                   │
//!   hook          LoadMetadataFile: read the file and    mods are opened, and
//!   one function  all manifests, create the types, and   their methods found on
//!                 give il2cpp the new tables             the first call
//! ```
//!
//! Until `LoadMetadataFile` returns, il2cpp has only stored where its tables
//! are. That is why a single hook is enough, and why the tables can be changed
//! in place.

pub mod attributes;
#[cfg(target_arch = "aarch64")]
pub mod invoker;
pub mod loader;
pub mod log;
pub mod memory;
pub mod stub;

#[cfg(all(target_os = "android", target_arch = "aarch64"))]
mod android;

pub use qmerge_metadata::{Result, builder, image, layout, metadata, raw};

/// Create the types of the manifests: `(file name, contents)`. Returns the
/// metadata file for il2cpp, or `None` if there is nothing to add.
///
/// # Safety
/// `file` is the game's whole metadata file, `image` its loaded `libil2cpp.so`,
/// and il2cpp has not read either.
pub unsafe fn add_types(
    file: *const u8,
    image: &image::Image,
    manifests: &[(String, String)],
) -> Result<Option<*const u8>> {
    let mut names = Vec::new();
    let mut parsed = Vec::new();
    for (name, text) in manifests {
        match loader::parse(text) {
            None => {}
            Some(Ok(manifest)) => {
                names.push(name);
                parsed.push(manifest);
            }
            Some(Err(error)) => log::error(&format!("{name}: {error}")),
        }
    }
    if parsed.is_empty() {
        return Ok(None);
    }
    unsafe {
        let header = metadata::Header::read(file)?;
        let registration = image.metadata_registration(header.type_definitions())?;
        let code = image.code_registration(header.images())?;
        let types = (*registration).type_count as usize;
        let metadata = metadata::Metadata::read(file, &header, types)?;
        let mut builder = builder::Builder::new(metadata, *registration, &*code);

        for (i, error) in loader::load_all(&mut builder, &parsed) {
            log::error(&format!("{}: no type was created: {error}", names[i]));
        }
        for class in builder.added_types() {
            log::info(&format!("created {}", builder.name(class)));
        }
        memory::make_executable()?;
        memory::make_writable(registration)?;
        memory::make_writable(code)?;
        builder.finish(registration, code).map(Some)
    }
}
