//! Adds entries to the tables, and names those that are there.

use crate::*;

/// Il2CppTypeEnum, as far as a type's data does not tell it
pub mod kind {
    pub const PTR: u8 = 0x0f;
    pub const GENERICINST: u8 = 0x15;
    pub const SZARRAY: u8 = 0x1d;
}

/// Bit of [`AddedTypeDefinition::bitfield`]
pub const IS_VALUE_TYPE: u32 = 1;

/// The index of an entry, which is added if there is none like it.
fn intern<T: PartialEq>(table: &mut Vec<T>, entry: T) -> usize {
    table.iter().position(|e| *e == entry).unwrap_or_else(|| {
        table.push(entry);
        table.len() - 1
    })
}

/// A reference without its type arguments, and those arguments.
fn split_generic(reference: &str) -> (&str, Option<&str>) {
    // The arity comes first: names made by compilers have <> as well
    let open = reference
        .find('`')
        .and_then(|arity| Some(arity + reference[arity..].find('<')?));
    match (open, reference.strip_suffix('>')) {
        (Some(open), Some(inner)) => (&reference[..open], Some(&inner[open + 1..])),
        _ => (reference, None),
    }
}

/// Split at the commas that are not inside of other type arguments.
fn split_arguments(arguments: &str) -> Vec<&str> {
    let mut depth = 0;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, c) in arguments.char_indices() {
        match c {
            '<' | '[' => depth += 1,
            '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&arguments[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&arguments[start..]);
    parts
}

/// The namespace and name that a reference without arguments means.
fn split_name(reference: &str) -> (&str, &str) {
    let primitive = match reference {
        "void" => "Void",
        "object" => "Object",
        "string" => "String",
        "bool" => "Boolean",
        "char" => "Char",
        "sbyte" => "SByte",
        "byte" => "Byte",
        "int16" => "Int16",
        "uint16" => "UInt16",
        "int32" => "Int32",
        "uint32" => "UInt32",
        "int64" => "Int64",
        "uint64" => "UInt64",
        "float" => "Single",
        "double" => "Double",
        "intptr" => "IntPtr",
        "uintptr" => "UIntPtr",
        _ => {
            // Only the outermost type has a namespace
            let outer = reference.find('/').unwrap_or(reference.len());
            return match reference[..outer].rfind('.') {
                Some(dot) => (&reference[..dot], &reference[dot + 1..]),
                None => ("", reference),
            };
        }
    };
    ("System", primitive)
}

impl MergeModData {
    /// With nothing in it. The image is the first one.
    pub fn new(assembly: &str) -> Self {
        let image = format!("{}.dll", assembly);
        MergeModData {
            merge_data_version: VERSION,
            code_file: None,
            code_table_sizes: CodeTableSizes::default(),
            image_descriptions: vec![ImageDescription {
                name: image.clone(),
            }],
            type_def_descriptions: Vec::new(),
            type_descriptions: Vec::new(),
            method_descriptions: Vec::new(),
            field_descriptions: Vec::new(),
            dependencies: Vec::new(),
            load_before: Vec::new(),
            load_after: Vec::new(),
            added_assembly: AddedAssembly {
                name: assembly.to_owned(),
                ..Default::default()
            },
            added_image: AddedImage {
                name: image,
                token: 0,
            },
            added_type_defintions: Vec::new(),
            added_usage_lists: Vec::new(),
            added_string_literals: Vec::new(),
            added_ca_ranges: Vec::new(),
            generic_instances: Vec::new(),
            generic_method_insts: Vec::new(),
            generic_method_funcs: Vec::new(),
            generic_class_insts: Vec::new(),
        }
    }

    /// A type to put into `added_type_defintions`, without members.
    pub fn new_type(&mut self, namespace: &str, name: &str) -> AddedTypeDefinition {
        let def = self.type_def(namespace, name);
        let own = self.type_of_def(def);
        AddedTypeDefinition {
            name: name.to_owned(),
            namespace: namespace.to_owned(),
            byval_type: own,
            byref_type: self.reference_to(own),
            declaring_type_def: None,
            declaring_type: None,
            parent_type: None,
            element_type: own,
            generic_container: None,
            flags: 0,
            fields: Vec::new(),
            methods: Vec::new(),
            events: Vec::new(),
            properties: Vec::new(),
            nested_types: Vec::new(),
            interfaces: Vec::new(),
            vtable: Vec::new(),
            interface_offsets: Vec::new(),
            bitfield: 0,
            token: 0,
            native_size: 0,
            hash: None,
            hash_symbol: None,
            custom_attributes: Vec::new(),
        }
    }

    /// A type in any image. `name` is `Outer/Inner` for a nested one.
    pub fn type_def(&mut self, namespace: &str, name: &str) -> TypeDefDescriptionIdx {
        self.nested_type_def(None, namespace, name)
    }

    pub fn nested_type_def(
        &mut self,
        mut decl_type: Option<TypeDefDescriptionIdx>,
        mut namespace: &str,
        name: &str,
    ) -> TypeDefDescriptionIdx {
        let mut parts = name.split('/').peekable();
        loop {
            let entry = TypeDefDescription {
                image: None,
                decl_type,
                name: parts.next().unwrap_or_default().to_owned(),
                namespace: namespace.to_owned(),
            };
            let index = intern(&mut self.type_def_descriptions, entry);
            if parts.peek().is_none() {
                return index;
            }
            decl_type = Some(index);
            namespace = "";
        }
    }

    pub fn add_type(&mut self, description: TypeDescription) -> TypeDescriptionIdx {
        intern(&mut self.type_descriptions, description)
    }

    fn plain(&mut self, data: TypeDescriptionData, ty: u8) -> TypeDescriptionIdx {
        self.add_type(TypeDescription {
            data,
            attrs: 0,
            ty,
            by_ref: false,
            pinned: false,
        })
    }

    pub fn type_of_def(&mut self, def: TypeDefDescriptionIdx) -> TypeDescriptionIdx {
        self.plain(TypeDescriptionData::TypeDefIdx(def), 0)
    }

    pub fn array_of(&mut self, element: TypeDescriptionIdx) -> TypeDescriptionIdx {
        self.plain(TypeDescriptionData::TypeIdx(element), kind::SZARRAY)
    }

    pub fn pointer_to(&mut self, target: TypeDescriptionIdx) -> TypeDescriptionIdx {
        self.plain(TypeDescriptionData::TypeIdx(target), kind::PTR)
    }

    pub fn reference_to(&mut self, target: TypeDescriptionIdx) -> TypeDescriptionIdx {
        let mut description = self.type_descriptions[target].clone();
        description.by_ref = true;
        self.add_type(description)
    }

    /// The type of a field or parameter, which also has its attributes.
    pub fn with_attrs(&mut self, ty: TypeDescriptionIdx, attrs: u16) -> TypeDescriptionIdx {
        let mut description = self.type_descriptions[ty].clone();
        description.attrs = attrs;
        self.add_type(description)
    }

    pub fn generic_instance(
        &mut self,
        class: TypeDefDescriptionIdx,
        types: Vec<TypeDescriptionIdx>,
    ) -> TypeDescriptionIdx {
        let instance = intern(&mut self.generic_instances, GenericInst { types });
        let entry = GenericClassInst {
            class: Some(class),
            context: GenericContext {
                class: Some(instance),
                method: None,
            },
        };
        let class = intern(&mut self.generic_class_insts, entry);
        self.plain(TypeDescriptionData::GenericClass(class), kind::GENERICINST)
    }

    pub fn add_method(&mut self, method: MethodDescription) -> MethodDescriptionIdx {
        intern(&mut self.method_descriptions, method)
    }

    /// The type that a text means: the name of a primitive (`int32`, `string`,
    /// ..) or `Namespace.Name`, with `Outer/Inner` for a nested type and
    /// ``Name`1<Argument>`` for a generic instance. `[]`, `*` and `&` may follow.
    pub fn parse_type(&mut self, reference: &str) -> TypeDescriptionIdx {
        let reference = reference.trim();
        if let Some(element) = reference.strip_suffix("[]") {
            let element = self.parse_type(element);
            return self.array_of(element);
        }
        if let Some(target) = reference.strip_suffix('*') {
            let target = self.parse_type(target);
            return self.pointer_to(target);
        }
        if let Some(target) = reference.strip_suffix('&') {
            let target = self.parse_type(target);
            return self.reference_to(target);
        }
        let (definition, arguments) = split_generic(reference);
        let (namespace, name) = split_name(definition);
        let class = self.type_def(namespace, name);
        match arguments {
            None => self.type_of_def(class),
            Some(arguments) => {
                let arguments = split_arguments(arguments)
                    .into_iter()
                    .map(|argument| self.parse_type(argument))
                    .collect();
                self.generic_instance(class, arguments)
            }
        }
    }

    /// The class of a type, unless it is an array, a pointer or a parameter.
    pub fn definition_of(&self, ty: TypeDescriptionIdx) -> Option<TypeDefDescriptionIdx> {
        match self.type_descriptions.get(ty)?.data {
            TypeDescriptionData::TypeDefIdx(def) => Some(def),
            TypeDescriptionData::GenericClass(class) => self.generic_class_insts.get(class)?.class,
            _ => None,
        }
    }

    /// `Namespace.Outer/Inner`
    pub fn type_def_name(&self, def: TypeDefDescriptionIdx) -> String {
        let mut name = String::new();
        let mut next = Some(def);
        // A broken file could have a type in itself
        for _ in 0..=self.type_def_descriptions.len() {
            let def = match next {
                Some(def) => def,
                None => break,
            };
            let def = match self.type_def_descriptions.get(def) {
                Some(def) => def,
                None => return "?".to_owned(),
            };
            if !name.is_empty() {
                name.insert(0, '/');
            }
            name.insert_str(0, &def.name);
            if !def.namespace.is_empty() {
                name.insert(0, '.');
                name.insert_str(0, &def.namespace);
            }
            next = def.decl_type;
        }
        name
    }

    /// As [`Self::parse_type`] reads it. The file must not have a type that is
    /// made of itself.
    pub fn type_name(&self, ty: TypeDescriptionIdx) -> String {
        let description = match self.type_descriptions.get(ty) {
            Some(description) => description,
            None => return "?".to_owned(),
        };
        let mut name = match (&description.data, self.definition_of(ty)) {
            (TypeDescriptionData::TypeIdx(inner), _) => {
                let suffix = match description.ty {
                    kind::PTR => "*",
                    _ => "[]",
                };
                self.type_name(*inner) + suffix
            }
            (_, Some(def)) => self.type_def_name(def),
            _ => "?".to_owned(),
        };
        if let TypeDescriptionData::GenericClass(class) = description.data {
            let arguments = self
                .generic_class_insts
                .get(class)
                .and_then(|class| self.generic_instances.get(class.context.class?))
                .map_or(&[][..], |instance| &instance.types);
            let arguments: Vec<String> = arguments.iter().map(|&ty| self.type_name(ty)).collect();
            name += &format!("<{}>", arguments.join(","));
        }
        if description.by_ref {
            name.push('&');
        }
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_references() {
        assert_eq!(split_name("int32"), ("System", "Int32"));
        assert_eq!(split_name("A.B.C/D.E"), ("A.B", "C/D.E"));
        assert_eq!(split_name("Plain"), ("", "Plain"));
        assert_eq!(split_generic("A.<M>d__1"), ("A.<M>d__1", None));
        let (definition, arguments) = split_generic("D`2<int32,L`1<A,B>>");
        assert_eq!((definition, arguments), ("D`2", Some("int32,L`1<A,B>")));
        assert_eq!(split_arguments(arguments.unwrap()), ["int32", "L`1<A,B>"]);
    }

    #[test]
    fn names_what_it_parsed() {
        let mut data = MergeModData::new("A");
        for (text, name) in [
            ("int32", "System.Int32"),
            ("Ns.Outer/Mid/In[]", "Ns.Outer/Mid/In[]"),
            ("void*", "System.Void*"),
            ("N.D`2<string, L`1<P>[]>&", "N.D`2<System.String,L`1<P>[]>&"),
        ] {
            let ty = data.parse_type(text);
            assert_eq!(data.type_name(ty), name);
            assert_eq!(data.parse_type(name), ty, "it was added again");
        }
    }

    #[test]
    fn survives_json() {
        let mut data = MergeModData::new("A");
        let mut ty = data.new_type("N", "T");
        let value = |json: &str| serde_json::from_str::<AttributeValue>(json).unwrap();
        ty.custom_attributes.push(CustomAttribute {
            ty: data.parse_type("N.B"),
            arguments: vec![
                value("null"),
                value("true"),
                value("-1"),
                value("1.0"),
                value(r#"["a", {"type_of": 0}, {"ty": 1, "value": 18446744073709551615}]"#),
            ],
            named: BTreeMap::new(),
        });
        data.added_type_defintions.push(ty);
        let json = data.serialize().unwrap();
        assert_eq!(MergeModData::deserialize(&json).unwrap(), data);
        data.merge_data_version += 1;
        let error = MergeModData::deserialize(&data.serialize().unwrap()).unwrap_err();
        assert!(error.to_string().contains("merge_data_version is 2"));
    }
}
