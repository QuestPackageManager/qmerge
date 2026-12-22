//! The structs of il2cpp v39 that the runtime reads or makes, from
//! `il2cpp-class-internals.h` and `il2cpp-runtime-metadata.h` of Unity 6000.

use std::ffi::{c_char, c_void};

pub type MethodPointer = *const c_void;

/// `Il2CppTypeEnum`
pub mod kind {
    pub const VOID: u8 = 0x01;
    pub const BOOLEAN: u8 = 0x02;
    pub const CHAR: u8 = 0x03;
    pub const I1: u8 = 0x04;
    pub const U1: u8 = 0x05;
    pub const I2: u8 = 0x06;
    pub const U2: u8 = 0x07;
    pub const I4: u8 = 0x08;
    pub const U4: u8 = 0x09;
    pub const I8: u8 = 0x0a;
    pub const U8: u8 = 0x0b;
    pub const R4: u8 = 0x0c;
    pub const R8: u8 = 0x0d;
    pub const STRING: u8 = 0x0e;
    pub const PTR: u8 = 0x0f;
    pub const VALUETYPE: u8 = 0x11;
    pub const CLASS: u8 = 0x12;
    pub const VAR: u8 = 0x13;
    pub const ARRAY: u8 = 0x14;
    pub const GENERICINST: u8 = 0x15;
    pub const TYPEDBYREF: u8 = 0x16;
    pub const I: u8 = 0x18;
    pub const U: u8 = 0x19;
    pub const OBJECT: u8 = 0x1c;
    pub const SZARRAY: u8 = 0x1d;
    pub const MVAR: u8 = 0x1e;
    /// Only in the data of custom attributes
    pub const ENUM: u8 = 0x55;
    pub const TYPE_INDEX: u8 = 0xff;
}

/// `il2cpp-tabledefs.h`
pub mod attrs {
    pub const FIELD_STATIC: u16 = 0x10;
    pub const FIELD_LITERAL: u16 = 0x40;
    pub const METHOD_STATIC: u16 = 0x10;
    pub const METHOD_VIRTUAL: u16 = 0x40;
    pub const METHOD_ABSTRACT: u16 = 0x400;
    pub const TYPE_LAYOUT_MASK: u32 = 0x18;
    pub const TYPE_EXPLICIT_LAYOUT: u32 = 0x10;
    pub const TYPE_INTERFACE: u32 = 0x20;
    pub const TYPE_ABSTRACT: u32 = 0x80;
}

/// Size of the header of every object: the class and the monitor.
pub const OBJECT_SIZE: u32 = 16;

#[repr(C)]
#[derive(Clone, Copy)]
pub union TypeData {
    pub dummy: *const c_void,
    /// CLASS, VALUETYPE and the primitives. il2cpp replaces it by a pointer
    /// when it starts.
    pub class_index: i32,
    /// PTR, SZARRAY
    pub ty: *const Il2CppType,
    pub array: *const ArrayType,
    /// VAR, MVAR
    pub generic_parameter_index: i32,
    pub generic_class: *const GenericClass,
}

/// `bits`: attrs 16, kind 8, num_mods 5, byref 1, pinned 1, valuetype 1
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Il2CppType {
    pub data: TypeData,
    pub bits: u32,
}

const BYREF: u32 = 1 << 29;
const VALUETYPE: u32 = 1 << 31;

impl Il2CppType {
    pub fn new(data: TypeData, kind: u8, value_type: bool) -> Self {
        let bits = (kind as u32) << 16 | if value_type { VALUETYPE } else { 0 };
        // The index leaves half of the union unset
        Self { data, bits }
    }

    pub fn of_class(index: i32, kind: u8) -> Self {
        let mut data = TypeData {
            dummy: std::ptr::null(),
        };
        data.class_index = index;
        Self::new(data, kind, kind == self::kind::VALUETYPE)
    }

    pub fn kind(&self) -> u8 {
        (self.bits >> 16) as u8
    }

    pub fn attrs(&self) -> u16 {
        self.bits as u16
    }

    pub fn with_attrs(mut self, attrs: u16) -> Self {
        self.bits = self.bits & !0xffff | attrs as u32;
        self
    }

    pub fn byref(&self) -> bool {
        self.bits & BYREF != 0
    }

    /// A reference to a value is not a value.
    pub fn to_byref(mut self) -> Self {
        self.bits = (self.bits | BYREF) & !VALUETYPE & !0xffff;
        self
    }
}

#[repr(C)]
pub struct ArrayType {
    pub element: *const Il2CppType,
    pub rank: u8,
    pub sizes_count: u8,
    pub bounds_count: u8,
    pub sizes: *const i32,
    pub bounds: *const i32,
}

#[repr(C)]
pub struct GenericInst {
    pub count: u32,
    pub types: *const *const Il2CppType,
}

impl GenericInst {
    /// # Safety
    /// `types` points to `count` types.
    pub unsafe fn types(&self) -> &[*const Il2CppType] {
        unsafe { std::slice::from_raw_parts(self.types, self.count as usize) }
    }
}

