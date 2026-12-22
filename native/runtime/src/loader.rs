//! Creates the types of manifests, which are [`MergeModData`] as JSON.
//!
//! Types may refer to each other in any order, also across manifests. A
//! manifest is created as a whole or not at all: half a type would corrupt the
//! game, and one broken mod should not take the others with it.

use crate::Result;
use crate::attributes::{Encoder, Types};
use crate::builder::{Builder, Code, NewMethod};
use crate::raw::attrs;
use crate::stub::{self, Pending};
use merge_data::{
    AddedMethod, AddedTypeDefinition, CodeTableSizes, CustomAttribute, IS_VALUE_TYPE, MergeModData,
    MethodDescription, TypeDescriptionData, kind,
};
use std::collections::HashMap;

/// Parse a file. `None` if it is something else: mods have other JSON files.
pub fn parse(text: &str) -> Option<Result<MergeModData>> {
    text.contains("\"merge_data_version\"")
        .then(|| MergeModData::deserialize(text.as_bytes()).map_err(|e| e.to_string()))
}

/// Create the types of all manifests. Returns the manifests that could not be,
/// by position, with the reason.
pub fn load_all(builder: &mut Builder, manifests: &[MergeModData]) -> Vec<(usize, String)> {
    let mut waiting: Vec<usize> = (0..manifests.len()).collect();
    loop {
        // One may need the types of another: try again as long as that helps
        let mut failed = Vec::new();
        for &i in &waiting {
            let mark = builder.mark();
            if let Err(error) = load(builder, &manifests[i]) {
                builder.reset(&mark);
                failed.push((i, error));
            }
        }
        if failed.len() == waiting.len() {
            return failed;
        }
        waiting = failed.into_iter().map(|(i, _)| i).collect();
    }
}

/// Create the types of one manifest. After an error, the builder has to be
/// reset.
pub fn load(builder: &mut Builder, data: &MergeModData) -> Result<()> {
    check_supported(data)?;
    check_references(data)?;
    let assembly = &data.added_assembly.name;
    if data.added_image.name != format!("{assembly}.dll") {
        return Err(format!("the image of {assembly} has to be {assembly}.dll"));
    }
    let module = builder.add_assembly(assembly)?;
    let order = creation_order(builder, data)?;
    let mut classes = Vec::with_capacity(order.len());
    for ty in &order {
        check_names(ty)?;
        let mut flags = ty.flags;
        if is_interface(ty) {
            flags |= attrs::TYPE_ABSTRACT;
        }
        classes.push(builder.declare(module, &ty.namespace, &ty.name, is_value(ty), flags)?);
    }
    let mut loader = Loader {
        builder,
        data,
        module,
        attributes: Vec::new(),
    };
    for (ty, class) in order.into_iter().zip(classes) {
        loader
            .create(ty, class)
            .map_err(|e| format!("{}: {e}", full_name(ty)))?;
    }
    // At the end, as they may refer to any type
    let mut encoded = Vec::new();
    for (token, attributes) in std::mem::take(&mut loader.attributes) {
        encoded.push((token, Encoder(&mut loader).encode(attributes)?));
    }
    builder.set_attributes(module, encoded);
    Ok(())
}

fn full_name(ty: &AddedTypeDefinition) -> String {
    match ty.namespace.as_str() {
        "" => ty.name.clone(),
        namespace => format!("{namespace}.{}", ty.name),
    }
}

fn is_value(ty: &AddedTypeDefinition) -> bool {
    ty.bitfield & IS_VALUE_TYPE != 0
}

fn is_interface(ty: &AddedTypeDefinition) -> bool {
    ty.flags & attrs::TYPE_INTERFACE != 0
}

