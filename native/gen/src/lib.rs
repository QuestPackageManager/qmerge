//! Each `merge_type!` leaves the mod data of its type in the library's section
//! `.qmerge`, as a line of JSON. This joins them, one for each assembly.

use merge_data::{
    AddedMethod, AddedTypeDefinition, AttributeValue, CustomAttribute, IS_VALUE_TYPE, MergeModData,
    MethodDescription, TypeDescriptionData,
};
use object::{Object, ObjectSection};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};

pub type Result<T, E = String> = std::result::Result<T, E>;

const VERSION: u32 = 2;

#[derive(Deserialize)]
struct Version {
    qmerge: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Description {
    #[serde(rename = "qmerge")]
    _version: u32,
    native_size: u32,
    /// Whether an object has to be dropped
    drop: bool,
    data: MergeModData,
}

/// The same as in `qmerge-rs`.
fn hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The data of one `merge_type!`, with what only the compiler knew put in.
fn read_line(line: &str) -> Result<MergeModData> {
    let error = |e: serde_json::Error| format!("the description of a type is broken: {e}");
    let Version { qmerge } = serde_json::from_str(line).map_err(error)?;
    if qmerge != VERSION {
        return Err(format!(
            "the library was built with another version of qmerge-rs ({qmerge}, not {VERSION})"
        ));
    }
    let description: Description = serde_json::from_str(line).map_err(error)?;
    let mut data = description.data;
    let object = data.type_def("System", "Object");
    let void = data.parse_type("void");
    let finalize = data.add_method(MethodDescription {
        defining_type: object,
        name: "Finalize".into(),
        params: Vec::new(),
        return_ty: void,
        num_gen_params: 0,
    });
    let own = data.added_type_defintions.first();
    let own = own.and_then(|ty| data.definition_of(ty.byval_type));
    let own = own.ok_or("the description of a type has none")?;
    for ty in &mut data.added_type_defintions {
        ty.native_size = description.native_size;
        ty.hash = Some(hash(line));
        if description.drop && ty.bitfield & IS_VALUE_TYPE == 0 {
            let symbol = ty.hash_symbol.as_deref().unwrap_or_default();
            ty.methods.push(AddedMethod {
                name: "Finalize".into(),
                declaring_type: own,
                return_ty: void,
                parameters: Vec::new(),
                generic_container: None,
                token: 0,
                // protected virtual hidebysig
                flags: 0x4 | 0x40 | 0x80,
                iflags: 0,
                slot: u16::MAX,
                symbol: Some(symbol.replacen("__hash", "_Finalize", 1)),
                overrides: Some(finalize),
                custom_attributes: Vec::new(),
            });
        }
    }
    Ok(data)
}

/// Copies entries from the tables of one type to those of its assembly, where
/// they have another index. Of what `merge_type!` never makes, there is none.
struct Import<'a> {
    from: &'a MergeModData,
    into: &'a mut MergeModData,
}

