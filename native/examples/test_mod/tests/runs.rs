//! Runs the mod's library as C# would, in a small stand-in for il2cpp that
//! makes its classes from the manifest.
#![cfg(all(target_arch = "x86_64", target_os = "linux"))]

mod library;

use merge_data::{AddedTypeDefinition, IS_VALUE_TYPE, MergeModData};
use qmerge_rs::libil2cpp::raw::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::{offset_of, zeroed};
use std::ptr::{from_ref, null, null_mut};
use test_mod::{Hit, ScoreCounter};

type Class = *mut Il2CppClass;
type Object = *mut c_void;

const STATIC: u16 = 0x10;
const VIRTUAL: u32 = 0x40;

/// One for each test, as each has its own thread
#[derive(Default)]
struct Vm {
    classes: HashMap<String, Class>,
    interfaces: HashMap<Class, Vec<Class>>,
    value_types: Vec<Class>,
    /// What has been called
    log: Vec<String>,
    barriers: usize,
}

thread_local! {
    static VM: RefCell<Vm> = RefCell::default();
}

fn leak<T>(value: T) -> *mut T {
    Box::leak(Box::new(value))
}

fn text(text: &str) -> *const c_char {
    CString::new(text).unwrap().into_raw()
}

fn log(line: &str) {
    VM.with_borrow_mut(|vm| vm.log.push(line.into()));
}

fn take_log() -> Vec<String> {
    VM.with_borrow_mut(|vm| std::mem::take(&mut vm.log))
}

unsafe fn string(text: *const c_char) -> String {
    unsafe { CStr::from_ptr(text) }.to_str().unwrap().to_owned()
}

/// A class of the game, which is made when something asks for it.
fn class(name: &str) -> Class {
    let name = match name {
        "void" => "System.Void",
        "bool" => "System.Boolean",
        "int32" => "System.Int32",
        "int64" => "System.Int64",
        "float" => "System.Single",
        name => name,
    };
    if let Some(class) = VM.with_borrow(|vm| vm.classes.get(name).copied()) {
        return class;
    }
    // Room for the methods in the vtable, which is at its end
    let size = size_of::<Il2CppClass>() + 32 * size_of::<VirtualInvokeData>();
    let class: Class = Box::leak(vec![0u64; size / 8].into_boxed_slice())
        .as_mut_ptr()
        .cast();
    let (namespace, short) = name.rsplit_once('.').unwrap_or(("", name));
    unsafe {
        (*class).name = text(short);
        (*class).namespaze = text(namespace);
    }
    let values = [
        "Void", "Boolean", "Int32", "Int64", "Single", "IntPtr", "Hit",
    ];
    VM.with_borrow_mut(|vm| {
        if values.contains(&short) {
            vm.value_types.push(class);
        }
        vm.classes.insert(name.into(), class);
    });
    class
}

fn is_value(class: Class) -> bool {
    VM.with_borrow(|vm| vm.value_types.contains(&class))
}

fn ty(name: &str) -> *const Il2CppType {
    let mut ty: Il2CppType = unsafe { zeroed() };
    ty.data.dummy = class(name).cast();
    leak(ty)
}

struct NewMethod<'a> {
    name: &'a str,
    result: &'a str,
    parameters: Vec<&'a str>,
    flags: u32,
    code: *const c_void,
}

fn method(class: Class, new: &NewMethod) -> *mut MethodInfo {
    let parameters: Vec<_> = new.parameters.iter().map(|name| ty(name)).collect();
    let mut method: MethodInfo = unsafe { zeroed() };
    method.methodPointer =
        unsafe { std::mem::transmute::<*const c_void, Il2CppMethodPointer>(new.code) };
    method.name = text(new.name);
    method.klass = class;
    method.return_type = ty(new.result);
    method.parameters_count = parameters.len() as u8;
    method.parameters = parameters.leak().as_mut_ptr();
    method.flags = new.flags as u16;
    method.slot = u16::MAX;
    leak(method)
}

unsafe fn vtable(class: Class, slot: u16) -> *mut VirtualInvokeData {
    let table: *mut VirtualInvokeData = unsafe { (&raw mut (*class).vtable).cast() };
    unsafe { table.add(slot as usize) }
}

