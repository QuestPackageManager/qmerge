//! `global-metadata.dat`, version 39, as tables that can grow.
//!
//! Some indices take 1, 2 or 4 bytes, depending on how many elements the table
//! they point into has. Adding one type can change that for the whole file, so
//! it is read into tables and written again (il2cpp's
//! `vm/MetadataDeserialization.cpp`).

use crate::Result;

const SANITY: u32 = 0xFAB1_1BAF;
pub const VERSION: i32 = 39;
const HEADER_SIZE: usize = 8 + SECTIONS * 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexSizes {
    ty: usize,
    class: usize,
    container: usize,
    parameter: usize,
}

/// il2cpp's `GetIndexSize`
fn index_size(count: usize) -> usize {
    match count {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 4,
    }
}

struct Reader<'a> {
    sizes: IndexSizes,
    data: &'a [u8],
}

impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.data.split_first_chunk::<N>()?;
        self.data = rest;
        Some(*head)
    }

    /// All ones is -1, whatever the size
    fn index(&mut self, size: usize) -> Option<i32> {
        let (head, rest) = self.data.split_at_checked(size)?;
        self.data = rest;
        let mut raw = [0; 4];
        raw[..size].copy_from_slice(head);
        let raw = u32::from_le_bytes(raw);
        let invalid = u32::MAX >> (32 - size * 8);
        Some(if raw == invalid { -1 } else { raw as i32 })
    }
}

struct Writer {
    sizes: IndexSizes,
    data: Vec<u8>,
}

impl Writer {
    fn index(&mut self, value: i32, size: usize) {
        self.data.extend_from_slice(&value.to_le_bytes()[..size]);
    }
}

trait Record: Sized {
    fn read(reader: &mut Reader) -> Option<Self>;
    fn write(&self, writer: &mut Writer);
}

macro_rules! raw_record {
    ($($ty:ty),*) => {$(
        impl Record for $ty {
            fn read(reader: &mut Reader) -> Option<Self> {
                reader.bytes().map(Self::from_le_bytes)
            }
            fn write(&self, writer: &mut Writer) {
                writer.data.extend_from_slice(&self.to_le_bytes());
            }
        }
    )*};
}
raw_record!(u8, u16, i16, u32, i32);

impl<const N: usize> Record for [u8; N] {
    fn read(reader: &mut Reader) -> Option<Self> {
        reader.bytes()
    }
    fn write(&self, writer: &mut Writer) {
        writer.data.extend_from_slice(self);
    }
}

/// An element of a table of nothing but type indices
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeIndex(pub i32);

impl Record for TypeIndex {
    fn read(reader: &mut Reader) -> Option<Self> {
        reader.index(reader.sizes.ty).map(Self)
    }
    fn write(&self, writer: &mut Writer) {
        writer.index(self.0, writer.sizes.ty);
    }
}

macro_rules! field_type {
    ([$size:ident]) => {
        i32
    };
    ($ty:tt) => {
        $ty
    };
}
macro_rules! read_field {
    ($reader:ident, [$size:ident]) => {
        $reader.index($reader.sizes.$size)?
    };
    ($reader:ident, $ty:tt) => {
        Record::read($reader)?
    };
}
macro_rules! write_field {
    ($writer:ident, $value:expr, [$size:ident]) => {
        $writer.index($value, $writer.sizes.$size)
    };
    ($writer:ident, $value:expr, $ty:tt) => {
        Record::write(&$value, $writer)
    };
}

/// Fields in file order. `[x]` is an index whose size depends on the table `x`.
macro_rules! records {
    ($($(#[$doc:meta])* $name:ident { $($field:ident: $ty:tt),* $(,)? })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name {
            $(pub $field: field_type!($ty),)*
        }
        impl Record for $name {
            fn read(reader: &mut Reader) -> Option<Self> {
                Some(Self { $($field: read_field!(reader, $ty),)* })
            }
            fn write(&self, writer: &mut Writer) {
                $(write_field!(writer, self.$field, $ty);)*
            }
        }
    )*};
}