/// What only the C# pipeline writes would be lost without a word.
fn check_supported(data: &MergeModData) -> Result<()> {
    let refuse = |what: &str| Err(format!("{what} not supported for metadata v39"));
    if data.code_table_sizes != CodeTableSizes::default()
        || !data.added_usage_lists.is_empty()
        || !data.added_string_literals.is_empty()
        || !data.added_ca_ranges.is_empty()
        || !data.field_descriptions.is_empty()
        || !data.generic_method_insts.is_empty()
        || !data.generic_method_funcs.is_empty()
    {
        return refuse("code that il2cpp compiled from C# is");
    }
    for ty in &data.added_type_defintions {
        let methods = || ty.methods.iter();
        let mut parameters = methods().flat_map(|m| &m.parameters);
        let wrong = [
            (
                ty.generic_container.is_some() || methods().any(|m| m.generic_container.is_some()),
                "generic types and methods are",
            ),
            (
                ty.declaring_type.is_some()
                    || ty.declaring_type_def.is_some()
                    || !ty.nested_types.is_empty(),
                "nested types are",
            ),
            (!ty.events.is_empty(), "events are"),
            (
                ty.fields.iter().any(|f| f.default_val.is_some())
                    || parameters.any(|p| p.default_val.is_some()),
                "constants are",
            ),
            (
                !ty.vtable.is_empty() || !ty.interface_offsets.is_empty(),
                "a finished vtable is",
            ),
            (
                ty.bitfield & !IS_VALUE_TYPE != 0,
                "a bitfield with more than the bit for value types is",
            ),
        ];
        if let Some((_, what)) = wrong.iter().find(|(is_wrong, _)| *is_wrong) {
            return refuse(what).map_err(|e| format!("{}: {e}", full_name(ty)));
        }
    }
    Ok(())
}

fn at<'a, T>(table: &'a [T], index: usize, what: &str) -> Result<&'a T> {
    let error = || format!("there is no {what} {index}");
    table.get(index).ok_or_else(error)
}

/// Every entry of the tables of types refers to one that is there, and none to
/// itself. The functions that follow them rely on it.
fn check_references(data: &MergeModData) -> Result<()> {
    let definitions = &data.type_def_descriptions;
    let definition = |index| at(definitions, index, "type_def_description");
    for (i, ty) in definitions.iter().enumerate() {
        if let Some(image) = ty.image {
            at(&data.image_descriptions, image, "image_description")?;
        }
        let mut outer = ty.decl_type;
        for depth in 0.. {
            let Some(index) = outer else { break };
            if depth > definitions.len() {
                return Err(format!("type_def_description {i} is inside of itself"));
            }
            outer = definition(index)?.decl_type;
        }
    }

    fn visit(data: &MergeModData, index: usize, state: &mut [Option<bool>]) -> Result<()> {
        let ty = at(&data.type_descriptions, index, "type_description")?;
        match state[index] {
            Some(true) => return Ok(()),
            Some(false) => return Err(format!("type_description {index} is made of itself")),
            None => state[index] = Some(false),
        }
        match ty.data {
            TypeDescriptionData::TypeDefIdx(class) => {
                at(&data.type_def_descriptions, class, "type_def_description")?;
            }
            TypeDescriptionData::TypeIdx(inner) => {
                if ty.ty != kind::PTR && ty.ty != kind::SZARRAY {
                    return Err(format!(
                        "type_description {index} is neither a pointer nor an array"
                    ));
                }
                visit(data, inner, state)?;
            }
            TypeDescriptionData::GenericClass(class) => {
                let class = at(&data.generic_class_insts, class, "generic_class_inst")?;
                let (Some(definition), Some(arguments)) = (class.class, class.context.class) else {
                    return Err(format!("type_description {index} is an unfinished generic"));
                };
                at(
                    &data.type_def_descriptions,
                    definition,
                    "type_def_description",
                )?;
                let arguments = at(&data.generic_instances, arguments, "generic_instance")?;
                for &argument in &arguments.types {
                    visit(data, argument, state)?;
                }
            }
            TypeDescriptionData::GenericParam(..) => {
                return Err("type parameters are not supported for metadata v39".into());
            }
        }
        state[index] = Some(true);
        Ok(())
    }
    let mut state = vec![None; data.type_descriptions.len()];
    (0..state.len()).try_for_each(|i| visit(data, i, &mut state))
}

