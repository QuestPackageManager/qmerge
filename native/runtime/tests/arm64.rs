//! The parts that need an AArch64 CPU: stubs, invoker, thunks and hook.
//! `tests/arm64.sh` runs them in an emulator.
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]
#![allow(improper_ctypes_definitions)] // An array in place of a struct

use qmerge::invoker::{Api, invoke_any, set_api};
use qmerge::memory;
use qmerge::raw::*;
use qmerge::stub::{self, Pending};
use std::ffi::{CString, c_void};
use std::ptr::{from_ref, null, null_mut};

/// Compile and name a library, but do not open it.
fn library(name: &str, source: &str) -> CString {
    let directory = std::env::temp_dir().join(format!("qmerge-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let (file, path) = (directory.join(format!("{name}.c")), directory.join(name));
    std::fs::write(&file, source).unwrap();
    let mut compiler = std::process::Command::new("aarch64-linux-gnu-gcc");
    compiler
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&path)
        .arg(&file);
    assert!(compiler.status().unwrap().success());
    CString::new(path.to_str().unwrap()).unwrap()
}

fn open(path: &CString) {
    assert!(!unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) }.is_null());
}

fn stub(library: &str, symbol: &str, hash: Option<(&str, &str)>) -> MethodPointer {
    let pending = Pending::new(library, symbol, "Test::method", hash).unwrap();
    let pointer = stub::late_bound(pending).unwrap();
    memory::make_executable().unwrap();
    pointer
}