type Bytes8 = [u8; 8];

records! {
    Event { name: i32, ty: [ty], add: i32, remove: i32, raise: i32, token: u32 }
    /// `get` and `set` are positions among the methods of the type
    Property { name: i32, get: i32, set: i32, attrs: u32, token: u32 }
    Method {
        name: i32, declaring_type: [class], return_type: [ty],
        return_token: u32, parameter_start: [parameter],
        generic_container: [container], token: u32, flags: u16, iflags: u16,
        slot: u16, parameter_count: u16,
    }
    ParameterDefault { parameter: [parameter], ty: [ty], data: i32 }
    FieldDefault { field: i32, ty: [ty], data: i32 }
    FieldMarshaledSize { field: i32, ty: [ty], size: i32 }
    Parameter { name: i32, token: u32, ty: [ty] }
    Field { name: i32, ty: [ty], token: u32 }
    GenericParameter {
        owner: [container], name: i32, constraints_start: i16,
        constraints_count: i16, num: u16, flags: u16,
    }
    GenericContainer { owner: i32, count: i32, is_method: i32, start: i32 }
    InterfaceOffset { interface: [ty], offset: i32 }
    TypeDefinition {
        name: i32, namespace: i32, byval_type: [ty], declaring_type: [ty],
        parent: [ty], generic_container: [container], flags: u32,
        field_start: i32, method_start: i32, event_start: i32,
        property_start: i32, nested_start: i32, interfaces_start: i32,
        vtable_start: i32, interface_offsets_start: i32, method_count: u16,
        property_count: u16, field_count: u16, event_count: u16,
        nested_count: u16, vtable_count: u16, interfaces_count: u16,
        interface_offsets_count: u16, bitfield: u32, token: u32,
    }
    Image {
        name: i32, assembly: i32, type_start: [class], type_count: u32,
        exported_start: [class], exported_count: u32, entry_point: i32,
        token: u32, attribute_start: i32, attribute_count: u32,
    }
    Assembly {
        image: i32, token: u32, module_token: u32, referenced_start: i32,
        referenced_count: i32, name: i32, culture: i32, public_key: i32,
        hash_algorithm: u32, hash_length: i32, flags: u32, major: i32,
        minor: i32, build: i32, revision: i32, public_key_token: Bytes8,
    }
    FieldRef { ty: [ty], field: i32 }
    AttributeRange { token: u32, start: u32 }
    Range { start: i32, length: i32 }
    WindowsTypeName { name: i32, ty: [ty] }
}

/// The section holds bytes, and its count is not their number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    pub data: Vec<u8>,
    count: i32,
}

struct Section {
    offset: i32,
    size: i32,
    count: i32,
}

trait Table: Sized {
    fn read(data: &[u8], count: usize, sizes: IndexSizes) -> Option<Self>;
    fn write(&self, writer: &mut Writer) -> i32;
    fn mark(&self) -> usize;
    fn reset(&mut self, mark: usize);
}

impl<T: Record> Table for Vec<T> {
    fn read(data: &[u8], count: usize, sizes: IndexSizes) -> Option<Self> {
        let mut reader = Reader { sizes, data };
        let table = (0..count)
            .map(|_| T::read(&mut reader))
            .collect::<Option<_>>();
        // il2cpp pads tables to 4 bytes, but never by a whole record
        table.filter(|_| reader.data.is_empty())
    }
    fn write(&self, writer: &mut Writer) -> i32 {
        self.iter().for_each(|record| record.write(writer));
        self.len() as i32
    }
    fn mark(&self) -> usize {
        self.len()
    }
    fn reset(&mut self, mark: usize) {
        self.truncate(mark);
    }
}

