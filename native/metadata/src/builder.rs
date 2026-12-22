//! Adds types to the metadata: the file's tables, and those in `libil2cpp.so`
//! that go with it.

use crate::Result;
use crate::metadata::*;
use crate::raw::{self, *};
use std::collections::HashMap;
use std::ffi::CString;
use std::ptr::null;

/// Bits of `TypeDefinition::bitfield`
pub const IS_VALUE_TYPE: u32 = 1;
pub const IS_ENUM: u32 = 1 << 1;
pub const HAS_FINALIZER: u32 = 1 << 2;
pub const HAS_STATIC_CONSTRUCTOR: u32 = 1 << 3;

pub const NO_SLOT: u16 = u16::MAX;

/// A method as an entry of a vtable: the kind of index in the top 3 bits, the
/// index, and a bit that il2cpp's files always have set.
pub fn encode_method(method: i32) -> u32 {
    3 << 29 | (method as u32) << 1 | 1
}

/// Rows so far in the tables of tokens. The first row is 1.
#[derive(Clone, Copy, Default)]
struct Rows {
    types: u32,
    fields: u32,
    methods: u32,
    parameters: u32,
    properties: u32,
}

fn next(rows: &mut u32, table: u32) -> u32 {
    *rows += 1;
    table << 24 | *rows
}

/// The code of an added image.
struct Module {
    name: CString,
    image: i32,
    rows: Rows,
    methods: Vec<MethodPointer>,
    invokers: Vec<i32>,
    thunks: Vec<AdjustorThunk>,
}

/// How to call the body of a method.
#[derive(Clone, Copy)]
pub struct Code {
    pub pointer: MethodPointer,
    pub invoker: MethodPointer,
    /// For virtual calls on a value type, which pass the boxed object
    pub unboxing: Option<MethodPointer>,
}

pub struct NewMethod<'a> {
    pub name: &'a str,
    pub return_type: i32,
    /// Name and type, with the attributes as part of the type
    pub parameters: &'a [(&'a str, i32)],
    pub flags: u16,
    pub iflags: u16,
    pub code: Option<Code>,
}

pub struct Builder {
    pub metadata: Metadata,
    pub types: Vec<*const Il2CppType>,
    generic_classes: Vec<*const GenericClass>,
    generic_insts: Vec<*const GenericInst>,
    invokers: Vec<MethodPointer>,
    modules: Vec<Module>,
    base: MetadataRegistration,
    base_modules: Vec<*const CodeGenModule>,
    /// Types that are not nested, by namespace and name
    names: HashMap<(String, String), i32>,
    /// What to add to the size that the fields of a type need
    pub extra_sizes: HashMap<i32, u32>,
    base_type_definitions: i32,
}

/// Everything there was at some point.
pub struct Mark {
    metadata: Vec<usize>,
    types: usize,
    generic_classes: usize,
    generic_insts: usize,
    invokers: usize,
    modules: usize,
}

/// # Safety
/// `start` points to `count` elements, or `count` is 0.
unsafe fn copy<T: Copy>(start: *const T, count: usize) -> Vec<T> {
    match count {
        0 => Vec::new(),
        _ => unsafe { std::slice::from_raw_parts(start, count) }.to_vec(),
    }
}

/// il2cpp keeps pointers to everything, for as long as the game runs.
fn leak<T>(table: Vec<T>) -> *const T {
    table.leak().as_ptr()
}

impl Builder {
    /// # Safety
    /// The registrations are il2cpp's own, before it has read them.
    pub unsafe fn new(
        metadata: Metadata,
        base: MetadataRegistration,
        code: &CodeRegistration,
    ) -> Self {
        let mut names = HashMap::with_capacity(metadata.type_definitions.len());
        for (i, ty) in metadata.type_definitions.iter().enumerate() {
            if ty.declaring_type == -1 {
                let name = metadata.string(ty.name).to_owned();
                let namespace = metadata.string(ty.namespace).to_owned();
                // The first is the one that il2cpp's own search finds
                names.entry((namespace, name)).or_insert(i as i32);
            }
        }
        unsafe {
            Self {
                types: copy(base.types, base.type_count as usize),
                generic_classes: copy(base.generic_classes, base.generic_class_count as usize),
                generic_insts: copy(base.generic_insts, base.generic_inst_count as usize),
                invokers: copy(code.invokers, code.invoker_count as usize),
                base_modules: copy(code.modules, code.module_count as usize),
                modules: Vec::new(),
                base,
                names,
                extra_sizes: HashMap::new(),
                base_type_definitions: metadata.type_definitions.len() as i32,
                metadata,
            }
        }
    }