unsafe fn put(class: Class, slot: u16, method: *mut MethodInfo) {
    unsafe {
        (*method).slot = slot;
        (*vtable(class, slot)).method = method;
        (*class).vtable_count = (*class).vtable_count.max(slot + 1);
    }
}

unsafe fn set_methods(class: Class, methods: Vec<*const MethodInfo>) {
    unsafe {
        (*class).method_count = methods.len() as u16;
        (*class).methods = methods.leak().as_mut_ptr();
    }
}

fn game_classes() {
    extern "C" fn nothing(_: Object) {
        log("Object::.ctor");
    }
    extern "C" fn finalize(_: Object) {
        log("Object::Finalize");
    }
    extern "C" fn hash(_: Object) -> i32 {
        -1
    }
    let object = class("System.Object");
    let add = |name, result, code| {
        let new = NewMethod {
            name,
            result,
            parameters: vec![],
            flags: VIRTUAL,
            code,
        };
        method(object, &new)
    };
    let constructor = add(".ctor", "void", nothing as *const c_void);
    let finalizer = add("Finalize", "void", finalize as *const c_void);
    let get_hash = add("GetHashCode", "int32", hash as *const c_void);
    unsafe {
        put(object, 0, finalizer);
        put(object, 1, get_hash);
        set_methods(object, vec![constructor, finalizer, get_hash]);
    }
    let disposable = class("System.IDisposable");
    let dispose = NewMethod {
        name: "Dispose",
        result: "void",
        parameters: vec![],
        flags: VIRTUAL,
        code: null(),
    };
    let dispose = method(disposable, &dispose);
    unsafe {
        (*dispose).slot = 0;
        (*disposable).flags = TYPE_ATTRIBUTE_INTERFACE;
        set_methods(disposable, vec![dispose]);
    }
}

/// What il2cpp does with the types that qmerge added.
unsafe fn create(data: &MergeModData, ty_: &AddedTypeDefinition, library: *mut c_void) {
    let class = class(&format!("{}.{}", ty_.namespace, ty_.name));
    let default = match ty_.bitfield & IS_VALUE_TYPE {
        0 => "System.Object",
        _ => "System.ValueType",
    };
    let parent = ty_.parent_type.map(|parent| data.type_name(parent));
    let parent = self::class(parent.as_deref().unwrap_or(default));
    unsafe {
        (*class).parent = parent;
        (*class).vtable_count = (*parent).vtable_count;
        let inherited = vtable(parent, 0);
        vtable(class, 0).copy_from(inherited, (*parent).vtable_count as usize);
    }

    let mut statics = 0;
    let mut fields = Vec::new();
    for field in &ty_.fields {
        let mut info: FieldInfo = unsafe { zeroed() };
        info.name = text(&field.name);
        if data.type_descriptions[field.ty].attrs & STATIC != 0 {
            info.offset = statics;
            statics += 8;
        }
        fields.push(info);
    }
    unsafe {
        (*class).field_count = fields.len() as u16;
        (*class).fields = fields.leak().as_mut_ptr();
        (*class).static_fields = vec![0u64; 8].leak().as_mut_ptr().cast();
    }

    let mut methods = Vec::new();
    for new in &ty_.methods {
        let symbol = CString::new(new.symbol.as_deref().unwrap()).unwrap();
        let code = unsafe { libc::dlsym(library, symbol.as_ptr()) };
        assert!(!code.is_null(), "{symbol:?} is not exported");
        let parameters = new.parameters.iter().map(|p| data.type_name(p.ty));
        let parameters: Vec<_> = parameters.collect();
        let info = NewMethod {
            name: &new.name,
            result: &data.type_name(new.return_ty),
            parameters: parameters.iter().map(String::as_str).collect(),
            flags: new.flags.into(),
            code,
        };
        let info = method(class, &info);
        methods.push(info.cast_const());
        if u32::from(new.flags) & VIRTUAL == 0 {
            continue;
        }
        unsafe {
            let inherited = (0..(*parent).vtable_count).find(|&slot| {
                let method = (*vtable(parent, slot)).method;
                CStr::from_ptr((*method).name).to_str() == Ok(&new.name)
            });
            put(class, inherited.unwrap_or((*class).vtable_count), info);
        }
    }
    unsafe { set_methods(class, methods) };
    let interfaces = ty_
        .interfaces
        .iter()
        .map(|&i| self::class(&data.type_name(i)));
    let interfaces = interfaces.collect();
    VM.with_borrow_mut(|vm| vm.interfaces.insert(class, interfaces));
}

