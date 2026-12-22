//! Calls a method of any signature.
//!
//! il2cpp calls a method through its invoker when it does not know the signature
//! at compile time: reflection, Unity messages, finalizers, Zenject. The game's
//! code has one per signature, which a method that is only described by metadata
//! cannot have. This one reads the signature and passes the arguments as the
//! AArch64 procedure call standard asks.

use crate::memory;
use crate::raw::{attrs, *};
use std::ffi::{CStr, c_void};
use std::ptr::null_mut;
use std::sync::OnceLock;

#[repr(C, align(16))]
#[derive(Default)]
struct Registers {
    x: [u64; 8],
    /// x8: where to write a result that does not fit in registers
    indirect_result: u64,
    padding: u64,
    v: [[u8; 16]; 8],
}

const _: () = assert!(std::mem::offset_of!(Registers, v) == 80);

/// Load the registers, push `stack_words` (even) words, call, and store the
/// registers with the result. Exceptions pass through it.
#[unsafe(naked)]
unsafe extern "C-unwind" fn call(
    registers: *mut Registers,
    stack: *const u64,
    stack_words: usize,
    function: MethodPointer,
) {
    std::arch::naked_asm!(
        ".cfi_startproc",
        "stp x29, x30, [sp, #-32]!",
        ".cfi_def_cfa_offset 32",
        ".cfi_offset x29, -32",
        ".cfi_offset x30, -24",
        "str x19, [sp, #16]",
        ".cfi_offset x19, -16",
        "mov x29, sp",
        ".cfi_def_cfa x29, 32",
        "mov x19, x0",
        "mov x16, x3",
        "sub sp, sp, x2, lsl #3",
        "mov x9, sp",
        "2: cbz x2, 3f",
        "ldp x10, x11, [x1], #16",
        "stp x10, x11, [x9], #16",
        "sub x2, x2, #2",
        "b 2b",
        "3: ldp q0, q1, [x19, #80]",
        "ldp q2, q3, [x19, #112]",
        "ldp q4, q5, [x19, #144]",
        "ldp q6, q7, [x19, #176]",
        "ldp x0, x1, [x19]",
        "ldp x2, x3, [x19, #16]",
        "ldp x4, x5, [x19, #32]",
        "ldp x6, x7, [x19, #48]",
        "ldr x8, [x19, #64]",
        "blr x16",
        "stp x0, x1, [x19]",
        "stp q0, q1, [x19, #80]",
        "stp q2, q3, [x19, #112]",
        "mov sp, x29",
        ".cfi_def_cfa sp, 32",
        "ldr x19, [sp, #16]",
        "ldp x29, x30, [sp], #32",
        ".cfi_def_cfa_offset 0",
        ".cfi_restore x19",
        ".cfi_restore x29",
        ".cfi_restore x30",
        "ret",
        ".cfi_endproc",
    )
}

macro_rules! il2cpp_api {
    ($($name:ident: fn($($arg:ty),*) $(-> $result:ty)?;)*) => {
        /// The functions that `libil2cpp.so` exports with an `il2cpp_` prefix.
        pub struct Api { $(pub $name: unsafe extern "C" fn($($arg),*) $(-> $result)?,)* }

        impl Api {
            fn load() -> Option<Self> {
                let library = memory::loaded_library("libil2cpp.so")?;
                Some(Self {$(
                    $name: {
                        let name = concat!("il2cpp_", stringify!($name), "\0");
                        let name = CStr::from_bytes_with_nul(name.as_bytes()).unwrap();
                        let symbol = library.symbol(name);
                        if symbol.is_null() {
                            return None;
                        }
                        unsafe { std::mem::transmute::<*mut c_void, _>(symbol) }
                    },
                )*})
            }
        }
    };
}

type Class = *mut c_void;
type Field = *mut c_void;

il2cpp_api! {
    class_from_il2cpp_type: fn(*const Il2CppType) -> Class;
    class_value_size: fn(Class, *mut u32) -> i32;
    class_get_flags: fn(Class) -> i32;
    class_get_fields: fn(Class, *mut *mut c_void) -> Field;
    field_get_flags: fn(Field) -> i32;
    field_get_offset: fn(Field) -> usize;
    field_get_type: fn(Field) -> *const Il2CppType;
}