    pub fn mark(&self) -> Mark {
        Mark {
            metadata: self.metadata.mark(),
            types: self.types.len(),
            generic_classes: self.generic_classes.len(),
            generic_insts: self.generic_insts.len(),
            invokers: self.invokers.len(),
            modules: self.modules.len(),
        }
    }

    /// Undo everything since the mark. Only works because nothing that was
    /// there before is ever changed.
    pub fn reset(&mut self, mark: &Mark) {
        self.metadata.reset(&mark.metadata);
        self.types.truncate(mark.types);
        self.generic_classes.truncate(mark.generic_classes);
        self.generic_insts.truncate(mark.generic_insts);
        self.invokers.truncate(mark.invokers);
        self.modules.truncate(mark.modules);
        let count = self.metadata.type_definitions.len() as i32;
        self.names.retain(|_, &mut index| index < count);
        self.extra_sizes.retain(|&index, _| index < count);
    }

    pub fn added_types(&self) -> std::ops::Range<i32> {
        self.base_type_definitions..self.metadata.type_definitions.len() as i32
    }

    // Looking things up

    pub fn ty(&self, index: i32) -> &Il2CppType {
        // All pointers are to types that are never freed
        unsafe { &*self.types[index as usize] }
    }

    pub fn definition(&self, class: i32) -> &TypeDefinition {
        &self.metadata.type_definitions[class as usize]
    }

    /// The definition that a class, a value type or a generic instance has.
    pub fn class_of(&self, ty: i32) -> Result<i32> {
        let ty = self.ty(ty);
        let not_a_class = || Err("an array, pointer or type parameter is no class".to_owned());
        if ty.byref() {
            return not_a_class();
        }
        unsafe {
            match ty.kind() {
                kind::GENERICINST => Ok((*(*ty.data.generic_class).ty).data.class_index),
                kind::PTR | kind::SZARRAY | kind::ARRAY | kind::VAR | kind::MVAR => not_a_class(),
                _ => Ok(ty.data.class_index),
            }
        }
    }

    /// `Outer/Inner` is a nested type.
    pub fn find_class(&self, namespace: &str, name: &str) -> Option<i32> {
        self.find_class_in(None, namespace, name)
    }

    /// `image` is a file name such as `mscorlib.dll`. Without one, it is the
    /// first of all images that has such a type.
    pub fn find_class_in(&self, image: Option<&str>, namespace: &str, name: &str) -> Option<i32> {
        let string = |offset| self.metadata.string(offset);
        let mut parts = name.split('/');
        let outer = parts.next()?;
        let mut class = match image {
            None => *self.names.get(&(namespace.to_owned(), outer.to_owned()))?,
            Some(image) => {
                let image = self
                    .metadata
                    .images
                    .iter()
                    .find(|i| string(i.name) == image)?;
                (image.type_start..image.type_start + image.type_count as i32).find(|&class| {
                    let ty = self.definition(class);
                    ty.declaring_type == -1
                        && string(ty.name) == outer
                        && string(ty.namespace) == namespace
                })?
            }
        };
        for part in parts {
            let ty = self.definition(class);
            let start = ty.nested_start.max(0) as usize;
            let nested = &self.metadata.nested_types[start..start + ty.nested_count as usize];
            class = *nested
                .iter()
                .find(|&&n| string(self.definition(n).name) == part)?;
        }
        Some(class)
    }

    /// For messages
    pub fn name(&self, class: i32) -> String {
        let ty = self.definition(class);
        let name = self.metadata.string(ty.name);
        match self.metadata.string(ty.namespace) {
            "" => name.to_owned(),
            namespace => format!("{namespace}.{name}"),
        }
    }

    pub fn methods(&self, class: i32) -> impl Iterator<Item = (i32, &Method)> {
        let ty = self.definition(class);
        let start = ty.method_start.max(0);
        (start..start + ty.method_count as i32)
            .map(|index| (index, &self.metadata.methods[index as usize]))
    }

    pub fn parameters(&self, method: &Method) -> &[Parameter] {
        let start = method.parameter_start.max(0) as usize;
        &self.metadata.parameters[start..start + method.parameter_count as usize]
    }