// il2cpp's functions

extern "C" fn something() -> *const c_void {
    static SOMETHING: u64 = 0;
    from_ref(&SOMETHING).cast()
}

extern "C" fn assemblies(_: *const c_void, count: &mut usize) -> *const *const c_void {
    *count = 1;
    leak(something())
}

unsafe extern "C" fn class_from_name(
    _: *const c_void,
    namespace: *const c_char,
    name: *const c_char,
) -> Class {
    let name = unsafe { format!("{}.{}", string(namespace), string(name)) };
    match name.starts_with("System.") {
        true => class(&name),
        false => VM.with_borrow(|vm| vm.classes.get(&name).copied().unwrap_or(null_mut())),
    }
}

unsafe extern "C" fn class_from_type(ty: *const Il2CppType) -> Class {
    unsafe { (*ty).data.dummy.cast() }
}

unsafe extern "C" fn is_assignable(to: Class, from: Class) -> bool {
    let parents = std::iter::successors(Some(from), |&class| {
        let parent = unsafe { (*class).parent };
        (!parent.is_null()).then_some(parent)
    });
    let mut parents = parents;
    parents.any(|class| {
        let interfaces = VM.with_borrow(|vm| vm.interfaces.get(&class).cloned());
        class == to || interfaces.is_some_and(|list| list.contains(&to))
    })
}

extern "C" fn is_value_type(class: Class) -> bool {
    is_value(class)
}

unsafe extern "C-unwind" fn initialize(class: Class) {
    unsafe {
        if (*class).cctor_started != 0 || (*class).methods.is_null() {
            return;
        }
        (*class).cctor_started = 1;
        for method in std::slice::from_raw_parts((*class).methods, (*class).method_count as usize) {
            if string((**method).name) == ".cctor" {
                invoke(*method, null_mut(), null());
            }
        }
    }
}

unsafe extern "C-unwind" fn object_new(class: Class) -> Object {
    unsafe {
        initialize(class);
        let object = Box::leak(vec![0u64; 128].into_boxed_slice());
        object[0] = class.expose_provenance() as u64;
        object.as_mut_ptr().cast()
    }
}

unsafe extern "C" fn write_barrier(_: Object, to: *mut Object, value: Object) {
    unsafe { to.write(value) };
    VM.with_borrow_mut(|vm| vm.barriers += 1);
}

unsafe extern "C-unwind" fn new_exception(
    _: *const c_void,
    _: *const c_char,
    name: *const c_char,
    message: *const c_char,
) -> Object {
    unsafe {
        let name = string(name);
        log(&format!("{name}: {}", string(message)));
        object_new(class(&format!("System.{name}")))
    }
}

/// All arguments that are used here fit into these registers.
unsafe extern "C-unwind" fn invoke(
    method: *const MethodInfo,
    object: Object,
    arguments: *const *const c_void,
) -> Object {
    type Code = unsafe extern "C-unwind" fn(i64, i64, i64, f32) -> i64;
    unsafe {
        let method = &*method;
        let code = std::mem::transmute::<Il2CppMethodPointer, Option<Code>>(method.methodPointer);
        let code = code.expect("the method is abstract");
        let mut integers = Vec::new();
        let mut float = 0.0;
        if method.flags & STATIC == 0 {
            integers.push(object.expose_provenance() as i64);
        }
        for i in 0..method.parameters_count as usize {
            let class = class_from_type(*method.parameters.add(i));
            let argument = *arguments.add(i);
            match string((*class).name).as_str() {
                "Single" => float = argument.cast::<f32>().read(),
                "Int32" => integers.push(argument.cast::<i32>().read().into()),
                "Int64" | "IntPtr" | "Hit" => {
                    integers.push(argument.cast::<i64>().read_unaligned())
                }
                name => {
                    assert!(!is_value(class), "{name}");
                    integers.push(argument.expose_provenance() as i64);
                }
            }
        }
        integers.resize(3, 0);
        let result = code(integers[0], integers[1], integers[2], float);
        let class = class_from_type(method.return_type);
        if !is_value(class) {
            return std::ptr::with_exposed_provenance_mut(result as usize);
        }
        if class == self::class("void") {
            return null_mut();
        }
        let object = object_new(class);
        object.cast::<i64>().add(2).write(result);
        object
    }
}

