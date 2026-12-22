//! Loaded libraries, and memory for code.

use crate::Result;
use crate::image::{Image, arm64};
use crate::raw::MethodPointer;
use std::ffi::{CStr, CString, c_int, c_void};
use std::ptr::null_mut;
use std::sync::Mutex;

pub struct Library(*mut c_void);

impl Library {
    pub fn symbol(&self, name: &CStr) -> *mut c_void {
        unsafe { libc::dlsym(self.0, name.as_ptr()) }
    }
}

type Visit<'a, T> = dyn FnMut(&CStr, usize, &[libc::Elf64_Phdr]) -> Option<T> + 'a;

/// Call `visit` with the path, the base address and the segments of each loaded
/// library, until it returns something.
fn find_loaded<T>(
    mut visit: impl FnMut(&CStr, usize, &[libc::Elf64_Phdr]) -> Option<T>,
) -> Option<T> {
    struct State<'a, T> {
        visit: &'a mut Visit<'a, T>,
        found: Option<T>,
    }
    unsafe extern "C" fn callback<T>(
        info: *mut libc::dl_phdr_info,
        _: libc::size_t,
        state: *mut c_void,
    ) -> c_int {
        unsafe {
            let (info, state) = (&*info, &mut *state.cast::<State<T>>());
            if info.dlpi_name.is_null() || info.dlpi_phdr.is_null() {
                return 0;
            }
            let headers = std::slice::from_raw_parts(info.dlpi_phdr, info.dlpi_phnum as usize);
            let name = CStr::from_ptr(info.dlpi_name);
            state.found = (state.visit)(name, info.dlpi_addr as usize, headers);
            state.found.is_some() as c_int
        }
    }
    let mut state = State {
        visit: &mut visit,
        found: None,
    };
    unsafe { libc::dl_iterate_phdr(Some(callback::<T>), (&raw mut state).cast()) };
    state.found
}

fn has_file_name(path: &CStr, name: &str) -> bool {
    let path = path.to_bytes();
    let start = path.iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1);
    &path[start..] == name.as_bytes()
}

/// The library if it is loaded, from whatever directory. Never loads it:
/// a second copy would have its own variables.
pub fn loaded_library(file_name: &str) -> Option<Library> {
    let path: CString =
        find_loaded(|path, _, _| has_file_name(path, file_name).then(|| path.into()))?;
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOLOAD | libc::RTLD_LAZY) };
    (!handle.is_null()).then_some(Library(handle))
}

pub fn loaded_image(file_name: &str) -> Option<Image> {
    find_loaded(|path, base, headers| {
        has_file_name(path, file_name).then(|| {
            let mut image = Image::default();
            for header in headers.iter().filter(|h| h.p_type == libc::PT_LOAD) {
                let start = base + header.p_vaddr as usize;
                let range = start..start + header.p_filesz as usize;
                match header.p_flags & PF_X {
                    0 => image.data.push(range),
                    _ => image.code.push(range),
                }
            }
            image
        })
    })
}

fn protect(start: usize, size: usize, protection: c_int) -> Result<()> {
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let first = start & !(page - 1);
    let size = (start + size).next_multiple_of(page) - first;
    let start = std::ptr::with_exposed_provenance_mut(first);
    match unsafe { libc::mprotect(start, size, protection) } {
        0 => Ok(()),
        _ => Err(format!("mprotect: {}", std::io::Error::last_os_error())),
    }
}

/// il2cpp's registrations are constants.
pub fn make_writable<T>(value: *mut T) -> Result<()> {
    let protection = libc::PROT_READ | libc::PROT_WRITE;
    protect(value.expose_provenance(), size_of::<T>(), protection)
}

/// Four instructions and a pointer that they load.
#[repr(C, align(8))]
struct Snippet {
    code: [u32; 4],
    data: *const c_void,
}

struct Snippets {
    region: *mut Snippet,
    used: usize,
}

unsafe impl Send for Snippets {}