    // Types made of others

    pub fn add_type(&mut self, ty: Il2CppType) -> i32 {
        self.types.push(Box::leak(Box::new(ty)));
        self.types.len() as i32 - 1
    }

    /// The attributes of fields and parameters are part of their type.
    pub fn with_attrs(&mut self, ty: i32, attrs: u16) -> i32 {
        match self.ty(ty) {
            same if same.attrs() == attrs => ty,
            other => self.add_type(other.with_attrs(attrs)),
        }
    }

    pub fn array_of(&mut self, element: i32) -> i32 {
        let ty = self.types[element as usize];
        self.add_type(Il2CppType::new(TypeData { ty }, kind::SZARRAY, false))
    }

    pub fn pointer_to(&mut self, target: i32) -> i32 {
        let ty = self.types[target as usize];
        self.add_type(Il2CppType::new(TypeData { ty }, kind::PTR, false))
    }

    pub fn reference_to(&mut self, target: i32) -> i32 {
        self.add_type(self.ty(target).to_byref())
    }

    /// How many type arguments a class takes.
    pub fn arity(&self, class: i32) -> usize {
        match self.definition(class).generic_container {
            -1 => 0,
            container => self.metadata.generic_containers[container as usize].count as usize,
        }
    }

    pub fn generic_instance(&mut self, class: i32, arguments: &[i32]) -> Result<i32> {
        let arity = self.arity(class);
        if arity != arguments.len() || arity == 0 {
            return Err(format!(
                "{} takes {arity} type arguments, not {}",
                self.name(class),
                arguments.len()
            ));
        }
        let arguments = arguments.iter().map(|&i| self.types[i as usize]).collect();
        Ok(self.instance(class, arguments))
    }

    /// il2cpp makes one class for each `GenericClass`: a second one for
    /// `List<int>` would not be the game's.
    fn instance(&mut self, class: i32, arguments: Vec<*const Il2CppType>) -> i32 {
        let definition = self.types[self.definition(class).byval_type as usize];
        let wanted = GenericInst {
            count: arguments.len() as u32,
            types: arguments.as_ptr(),
        };
        let found = self.generic_insts.iter().copied();
        let inst = found
            .into_iter()
            .find(|&i| unsafe { same_inst(i, &wanted) });
        let inst = inst.unwrap_or_else(|| {
            let inst = Box::leak(Box::new(GenericInst {
                count: wanted.count,
                types: leak(arguments),
            }));
            self.generic_insts.push(inst);
            inst
        });
        let is_wanted = |&c: &*const GenericClass| unsafe {
            let c = &*c;
            !c.ty.is_null()
                && c.method_inst.is_null()
                && (*c.ty).data.class_index == class
                && same_inst(c.class_inst, inst)
        };
        let found = self.generic_classes.iter().copied().find(is_wanted);
        let generic_class = found.unwrap_or_else(|| {
            let generic = Box::leak(Box::new(GenericClass {
                ty: definition,
                class_inst: inst,
                method_inst: null(),
                cached_class: std::ptr::null_mut(),
            }));
            self.generic_classes.push(generic);
            generic
        });
        let is_value = unsafe { (*definition).kind() } == kind::VALUETYPE;
        let data = TypeData { generic_class };
        self.add_type(Il2CppType::new(data, kind::GENERICINST, is_value))
    }

    /// `ty` with type arguments in place of the parameters of its class.
    fn inflate(
        &mut self,
        ty: *const Il2CppType,
        arguments: &[*const Il2CppType],
    ) -> *const Il2CppType {
        let original = unsafe { &*ty };
        unsafe {
            match original.kind() {
                kind::VAR => {
                    let parameter = original.data.generic_parameter_index as usize;
                    arguments[self.metadata.generic_parameters[parameter].num as usize]
                }
                kind::SZARRAY | kind::PTR => {
                    let element = self.inflate(original.data.ty, arguments);
                    if element == original.data.ty {
                        return ty;
                    }
                    let data = TypeData { ty: element };
                    let index = self.add_type(Il2CppType::new(data, original.kind(), false));
                    self.types[index as usize]
                }
                kind::GENERICINST => {
                    let generic = &*original.data.generic_class;
                    let old = (*generic.class_inst).types();
                    let new: Vec<_> = old.iter().map(|&t| self.inflate(t, arguments)).collect();
                    if new == old {
                        return ty;
                    }
                    let index = self.instance((*generic.ty).data.class_index, new);
                    self.types[index as usize]
                }
                _ => ty,
            }
        }
    }