/// `GameAssembly.so`, which is what libil2cpp opens on Linux.
fn il2cpp() -> *mut c_void {
    let name = format!("qmerge-il2cpp-{}", std::process::id());
    let directory = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("GameAssembly.so");
    let status = std::process::Command::new("g++")
        .args(["-shared", "-fPIC", "-Wl,-soname,GameAssembly.so", "-o"])
        .arg(&path)
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/il2cpp.cpp"))
        .status();
    assert!(status.expect("this test needs g++").success());
    let library = open(path.to_str().unwrap());
    std::fs::remove_dir_all(directory).unwrap();
    let functions: [(&CStr, *const c_void); 14] = [
        (c"domain_get_impl", something as _),
        (c"domain_get_assemblies_impl", assemblies as _),
        (c"assembly_get_image_impl", something as _),
        (c"get_corlib_impl", something as _),
        (c"class_from_name_impl", class_from_name as _),
        (c"class_from_il2cpp_type_impl", class_from_type as _),
        (c"class_is_assignable_from_impl", is_assignable as _),
        (c"class_is_valuetype_impl", is_value_type as _),
        (c"class_get_method_from_name_impl", something as _),
        (c"object_new_impl", object_new as _),
        (c"runtime_class_init_impl", initialize as _),
        (c"gc_wbarrier_set_field_impl", write_barrier as _),
        (c"exception_from_name_msg_impl", new_exception as _),
        (c"invoke_impl", invoke as _),
    ];
    for (name, function) in functions {
        unsafe {
            let pointer = libc::dlsym(library, name.as_ptr());
            assert!(!pointer.is_null(), "{name:?}");
            pointer.cast::<*const c_void>().write(function);
        }
    }
    library
}

fn open(path: &str) -> *mut c_void {
    let path = CString::new(path).unwrap();
    let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
    assert!(!library.is_null(), "{path:?}");
    library
}

struct Runner {
    il2cpp: *mut c_void,
}

impl Runner {
    fn start() -> Self {
        let il2cpp = il2cpp();
        game_classes();
        let library = open(library::path().to_str().unwrap());
        let manifests = library::manifests();
        let is_scoring = |m: &&MergeModData| m.added_assembly.name == "TestMod";
        let data = manifests.iter().find(is_scoring).unwrap();
        for name in ["Hit", "ScoreCounter", "BigCounter"] {
            let mut types = data.added_type_defintions.iter();
            let ty = types.find(|ty| ty.name == name).unwrap();
            unsafe { create(data, ty, library) };
        }
        Self { il2cpp }
    }

    /// Call the version of the object's class, or the method of `class`.
    fn call(
        &self,
        class: Class,
        name: &str,
        object: Object,
        arguments: &[*const c_void],
    ) -> Result<Object, Object> {
        type Invoke = unsafe extern "C" fn(
            *const MethodInfo,
            Object,
            *const *const c_void,
            *mut Object,
        ) -> Object;
        unsafe {
            let methods = (*class).methods;
            let methods = std::slice::from_raw_parts(methods, (*class).method_count as usize);
            let method = methods.iter().copied().find(|&method| {
                string((*method).name) == name
                    && (*method).parameters_count == arguments.len() as u8
            });
            let method = method.unwrap_or_else(|| panic!("no method {name}"));
            let invoke = libc::dlsym(self.il2cpp, c"il2cpp_runtime_invoke".as_ptr());
            let invoke = std::mem::transmute::<*mut c_void, Invoke>(invoke);
            let mut exception = null_mut();
            let result = invoke(method, object, arguments.as_ptr(), &mut exception);
            if exception.is_null() {
                Ok(result)
            } else {
                Err(exception)
            }
        }
    }

    fn int(&self, class: Class, name: &str, object: Object, arguments: &[*const c_void]) -> i32 {
        let result = self.call(class, name, object, arguments);
        unbox(result.expect("an exception was thrown"))
    }
}