/// il2cpp's strings end at a NUL.
fn check_names(ty: &AddedTypeDefinition) -> Result<()> {
    let fields = ty.fields.iter().map(|f| &f.name);
    let methods = ty.methods.iter().map(|m| &m.name);
    let parameters = ty.methods.iter().flat_map(|m| &m.parameters);
    let properties = ty.properties.iter().map(|p| &p.name);
    let mut names = [&ty.name, &ty.namespace]
        .into_iter()
        .chain(fields)
        .chain(methods)
        .chain(parameters.map(|p| &p.name))
        .chain(properties);
    match names.find(|name| name.contains('\0')) {
        Some(name) => Err(format!("the name {name:?} has a NUL in it")),
        None => Ok(()),
    }
}

/// The class that a description means.
fn find_class(builder: &Builder, data: &MergeModData, definition: usize) -> Result<i32> {
    let mut ty = at(
        &data.type_def_descriptions,
        definition,
        "type_def_description",
    )?;
    let mut name = ty.name.clone();
    while let Some(outer) = ty.decl_type {
        ty = &data.type_def_descriptions[outer];
        name = format!("{}/{name}", ty.name);
    }
    let image = ty.image.map(|i| data.image_descriptions[i].name.as_str());
    builder
        .find_class_in(image, &ty.namespace, &name)
        .ok_or_else(|| match image {
            None => format!("type {} not found", data.type_def_name(definition)),
            Some(image) => format!(
                "type {} not found in {image}",
                data.type_def_name(definition)
            ),
        })
}

/// The types with parents, interfaces, and structs that are held by value,
/// before those that need them.
fn creation_order<'a>(
    builder: &Builder,
    data: &'a MergeModData,
) -> Result<Vec<&'a AddedTypeDefinition>> {
    let types = &data.added_type_defintions;
    let by_name: HashMap<_, _> = types
        .iter()
        .enumerate()
        .map(|(i, ty)| ((ty.namespace.as_str(), ty.name.as_str()), i))
        .collect();
    // Which of the added types each description means
    let own: Vec<Option<usize>> = data
        .type_def_descriptions
        .iter()
        .map(|ty| {
            let image = ty.image.map(|i| &data.image_descriptions[i].name);
            let is_own =
                ty.decl_type.is_none() && image.is_none_or(|i| *i == data.added_image.name);
            let index = by_name.get(&(ty.namespace.as_str(), ty.name.as_str()));
            index.copied().filter(|_| is_own)
        })
        .collect();
    let class_of = |ty: usize| own[data.definition_of(ty)?];

    /// Which own structs a value of a type contains.
    fn held(
        ty: usize,
        own: &[Option<usize>],
        builder: &Builder,
        data: &MergeModData,
        found: &mut Vec<usize>,
    ) {
        let description = &data.type_descriptions[ty];
        if description.by_ref {
            return;
        }
        match description.data {
            TypeDescriptionData::TypeDefIdx(class) => {
                let is_struct = |&i: &usize| is_value(&data.added_type_defintions[i]);
                found.extend(own[class].filter(is_struct));
            }
            TypeDescriptionData::GenericClass(class) => {
                // `List<T>` is a reference, `Nullable<T>` holds a T
                let class = &data.generic_class_insts[class];
                let definition = class.class.expect("checked");
                let definition = find_class(builder, data, definition);
                let is_value = |c| builder.definition(c).bitfield & IS_VALUE_TYPE != 0;
                if definition.is_ok_and(is_value) {
                    let arguments = class.context.class.expect("checked");
                    for &argument in &data.generic_instances[arguments].types {
                        held(argument, own, builder, data, found);
                    }
                }
            }
            _ => {}
        }
    }

    fn visit(
        i: usize,
        needs: &[Vec<usize>],
        state: &mut [Option<bool>],
        order: &mut Vec<usize>,
    ) -> std::result::Result<(), usize> {
        match state[i] {
            Some(true) => return Ok(()),
            Some(false) => return Err(i),
            None => state[i] = Some(false),
        }
        for &need in &needs[i] {
            visit(need, needs, state, order)?;
        }
        state[i] = Some(true);
        order.push(i);
        Ok(())
    }

    let mut needs = Vec::with_capacity(types.len());
    for ty in types {
        let bases = ty.parent_type.iter().chain(&ty.interfaces);
        let mut needed: Vec<usize> = bases.filter_map(|&base| class_of(base)).collect();
        for field in &ty.fields {
            let description = at(&data.type_descriptions, field.ty, "type_description")?;
            if description.attrs & attrs::FIELD_STATIC == 0 {
                held(field.ty, &own, builder, data, &mut needed);
            }
        }
        needs.push(needed);
    }
    let mut state = vec![None; types.len()];
    let mut order = Vec::with_capacity(types.len());
    for i in 0..types.len() {
        visit(i, &needs, &mut state, &mut order).map_err(|i| {
            let name = full_name(&types[i]);
            format!("{name} is its own parent, or holds itself by value")
        })?;
    }
    Ok(order.into_iter().map(|i| &types[i]).collect())
}