    /// The interfaces and all that those extend, as C# compilers list them.
    fn with_inherited(&mut self, interfaces: &[i32]) -> Result<Vec<i32>> {
        let mut all: Vec<i32> = Vec::new();
        for &interface in interfaces {
            let class = self.class_of(interface)?;
            let ty = *self.definition(class);
            if ty.flags & attrs::TYPE_INTERFACE == 0 {
                return Err(format!("{} is no interface", self.name(class)));
            }
            let arguments = match self.ty(interface) {
                t if t.kind() == kind::GENERICINST => unsafe {
                    (*(*t.data.generic_class).class_inst).types().to_vec()
                },
                _ => Vec::new(),
            };
            let mut family = vec![interface];
            for i in 0..ty.interfaces_count as usize {
                let TypeIndex(inherited) =
                    self.metadata.interfaces[ty.interfaces_start as usize + i];
                let old = self.types[inherited as usize];
                let new = self.inflate(old, &arguments);
                family.push(if new == old {
                    inherited
                } else {
                    self.add_type(unsafe { *new })
                });
            }
            for ty in family {
                if !all.iter().any(|&other| self.same(other, ty)) {
                    all.push(ty);
                }
            }
        }
        Ok(all)
    }

    pub fn same(&self, a: i32, b: i32) -> bool {
        unsafe { raw::same_type(self.types[a as usize], self.types[b as usize]) }
    }

    // Adding an assembly and its types

    /// Returns the module, which the other functions want.
    pub fn add_assembly(&mut self, name: &str) -> Result<usize> {
        let file = format!("{name}.dll");
        let metadata = &mut self.metadata;
        if metadata
            .images
            .iter()
            .any(|i| metadata.string(i.name) == file)
        {
            return Err(format!("there already is an assembly {name}"));
        }
        let image = metadata.images.len() as i32;
        let assembly = metadata.assemblies.len() as i32;
        let empty = metadata.add_string("");
        let assembly_name = metadata.add_string(name);
        metadata.assemblies.push(Assembly {
            image,
            token: 0x2000_0001,
            module_token: 1,
            referenced_start: -1,
            referenced_count: 0,
            name: assembly_name,
            culture: empty,
            public_key: empty,
            hash_algorithm: 0,
            hash_length: 0,
            flags: 0,
            major: 0,
            minor: 0,
            build: 0,
            revision: 0,
            public_key_token: [0; 8],
        });
        let image_name = metadata.add_string(&file);
        metadata.images.push(Image {
            name: image_name,
            assembly,
            type_start: metadata.type_definitions.len() as i32,
            type_count: 0,
            exported_start: -1,
            exported_count: 0,
            entry_point: -1,
            token: 1,
            attribute_start: -1,
            attribute_count: 0,
        });
        self.modules.push(Module {
            name: CString::new(file).map_err(|_| "a name has a NUL in it")?,
            image,
            rows: Rows::default(),
            methods: Vec::new(),
            invokers: Vec::new(),
            thunks: Vec::new(),
        });
        Ok(self.modules.len() - 1)
    }

    /// Give a type its index, so that others can refer to it.
    /// [`define`](Self::define) has to follow, in the same order.
    pub fn declare(
        &mut self,
        module: usize,
        namespace: &str,
        name: &str,
        value_type: bool,
        flags: u32,
    ) -> Result<i32> {
        let key = (namespace.to_owned(), name.to_owned());
        if self.names.contains_key(&key) {
            return Err(format!("there already is a type {namespace}.{name}"));
        }
        let index = self.metadata.type_definitions.len() as i32;
        self.names.insert(key, index);
        let kind = if value_type {
            kind::VALUETYPE
        } else {
            kind::CLASS
        };
        let byval_type = self.add_type(Il2CppType::of_class(index, kind));
        let module = &mut self.modules[module];
        self.metadata.images[module.image as usize].type_count += 1;
        let ty = TypeDefinition {
            name: self.metadata.add_string(name),
            namespace: self.metadata.add_string(namespace),
            byval_type,
            declaring_type: -1,
            parent: -1,
            generic_container: -1,
            flags,
            field_start: -1,
            method_start: -1,
            event_start: -1,
            property_start: -1,
            nested_start: -1,
            interfaces_start: -1,
            vtable_start: -1,
            interface_offsets_start: -1,
            method_count: 0,
            property_count: 0,
            field_count: 0,
            event_count: 0,
            nested_count: 0,
            vtable_count: 0,
            interfaces_count: 0,
            interface_offsets_count: 0,
            bitfield: if value_type { IS_VALUE_TYPE } else { 0 },
            token: next(&mut module.rows.types, 0x02),
        };
        self.metadata.type_definitions.push(ty);
        Ok(index)
    }