fn unbox(object: Object) -> i32 {
    unsafe { object.cast::<i32>().add(4).read() }
}

fn arg<T>(value: &T) -> *const c_void {
    from_ref(value).cast()
}

/// Only one, as the library finds its classes once for the whole process.
#[test]
fn behaves_like_a_csharp_class() {
    let vm = Runner::start();
    let counter = class("TestMod.Scoring.ScoreCounter");
    let big = class("TestMod.Scoring.BigCounter");
    let alive = || unsafe { (*counter).static_fields.cast::<i32>().read() };

    // The constructor: default values, native fields, the parent's constructor
    let object = unsafe { object_new(counter) };
    let label = unsafe { object_new(class("System.String")) };
    vm.call(counter, ".ctor", object, &[label]).unwrap();
    assert_eq!(take_log(), ["Object::.ctor"]);
    assert_eq!(alive(), 1);
    unsafe {
        let field = |offset: usize| object.cast::<u8>().add(offset);
        assert_eq!(
            field(offset_of!(ScoreCounter, multiplier))
                .cast::<f32>()
                .read(),
            1.5
        );
        assert_eq!(
            field(offset_of!(ScoreCounter, label))
                .cast::<Object>()
                .read(),
            label
        );
    }
    assert!(
        VM.with_borrow(|vm| vm.barriers) > 0,
        "the GC was not told of the label"
    );

    // Results, exceptions and properties
    assert_eq!(vm.int(counter, "NameLength", object, &[arg(&0)]), 5);
    let exception = vm
        .call(counter, "NameLength", object, &[arg(&7)])
        .unwrap_err();
    let of_class = unsafe { exception.cast::<Class>().read() };
    assert_eq!(of_class, class("System.ArgumentException"));
    assert_eq!(take_log(), ["ArgumentException: no such name"]);
    vm.call(counter, "set_Combo", object, &[arg(&4)]).unwrap();
    assert_eq!(vm.int(counter, "get_Combo", object, &[]), 4);
    let largest = vm.int(counter, "Largest", null_mut(), &[arg(&0i64), arg(&12)]);
    assert_eq!(largest, 12);

    // An object that C# made without a constructor
    let bare = unsafe { object_new(big) };
    assert_eq!(vm.int(counter, "OnHit", bare, &[arg(&0.5f32)]), 1);
    assert_eq!(vm.int(big, "Log", bare, &[]), 1);

    // Made from Rust. Its parent is a declared type, and has two constructors
    let other = vm.call(counter, "Create", null_mut(), &[arg(&3)]).unwrap();
    assert_eq!(unsafe { other.cast::<Class>().read() }, big);
    assert_eq!(alive(), 2);
    assert_eq!(vm.int(counter, "get_Combo", other, &[]), 300);
    take_log();

    // `Points` of the other object is the override, which calls the parent's
    assert_eq!(vm.int(big, "Points", other, &[arg(&5)]), (3000 + 5) * 3);
    let versus = vm.int(counter, "Versus", object, &[other]);
    assert_eq!(versus, (3000 + 1) * 3 - (40 + 1));
    let same = |object, other| vm.int(counter, "SameHash", object, &[other]) & 0xff;
    assert_eq!((same(object, other), same(object, object)), (0, 1));

    // The finalizers of the class, its parent, and that one's parent
    vm.call(big, "Finalize", other, &[]).unwrap();
    assert_eq!(take_log(), ["Object::Finalize"]);
    assert_eq!(alive(), 1);
    // Something can still use it
    assert_eq!(vm.int(big, "Log", other, &[]), 1);

    // A struct
    let hit = class("TestMod.Scoring.Hit");
    let mut value: Hit = unsafe { zeroed() };
    let this: Object = (&raw mut value).cast();
    vm.call(hit, ".ctor", this, &[arg(&8)]).unwrap();
    assert_eq!((value.note, value.accuracy), (8, 1.0));
    assert_eq!(vm.int(hit, "IsPerfect", this, &[]) & 0xff, 1);
    let other = Hit {
        note: 9,
        accuracy: 0.5,
    };
    assert_eq!(vm.int(hit, "CompareTo", this, &[arg(&other)]), -1);
}
