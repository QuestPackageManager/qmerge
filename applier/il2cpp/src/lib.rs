//! Classes and methods of the running game. il2cpp has to have loaded its
//! metadata.

// Il2CppTypeEnum variants
#![allow(non_upper_case_globals)]

use anyhow::{Context, Result, ensure};
use game::{
    _ZN6il2cpp2vm12ClassInlines19InitFromCodegenSlowEP11Il2CppClass,
    _ZN6il2cpp2vm13MetadataCache34GetTypeInfoFromTypeDefinitionIndexEi,
};
use il2cpp_types::{
    FieldInfo, Il2CppClass, Il2CppImage, Il2CppType, Il2CppTypeEnum_IL2CPP_TYPE_CLASS,
    Il2CppTypeEnum_IL2CPP_TYPE_VALUETYPE, MethodInfo, TypeDefinitionIndex,
};
use merge_xref::proxy_codegen_api;
use std::mem::transmute;
use std::slice;
use std::sync::OnceLock;

/// The game's own functions that this crate calls.
mod game {
    use super::*;

    #[proxy_codegen_api]
    fn _ZN6il2cpp2vm12ClassInlines19InitFromCodegenSlowEP11Il2CppClass(_: *mut Il2CppClass);

    #[proxy_codegen_api]
    fn _ZN6il2cpp2vm13MetadataCache34GetTypeInfoFromTypeDefinitionIndexEi(
        index: TypeDefinitionIndex,
    ) -> *const Il2CppClass;
}

pub unsafe fn ensure_class_init(class: *mut Il2CppClass) {
    unsafe {
        if (*class).initialized_and_no_error() == 0 {
            _ZN6il2cpp2vm12ClassInlines19InitFromCodegenSlowEP11Il2CppClass(class);
        }
    }
}

pub unsafe fn get_fields(class: *mut Il2CppClass) -> &'static [FieldInfo] {
    unsafe {
        ensure_class_init(class);
        let class = &*class;
        slice::from_raw_parts(class.fields, class.field_count as usize)
    }
}

fn get_class_from_idx(idx: TypeDefinitionIndex) -> &'static Il2CppClass {
    let ptr = _ZN6il2cpp2vm13MetadataCache34GetTypeInfoFromTypeDefinitionIndexEi(idx);
    if ptr.is_null() {
        panic!("tried to look up invalid type definition index");
    }
    unsafe { &*ptr }
}

/// type data must be klassIndex
pub fn get_ty_class(ty: &Il2CppType) -> &Il2CppClass {
    assert!(matches!(
        ty.type_(),
        Il2CppTypeEnum_IL2CPP_TYPE_CLASS | Il2CppTypeEnum_IL2CPP_TYPE_VALUETYPE
    ));
    get_class_from_idx(unsafe { ty.data.klassIndex })
}

pub fn get_method_pointer(image: *const Il2CppImage, token: u32) -> Result<unsafe extern "C" fn()> {
    let rid = token & 0x00FFFFFF;
    // let table = token & 0xFF000000;
    ensure!(rid != 0);

    let code_gen_module = unsafe { &*(*image).codeGenModule };
    ensure!(rid <= code_gen_module.methodPointerCount);

    unsafe { code_gen_module.methodPointers.add(rid as usize - 1).read() }
        .context("method pointer was null")
}

pub fn get_method_info_from_idx(idx: usize) -> &'static MethodInfo {
    static FN_ADDR: OnceLock<extern "C" fn(i32) -> *const MethodInfo> = OnceLock::new();
    let fn_addr = FN_ADDR.get_or_init(|| {
        let addr = merge_xref::get_symbol(
            "_ZN6il2cpp2vm13MetadataCache38GetMethodInfoFromMethodDefinitionIndexEi",
        )
        .unwrap();
        unsafe { transmute(addr) }
    });
    unsafe { &*fn_addr(idx as i32) }
}
