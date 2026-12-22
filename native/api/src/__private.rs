use libil2cpp::{
    Arguments, IL2CPP_BINARY, Il2CppClass, Il2CppException, Il2CppObject, MethodInfo, Result,
    Returned, Type, ValueType, WrapRaw,
};
use std::ffi::c_void;
use std::sync::{LazyLock, OnceLock};

// The description of a type

#[diagnostic::on_unimplemented(
    message = "`{Self}` has no name in C#",
    label = "add `#[merge(type = \"Namespace.Name\")]`",
    note = "or implement `libil2cpp::Type` for it"
)]
pub trait Named {
    const NAMESPACE: &'static str;
    const CLASS_NAME: &'static str;
}

impl<T: Type> Named for T {
    const NAMESPACE: &'static str = T::NAMESPACE;
    const CLASS_NAME: &'static str = T::CLASS_NAME;
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not held by value",
    label = "if it is a class, write `Gc<{Self}>`",
    note = "a type that C# does not know needs `#[merge(type = \"Namespace.Name\")]`"
)]
pub trait Value {}

impl<T: ValueType> Value for T {}

pub const fn holds_value<T: Value>() {}

/// Whether a class name is that of a generic type.
pub const fn is_generic(name: &str) -> bool {
    let name = name.as_bytes();
    let mut i = 0;
    while i < name.len() {
        if name[i] == b'`' {
            return true;
        }
        i += 1;
    }
    false
}

/// A number, with spaces in front.
pub const fn decimal(mut number: usize) -> [u8; 10] {
    let mut text = [b' '; 10];
    let mut i = text.len();
    loop {
        i -= 1;
        text[i] = b'0' + (number % 10) as u8;
        number /= 10;
        if number == 0 {
            return text;
        }
    }
}

pub const fn text(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("not UTF-8"),
    }
}

pub const fn length(parts: &[&str]) -> usize {
    let (mut length, mut i) = (0, 0);
    while i < parts.len() {
        length += parts[i].len();
        i += 1;
    }
    length
}

/// The parts, and the end of the line.
pub const fn line<const N: usize>(parts: &[&str]) -> [u8; N] {
    let mut line = [b'\n'; N];
    let (mut at, mut i) = (0, 0);
    while i < parts.len() {
        let part = parts[i].as_bytes();
        let mut j = 0;
        while j < part.len() {
            line[at] = part[j];
            at += 1;
            j += 1;
        }
        i += 1;
    }
    line
}

/// FNV-1a in hexadecimal, and a zero. `qmerge-gen` does the same.
pub const fn hash(parts: &[&str]) -> [u8; 17] {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut i = 0;
    while i < parts.len() {
        let part = parts[i].as_bytes();
        let mut j = 0;
        while j < part.len() {
            hash = (hash ^ part[j] as u64).wrapping_mul(0x100_0000_01b3);
            j += 1;
        }
        i += 1;
    }
    let mut text = [0; 17];
    let mut i = 0;
    while i < 16 {
        text[i] = b"0123456789abcdef"[(hash >> (60 - 4 * i)) as usize & 15];
        i += 1;
    }
    text
}

// Calls from C#

/// Ends the game instead of unwinding into C#, which cannot handle a panic.
struct Abort;

impl Drop for Abort {
    fn drop(&mut self) {
        std::process::abort();
    }
}

/// Run a method, and throw its error to C#.
///
/// # Safety
/// Only from a function that il2cpp calls.
pub unsafe fn run<T>(body: impl FnOnce() -> Result<T>) -> T {
    let abort = Abort;
    let result = body().map_err(|exception| match exception.is_null() {
        true => Il2CppException::null_reference("the exception to throw is null"),
        false => exception,
    });
    std::mem::forget(abort);
    match result {
        Ok(value) => value,
        // SAFETY: C# is the caller, and nothing here has to be dropped.
        Err(exception) => unsafe { exception.throw() },
    }
}

/// For a trait whose method cannot return the exception.
pub fn expect<T>(result: Result<T>, method: &str) -> T {
    result.unwrap_or_else(|exception| panic!("{method} has thrown {exception:?}"))
}

// Constructors and finalizers

/// What a parent has that `merge_type!` did not declare. A declared one has a
/// function of its own with this name, and Rust prefers that.
pub trait NotDeclared {
    /// # Safety
    /// It does nothing.
    unsafe fn __qmerge_prepare(_: *mut c_void) {}
}

impl<T> NotDeclared for T {}