static API: OnceLock<Api> = OnceLock::new();

/// Tests have no il2cpp: they give their own.
pub fn set_api(api: Api) {
    let _ = API.set(api);
}

fn api() -> &'static Api {
    API.get_or_init(|| Api::load().expect("il2cpp calls this, so it is loaded"))
}

/// Whether an invoker gets a value of this type by address. Anything else is
/// passed as it is: a reference or a pointer.
unsafe fn is_value(ty: &Il2CppType) -> bool {
    !ty.byref()
        && match ty.kind() {
            kind::VALUETYPE | kind::TYPEDBYREF => true,
            kind::GENERICINST => unsafe {
                (*(*ty.data.generic_class).ty).kind() == kind::VALUETYPE
            },
            other => primitive_size(other) != 0,
        }
}

/// How a value travels: `floats` members of `float_size` bytes in as many SIMD
/// registers, or else as `size` plain bytes.
#[derive(Clone, Copy)]
struct Passing {
    size: usize,
    floats: usize,
    float_size: usize,
}

const POINTER: Passing = Passing {
    size: 8,
    floats: 0,
    float_size: 0,
};

impl Passing {
    /// # Safety
    /// il2cpp has started, and the type is one of its own.
    unsafe fn of(ty: &Il2CppType) -> Self {
        if !unsafe { is_value(ty) } {
            return POINTER;
        }
        let size = primitive_size(ty.kind()) as usize;
        if size != 0 {
            let is_float = matches!(ty.kind(), kind::R4 | kind::R8);
            return Self {
                size,
                floats: is_float as usize,
                float_size: size,
            };
        }
        let class = unsafe { (api().class_from_il2cpp_type)(ty) };
        // Initializes the class, so its fields have offsets
        let size = unsafe { (api().class_value_size)(class, null_mut()) } as usize;
        let mut aggregate = FloatAggregate::default();
        let plain = Self {
            size,
            floats: 0,
            float_size: 0,
        };
        if !unsafe { aggregate.add_fields(class, 0) } {
            return plain;
        }
        let float_size = aggregate.float_size;
        let floats = size / float_size;
        let complete = size % float_size == 0 && floats <= 4;
        if complete && aggregate.members == (1 << floats) - 1 {
            return Self {
                size,
                floats,
                float_size,
            };
        }
        plain
    }

    fn words(self) -> usize {
        self.size.div_ceil(8)
    }

    /// Too big for registers: a pointer to a copy
    fn is_indirect(self) -> bool {
        self.floats == 0 && self.size > 16
    }
}

/// Finds out whether a struct is one to four floats, or doubles, and nothing
/// else: those travel in SIMD registers.
#[derive(Default)]
struct FloatAggregate {
    float_size: usize,
    /// One bit per member that was seen
    members: u32,
}

impl FloatAggregate {
    fn add(&mut self, size: usize, offset: usize) -> bool {
        let member = offset / size;
        if self.float_size != 0 && self.float_size != size || offset % size != 0 || member >= 4 {
            return false;
        }
        self.float_size = size;
        self.members |= 1 << member;
        true
    }

    unsafe fn add_fields(&mut self, class: Class, base: usize) -> bool {
        let api = api();
        unsafe {
            let layout = (api.class_get_flags)(class) as u32 & attrs::TYPE_LAYOUT_MASK;
            // il2cpp pads members of explicit layouts with chars
            let explicit = layout == attrs::TYPE_EXPLICIT_LAYOUT;
            let mut any = false;
            let mut iterator = null_mut();
            loop {
                let field = (api.class_get_fields)(class, &mut iterator);
                if field.is_null() {
                    return any;
                }
                if (api.field_get_flags)(field) as u16 & attrs::FIELD_STATIC != 0 {
                    continue;
                }
                // Offsets are those in the boxed object
                let offset = (api.field_get_offset)(field) - OBJECT_SIZE as usize;
                let ty = &*(api.field_get_type)(field);
                if explicit && offset != 0 || !self.add_type(ty, base + offset) {
                    return false;
                }
                any = true;
            }
        }
    }