    /// Set what a type inherits. `parent` is -1 for an interface.
    ///
    /// The members of a type have to follow before the next type is defined:
    /// il2cpp wants those of a type, vtable slots too, next to each other.
    pub fn define(&mut self, class: i32, parent: i32, interfaces: &[i32]) -> Result<()> {
        let parent_type = match parent {
            -1 => None,
            _ if self.ty(parent).kind() == kind::GENERICINST => {
                return Err("a generic parent is not supported".into());
            }
            _ => Some(*self.definition(self.class_of(parent)?)),
        };
        let own = self.with_inherited(interfaces)?;
        let metadata = &mut self.metadata;

        /// Append a copy of a part of the same table.
        fn inherit<T: Clone>(table: &mut Vec<T>, start: i32, count: u16) -> (i32, u16) {
            let new_start = table.len() as i32;
            let start = start.max(0) as usize;
            table.extend_from_within(start..start + count as usize);
            (new_start, count)
        }
        let (interfaces_start, mut interfaces_count) = match &parent_type {
            Some(p) => inherit(
                &mut metadata.interfaces,
                p.interfaces_start,
                p.interfaces_count,
            ),
            None => (metadata.interfaces.len() as i32, 0),
        };
        let (offsets_start, mut offsets_count) = match &parent_type {
            Some(p) => inherit(
                &mut metadata.interface_offsets,
                p.interface_offsets_start,
                p.interface_offsets_count,
            ),
            None => (metadata.interface_offsets.len() as i32, 0),
        };
        let (vtable_start, mut vtable_count) = match &parent_type {
            Some(p) => inherit(&mut metadata.vtable_methods, p.vtable_start, p.vtable_count),
            None => (metadata.vtable_methods.len() as i32, 0),
        };

        let is_interface = self.definition(class).flags & attrs::TYPE_INTERFACE != 0;
        for interface in own {
            let listed = (0..interfaces_count).any(|i| {
                let index = interfaces_start as usize + i as usize;
                self.same(self.metadata.interfaces[index].0, interface)
            });
            if !listed {
                self.metadata.interfaces.push(TypeIndex(interface));
                interfaces_count += 1;
            }
            // The parent may implement it already. il2cpp uses the first
            // slots it finds, so those are the ones to override. An interface
            // has no slots for others.
            let implemented = (0..offsets_count).any(|i| {
                let index = offsets_start as usize + i as usize;
                self.same(self.metadata.interface_offsets[index].interface, interface)
            });
            if implemented || is_interface {
                continue;
            }
            self.metadata.interface_offsets.push(InterfaceOffset {
                interface,
                offset: vtable_count as i32,
            });
            offsets_count += 1;
            // 0 is no method: il2cpp throws when it is called
            let methods = self.definition(self.class_of(interface)?).method_count;
            let slots = self.metadata.vtable_methods.len() + methods as usize;
            self.metadata.vtable_methods.resize(slots, 0);
            vtable_count += methods;
        }

        let ty = &mut self.metadata.type_definitions[class as usize];
        ty.parent = parent;
        ty.interfaces_start = interfaces_start;
        ty.interfaces_count = interfaces_count;
        ty.interface_offsets_start = offsets_start;
        ty.interface_offsets_count = offsets_count;
        ty.vtable_start = vtable_start;
        ty.vtable_count = vtable_count;
        Ok(())
    }

    pub fn add_field(&mut self, module: usize, class: i32, name: &str, ty: i32) -> i32 {
        let index = self.metadata.fields.len() as i32;
        let field = Field {
            name: self.metadata.add_string(name),
            ty,
            token: next(&mut self.modules[module].rows.fields, 0x04),
        };
        self.metadata.fields.push(field);
        let ty = &mut self.metadata.type_definitions[class as usize];
        if ty.field_count == 0 {
            ty.field_start = index;
        }
        ty.field_count += 1;
        index
    }