/// The signal that ends a process which does this.
fn signal_of(action: impl FnOnce()) -> i32 {
    unsafe {
        let child = libc::fork();
        if child == 0 {
            action();
            libc::_exit(0);
        }
        let mut status = 0;
        libc::waitpid(child, &mut status, 0);
        if libc::WIFSIGNALED(status) {
            libc::WTERMSIG(status)
        } else {
            0
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Big([u64; 4]);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Vector3 {
    x: f32,
    y: f32,
    z: f32,
}

/// All that can hold an argument: x0 to x8, v0 to v7, and the stack.
type Many = extern "C" fn(
    i64,
    i32,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    u8,
    f32,
    f64,
    Vector3,
    f32,
    f64,
    f32,
    f64,
) -> Big;

#[test]
fn a_library_that_is_opened_later() {
    let path = library(
        "liblate.so",
        r#"
        typedef struct { unsigned long v[4]; } Big;
        typedef struct { float x, y, z; } Vector3;
        const char hash[] = "abc";
        static int calls;
        Big many(long a, int b, long c, long d, long e, long f, long g, long h, long i, unsigned char j,
                 float k, double l, Vector3 m, float n, double o, float p, double q) {
            Big r = {{ ++calls, a + b * 10L + c * 100 + d * 1000 + e * 10000 + f * 100000 + g * 1000000
                       + h * 10000000 + i * 100000000 + j * 1000000000L,
                       (unsigned long)(k + l * 10 + m.x * 100 + m.y * 1000 + m.z * 10000),
                       (unsigned long)(n + o * 10 + p * 100 + q * 1000) }};
            return r;
        }"#,
    );
    let many = stub("liblate.so", "many", Some(("hash", "abc")));
    let many = unsafe { std::mem::transmute::<MethodPointer, Many>(many) };
    let call = || {
        let v = Vector3 {
            x: 3.,
            y: 4.,
            z: 5.,
        };
        many(1, 2, 3, 4, 5, 6, 7, 8, 9, 1, 1., 2., v, 1., 2., 3., 4.)
    };
    assert_eq!(
        signal_of(|| {
            call();
        }),
        libc::SIGABRT,
        "not open yet"
    );
    open(&path);
    assert_eq!(call(), Big([1, 1_987_654_321, 54_321, 4_321]));
    // Straight to the method now, the same copy of it
    assert_eq!(call().0[0], 2);

    let missing = stub("liblate.so", "no_such", None);
    let outdated = stub("liblate.so", "many", Some(("hash", "abd")));
    let unknown = stub("liblate.so", "many", Some(("no_hash", "abc")));
    for bad in [missing, outdated, unknown] {
        let bad = unsafe { std::mem::transmute::<MethodPointer, extern "C" fn()>(bad) };
        assert_eq!(signal_of(|| bad()), libc::SIGABRT);
    }
}

#[test]
fn unboxing_passes_the_value() {
    extern "C" fn read(value: *const u64, second: u64) -> u64 {
        unsafe { *value + second }
    }
    let thunk = stub::unboxing(read as MethodPointer).unwrap();
    memory::make_executable().unwrap();
    let thunk = unsafe {
        std::mem::transmute::<MethodPointer, extern "C" fn(*const u64, u64) -> u64>(thunk)
    };
    assert_eq!(thunk([1, 2, 40].as_ptr(), 2), 42);
}

#[test]
fn a_hook_keeps_the_original() {
    #[unsafe(naked)]
    extern "C" fn function(value: u64) -> u64 {
        std::arch::naked_asm!(
            "sub sp, sp, #16",
            "add x0, x0, #1",
            "add x0, x0, #2",
            "add x0, x0, #3",
            "add x0, x0, #4",
            "add sp, sp, #16",
            "ret",
        )
    }
    #[unsafe(naked)]
    extern "C" fn unmovable(value: u64) -> u64 {
        std::arch::naked_asm!("cbz x0, 2f", "nop", "nop", "nop", "2: ret")
    }
    extern "C" fn replacement(value: u64) -> u64 {
        value * 100
    }
    let called = std::hint::black_box(function as extern "C" fn(u64) -> u64);
    assert_eq!(called(1), 11);
    let original = unsafe { memory::hook(function as *mut u32, replacement as *const c_void) };
    let original = unsafe {
        std::mem::transmute::<*const c_void, extern "C" fn(u64) -> u64>(original.unwrap())
    };
    assert_eq!((called(1), original(1)), (100, 11));
    let error = unsafe { memory::hook(unmovable as *mut u32, replacement as *const c_void) };
    assert!(error.unwrap_err().contains("cannot be moved"));
}

// A stand-in for il2cpp: a class is a `Class`, and a type refers to it by its
// pointer, as after il2cpp has started.

struct Field {
    ty: Il2CppType,
    offset: usize,
}
struct Class {
    size: i32,
    fields: Vec<Field>,
}

fn primitive(kind: u8) -> Il2CppType {
    Il2CppType::of_class(0, kind)
}

fn structure(size: i32, fields: &[(u8, usize)]) -> Il2CppType {
    let fields = fields.iter().map(|&(kind, offset)| Field {
        ty: primitive(kind),
        offset,
    });
    nested(size, fields.collect())
}

fn nested(size: i32, fields: Vec<Field>) -> Il2CppType {
    let class = Box::leak(Box::new(Class { size, fields }));
    Il2CppType::new(
        TypeData {
            dummy: from_ref(class).cast(),
        },
        kind::VALUETYPE,
        true,
    )
}

fn api() -> Api {
    unsafe extern "C" fn class_from_type(ty: *const Il2CppType) -> *mut c_void {
        unsafe { (*ty).data.dummy.cast_mut() }
    }
    unsafe extern "C" fn value_size(class: *mut c_void, _: *mut u32) -> i32 {
        unsafe { (*class.cast::<Class>()).size }
    }
    unsafe extern "C" fn no_flags(_: *mut c_void) -> i32 {
        0
    }
    unsafe extern "C" fn fields(class: *mut c_void, iterator: *mut *mut c_void) -> *mut c_void {
        unsafe {
            let i = (*iterator).addr();
            *iterator = std::ptr::without_provenance_mut(i + 1);
            let field = (&(*class.cast::<Class>()).fields).get(i);
            field.map_or(null_mut(), |f| from_ref(f).cast_mut().cast())
        }
    }
    unsafe extern "C" fn offset(field: *mut c_void) -> usize {
        unsafe { (*field.cast::<Field>()).offset + 16 }
    }
    unsafe extern "C" fn field_type(field: *mut c_void) -> *const Il2CppType {
        unsafe { &(*field.cast::<Field>()).ty }
    }
    Api {
        class_from_il2cpp_type: class_from_type,
        class_value_size: value_size,
        class_get_flags: no_flags,
        class_get_fields: fields,
        field_get_flags: no_flags,
        field_get_offset: offset,
        field_get_type: field_type,
    }
}

/// Invoke a method with the addresses of its arguments.
fn invoke<R: Default>(
    function: MethodPointer,
    object: Option<&u64>,
    parameters: &[(Il2CppType, *const c_void)],
    return_type: Il2CppType,
) -> R {
    set_api(api());
    let types: Vec<_> = parameters.iter().map(|(ty, _)| from_ref(ty)).collect();
    let args: Vec<_> = parameters.iter().map(|&(_, arg)| arg).collect();
    let method = MethodInfo {
        pointer: function,
        virtual_pointer: function,
        invoker: null(),
        name: c"Method".as_ptr(),
        class: null_mut(),
        return_type: &return_type,
        parameters: types.as_ptr(),
        handle: null(),
        generic: null(),
        token: 77,
        flags: if object.is_some() {
            0
        } else {
            attrs::METHOD_STATIC
        },
        iflags: 0,
        slot: 0,
        parameter_count: args.len() as u8,
        bits: 0,
    };
    let object = object.map_or(null_mut(), |o| from_ref(o).cast_mut().cast());
    let mut result = R::default();
    let to = (&raw mut result).cast();
    unsafe { invoke_any(function, &method, object, args.as_ptr(), to) };
    result
}

fn arg<T>(value: &T) -> *const c_void {
    from_ref(value).cast()
}

#[test]
fn invokes_with_everything() {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Mixed {
        a: f32,
        b: i32,
        c: f64,
    }
    #[allow(clippy::too_many_arguments)]
    extern "C" fn method(
        this: &u64,
        a: u8,
        b: i64,
        big: Big,
        v: Vector3,
        mixed: Mixed,
        c: f64,
        reference: &i32,
        d: i32,
        pair: [u64; 2],
        v2: Vector3,
        e: f32,
        last: i16,
        method: &MethodInfo,
    ) -> Vector3 {
        assert_eq!((*this, a, b, big), (5, 200, -1, Big([1, 2, 3, 4])));
        assert_eq!(
            (v.x, v.y, v.z, mixed.a, mixed.b, mixed.c),
            (1., 2., 3., 4., 5, 6.)
        );
        assert_eq!((c, *reference, d, pair), (7., 8, 9, [10, 11]));
        assert_eq!((v2.x, v2.y, v2.z, e, last), (12., 13., 14., 15., -16));
        assert_eq!(method.token, 77);
        Vector3 {
            x: 0.5,
            y: 1.5,
            z: 2.5,
        }
    }
    let vector = structure(12, &[(kind::R4, 0), (kind::R4, 4), (kind::R4, 8)]);
    let mixed = structure(16, &[(kind::R4, 0), (kind::I4, 4), (kind::R8, 8)]);
    let pair = structure(16, &[(kind::I8, 0), (kind::I8, 8)]);
    let big = structure(
        32,
        &[(kind::I8, 0), (kind::I8, 8), (kind::I8, 16), (kind::I8, 24)],
    );
    let vector_value = [1f32, 2., 3.];
    let v2 = [12f32, 13., 14.];
    let result: [f32; 3] = invoke(
        method as MethodPointer,
        Some(&5),
        &[
            (primitive(kind::U1), arg(&200u8)),
            (primitive(kind::I8), arg(&-1i64)),
            (big, arg(&[1u64, 2, 3, 4])),
            (vector, arg(&vector_value)),
            (mixed, arg(&Mixed { a: 4., b: 5, c: 6. })),
            (primitive(kind::R8), arg(&7f64)),
            (primitive(kind::I4).to_byref(), arg(&8i32)),
            (primitive(kind::I4), arg(&9i32)),
            (pair, arg(&[10u64, 11])),
            (vector, arg(&v2)),
            (primitive(kind::R4), arg(&15f32)),
            (primitive(kind::I2), arg(&-16i16)),
        ],
        vector,
    );
    assert_eq!(result, [0.5, 1.5, 2.5]);
}

#[test]
fn returns_everything() {
    extern "C" fn big(_: &MethodInfo) -> Big {
        Big([1, 2, 3, 4])
    }
    extern "C" fn double(_: &MethodInfo) -> f64 {
        0.25
    }
    extern "C" fn byte(_: &MethodInfo) -> u8 {
        9
    }
    #[repr(C)]
    struct Nested([f32; 2], [f32; 2]);
    extern "C" fn rect(_: &MethodInfo) -> Nested {
        Nested([1., 2.], [3., 4.])
    }
    let big_type = structure(32, &[(kind::I8, 0)]);
    let result: [u64; 4] = invoke(big as MethodPointer, None, &[], big_type);
    assert_eq!(result, [1, 2, 3, 4]);
    let result: f64 = invoke(double as MethodPointer, None, &[], primitive(kind::R8));
    assert_eq!(result, 0.25);
    // Only the byte is written
    let result: [u8; 4] = invoke(byte as MethodPointer, None, &[], primitive(kind::U1));
    assert_eq!(result, [9, 0, 0, 0]);
    let half = || structure(8, &[(kind::R4, 0), (kind::R4, 4)]);
    let fields = [0, 8].map(|offset| Field { ty: half(), offset });
    let whole = nested(16, fields.into());
    let result: [f32; 4] = invoke(rect as MethodPointer, None, &[], whole);
    assert_eq!(result, [1., 2., 3., 4.]);
}

#[test]
fn exceptions_pass_through() {
    extern "C-unwind" fn throws(_: &MethodInfo) {
        std::panic::resume_unwind(Box::new(42));
    }
    let caught = std::panic::catch_unwind(|| {
        invoke::<()>(throws as MethodPointer, None, &[], primitive(kind::VOID))
    });
    assert_eq!(caught.unwrap_err().downcast_ref(), Some(&42));
}