    unsafe fn add_type(&mut self, ty: &Il2CppType, offset: usize) -> bool {
        unsafe {
            match ty.kind() {
                _ if !is_value(ty) => false,
                kind::R4 => self.add(4, offset),
                kind::R8 => self.add(8, offset),
                kind::VALUETYPE | kind::GENERICINST => {
                    let class = (api().class_from_il2cpp_type)(ty);
                    (api().class_value_size)(class, null_mut());
                    self.add_fields(class, offset)
                }
                _ => false,
            }
        }
    }
}

/// Places arguments in registers, and on the stack once those run out.
#[derive(Default)]
struct Arguments {
    registers: Registers,
    stack: Vec<u64>,
    next_integer: usize,
    next_float: usize,
}

impl Arguments {
    /// # Safety
    /// `value` points to a value that is passed like this.
    unsafe fn add(&mut self, value: *const u8, passing: Passing) {
        let copy = |to: *mut u8, offset: usize, size: usize| unsafe {
            value.add(offset).copy_to_nonoverlapping(to, size)
        };
        let words = passing.words();
        if passing.floats != 0 {
            if self.next_float + passing.floats <= 8 {
                for i in 0..passing.floats {
                    let register = self.registers.v[self.next_float].as_mut_ptr();
                    copy(register, i * passing.float_size, passing.float_size);
                    self.next_float += 1;
                }
                return;
            }
            // An argument is never split, nor do later ones fill the gap
            self.next_float = 8;
        } else {
            if self.next_integer + words <= 8 {
                let registers = &mut self.registers.x[self.next_integer..][..words];
                copy(registers.as_mut_ptr().cast(), 0, passing.size);
                self.next_integer += words;
                return;
            }
            self.next_integer = 8;
        }
        let start = self.stack.len();
        self.stack.resize(start + words, 0);
        copy(self.stack[start..].as_mut_ptr().cast(), 0, passing.size);
    }

    fn add_pointer(&mut self, pointer: *const c_void) {
        unsafe { self.add((&raw const pointer).cast(), POINTER) }
    }
}

/// il2cpp's `InvokerMethod`.
///
/// # Safety
/// As il2cpp calls it: `args` has the values, or for references the references
/// themselves, that `method` takes.
pub unsafe extern "C-unwind" fn invoke_any(
    pointer: MethodPointer,
    method: *const MethodInfo,
    object: *mut c_void,
    args: *const *const c_void,
    result: *mut c_void,
) {
    unsafe {
        let info = &*method;
        let mut arguments = Arguments::default();
        // The method owns its copy: `args` may point into a boxed object
        let mut copies: Vec<Vec<u64>> = Vec::new();
        if info.flags & attrs::METHOD_STATIC == 0 {
            arguments.add_pointer(object);
        }
        for i in 0..info.parameter_count as usize {
            let ty = &**info.parameters.add(i);
            let argument = *args.add(i);
            if !is_value(ty) {
                arguments.add_pointer(argument);
                continue;
            }
            let passing = Passing::of(ty);
            if passing.is_indirect() {
                let mut copy = vec![0u64; passing.words()];
                let to = copy.as_mut_ptr().cast::<u8>();
                argument
                    .cast::<u8>()
                    .copy_to_nonoverlapping(to, passing.size);
                arguments.add_pointer(copy.as_ptr().cast());
                copies.push(copy);
            } else {
                arguments.add(argument.cast(), passing);
            }
        }
        arguments.add_pointer(method.cast());

        let Arguments {
            mut registers,
            mut stack,
            ..
        } = arguments;
        // Only read by methods whose result does not fit in registers
        registers.indirect_result = result.expose_provenance() as u64;
        stack.resize(stack.len().next_multiple_of(2), 0);
        call(&mut registers, stack.as_ptr(), stack.len(), pointer);

        let return_type = &*info.return_type;
        if return_type.kind() == kind::VOID && !return_type.byref() {
            return;
        }
        let passing = Passing::of(return_type);
        if passing.is_indirect() {
            return;
        }
        let result = result.cast::<u8>();
        if passing.floats == 0 {
            let from = registers.x.as_ptr().cast();
            result.copy_from_nonoverlapping(from, passing.size);
        }
        for i in 0..passing.floats {
            let to = result.add(i * passing.float_size);
            to.copy_from_nonoverlapping(registers.v[i].as_ptr(), passing.float_size);
        }
    }
}