    pub fn add_method(&mut self, module: usize, class: i32, new: &NewMethod) -> i32 {
        let index = self.metadata.methods.len() as i32;
        let module = &mut self.modules[module];
        let parameter_start = self.metadata.parameters.len() as i32;
        for &(name, ty) in new.parameters {
            let parameter = Parameter {
                name: self.metadata.add_string(name),
                token: next(&mut module.rows.parameters, 0x08),
                ty,
            };
            self.metadata.parameters.push(parameter);
        }
        let token = next(&mut module.rows.methods, 0x06);
        let method = Method {
            name: self.metadata.add_string(new.name),
            declaring_type: class,
            return_type: new.return_type,
            return_token: 0,
            parameter_start,
            generic_container: -1,
            token,
            flags: new.flags,
            iflags: new.iflags,
            slot: NO_SLOT,
            parameter_count: new.parameters.len() as u16,
        };
        self.metadata.methods.push(method);

        // il2cpp finds the code by the row of the token
        module.methods.push(new.code.map_or(null(), |c| c.pointer));
        module.invokers.push(match new.code {
            Some(code) => {
                let known = self.invokers.iter().rposition(|&i| i == code.invoker);
                known.unwrap_or_else(|| {
                    self.invokers.push(code.invoker);
                    self.invokers.len() - 1
                }) as i32
            }
            None => -1,
        });
        if let Some(pointer) = new.code.and_then(|c| c.unboxing) {
            module.thunks.push(AdjustorThunk { token, pointer });
        }

        let ty = &mut self.metadata.type_definitions[class as usize];
        if ty.method_count == 0 {
            ty.method_start = index;
        }
        ty.method_count += 1;
        if new.name == ".cctor" {
            ty.bitfield |= HAS_STATIC_CONSTRUCTOR;
        }
        index
    }

    /// `get` and `set` are methods of the same type, or -1.
    pub fn add_property(
        &mut self,
        module: usize,
        class: i32,
        name: &str,
        [get, set]: [i32; 2],
        attrs: u32,
    ) -> i32 {
        let index = self.metadata.properties.len() as i32;
        let start = self.definition(class).method_start;
        let position = |method: i32| if method == -1 { -1 } else { method - start };
        let property = Property {
            name: self.metadata.add_string(name),
            get: position(get),
            set: position(set),
            attrs,
            token: next(&mut self.modules[module].rows.properties, 0x17),
        };
        self.metadata.properties.push(property);
        let ty = &mut self.metadata.type_definitions[class as usize];
        if ty.property_count == 0 {
            ty.property_start = index;
        }
        ty.property_count += 1;
        index
    }

    /// A slot of its own for a virtual method.
    pub fn add_slot(&mut self, method: i32) {
        let class = self.metadata.methods[method as usize].declaring_type;
        let ty = &mut self.metadata.type_definitions[class as usize];
        let slot = if ty.flags & attrs::TYPE_INTERFACE != 0 {
            // The slots are in the types that implement it
            (method - ty.method_start) as u16
        } else {
            self.metadata.vtable_methods.push(encode_method(method));
            ty.vtable_count += 1;
            ty.vtable_count - 1
        };
        self.metadata.methods[method as usize].slot = slot;
    }

    /// Put a method into the slot of one that its type inherits.
    pub fn set_override(&mut self, method: i32, overridden: i32) -> Result<()> {
        let class = self.metadata.methods[method as usize].declaring_type;
        let ty = *self.definition(class);
        let target = self.metadata.methods[overridden as usize];
        if target.slot == NO_SLOT {
            return Err("the method to override is not virtual".into());
        }
        let start = ty.interface_offsets_start as usize;
        let offsets =
            &self.metadata.interface_offsets[start..][..ty.interface_offsets_count as usize];
        let of_interface = offsets
            .iter()
            .find(|o| self.class_of(o.interface) == Ok(target.declaring_type));
        let slot = match of_interface {
            Some(o) => o.offset as u16 + target.slot,
            None if self.inherits(class, target.declaring_type) => target.slot,
            None => {
                return Err(format!(
                    "it neither inherits nor implements {}",
                    self.name(target.declaring_type)
                ));
            }
        };
        let entry = ty.vtable_start as usize + slot as usize;
        self.metadata.vtable_methods[entry] = encode_method(method);
        self.metadata.methods[method as usize].slot = slot;
        if self.name(target.declaring_type) == "System.Object"
            && self.metadata.string(target.name) == "Finalize"
        {
            self.metadata.type_definitions[class as usize].bitfield |= HAS_FINALIZER;
        }
        Ok(())
    }