impl Import<'_> {
    fn definition(&mut self, index: usize) -> usize {
        let ty = &self.from.type_def_descriptions[index];
        let outer = ty.decl_type.map(|outer| self.definition(outer));
        // The name of a nested type came from the compiler, as `Outer/Inner`
        self.into.nested_type_def(outer, &ty.namespace, &ty.name)
    }

    fn ty(&mut self, index: usize) -> usize {
        let mut ty = self.from.type_descriptions[index].clone();
        ty.data = match ty.data {
            TypeDescriptionData::TypeDefIdx(class) => {
                TypeDescriptionData::TypeDefIdx(self.definition(class))
            }
            TypeDescriptionData::TypeIdx(inner) => TypeDescriptionData::TypeIdx(self.ty(inner)),
            TypeDescriptionData::GenericClass(class) => {
                let class = &self.from.generic_class_insts[class];
                let (definition, arguments) = class.class.zip(class.context.class).unwrap();
                let definition = self.definition(definition);
                let arguments = self.types(&self.from.generic_instances[arguments].types);
                let instance = self.into.generic_instance(definition, arguments);
                self.into.type_descriptions[instance].data.clone()
            }
            TypeDescriptionData::GenericParam(..) => unreachable!("no declared type is generic"),
        };
        self.into.add_type(ty)
    }

    fn types(&mut self, types: &[usize]) -> Vec<usize> {
        types.iter().map(|&ty| self.ty(ty)).collect()
    }

    fn method(&mut self, index: usize) -> usize {
        let method = &self.from.method_descriptions[index];
        let new = MethodDescription {
            defining_type: self.definition(method.defining_type),
            params: self.types(&method.params),
            return_ty: self.ty(method.return_ty),
            ..method.clone()
        };
        self.into.add_method(new)
    }

    fn value(&mut self, value: &mut AttributeValue) {
        match value {
            AttributeValue::TypeOf { type_of } => *type_of = self.ty(*type_of),
            AttributeValue::Typed { ty, value } => {
                *ty = self.ty(*ty);
                self.value(value);
            }
            AttributeValue::Array(values) => values.iter_mut().for_each(|v| self.value(v)),
            _ => {}
        }
    }

    fn attributes(&mut self, attributes: &mut [CustomAttribute]) {
        for attribute in attributes {
            attribute.ty = self.ty(attribute.ty);
            let values = attribute.arguments.iter_mut();
            for value in values.chain(attribute.named.values_mut()) {
                self.value(value);
            }
        }
    }

    fn added_type(&mut self, ty: &AddedTypeDefinition) {
        let mut ty = ty.clone();
        for index in [&mut ty.byval_type, &mut ty.byref_type, &mut ty.element_type] {
            *index = self.ty(*index);
        }
        ty.parent_type = ty.parent_type.map(|parent| self.ty(parent));
        ty.interfaces = self.types(&ty.interfaces);
        self.attributes(&mut ty.custom_attributes);
        for field in &mut ty.fields {
            field.ty = self.ty(field.ty);
            self.attributes(&mut field.custom_attributes);
        }
        for method in &mut ty.methods {
            method.declaring_type = self.definition(method.declaring_type);
            method.return_ty = self.ty(method.return_ty);
            method.overrides = method.overrides.map(|method| self.method(method));
            self.attributes(&mut method.custom_attributes);
            for parameter in &mut method.parameters {
                parameter.ty = self.ty(parameter.ty);
                self.attributes(&mut parameter.custom_attributes);
            }
        }
        for property in &mut ty.properties {
            property.get = property.get.map(|method| self.method(method));
            property.set = property.set.map(|method| self.method(method));
            self.attributes(&mut property.custom_attributes);
        }
        self.into.added_type_defintions.push(ty);
    }
}

fn join(assembly: &str, file_name: &str, mut parts: Vec<MergeModData>) -> MergeModData {
    let key = |data: &MergeModData| {
        let ty = &data.added_type_defintions[0];
        (ty.namespace.clone(), ty.name.clone())
    };
    // The linker's order may change from build to build
    parts.sort_by_key(key);
    let mut all = MergeModData::new(assembly);
    all.code_file = Some(file_name.into());
    for part in &parts {
        for ty in &part.added_type_defintions {
            Import {
                from: part,
                into: &mut all,
            }
            .added_type(ty);
        }
    }
    // Only now is it known which types are from here
    let own: HashSet<_> = parts.iter().map(key).collect();
    for ty in &mut all.type_def_descriptions {
        if ty.decl_type.is_none() && own.contains(&(ty.namespace.clone(), ty.name.clone())) {
            ty.image = Some(0);
        }
    }
    all
}

/// The manifests of a library, one for each assembly.
pub fn manifests(library: &[u8], file_name: &str) -> Result<Vec<MergeModData>> {
    let file = object::File::parse(library).map_err(|e| format!("this is no library: {e}"))?;
    let section = file
        .section_by_name(".qmerge")
        .ok_or("no merge_type! in this library")?;
    let data = section.data().map_err(|e| e.to_string())?;
    let text = std::str::from_utf8(data).map_err(|e| e.to_string())?;

    let mut assemblies = BTreeMap::<String, Vec<MergeModData>>::new();
    for line in text.split(['\n', '\0']).filter(|line| !line.is_empty()) {
        let data = read_line(line)?;
        let assembly = data.added_assembly.name.clone();
        assemblies.entry(assembly).or_default().push(data);
    }
    let joined = assemblies
        .into_iter()
        .map(|(assembly, parts)| join(&assembly, file_name, parts));
    Ok(joined.collect())
}