impl Table for Blob {
    fn read(data: &[u8], count: usize, _: IndexSizes) -> Option<Self> {
        Some(Self {
            data: data.to_vec(),
            count: count as i32,
        })
    }
    fn write(&self, writer: &mut Writer) -> i32 {
        writer.data.extend_from_slice(&self.data);
        self.count
    }
    fn mark(&self) -> usize {
        self.data.len()
    }
    fn reset(&mut self, mark: usize) {
        self.data.truncate(mark);
    }
}

macro_rules! metadata {
    ($($name:ident: $ty:ty,)*) => {
        const SECTIONS: usize = [$(stringify!($name)),*].len();

        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct Metadata {
            $(pub $name: $ty,)*
        }

        impl Metadata {
            fn read_tables(
                mut section: impl FnMut(&str) -> Result<(Vec<u8>, usize)>,
                sizes: IndexSizes,
            ) -> Result<Self> {
                Ok(Self {$(
                    $name: {
                        let name = stringify!($name);
                        let (data, count) = section(name)?;
                        Table::read(&data, count, sizes).ok_or_else(|| format!(
                            "metadata: {} bytes are not {count} {name}", data.len()
                        ))?
                    },
                )*})
            }

            fn write_tables(&self, writer: &mut Writer) -> Vec<Section> {
                let mut sections = Vec::with_capacity(SECTIONS);
                $(
                    // il2cpp reads some of them through plain pointers
                    writer.data.resize(writer.data.len().next_multiple_of(4), 0);
                    let offset = writer.data.len();
                    let count = self.$name.write(writer);
                    sections.push(Section {
                        offset: offset as i32,
                        size: (writer.data.len() - offset) as i32,
                        count,
                    });
                )*
                sections
            }

            /// The lengths of all tables, to undo everything added after it.
            pub fn mark(&self) -> Vec<usize> {
                vec![$(Table::mark(&self.$name)),*]
            }

            pub fn reset(&mut self, mark: &[usize]) {
                let mut mark = mark.iter();
                $(Table::reset(&mut self.$name, *mark.next().unwrap());)*
            }
        }
    };
}

// In file order
metadata! {
    string_literals: Vec<i32>,
    string_literal_data: Blob,
    strings: Blob,
    events: Vec<Event>,
    properties: Vec<Property>,
    methods: Vec<Method>,
    parameter_defaults: Vec<ParameterDefault>,
    field_defaults: Vec<FieldDefault>,
    default_data: Blob,
    field_marshaled_sizes: Vec<FieldMarshaledSize>,
    parameters: Vec<Parameter>,
    fields: Vec<Field>,
    generic_parameters: Vec<GenericParameter>,
    generic_constraints: Vec<TypeIndex>,
    generic_containers: Vec<GenericContainer>,
    nested_types: Vec<i32>,
    interfaces: Vec<TypeIndex>,
    vtable_methods: Vec<u32>,
    interface_offsets: Vec<InterfaceOffset>,
    type_definitions: Vec<TypeDefinition>,
    images: Vec<Image>,
    assemblies: Vec<Assembly>,
    field_refs: Vec<FieldRef>,
    referenced_assemblies: Vec<i32>,
    attribute_data: Blob,
    attribute_ranges: Vec<AttributeRange>,
    indirect_call_types: Vec<TypeIndex>,
    indirect_call_ranges: Vec<Range>,
    windows_type_names: Vec<WindowsTypeName>,
    windows_strings: Blob,
    exported_types: Vec<i32>,
}

/// Where a file's sections are.
pub struct Header([Section; SECTIONS]);

impl Header {
    /// # Safety
    /// `file` points to at least a header.
    pub unsafe fn read(file: *const u8) -> Result<Self> {
        let word = |i: usize| unsafe { file.cast::<i32>().add(i).read_unaligned() };
        if word(0) as u32 != SANITY {
            return Err("this is no global-metadata.dat".into());
        }
        if word(1) != VERSION {
            return Err(format!(
                "the game has metadata version {}, but only {VERSION} is supported",
                word(1)
            ));
        }
        Ok(Self(std::array::from_fn(|i| Section {
            offset: word(2 + i * 3),
            size: word(3 + i * 3),
            count: word(4 + i * 3),
        })))
    }