    /// The parent's class, if there is one.
    pub fn parent(&self, class: i32) -> Option<i32> {
        let parent = self.definition(class).parent;
        (parent != -1).then(|| self.class_of(parent).ok())?
    }

    fn inherits(&self, class: i32, ancestor: i32) -> bool {
        std::iter::successors(Some(class), |&c| self.parent(c)).any(|c| c == ancestor)
    }

    /// Each type has its own bit for whether il2cpp finalizes it. Call it when
    /// the parent is complete.
    pub fn inherit_finalizer(&mut self, class: i32) {
        if let Some(parent) = self.parent(class) {
            let inherited = self.definition(parent).bitfield & HAS_FINALIZER;
            self.metadata.type_definitions[class as usize].bitfield |= inherited;
        }
    }

    /// Encoded attributes and the token they are on, for all of an assembly.
    pub fn set_attributes(&mut self, module: usize, mut attributes: Vec<(u32, Vec<u8>)>) {
        if attributes.is_empty() {
            return;
        }
        // il2cpp searches by token, and one's data ends where the next starts
        attributes.sort_by_key(|&(token, _)| token);
        let metadata = &mut self.metadata;
        let image = &mut metadata.images[self.modules[module].image as usize];
        image.attribute_start = metadata.attribute_ranges.len() as i32;
        image.attribute_count = attributes.len() as u32;
        for (token, data) in attributes {
            let start = metadata.attribute_data.data.len() as u32;
            metadata
                .attribute_ranges
                .push(AttributeRange { token, start });
            metadata.attribute_data.data.extend(data);
        }
        let start = metadata.attribute_data.data.len() as u32;
        metadata
            .attribute_ranges
            .push(AttributeRange { token: 0, start });
    }

    /// Write the file, and make il2cpp's tables refer to everything added.
    ///
    /// # Safety
    /// Both are il2cpp's own and writable, and il2cpp has not read them yet.
    pub unsafe fn finish(
        self,
        registration: *mut MetadataRegistration,
        code: *mut CodeRegistration,
    ) -> Result<*const u8> {
        let (sizes, offsets) = crate::layout::tables(&self, &self.base)?;
        let file = self.metadata.write(self.types.len());
        // Aligned for the records that il2cpp reads through pointers
        let mut words = vec![0u64; file.len().div_ceil(8)];
        for (word, bytes) in words.iter_mut().zip(file.chunks(8)) {
            let mut padded = [0; 8];
            padded[..bytes.len()].copy_from_slice(bytes);
            *word = u64::from_le_bytes(padded);
        }

        let mut modules = self.base_modules;
        for module in self.modules {
            modules.push(Box::leak(Box::new(CodeGenModule {
                name: module.name.into_raw(),
                method_count: module.methods.len() as u32,
                methods: leak(module.methods),
                thunk_count: module.thunks.len() as u32,
                thunks: leak(module.thunks),
                invoker_indices: leak(module.invokers),
                reverse_wrapper_count: 0,
                reverse_wrappers: null(),
                rgctx_range_count: 0,
                rgctx_ranges: null(),
                rgctx_count: 0,
                rgctxs: null(),
                debugger_metadata: null(),
                initializer: null(),
                static_constructor_types: null(),
                metadata_registration: null(),
                code_registration: null(),
            })));
        }
        unsafe {
            let r = &mut *registration;
            r.type_count = self.types.len() as i32;
            r.types = leak(self.types);
            r.generic_class_count = self.generic_classes.len() as i32;
            r.generic_classes = leak(self.generic_classes);
            r.generic_inst_count = self.generic_insts.len() as i32;
            r.generic_insts = leak(self.generic_insts);
            r.size_count = sizes.len() as i32;
            r.sizes = leak(sizes);
            r.field_offset_count = offsets.len() as i32;
            r.field_offsets = leak(offsets);
            let c = &mut *code;
            c.invoker_count = self.invokers.len() as u32;
            c.invokers = leak(self.invokers);
            c.module_count = modules.len() as u32;
            c.modules = leak(modules);
        }
        Ok(leak(words).cast())
    }
}
