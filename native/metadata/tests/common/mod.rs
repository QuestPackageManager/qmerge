//! The files of a real game: a Unity 6 build for Android with metadata v39, from
//! brocolib's tests. `QMERGE_FIXTURE` is the directory with its
//! `global-metadata.dat` and `libil2cpp.so`.
#![allow(dead_code)]

use qmerge_metadata::builder::Builder;
use qmerge_metadata::image::Image;
use qmerge_metadata::metadata::{Header, Metadata};
use qmerge_metadata::raw::*;
use std::path::{Path, PathBuf};

pub struct Game {
    pub file: Vec<u64>,
    pub image: Image,
}

fn word(data: &[u8], at: usize) -> usize {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize
}

impl Game {
    pub fn load() -> Option<Self> {
        let directory = match std::env::var_os("QMERGE_FIXTURE") {
            Some(directory) => PathBuf::from(directory),
            // Next to this repository, whichever crate the test is of
            None => Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .map(|parent| parent.join("brocolib/tests/il2cpp_v39/android"))
                .find(|directory| directory.is_dir())
                .unwrap_or_default(),
        };
        let Ok(elf) = std::fs::read(directory.join("libil2cpp.so")) else {
            eprintln!("skipped: no game in {directory:?}, see tests/common/mod.rs");
            return None;
        };
        let bytes = std::fs::read(directory.join("global-metadata.dat")).unwrap();
        let mut file = vec![0u64; bytes.len().div_ceil(8)];
        unsafe {
            let to = file.as_mut_ptr().cast::<u8>();
            to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        }
        let image = map(&elf);
        Some(Self { file, image })
    }

    pub fn metadata(&self) -> *const u8 {
        self.file.as_ptr().cast()
    }

    pub fn registrations(&self) -> (*mut MetadataRegistration, *mut CodeRegistration) {
        unsafe {
            let header = Header::read(self.metadata()).unwrap();
            let types = self.image.metadata_registration(header.type_definitions());
            let code = self.image.code_registration(header.images());
            (types.unwrap(), code.unwrap())
        }
    }

    pub fn builder(&self) -> Builder {
        let (registration, code) = self.registrations();
        unsafe { read(self.metadata(), registration, code) }
    }
}

pub unsafe fn read(
    file: *const u8,
    registration: *mut MetadataRegistration,
    code: *mut CodeRegistration,
) -> Builder {
    unsafe {
        let header = Header::read(file).unwrap();
        let types = (*registration).type_count as usize;
        let metadata = Metadata::read(file, &header, types).unwrap();
        Builder::new(metadata, *registration, &*code)
    }
}

/// The segments of an ELF file, with its relative relocations applied.
fn map(elf: &[u8]) -> Image {
    let half = |at: usize| u16::from_le_bytes([elf[at], elf[at + 1]]) as usize;
    let headers: Vec<&[u8]> = (0..half(56))
        .map(|i| &elf[word(elf, 32) + i * 56..][..56])
        .collect();
    let kind = |h: &[u8]| u32::from_le_bytes(h[..4].try_into().unwrap());
    let (offset, address, in_file, in_memory) = (8, 16, 32, 40);
    let loads: Vec<_> = headers.iter().filter(|h| kind(h) == 1).collect();
    let end = loads.iter().map(|h| word(h, address) + word(h, in_memory));
    // Page aligned, as the real one
    let size = end.max().unwrap();
    let memory = unsafe {
        let access = libc::PROT_READ | libc::PROT_WRITE;
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
        libc::mmap(std::ptr::null_mut(), size, access, flags, -1, 0)
    };
    assert_ne!(memory, libc::MAP_FAILED);
    let base = memory.expose_provenance();
    let memory = unsafe { std::slice::from_raw_parts_mut(memory.cast::<u8>(), size) };

    let mut image = Image::default();
    for h in loads {
        let (from, to, length) = (word(h, offset), word(h, address), word(h, in_file));
        memory[to..to + length].copy_from_slice(&elf[from..from + length]);
        let executable = h[4] & 1 != 0;
        let ranges = if executable {
            &mut image.code
        } else {
            &mut image.data
        };
        ranges.push(base + to..base + to + length);
    }

    let dynamic = headers.iter().find(|h| kind(h) == 2).unwrap();
    let entry = |tag: usize| {
        let start = word(dynamic, offset);
        let mut at = (start..start + word(dynamic, in_file)).step_by(16);
        at.find(|&at| word(elf, at) == tag)
            .map(|at| word(elf, at + 8))
    };
    let (rela, rela_size) = (entry(7).unwrap(), entry(8).unwrap());
    for at in (rela..rela + rela_size).step_by(24) {
        let (target, info, addend) = (
            word(memory, at),
            word(memory, at + 8),
            word(memory, at + 16),
        );
        const RELATIVE: usize = 1027;
        if info & 0xffff_ffff == RELATIVE {
            memory[target..target + 8].copy_from_slice(&(base + addend).to_le_bytes());
        }
    }
    image
}
