//! The code of methods whose library is not loaded yet.
//!
//! il2cpp copies method pointers when it starts, but most mods are loaded at the
//! first scene. So it gets a stub, which looks the method up on the first call
//! and jumps straight to it from then on:
//!
//! ```text
//!   stub ──> Pending::target ──> resolve, at first
//!                          └───> the method, afterwards
//! ```

use crate::Result;
use crate::memory;
use crate::raw::MethodPointer;
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicPtr, Ordering};

/// A method that is not looked up yet.
#[repr(C)]
pub struct Pending {
    /// What the stub jumps to. First, as the stub's code relies on it.
    target: AtomicPtr<()>,
    library: String,
    symbol: CString,
    /// For messages
    method: String,
    /// A symbol, and what it has to contain
    hash: Option<(CString, CString)>,
}

impl Pending {
    pub fn new(
        library: &str,
        symbol: &str,
        method: &str,
        hash: Option<(&str, &str)>,
    ) -> Result<Self> {
        let c_string = |s: &str| CString::new(s).map_err(|_| format!("{s:?} has a NUL in it"));
        Ok(Self {
            target: AtomicPtr::new(first_call()),
            library: library.to_owned(),
            symbol: c_string(symbol)?,
            method: method.to_owned(),
            hash: hash
                .map(|(symbol, value)| Ok::<_, String>((c_string(symbol)?, c_string(value)?)))
                .transpose()?,
        })
    }

    fn find(&self) -> Result<*mut ()> {
        let library = memory::loaded_library(&self.library).ok_or_else(|| {
            format!(
                "{} is not loaded yet: C# used the type before the mod was opened",
                self.library
            )
        })?;
        if let Some((symbol, expected)) = &self.hash {
            let found = library.symbol(symbol);
            // The library exports it with a NUL at the end
            let same = !found.is_null() && unsafe { CStr::from_ptr(found.cast()) } == &**expected;
            if !same {
                return Err(format!(
                    "the manifest is not the one of this {}: run qmerge-gen again",
                    self.library
                ));
            }
        }
        match library.symbol(&self.symbol) {
            found if found.is_null() => Err(format!(
                "{} does not export {}",
                self.library,
                self.symbol.to_string_lossy()
            )),
            found => Ok(found.cast()),
        }
    }
}

/// Called by [`first_call`]. There is no way to go on without the method: the
/// caller expects a result of a type that is not known here.
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
extern "C" fn resolve(pending: &'static Pending) -> *mut () {
    match pending.find() {
        Ok(target) => {
            pending.target.store(target, Ordering::Release);
            target
        }
        Err(error) => {
            tracing::error!("cannot call {}: {error}", pending.method);
            merge_log::flush();
            std::process::abort()
        }
    }
}

pub fn late_bound(pending: Pending) -> Result<MethodPointer> {
    let pending: &'static Pending = Box::leak(Box::new(pending));
    let code = [
        0x5800_0091, // ldr x17, #16
        0xf940_0230, // ldr x16, [x17]
        0xd61f_0200, // br x16
        0xd503_201f, // nop
    ];
    memory::add_code(&code, std::ptr::from_ref(pending).cast())
}

/// `target` for virtual calls on a value type: they pass the boxed object, but
/// the method expects the value.
pub fn unboxing(target: MethodPointer) -> Result<MethodPointer> {
    let code = [
        0x9100_4000, // add x0, x0, #16
        0x5800_0070, // ldr x16, #12
        0xd61f_0200, // br x16
        0xd503_201f, // nop
    ];
    memory::add_code(&code, target)
}

#[cfg(target_arch = "aarch64")]
fn first_call() -> *mut () {
    /// Entered from the stub with the `Pending` in x17. Any register that can
    /// hold an argument has to survive.
    #[unsafe(naked)]
    unsafe extern "C" fn first_call() {
        std::arch::naked_asm!(
            "stp x29, x30, [sp, #-224]!",
            "mov x29, sp",
            "stp x0, x1, [sp, #16]",
            "stp x2, x3, [sp, #32]",
            "stp x4, x5, [sp, #48]",
            "stp x6, x7, [sp, #64]",
            "str x8, [sp, #80]",
            "stp q0, q1, [sp, #96]",
            "stp q2, q3, [sp, #128]",
            "stp q4, q5, [sp, #160]",
            "stp q6, q7, [sp, #192]",
            "mov x0, x17",
            "bl {resolve}",
            "mov x16, x0",
            "ldp x0, x1, [sp, #16]",
            "ldp x2, x3, [sp, #32]",
            "ldp x4, x5, [sp, #48]",
            "ldp x6, x7, [sp, #64]",
            "ldr x8, [sp, #80]",
            "ldp q0, q1, [sp, #96]",
            "ldp q2, q3, [sp, #128]",
            "ldp q4, q5, [sp, #160]",
            "ldp q6, q7, [sp, #192]",
            "ldp x29, x30, [sp], #224",
            "br x16",
            resolve = sym resolve,
        )
    }
    first_call as *mut ()
}

/// Only so that the rest can be tested on a PC: nothing is ever called there.
#[cfg(not(target_arch = "aarch64"))]
fn first_call() -> *mut () {
    std::ptr::null_mut()
}

pub fn invoker() -> MethodPointer {
    #[cfg(target_arch = "aarch64")]
    return crate::invoker::invoke_any as MethodPointer;
    #[cfg(not(target_arch = "aarch64"))]
    return resolve as MethodPointer;
}
