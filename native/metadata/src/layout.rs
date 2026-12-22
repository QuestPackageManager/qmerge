//! Sizes and field offsets of the added types.
//!
//! The fields follow the parent's whole instance, tail padding included, in the
//! order they are declared, aligned as in C. That is what C++ and Rust compilers
//! make of a struct whose first member is the parent.

use crate::Result;
use crate::builder::{Builder, IS_ENUM, IS_VALUE_TYPE};
use crate::raw::{attrs, *};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Storage {
    pub size: u32,
    pub align: u32,
}

const POINTER: Storage = Storage { size: 8, align: 8 };

struct Layouts<'a> {
    builder: &'a Builder,
    sizes: Vec<*const TypeSizes>,
}

type Tables = (Vec<*const TypeSizes>, Vec<*const i32>);

/// il2cpp's tables of sizes and offsets, with those of the added types.
pub fn tables(builder: &Builder, base: &MetadataRegistration) -> Result<Tables> {
    // Non-empty, or the registration would not have been found
    let mut offsets =
        unsafe { std::slice::from_raw_parts(base.field_offsets, base.field_offset_count as usize) }
            .to_vec();
    let sizes = unsafe { std::slice::from_raw_parts(base.sizes, base.size_count as usize) };
    let mut layouts = Layouts {
        builder,
        sizes: sizes.to_vec(),
    };
    let context = |class, e| format!("{}: {e}", builder.name(class));
    // A parent, or a struct in a field, is always added before
    let mut added = Vec::new();
    for class in builder.added_types() {
        let mut own = vec![0; builder.definition(class).field_count as usize];
        let instance = layouts.instance_size(class, &mut own);
        let sizes = Box::new(TypeSizes {
            instance: instance.map_err(|e| context(class, e))?,
            ..Default::default()
        });
        layouts.sizes.push(Box::into_raw(sizes));
        added.push((class, own));
    }
    // A static field may be of any type, also its own
    for (class, mut own) in added {
        let statics = layouts.statics_size(class, &mut own);
        let sizes = TypeSizes {
            statics: statics.map_err(|e| context(class, e))?,
            ..layouts.size(class).unwrap()
        };
        layouts.sizes[class as usize] = Box::leak(Box::new(sizes));
        offsets.push(own.leak().as_ptr());
    }
    Ok((layouts.sizes, offsets))
}

/// The instance size and field offsets that the rules here give one of the
/// game's own types, to compare them with those of Unity.
pub fn recompute(
    builder: &Builder,
    base: &MetadataRegistration,
    class: i32,
) -> Result<(u32, Vec<i32>)> {
    let sizes = unsafe { std::slice::from_raw_parts(base.sizes, base.size_count as usize) };
    let sizes = sizes.to_vec();
    let layouts = Layouts { builder, sizes };
    let mut offsets = vec![0; builder.definition(class).field_count as usize];
    let size = layouts.instance_size(class, &mut offsets)?;
    Ok((size, offsets))
}