struct Loader<'a> {
    builder: &'a mut Builder,
    data: &'a MergeModData,
    module: usize,
    /// With the token of what they are on
    attributes: Vec<(u32, &'a [CustomAttribute])>,
}

impl Types for Loader<'_> {
    fn builder(&mut self) -> &mut Builder {
        self.builder
    }

    fn name(&self, ty: usize) -> String {
        self.data.type_name(ty)
    }

    fn resolve(&mut self, ty: usize) -> Result<i32> {
        let data = self.data;
        let ty = at(&data.type_descriptions, ty, "type_description")?;
        let mut resolved = match ty.data {
            TypeDescriptionData::TypeDefIdx(class) => {
                let class = find_class(self.builder, data, class)?;
                self.builder.definition(class).byval_type
            }
            TypeDescriptionData::TypeIdx(inner) => {
                let inner = self.resolve(inner)?;
                match ty.ty {
                    kind::PTR => self.builder.pointer_to(inner),
                    _ => self.builder.array_of(inner),
                }
            }
            TypeDescriptionData::GenericClass(class) => {
                let class = &data.generic_class_insts[class];
                let arguments = class.context.class.expect("checked");
                let class = find_class(self.builder, data, class.class.expect("checked"))?;
                let arguments = data.generic_instances[arguments].types.iter();
                let arguments = arguments.map(|&argument| self.resolve(argument));
                let arguments = arguments.collect::<Result<Vec<_>>>()?;
                self.builder.generic_instance(class, &arguments)?
            }
            TypeDescriptionData::GenericParam(..) => unreachable!("checked"),
        };
        if ty.by_ref {
            resolved = self.builder.reference_to(resolved);
        }
        Ok(self.builder.with_attrs(resolved, ty.attrs))
    }
}

impl<'a> Loader<'a> {
    fn note_attributes(&mut self, token: u32, attributes: &'a [CustomAttribute]) {
        if !attributes.is_empty() {
            self.attributes.push((token, attributes));
        }
    }

    fn system(&self, name: &str) -> Result<i32> {
        let class = self.builder.find_class("System", name);
        let class = class.ok_or_else(|| format!("type System.{name} not found"))?;
        Ok(self.builder.definition(class).byval_type)
    }

