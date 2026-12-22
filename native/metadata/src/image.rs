//! Finds il2cpp's tables and functions in the loaded `libil2cpp.so`.
//!
//! None of them are exported. The tables are found by what they contain, which
//! has to agree with the counts in the metadata file, and the function by the
//! string it is called with. Everything found has to be unique.

use crate::Result;
use crate::raw::{CodeGenModule, CodeRegistration, MetadataRegistration};
use std::ffi::CStr;
use std::ops::Range;

/// A library in memory: the address ranges of its segments.
#[derive(Clone, Debug, Default)]
pub struct Image {
    pub code: Vec<Range<usize>>,
    /// Constants and variables, without what is only zeros in the file
    pub data: Vec<Range<usize>>,
}

const METADATA_FILE: &[u8] = b"global-metadata.dat\0";

/// The only element, or an error that says how many there are.
fn only<T>(what: &str, mut found: Vec<T>) -> Result<T> {
    match found.len() {
        1 => Ok(found.remove(0)),
        n => Err(format!("found {n} candidates for {what} in libil2cpp.so")),
    }
}

impl Image {
    fn contains(&self, address: usize, size: usize) -> bool {
        let end = address.saturating_add(size);
        let mut ranges = self.data.iter().chain(&self.code);
        ranges.any(|range| range.start <= address && end <= range.end)
    }

    fn holds<T>(&self, start: *const T, count: usize) -> bool {
        let size = count.saturating_mul(size_of::<T>());
        start.is_aligned() && self.contains(start.addr(), size)
    }

    /// All places in the data that a `T` may be at and pass the check.
    ///
    /// # Safety
    /// The ranges are readable, and `T` is valid for any bytes.
    unsafe fn find<T>(&self, check: impl Fn(&T) -> bool) -> Vec<*mut T> {
        let mut found = Vec::new();
        for range in &self.data {
            let last = range.end.saturating_sub(size_of::<T>());
            for address in (range.start.next_multiple_of(8)..=last).step_by(8) {
                let candidate = std::ptr::with_exposed_provenance_mut::<T>(address);
                if check(unsafe { &*candidate }) {
                    found.push(candidate);
                }
            }
        }
        found
    }

    /// # Safety
    /// As for all of these, the ranges are those of a loaded library.
    pub unsafe fn metadata_registration(
        &self,
        type_definitions: usize,
    ) -> Result<*mut MetadataRegistration> {
        let count = type_definitions as i32;
        let check = |r: &MetadataRegistration| {
            r.field_offset_count == count
                && r.size_count == count
                && r.type_count > 0
                && r.generic_class_count >= 0
                && r.generic_inst_count >= 0
                && self.holds(r.field_offsets, type_definitions)
                && self.holds(r.sizes, type_definitions)
                && self.holds(r.types, r.type_count as usize)
                && self.holds(r.generic_classes, r.generic_class_count as usize)
                && self.holds(r.generic_insts, r.generic_inst_count as usize)
        };
        only("the metadata registration", unsafe { self.find(check) })
    }

    /// # Safety
    /// See [`metadata_registration`](Self::metadata_registration).
    pub unsafe fn code_registration(&self, images: usize) -> Result<*mut CodeRegistration> {
        let name = |module: *const CodeGenModule| {
            if !self.holds(module, 1) {
                return None;
            }
            let name = unsafe { (*module).name };
            let known = self.holds(name, 256.min(self.left(name.addr())));
            known.then(|| unsafe { CStr::from_ptr(name) }.to_bytes())
        };
        // Named as the images, which are files, except for `__Generated`
        let are_modules = |modules: &[*const CodeGenModule]| {
            let plausible = |name: &[u8]| !name.is_empty() && name.iter().all(u8::is_ascii_graphic);
            modules.iter().all(|&m| name(m).is_some_and(plausible))
                && modules.iter().any(|&m| name(m) == Some(b"mscorlib.dll"))
        };
        let check = |r: &CodeRegistration| {
            r.module_count as usize == images
                && images > 0
                && self.holds(r.modules, images)
                && self.holds(r.invokers, r.invoker_count as usize)
                && are_modules(unsafe { std::slice::from_raw_parts(r.modules, images) })
        };
        only("the code registration", unsafe { self.find(check) })
    }

    /// How much of its range follows an address.
    fn left(&self, address: usize) -> usize {
        let mut ranges = self.data.iter().chain(&self.code);
        let range = ranges.find(|range| range.contains(&address));
        range.map_or(1, |range| range.end - address)
    }