impl Layouts<'_> {
    /// Types of the fields of a class, without constants.
    fn fields(&self, class: i32) -> impl Iterator<Item = (usize, &Il2CppType)> {
        let ty = self.builder.definition(class);
        let start = ty.field_start.max(0) as usize;
        let fields = &self.builder.metadata.fields[start..start + ty.field_count as usize];
        let types = fields.iter().map(|field| self.builder.ty(field.ty));
        types
            .enumerate()
            .filter(|(_, ty)| ty.attrs() & attrs::FIELD_LITERAL == 0)
    }

    fn instance_fields(&self, class: i32) -> impl Iterator<Item = &Il2CppType> {
        self.fields(class)
            .map(|(_, ty)| ty)
            .filter(|ty| ty.attrs() & attrs::FIELD_STATIC == 0)
    }

    fn size(&self, class: i32) -> Option<TypeSizes> {
        let size = *self.sizes.get(class as usize)?;
        unsafe { size.as_ref() }.copied()
    }

    /// Place the fields of one kind after `end`. Returns the new end, and the
    /// strictest alignment.
    fn place(
        &self,
        class: i32,
        statics: bool,
        mut end: u32,
        offsets: &mut [i32],
    ) -> Result<Storage> {
        let mut align = 1;
        for (i, field) in self.fields(class) {
            if statics == (field.attrs() & attrs::FIELD_STATIC != 0) {
                let storage = self.storage(field, &HashMap::new())?;
                end = end.next_multiple_of(storage.align);
                offsets[i] = end as i32;
                end += storage.size;
                align = align.max(storage.align);
            }
        }
        Ok(Storage { size: end, align })
    }

    fn statics_size(&self, class: i32, offsets: &mut [i32]) -> Result<u32> {
        Ok(self.place(class, true, 0, offsets)?.size)
    }

    fn instance_size(&self, class: i32, offsets: &mut [i32]) -> Result<u32> {
        let ty = self.builder.definition(class);
        // Unity's enums only have the bit of an enum
        let value_type = ty.bitfield & (IS_VALUE_TYPE | IS_ENUM) != 0;
        let mut start = OBJECT_SIZE;
        if let Some(parent) = self.builder.parent(class) {
            start = self.size(parent).map_or(0, |size| size.instance);
            if start == 0 {
                return Err(format!(
                    "the size of its parent {} is not known",
                    self.builder.name(parent)
                ));
            }
        }
        let mut all = self.place(class, false, start, offsets)?;
        if value_type && all.size == start {
            // As in C++, an empty struct takes a byte
            all.size += 1;
        }
        let align = if value_type { all.align } else { 8 };
        let size = all.size.next_multiple_of(align);
        let extra = self.builder.extra_sizes.get(&class);
        // Children and the GC want pointer alignment
        Ok(extra.map_or(size, |extra| (size + extra).next_multiple_of(8)))
    }

    /// What a value of a type takes in a field. `arguments` are the type
    /// arguments in scope, by the index of their parameter.
    fn storage(&self, ty: &Il2CppType, arguments: &HashMap<i32, Storage>) -> Result<Storage> {
        let primitive = primitive_size(ty.kind());
        if ty.byref() {
            return Ok(POINTER);
        }
        if primitive != 0 {
            return Ok(Storage {
                size: primitive,
                align: primitive,
            });
        }
        match ty.kind() {
            kind::VALUETYPE => {
                let class = unsafe { ty.data.class_index };
                let size = self.size(class).filter(|size| size.instance > OBJECT_SIZE);
                let size = size.ok_or_else(|| {
                    format!("the size of {} is not known", self.builder.name(class))
                })?;
                let mut align = 1;
                for field in self.instance_fields(class) {
                    align = align.max(self.storage(field, arguments)?.align);
                }
                // [StructLayout(Pack = n)]
                let packing = self.builder.definition(class).bitfield >> 6 & 0xf;
                if packing != 0 {
                    align = align.min(1 << (packing - 1));
                }
                // An explicit layout can be less aligned than its fields. A
                // size is always a multiple of the alignment.
                let bytes = size.instance - OBJECT_SIZE;
                align = align.min(1 << bytes.trailing_zeros());
                Ok(Storage { size: bytes, align })
            }
            kind::GENERICINST => unsafe {
                let generic = &*ty.data.generic_class;
                if (*generic.ty).kind() != kind::VALUETYPE {
                    return Ok(POINTER);
                }
                // il2cpp lays each instance out when it is first used, by the
                // same rules as here
                let class = (*generic.ty).data.class_index;
                let container = self.builder.definition(class).generic_container;
                let first = self.builder.metadata.generic_containers[container as usize].start;
                let mut inner = HashMap::new();
                for (parameter, &argument) in (first..).zip((*generic.class_inst).types()) {
                    inner.insert(parameter, self.storage(&*argument, arguments)?);
                }
                let mut all = Storage { size: 0, align: 1 };
                for field in self.instance_fields(class) {
                    let one = self.storage(field, &inner)?;
                    all.size = all.size.next_multiple_of(one.align) + one.size;
                    all.align = all.align.max(one.align);
                }
                all.size = all.size.max(1).next_multiple_of(all.align);
                Ok(all)
            },
            kind::VAR => {
                let parameter = unsafe { ty.data.generic_parameter_index };
                let storage = arguments.get(&parameter).copied();
                storage.ok_or_else(|| "a type parameter outside of its type".into())
            }
            _ => Ok(POINTER),
        }
    }
}