    fn count(&self, name: &str) -> usize {
        self.0[Metadata::position(name)].count as usize
    }

    pub fn type_definitions(&self) -> usize {
        self.count("type_definitions")
    }

    pub fn images(&self) -> usize {
        self.count("images")
    }
}

impl Metadata {
    fn position(name: &str) -> usize {
        const NAMES: [&str; 4] = [
            "parameters",
            "generic_containers",
            "type_definitions",
            "images",
        ];
        const POSITIONS: [usize; 4] = [10, 14, 19, 20];
        POSITIONS[NAMES.iter().position(|n| *n == name).unwrap()]
    }

    /// `types`: the size of the game's table of `Il2CppType`s.
    ///
    /// # Safety
    /// `file` points to the whole file that `header` is of.
    pub unsafe fn read(file: *const u8, header: &Header, types: usize) -> Result<Self> {
        let sizes = IndexSizes {
            ty: index_size(types),
            class: index_size(header.type_definitions()),
            container: index_size(header.count("generic_containers")),
            parameter: index_size(header.count("parameters")),
        };
        let mut sections = header.0.iter();
        Self::read_tables(
            |name| {
                let s = sections.next().unwrap();
                if s.offset < HEADER_SIZE as i32 || s.size < 0 || s.count < 0 {
                    return Err(format!("metadata: bad section {name}"));
                }
                let start = unsafe { file.add(s.offset as usize) };
                let data = unsafe { std::slice::from_raw_parts(start, s.size as usize) };
                Ok((data.to_vec(), s.count as usize))
            },
            sizes,
        )
    }

    /// The file, with `types` as in [`read`](Self::read) but including those
    /// that were added.
    pub fn write(&self, types: usize) -> Vec<u8> {
        let mut writer = Writer {
            sizes: IndexSizes {
                ty: index_size(types),
                class: index_size(self.type_definitions.len()),
                container: index_size(self.generic_containers.len()),
                parameter: index_size(self.parameters.len()),
            },
            data: vec![0; HEADER_SIZE],
        };
        let sections = self.write_tables(&mut writer);
        let mut words = vec![SANITY as i32, VERSION];
        for s in &sections {
            words.extend([s.offset, s.size, s.count]);
        }
        for (bytes, word) in writer.data.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *bytes = word.to_le_bytes();
        }
        writer.data
    }

    pub fn string(&self, index: i32) -> &str {
        let tail = &self.strings.data[index as usize..];
        let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
        std::str::from_utf8(&tail[..end]).unwrap_or("<invalid UTF-8>")
    }

    /// il2cpp ends strings at the first NUL, so the callers reject those.
    pub fn add_string(&mut self, text: &str) -> i32 {
        let index = self.strings.data.len() as i32;
        self.strings.data.extend_from_slice(text.as_bytes());
        self.strings.data.push(0);
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_grow_with_their_table() {
        assert_eq!([255, 256, 65535, 65536].map(index_size), [1, 2, 2, 4]);
    }

    #[test]
    fn minus_one_survives_every_size() {
        for size in [1, 2, 4] {
            let sizes = IndexSizes {
                ty: size,
                class: size,
                container: size,
                parameter: size,
            };
            let mut writer = Writer {
                sizes,
                data: vec![],
            };
            for value in [-1, 0, 100] {
                TypeIndex(value).write(&mut writer);
            }
            let table = Vec::<TypeIndex>::read(&writer.data, 3, sizes).unwrap();
            assert_eq!(table, [-1, 0, 100].map(TypeIndex));
        }
    }

    #[test]
    fn section_positions_are_those_of_the_header() {
        // Unity's header: strings is 3rd, typeDefinitions 20th, images 21st
        assert_eq!(SECTIONS, 31);
        assert_eq!(HEADER_SIZE, 380);
    }
}