    /// `MetadataLoader::LoadMetadataFile`: what is called with the file's name.
    ///
    /// # Safety
    /// See [`metadata_registration`](Self::metadata_registration).
    pub unsafe fn load_metadata_file(&self) -> Result<*mut u32> {
        let mut names = Vec::new();
        for range in &self.data {
            let start = std::ptr::with_exposed_provenance(range.start);
            let bytes = unsafe { std::slice::from_raw_parts::<u8>(start, range.len()) };
            let mut from = 0;
            // The first byte is rare enough to make this fast
            while let Some(at) = bytes[from..].iter().position(|&b| b == METADATA_FILE[0]) {
                from += at + 1;
                if bytes[from - 1..].starts_with(METADATA_FILE) {
                    names.push(range.start + from - 1);
                }
            }
        }
        let name = only("the name of the metadata file", names)?;

        let mut targets = Vec::new();
        for range in &self.code {
            let start = std::ptr::with_exposed_provenance::<u32>(range.start);
            let code = unsafe { std::slice::from_raw_parts(start, range.len() / 4) };
            for i in 0..code.len() {
                let pc = range.start + i * 4;
                if arm64::address(&code[i..], pc) != Some(name) {
                    continue;
                }
                let call = (i..code.len().min(i + 16))
                    .find_map(|j| arm64::call_target(code[j], range.start + j * 4));
                targets.extend(call);
            }
        }
        targets.sort_unstable();
        targets.dedup();
        let target = only("LoadMetadataFile", targets)?;
        if !self.code.iter().any(|range| range.contains(&target)) {
            return Err("LoadMetadataFile is not in the code of libil2cpp.so".into());
        }
        Ok(std::ptr::with_exposed_provenance_mut(target))
    }
}

/// The few AArch64 instructions that matter here.
pub mod arm64 {
    fn sign_extend(value: u32, bits: u32) -> isize {
        ((value << (32 - bits)) as i32 >> (32 - bits)) as isize
    }

    /// The address that an `adrp` and the `add` for its register, within the
    /// next few instructions, make.
    pub fn address(code: &[u32], pc: usize) -> Option<usize> {
        let adrp = code[0];
        if adrp & 0x9f00_0000 != 0x9000_0000 {
            return None;
        }
        let register = adrp & 0x1f;
        let pages = (adrp >> 5 & 0x7ffff) << 2 | adrp >> 29 & 3;
        let page = (pc & !0xfff).wrapping_add_signed(sign_extend(pages, 21) << 12);
        code[1..code.len().min(8)].iter().find_map(|&add| {
            let same = add & 0xffc0_0000 == 0x9100_0000 && add >> 5 & 0x1f == register;
            same.then_some(page + (add >> 10 & 0xfff) as usize)
        })
    }

    pub fn call_target(instruction: u32, pc: usize) -> Option<usize> {
        let is_bl = instruction >> 26 == 0b100101;
        is_bl.then(|| pc.wrapping_add_signed(sign_extend(instruction & 0x3ff_ffff, 26) << 2))
    }

    /// Whether an instruction does the same at another address.
    pub fn is_movable(instruction: u32) -> bool {
        let adr = instruction & 0x1f00_0000 == 0x1000_0000;
        let load_literal = instruction & 0x3b00_0000 == 0x1800_0000;
        // Branches, exceptions and system instructions
        let branch = instruction & 0x1c00_0000 == 0x1400_0000;
        !(adr || load_literal || branch)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn decodes_addresses() {
            // adrp x0, #0x3000; nop; add x0, x0, #0x123
            let code = [0xb000_0000 | 1 << 5, 0xd503_201f, 0x9104_8c00];
            assert_eq!(address(&code, 0x1_0004), Some(0x1_5123));
            // adrp x0, #-0x1000; add x1, x1, ..: another register
            let code = [0xf0ff_ffe0, 0x9104_8c21];
            assert_eq!(address(&code, 0x1_0004), None);
        }

        #[test]
        fn decodes_calls() {
            assert_eq!(call_target(0x9400_0002, 0x1000), Some(0x1008));
            assert_eq!(call_target(0x97ff_ffff, 0x1000), Some(0x0ffc));
            assert_eq!(call_target(0x1400_0002, 0x1000), None);
        }

        #[test]
        fn knows_what_can_be_moved() {
            // stp x29, x30, [sp, #-32]!; sub sp, sp, #96; mov x29, sp
            for ok in [0xa9be_7bfd, 0xd101_83ff, 0x9100_03fd] {
                assert!(is_movable(ok), "{ok:#x}");
            }
            // adrp; bl; b; cbz; ldr x0, literal; b.eq; mrs
            for no in [
                0x9000_0000,
                0x9400_0002,
                0x1400_0002,
                0xb400_0040,
                0x5800_0040,
                0x5400_0040,
                0xd53b_d048,
            ] {
                assert!(!is_movable(no), "{no:#x}");
            }
        }
    }
}