/// Of a segment with code. Not in the `libc` crate for Android
const PF_X: u32 = 1;

const REGION_SIZE: usize = 64 * 1024;
const PER_REGION: usize = REGION_SIZE / size_of::<Snippet>();

/// Regions that are still written to. Their code cannot run yet.
static OPEN: Mutex<Vec<Snippets>> = Mutex::new(Vec::new());

/// Code that loads `data` from 16 bytes after its start. It cannot be called
/// before [`make_executable`].
pub fn add_code(code: &[u32; 4], data: *const c_void) -> Result<MethodPointer> {
    let mut open = OPEN.lock().unwrap();
    if open.last().is_none_or(|region| region.used == PER_REGION) {
        let region = unsafe {
            libc::mmap(
                null_mut(),
                REGION_SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if region == libc::MAP_FAILED {
            return Err(format!("mmap: {}", std::io::Error::last_os_error()));
        }
        let region = region.cast();
        open.push(Snippets { region, used: 0 });
    }
    let snippets = open.last_mut().unwrap();
    let snippet = unsafe { snippets.region.add(snippets.used) };
    snippets.used += 1;
    unsafe { snippet.write(Snippet { code: *code, data }) };
    Ok(snippet.cast_const().cast())
}

/// Finish all code that was added so far.
pub fn make_executable() -> Result<()> {
    for region in OPEN.lock().unwrap().drain(..) {
        let start = region.region.expose_provenance();
        protect(start, REGION_SIZE, libc::PROT_READ | libc::PROT_EXEC)?;
        clear_cache(start, REGION_SIZE);
    }
    Ok(())
}

fn clear_cache(start: usize, size: usize) {
    #[cfg(target_arch = "aarch64")]
    {
        unsafe extern "C" {
            fn __clear_cache(start: *mut c_void, end: *mut c_void);
        }
        let pointer = std::ptr::with_exposed_provenance_mut;
        unsafe { __clear_cache(pointer(start), pointer(start + size)) }
    }
    #[cfg(not(target_arch = "aarch64"))]
    let _ = (start, size);
}

/// Make a function jump to `replacement`. Returns what does the same as the
/// original did.
///
/// # Safety
/// `function` is the start of a function of at least four instructions, which
/// is not running, and `replacement` has the same signature.
pub unsafe fn hook(function: *mut u32, replacement: *const c_void) -> Result<*const c_void> {
    let jump = |target: *const c_void| {
        let target = target.expose_provenance() as u64;
        // ldr x16, #8; br x16; the address
        [
            0x5800_0050,
            0xd61f_0200,
            target as u32,
            (target >> 32) as u32,
        ]
    };
    let start = unsafe { function.cast::<[u32; 4]>().read() };
    if let Some(bad) = start.iter().find(|&&i| !arm64::is_movable(i)) {
        return Err(format!(
            "the function to hook starts with {bad:#010x}, which cannot be moved: \
             does another mod hook it?"
        ));
    }
    // Its own region: the start of the function, then on to the rest of it
    let rest = unsafe { function.add(4) }.cast_const().cast();
    let region = unsafe {
        libc::mmap(
            null_mut(),
            32,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if region == libc::MAP_FAILED {
        return Err(format!("mmap: {}", std::io::Error::last_os_error()));
    }
    unsafe { region.cast::<[[u32; 4]; 2]>().write([start, jump(rest)]) };
    protect(
        region.expose_provenance(),
        32,
        libc::PROT_READ | libc::PROT_EXEC,
    )?;
    clear_cache(region.expose_provenance(), 32);

    let size = size_of::<[u32; 4]>();
    let address = function.expose_provenance();
    let code = libc::PROT_READ | libc::PROT_EXEC;
    protect(address, size, code | libc::PROT_WRITE)?;
    unsafe { function.cast::<[u32; 4]>().write(jump(replacement)) };
    clear_cache(address, size);
    protect(address, size, code)?;
    Ok(region)
}