    fn create(&mut self, ty: &'a AddedTypeDefinition, class: i32) -> Result<()> {
        let parent = match ty.parent_type {
            Some(parent) => self.resolve(parent)?,
            None if is_interface(ty) => -1,
            None if is_value(ty) => self.system("ValueType")?,
            None => self.system("Object")?,
        };
        let interfaces = ty.interfaces.iter().map(|&i| self.resolve(i));
        let interfaces = interfaces.collect::<Result<Vec<_>>>()?;
        self.builder.define(class, parent, &interfaces)?;
        self.note_attributes(self.builder.definition(class).token, &ty.custom_attributes);
        if ty.native_size != 0 {
            self.builder.extra_sizes.insert(class, ty.native_size);
        }

        for field in &ty.fields {
            let resolved = self
                .resolve(field.ty)
                .map_err(|e| format!("field {}: {e}", field.name))?;
            let index = self
                .builder
                .add_field(self.module, class, &field.name, resolved);
            let token = self.builder.metadata.fields[index as usize].token;
            self.note_attributes(token, &field.custom_attributes);
        }
        for method in &ty.methods {
            self.create_method(ty, class, method)
                .map_err(|e| format!("method {}: {e}", method.name))?;
        }
        for property in &ty.properties {
            let mut accessors = [-1; 2];
            for (index, method) in accessors.iter_mut().zip([property.get, property.set]) {
                if let Some(method) = method {
                    *index = self
                        .accessor(class, method)
                        .map_err(|e| format!("property {}: {e}", property.name))?;
                }
            }
            let index = self.builder.add_property(
                self.module,
                class,
                &property.name,
                accessors,
                property.attrs,
            );
            let token = self.builder.metadata.properties[index as usize].token;
            self.note_attributes(token, &property.custom_attributes);
        }
        self.builder.inherit_finalizer(class);
        Ok(())
    }

    fn create_method(
        &mut self,
        ty: &AddedTypeDefinition,
        class: i32,
        method: &'a AddedMethod,
    ) -> Result<()> {
        let mut parameters = Vec::with_capacity(method.parameters.len());
        for parameter in &method.parameters {
            parameters.push((parameter.name.as_str(), self.resolve(parameter.ty)?));
        }
        let code = match &method.symbol {
            None => None,
            Some(symbol) => {
                let library = self.data.code_file.as_deref();
                let library = library.ok_or("it has a symbol, but there is no code_file")?;
                let pointer = stub::late_bound(Pending::new(
                    library,
                    symbol,
                    &format!("{}::{}", full_name(ty), method.name),
                    ty.hash_symbol.as_deref().zip(ty.hash.as_deref()),
                )?)?;
                let boxed = is_value(ty) && method.flags & attrs::METHOD_VIRTUAL != 0;
                Some(Code {
                    pointer,
                    invoker: stub::invoker(),
                    unboxing: boxed.then(|| stub::unboxing(pointer)).transpose()?,
                })
            }
        };
        let return_type = self.resolve(method.return_ty)?;
        let new = NewMethod {
            name: &method.name,
            return_type,
            parameters: &parameters,
            flags: method.flags,
            iflags: method.iflags,
            code,
        };
        let index = self.builder.add_method(self.module, class, &new);
        let added = self.builder.metadata.methods[index as usize];
        self.note_attributes(added.token, &method.custom_attributes);
        for (i, parameter) in (added.parameter_start..).zip(&method.parameters) {
            let token = self.builder.metadata.parameters[i as usize].token;
            self.note_attributes(token, &parameter.custom_attributes);
        }

        if let Some(overrides) = method.overrides {
            let (target, name) = self.overridden(overrides)?;
            self.builder
                .set_override(index, target)
                .map_err(|e| format!("cannot override {name}: {e}"))
        } else {
            if method.flags & attrs::METHOD_VIRTUAL != 0 {
                self.builder.add_slot(index);
            }
            Ok(())
        }
    }