/// # Safety
/// `this` is a new object of the class.
pub unsafe fn base_constructor<A: Arguments<N>, const N: usize>(
    class: &Il2CppClass,
    this: *mut c_void,
    mut arguments: A,
) -> Result<()> {
    let parent = class.parent().expect("a class has a parent");
    let constructor = parent
        .methods()
        .iter()
        .find(|method| method.name() == ".ctor" && A::matches_method(method))
        .unwrap_or_else(|| panic!("{parent} has no constructor for the arguments of {class}"));
    // SAFETY: the arguments match.
    unsafe { invoke(constructor, this, arguments.invokable().as_mut()) }
}

/// # Safety
/// `this` is an object of the class, or of one that inherits it.
pub unsafe fn finalize_parent(class: &Il2CppClass, this: *mut c_void) {
    let is_finalizer = |m: &&&MethodInfo| m.name() == "Finalize" && m.parameters().is_empty();
    let parents = std::iter::successors(class.parent(), |class| class.parent());
    let finalizer = parents
        .flat_map(|parent| parent.methods())
        .find(is_finalizer);
    if let Some(finalizer) = finalizer {
        // il2cpp ignores what a finalizer throws, too.
        // SAFETY: it has no parameters.
        let _: Result<()> = unsafe { invoke(finalizer, this, &mut []) };
    }
}

// Calls to C#

/// # Safety
/// The arguments and the result are those of the method.
unsafe fn invoke<R: Returned>(
    method: &MethodInfo,
    this: *mut c_void,
    arguments: &mut [*mut c_void],
) -> Result<R> {
    match unsafe { method.invoke_raw(this, arguments) } {
        Ok(object) => {
            let object = object.map(|object| unsafe { Il2CppObject::wrap_mut(object) });
            Ok(R::from_object(object))
        }
        Err(exception) => Err(unsafe { Il2CppException::wrap_mut(exception) }.into()),
    }
}

/// il2cpp keeps the methods in the order of the manifest.
fn own_method(class: &Il2CppClass, index: usize, name: &str) -> &'static MethodInfo {
    let method = class.methods().get(index).copied();
    method
        .filter(|method| method.name() == name)
        .unwrap_or_else(|| panic!("{class} is not from this build: run qmerge-gen again"))
}

/// The version of the object's own class.
///
/// # Safety
/// `this` is an object of the class, or of one that inherits it. The arguments
/// and the result are those of the method.
pub unsafe fn call_virtual<A: Arguments<N>, R: Returned, const N: usize>(
    class: &Il2CppClass,
    index: usize,
    name: &str,
    this: *mut c_void,
    mut arguments: A,
) -> Result<R> {
    let slot = own_method(class, index, name).slot();
    let object = unsafe { &*this.cast::<Il2CppObject>() }.class();
    let method = object.find_method_by_vtable(class, slot);
    let method = method.unwrap_or_else(|| panic!("{object} has no {name}"));
    unsafe { invoke(method, this, arguments.invokable().as_mut()) }
}

/// The parent's version.
///
/// # Safety
/// The same.
pub unsafe fn call_base<A: Arguments<N>, R: Returned, const N: usize>(
    class: &Il2CppClass,
    index: usize,
    name: &str,
    this: *mut c_void,
    mut arguments: A,
) -> Result<R> {
    let slot = own_method(class, index, name).slot();
    let parent = class.parent().expect("a class has a parent");
    let method = parent
        .find_method_by_vtable(parent, slot)
        .filter(|method| !method.is_abstract())
        .unwrap_or_else(|| panic!("{name} is abstract in {parent}"));
    unsafe { invoke(method, this, arguments.invokable().as_mut()) }
}

// Static fields

/// Run the static constructor, if it has not run yet.
fn initialize(class: &Il2CppClass) {
    type Initialize = unsafe extern "C-unwind" fn(*const c_void);
    static INITIALIZE: LazyLock<Initialize> = LazyLock::new(|| unsafe {
        // It is already open, and stays open
        let library = libloading::Library::new(IL2CPP_BINARY).expect("il2cpp has started");
        let function = library.get::<Initialize>(b"il2cpp_runtime_class_init");
        let function = *function.expect("il2cpp exports it");
        std::mem::forget(library);
        function
    });
    unsafe { INITIALIZE(std::ptr::from_ref(class.raw()).cast()) };
}

/// Where a static field is.
pub fn static_field(address: &OnceLock<usize>, class: &Il2CppClass, name: &str) -> *mut c_void {
    initialize(class);
    let address = address.get_or_init(|| {
        let field = class
            .find_field(name)
            .unwrap_or_else(|| panic!("{class} has no field {name}: run qmerge-gen again"));
        class.raw().static_fields.addr() + field.raw().offset as usize
    });
    std::ptr::with_exposed_provenance_mut(*address)
}

/// # Safety
/// `to` is valid for writes.
pub unsafe fn store<T>(to: *mut T, value: T) {
    unsafe {
        to.write(value);
        libil2cpp::write_barrier(&mut *to);
    }
}
