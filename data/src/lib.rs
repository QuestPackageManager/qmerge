//! Everything that qmerge has to know about a mod's types before the mod is
//! loaded. It is written as JSON.
//!
//! Types, methods and generic instances are entries of tables, and refer to
//! each other by their index. [`MergeModData::parse_type`] and the functions
//! next to it add entries, and reuse the equal ones.
//!
//! The C# pipeline knows the whole metadata of a mod and fills in everything.
//! Other writers need not: what has a default here may be left out, and is for
//! whoever loads the file to work out.

mod tables;

pub use tables::{IS_VALUE_TYPE, kind};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Changes when files of the version before can no longer be read.
pub const VERSION: u32 = 1;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

type ImageDescriptionIdx = usize;
type TypeDescriptionIdx = usize;
type TypeDefDescriptionIdx = usize;
type MethodDescriptionIdx = usize;
type FieldDescriptionIdx = usize;
type StringLiteralIdx = usize;

type GenericInstIdx = usize;
type GenericMethodInstIdx = usize;
type GenericClassInstIdx = usize;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImageDescription {
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TypeDefDescription {
    /// Without one, the type may be in any image
    #[serde(default, skip_serializing_if = "is_default")]
    pub image: Option<ImageDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub decl_type: Option<TypeDefDescriptionIdx>,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub namespace: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum GenericParamOwner {
    Class(TypeDefDescriptionIdx),
    Method(MethodDescriptionIdx),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum TypeDescriptionData {
    /// for VALUETYPE and CLASS
    TypeDefIdx(TypeDefDescriptionIdx),
    /// for PTR and SZARRAY
    TypeIdx(TypeDescriptionIdx),
    // TODO: Arrays
    /// for VAR and MVAR
    GenericParam(GenericContainerOwner, u16),
    /// for GENERICINST
    GenericClass(GenericClassInstIdx),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TypeDescription {
    pub data: TypeDescriptionData,
    #[serde(default, skip_serializing_if = "is_default")]
    pub attrs: u16,
    /// Il2CppTypeEnum. 0 with a `TypeDefIdx`: that of the type, which only the
    /// game may know
    #[serde(default, skip_serializing_if = "is_default")]
    pub ty: u8,
    #[serde(default, skip_serializing_if = "is_default")]
    pub by_ref: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MethodDescription {
    pub defining_type: TypeDefDescriptionIdx,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub params: Vec<TypeDescriptionIdx>,
    pub return_ty: TypeDescriptionIdx,
    #[serde(default, skip_serializing_if = "is_default")]
    pub num_gen_params: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FieldDescription {
    pub defining_type: TypeDescriptionIdx,
    pub idx: u32,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedAssembly {
    // Il2CppAssemblyNameDefinition
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub culture: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub public_key: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub hash_alg: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub hash_len: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub flags: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub major: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub minor: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub build: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub revision: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub public_key_token: [u8; 8],

    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedImage {
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedField {
    pub name: String,
    pub ty: TypeDescriptionIdx,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub default_val: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub custom_attributes: Vec<CustomAttribute>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedParameter {
    #[serde(default, skip_serializing_if = "is_default")]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,
    pub ty: TypeDescriptionIdx,
    #[serde(default, skip_serializing_if = "is_default")]
    pub default_val: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub custom_attributes: Vec<CustomAttribute>,
}

fn no_slot() -> u16 {
    u16::MAX
}

fn is_no_slot(slot: &u16) -> bool {
    *slot == no_slot()
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedMethod {
    pub name: String,
    pub declaring_type: TypeDefDescriptionIdx,
    pub return_ty: TypeDescriptionIdx,
    #[serde(default, skip_serializing_if = "is_default")]
    pub parameters: Vec<AddedParameter>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub generic_container: Option<AddedGenericContainer>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,
    pub flags: u16,
    #[serde(default, skip_serializing_if = "is_default")]
    pub iflags: u16,
    /// 0xFFFF: not virtual, or left to the loader
    #[serde(default = "no_slot", skip_serializing_if = "is_no_slot")]
    pub slot: u16,
    /// What `code_file` exports the method as. Without one it has no body
    #[serde(default, skip_serializing_if = "is_default")]
    pub symbol: Option<String>,
    /// The method whose slot it takes, for a type without a `vtable`
    #[serde(default, skip_serializing_if = "is_default")]
    pub overrides: Option<MethodDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub custom_attributes: Vec<CustomAttribute>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedEvent {
    pub name: String,
    pub ty: TypeDescriptionIdx,
    pub add: MethodDescriptionIdx,
    pub remove: MethodDescriptionIdx,
    pub raise: MethodDescriptionIdx,
    pub token: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedProperty {
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub get: Option<MethodDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub set: Option<MethodDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub attrs: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub custom_attributes: Vec<CustomAttribute>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum EncodedMethodIndex {
    Il2CppClass(TypeDescriptionIdx),
    Il2CppType(TypeDescriptionIdx),
    MethodInfo(MethodDescriptionIdx),
    FieldInfo(FieldDescriptionIdx),
    StringLiteral(StringLiteralIdx),
    MethodRef(GenericMethodInstIdx),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedTypeDefinition {
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub namespace: String,
    pub byval_type: TypeDescriptionIdx,
    pub byref_type: TypeDescriptionIdx,

    // TODO: we should probably only have one of these decl type fields
    #[serde(default, skip_serializing_if = "is_default")]
    pub declaring_type_def: Option<TypeDefDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub declaring_type: Option<TypeDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub parent_type: Option<TypeDescriptionIdx>,
    pub element_type: TypeDescriptionIdx,

    #[serde(default, skip_serializing_if = "is_default")]
    pub generic_container: Option<AddedGenericContainer>,

    pub flags: u32,

    #[serde(default, skip_serializing_if = "is_default")]
    pub fields: Vec<AddedField>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub methods: Vec<AddedMethod>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub events: Vec<AddedEvent>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub properties: Vec<AddedProperty>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub nested_types: Vec<TypeDefDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub interfaces: Vec<TypeDescriptionIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub vtable: Vec<EncodedMethodIndex>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub interface_offsets: Vec<(TypeDescriptionIdx, u32)>,

    #[serde(default, skip_serializing_if = "is_default")]
    pub bitfield: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token: u32,

    /// Bytes at the end of an object that il2cpp does not know of
    #[serde(default, skip_serializing_if = "is_default")]
    pub native_size: u32,
    /// Identifies the build of `code_file` that this describes: what its symbol
    /// `hash_symbol` contains
    #[serde(default, skip_serializing_if = "is_default")]
    pub hash: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub hash_symbol: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub custom_attributes: Vec<CustomAttribute>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedMetadataUsagePair {
    pub source: EncodedMethodIndex,
    pub dest: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum GenericContainerOwner {
    Class(TypeDefDescriptionIdx),
    Method(MethodDescriptionIdx),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedGenericParameter {
    pub name: String,
    pub constraints: Vec<TypeDescriptionIdx>,
    pub flags: u16,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddedGenericContainer {
    pub owner: GenericContainerOwner,
    pub parameters: Vec<AddedGenericParameter>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenericInst {
    pub types: Vec<TypeDescriptionIdx>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenericContext {
    #[serde(default, skip_serializing_if = "is_default")]
    pub class: Option<GenericInstIdx>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub method: Option<GenericInstIdx>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenericMethodInst {
    pub method: MethodDescriptionIdx,
    pub context: GenericContext,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenericMethodFunctions {
    pub generic_method: GenericMethodInstIdx,

    pub method_idx: usize,
    pub invoker_idx: usize,
    pub adjustor_thunk_idx: Option<usize>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenericClassInst {
    pub class: Option<TypeDefDescriptionIdx>,
    pub context: GenericContext,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CustomAttributeTypeRange {
    pub token: u32,
    pub types: Vec<TypeDescriptionIdx>,
}

/// An attribute with its values, as metadata since v29 stores them. Older
/// metadata has a [`CustomAttributeTypeRange`] and a function in the library.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CustomAttribute {
    pub ty: TypeDescriptionIdx,
    /// Of the constructor, which is found by them
    #[serde(default, skip_serializing_if = "is_default")]
    pub arguments: Vec<AttributeValue>,
    /// Fields and properties to set
    #[serde(default, skip_serializing_if = "is_default")]
    pub named: BTreeMap<String, AttributeValue>,
}

/// The first five are written as the JSON values that they are.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum AttributeValue {
    Null,
    Bool(bool),
    /// Also a member of an enum
    Number(serde_json::Number),
    String(String),
    Array(Vec<AttributeValue>),
    /// `typeof(..)`
    TypeOf {
        type_of: TypeDescriptionIdx,
    },
    /// A value whose type cannot be told from the parameter
    Typed {
        ty: TypeDescriptionIdx,
        value: Box<AttributeValue>,
    },
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CodeTableSizes {
    pub generic_adjustor_thunks: usize,
    pub generic_method_pointers: usize,
    pub invoker_pointers: usize,
    pub metadata_usages: usize,
    pub attribute_generators: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MergeModData {
    /// [`VERSION`]. The key also tells these files from other JSON
    pub merge_data_version: u32,
    /// File name of the library with the `symbol`s, such as `libmymod.so`
    #[serde(default, skip_serializing_if = "is_default")]
    pub code_file: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub code_table_sizes: CodeTableSizes,

    // Linkage information
    #[serde(default, skip_serializing_if = "is_default")]
    pub image_descriptions: Vec<ImageDescription>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub type_def_descriptions: Vec<TypeDefDescription>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub type_descriptions: Vec<TypeDescription>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub method_descriptions: Vec<MethodDescription>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub field_descriptions: Vec<FieldDescription>,

    // Load ordering
    #[serde(default, skip_serializing_if = "is_default")]
    pub dependencies: Vec<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub load_before: Vec<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub load_after: Vec<String>,

    // Added types
    pub added_assembly: AddedAssembly,
    pub added_image: AddedImage,
    pub added_type_defintions: Vec<AddedTypeDefinition>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub added_usage_lists: Vec<Vec<AddedMetadataUsagePair>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub added_string_literals: Vec<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub added_ca_ranges: Vec<CustomAttributeTypeRange>,

    // Generics
    #[serde(default, skip_serializing_if = "is_default")]
    pub generic_instances: Vec<GenericInst>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub generic_method_insts: Vec<GenericMethodInst>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub generic_method_funcs: Vec<GenericMethodFunctions>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub generic_class_insts: Vec<GenericClassInst>,
}

impl MergeModData {
    pub fn serialize(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec(self)
    }

    pub fn deserialize(data: &[u8]) -> serde_json::Result<MergeModData> {
        let data: MergeModData = serde_json::from_slice(data)?;
        match data.merge_data_version {
            VERSION => Ok(data),
            other => Err(serde::de::Error::custom(format!(
                "merge_data_version is {}, but this is for {}",
                other, VERSION
            ))),
        }
    }
}