    /// A method description with its class, parameter types and name for
    /// messages.
    fn method(&mut self, index: usize) -> Result<(&'a MethodDescription, i32, Vec<i32>, String)> {
        let data = self.data;
        let method = at(&data.method_descriptions, index, "method_description")?;
        if method.num_gen_params != 0 {
            return Err("generic methods are not supported for metadata v39".into());
        }
        let class = find_class(self.builder, data, method.defining_type)?;
        let parameters = method.params.iter().map(|&ty| self.resolve(ty));
        let parameters = parameters.collect::<Result<_>>()?;
        let ty = data.type_def_name(method.defining_type);
        let name = format!("{ty}::{}", method.name);
        Ok((method, class, parameters, name))
    }

    /// The method of the type itself that a property has.
    fn accessor(&mut self, class: i32, index: usize) -> Result<i32> {
        let (method, declaring, parameters, name) = self.method(index)?;
        let builder = &*self.builder;
        let fits = |m: &crate::metadata::Method| {
            let theirs = builder.parameters(m);
            builder.metadata.string(m.name) == method.name
                && theirs.len() == parameters.len()
                && theirs
                    .iter()
                    .zip(&parameters)
                    .all(|(p, &own)| builder.same(p.ty, own))
        };
        let mut methods = builder.methods(class).filter(|_| declaring == class);
        methods
            .find(|(_, m)| fits(m))
            .map(|(index, _)| index)
            .ok_or_else(|| format!("the type has no method {name}"))
    }

    /// The virtual method that a description means, and its name. If the type
    /// only inherits it, the closest ancestor's.
    fn overridden(&mut self, index: usize) -> Result<(i32, String)> {
        // Methods belong to the definition of a generic type
        let (method, first, parameters, reference) = self.method(index)?;
        let builder = &*self.builder;
        for class in std::iter::successors(Some(first), |&c| builder.parent(c)) {
            let candidates: Vec<_> = builder
                .methods(class)
                .filter(|(_, m)| builder.metadata.string(m.name) == method.name)
                .filter(|(_, m)| m.parameter_count as usize == parameters.len())
                .filter(|(_, m)| m.flags & attrs::METHOD_VIRTUAL != 0)
                .collect();
            // Of several, the one with the same types. A type parameter stands
            // for any.
            let fits = |method: &&(i32, &crate::metadata::Method)| {
                let theirs = builder.parameters(method.1).iter();
                theirs.zip(&parameters).all(|(p, &own)| {
                    builder.same(p.ty, own) || builder.ty(p.ty).kind() == crate::raw::kind::VAR
                })
            };
            match &candidates[..] {
                [] => continue,
                [(only, _)] => return Ok((*only, reference)),
                several => {
                    if let Some((index, _)) = several.iter().find(fits) {
                        return Ok((*index, reference));
                    }
                }
            }
        }
        Err(format!(
            "there is no virtual method {reference} with {} such parameters",
            parameters.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_json_is_not_a_manifest() {
        assert!(parse(r#"{"_QPVersion": "1.0.0"}"#).is_none());
        let mut data = MergeModData::new("A");
        let text = |data: &MergeModData| String::from_utf8(data.serialize().unwrap()).unwrap();
        assert!(parse(&text(&data)).unwrap().is_ok());
        data.merge_data_version = 9;
        assert!(parse(&text(&data)).unwrap().is_err());
    }

    #[test]
    fn broken_tables_are_errors() {
        let mut data = MergeModData::new("A");
        let own = data.parse_type("Own");
        let array = data.array_of(own);
        check_references(&data).unwrap();
        let mut looped = data.clone();
        looped.type_descriptions[array].data = TypeDescriptionData::TypeIdx(array);
        assert!(check_references(&looped).unwrap_err().contains("itself"));
        let mut looped = data.clone();
        looped.type_def_descriptions[0].decl_type = Some(0);
        assert!(check_references(&looped).unwrap_err().contains("itself"));
        data.type_descriptions[own].data = TypeDescriptionData::TypeDefIdx(5);
        let error = check_references(&data).unwrap_err();
        assert_eq!(error, "there is no type_def_description 5");
    }
}