#[repr(C)]
pub struct GenericClass {
    pub ty: *const Il2CppType,
    pub class_inst: *const GenericInst,
    pub method_inst: *const GenericInst,
    pub cached_class: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TypeSizes {
    /// With the header, for value types too
    pub instance: u32,
    pub native: i32,
    pub statics: u32,
    pub thread_statics: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AdjustorThunk {
    pub token: u32,
    pub pointer: MethodPointer,
}

#[repr(C)]
pub struct CodeGenModule {
    pub name: *const c_char,
    pub method_count: u32,
    pub methods: *const MethodPointer,
    pub thunk_count: u32,
    pub thunks: *const AdjustorThunk,
    pub invoker_indices: *const i32,
    pub reverse_wrapper_count: u32,
    pub reverse_wrappers: *const c_void,
    pub rgctx_range_count: u32,
    pub rgctx_ranges: *const c_void,
    pub rgctx_count: u32,
    pub rgctxs: *const c_void,
    pub debugger_metadata: *const c_void,
    pub initializer: MethodPointer,
    pub static_constructor_types: *const c_void,
    pub metadata_registration: *const c_void,
    pub code_registration: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CodeRegistration {
    pub reverse_wrapper_count: u32,
    pub reverse_wrappers: *const MethodPointer,
    pub generic_method_count: u32,
    pub generic_methods: *const MethodPointer,
    pub generic_thunks: *const MethodPointer,
    pub invoker_count: u32,
    pub invokers: *const MethodPointer,
    pub unresolved_count: u32,
    pub unresolved_virtual: *const MethodPointer,
    pub unresolved_instance: *const MethodPointer,
    pub unresolved_static: *const MethodPointer,
    pub interop_count: u32,
    pub interop: *const c_void,
    pub windows_count: u32,
    pub windows: *const c_void,
    pub module_count: u32,
    pub modules: *const *const CodeGenModule,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MetadataRegistration {
    pub generic_class_count: i32,
    pub generic_classes: *const *const GenericClass,
    pub generic_inst_count: i32,
    pub generic_insts: *const *const GenericInst,
    pub generic_method_count: i32,
    pub generic_methods: *const c_void,
    pub type_count: i32,
    pub types: *const *const Il2CppType,
    pub method_spec_count: i32,
    pub method_specs: *const c_void,
    pub field_offset_count: i32,
    pub field_offsets: *const *const i32,
    pub size_count: i32,
    pub sizes: *const *const TypeSizes,
    pub usage_count: usize,
    pub usages: *const c_void,
}

/// `parameters_count` and the bits after it are not used past the count.
#[repr(C)]
pub struct MethodInfo {
    pub pointer: MethodPointer,
    pub virtual_pointer: MethodPointer,
    pub invoker: MethodPointer,
    pub name: *const c_char,
    pub class: *mut c_void,
    pub return_type: *const Il2CppType,
    pub parameters: *const *const Il2CppType,
    pub handle: *const c_void,
    pub generic: *const c_void,
    pub token: u32,
    pub flags: u16,
    pub iflags: u16,
    pub slot: u16,
    pub parameter_count: u8,
    pub bits: u8,
}

const _: () = {
    assert!(size_of::<Il2CppType>() == 16);
    assert!(size_of::<CodeGenModule>() == 136);
    assert!(size_of::<CodeRegistration>() == 136);
    assert!(size_of::<MetadataRegistration>() == 128);
    assert!(size_of::<MethodInfo>() == 88);
};

/// Size, and alignment, of a primitive value. 0 for all other types.
pub fn primitive_size(kind: u8) -> u32 {
    match kind {
        kind::BOOLEAN | kind::I1 | kind::U1 => 1,
        kind::CHAR | kind::I2 | kind::U2 => 2,
        kind::I4 | kind::U4 | kind::R4 => 4,
        kind::I8 | kind::U8 | kind::R8 | kind::I | kind::U => 8,
        _ => 0,
    }
}

/// Whether two types are the same, attributes aside.
///
/// # Safety
/// Only before il2cpp starts: it replaces the indices by pointers.
pub unsafe fn same_type(a: *const Il2CppType, b: *const Il2CppType) -> bool {
    if a == b {
        return true;
    }
    unsafe {
        let (x, y) = (&*a, &*b);
        if x.kind() != y.kind() || x.byref() != y.byref() {
            return false;
        }
        match x.kind() {
            kind::CLASS | kind::VALUETYPE => x.data.class_index == y.data.class_index,
            kind::VAR | kind::MVAR => {
                x.data.generic_parameter_index == y.data.generic_parameter_index
            }
            kind::PTR | kind::SZARRAY => same_type(x.data.ty, y.data.ty),
            kind::ARRAY => {
                let (x, y) = (&*x.data.array, &*y.data.array);
                x.rank == y.rank && same_type(x.element, y.element)
            }
            kind::GENERICINST => {
                let (x, y) = (&*x.data.generic_class, &*y.data.generic_class);
                same_type(x.ty, y.ty) && same_inst(x.class_inst, y.class_inst)
            }
            _ => true,
        }
    }
}

/// # Safety
/// As [`same_type`]. Either may be null.
pub unsafe fn same_inst(a: *const GenericInst, b: *const GenericInst) -> bool {
    if a == b {
        return true;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    unsafe {
        let (a, b) = ((*a).types(), (*b).types());
        a.len() == b.len() && a.iter().zip(b).all(|(&a, &b)| same_type(a, b))
    }
}
