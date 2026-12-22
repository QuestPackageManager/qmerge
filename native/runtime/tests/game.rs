//! Against the files of a real game: a Unity 6 build for Android with metadata
//! v39, from brocolib's tests. `QMERGE_FIXTURE` is the directory with its
//! `global-metadata.dat` and `libil2cpp.so`. Without it these tests do nothing.
//!
//! The library is put into memory like the linker of Android does, so all code
//! but the one that needs an AArch64 CPU runs as in the game.

#[path = "../../metadata/tests/common/mod.rs"]
mod common;

use common::{Game, read};
use merge_data::{
    AddedField, AddedMethod, AddedParameter, AddedProperty, AddedTypeDefinition, AttributeValue,
    CustomAttribute, IS_VALUE_TYPE, ImageDescription, MergeModData, MethodDescription,
};
use qmerge::builder::{Builder, HAS_FINALIZER, encode_method};
use qmerge::metadata::TypeDefinition;
use qmerge::raw::*;
use qmerge::{add_types, loader};

/// Members to put into a type, with types as text.
struct Make<'a> {
    data: &'a mut MergeModData,
    ty: AddedTypeDefinition,
}

impl Make<'_> {
    fn parent(&mut self, parent: &str) {
        self.ty.parent_type = Some(self.data.parse_type(parent));
    }

    fn interface(&mut self, interface: &str) {
        let interface = self.data.parse_type(interface);
        self.ty.interfaces.push(interface);
    }

    fn field(&mut self, name: &str, ty: &str, attrs: u16) {
        let ty = self.data.parse_type(ty);
        self.ty.fields.push(AddedField {
            name: name.into(),
            ty: self.data.with_attrs(ty, attrs),
            token: 0,
            default_val: None,
            custom_attributes: Vec::new(),
        });
    }

    /// `overrides` is a type, whose method has the same name.
    fn method(
        &mut self,
        name: &str,
        flags: u16,
        result: &str,
        symbol: Option<&str>,
        overrides: Option<&str>,
    ) -> &mut AddedMethod {
        let return_ty = self.data.parse_type(result);
        let declaring_type = self.data.definition_of(self.ty.byval_type).unwrap();
        let base = overrides.map(|base| {
            let base = self.data.parse_type(base);
            self.data.definition_of(base).unwrap()
        });
        let mut describe = |defining_type| {
            self.data.add_method(MethodDescription {
                defining_type,
                name: name.into(),
                params: Vec::new(),
                return_ty,
                num_gen_params: 0,
            })
        };
        describe(declaring_type);
        let overrides = base.map(describe);
        self.ty.methods.push(AddedMethod {
            name: name.into(),
            declaring_type,
            return_ty,
            parameters: Vec::new(),
            generic_container: None,
            token: 0,
            flags,
            iflags: 0,
            slot: u16::MAX,
            symbol: symbol.map(Into::into),
            overrides,
            custom_attributes: Vec::new(),
        });
        self.ty.methods.last_mut().unwrap()
    }

    fn attribute(&mut self, ty: &str, arguments: Vec<AttributeValue>) -> &mut CustomAttribute {
        self.ty.custom_attributes.push(CustomAttribute {
            ty: self.data.parse_type(ty),
            arguments,
            named: Default::default(),
        });
        self.ty.custom_attributes.last_mut().unwrap()
    }
}

fn add(data: &mut MergeModData, name: &str, fill: impl FnOnce(&mut Make)) {
    let (namespace, name) = name.rsplit_once('.').unwrap_or(("", name));
    let ty = data.new_type(namespace, name);
    let mut make = Make { data, ty };
    fill(&mut make);
    let ty = make.ty;
    data.added_type_defintions.push(ty);
}

/// Every type refers to one after it.
fn example() -> MergeModData {
    let mut data = MergeModData::new("MyMod");
    data.code_file = Some("libmymod.so".into());
    let enumerator = "System.Collections.Generic.IEnumerator`1<MyMod.Pair>";
    add(&mut data, "MyMod.Child", |ty| {
        ty.ty.flags = 0x10_0001;
        ty.parent("MyMod.Base");
        ty.interface(enumerator);
        ty.field("partner", "MyMod.Base", 6);
        ty.field("maybe", "System.Nullable`1<MyMod.Pair>", 6);
        let list = "System.Collections.Generic.List`1<MyMod.Child>[]";
        ty.field("all", list, 22);
        let pair = "MyMod.Pair";
        ty.method("get_Current", 2534, pair, Some("a"), Some(enumerator));
        let base = Some("System.Collections.IEnumerator");
        ty.method("MoveNext", 486, "bool", Some("b"), base);
        let base = Some("System.IDisposable");
        ty.method("Dispose", 486, "void", Some("c"), base);
        ty.method("ToString", 198, "string", Some("d"), Some("MyMod.Base"));
        let own = ty.data.definition_of(ty.ty.byval_type).unwrap();
        let mut methods = ty.data.method_descriptions.iter();
        let get = methods.position(|m| m.defining_type == own && m.name == "get_Current");
        ty.ty.properties.push(AddedProperty {
            name: "Current".into(),
            get,
            set: None,
            attrs: 0,
            token: 0,
            custom_attributes: Vec::new(),
        });
    });
    add(&mut data, "MyMod.Pair", |ty| {
        ty.ty.flags = 0x10_0109;
        ty.ty.bitfield = IS_VALUE_TYPE;
        ty.field("a", "byte", 6);
        ty.field("b", "double", 6);
        ty.field("Zero", "MyMod.Pair", 22);
    });
    add(&mut data, "MyMod.Base", |ty| {
        ty.ty.flags = 0x10_0001;
        ty.ty.native_size = 20;
        let arguments = vec![
            AttributeValue::String("old".into()),
            AttributeValue::Bool(true),
        ];
        ty.attribute("System.ObsoleteAttribute", arguments);
        ty.field("child", "MyMod.Child", 6);
        ty.field("n", "int32", 6);
        let object = Some("System.Object");
        ty.method("Finalize", 196, "void", Some("e"), object);
        let value = ty.data.parse_type("int32&");
        let value = AddedParameter {
            name: "value".into(),
            token: 0,
            ty: ty.data.with_attrs(value, 2),
            default_val: None,
            custom_attributes: Vec::new(),
        };
        let mine = ty.method("Mine", 454, "void", Some("f"), None);
        mine.parameters.push(value);
    });
    data
}

fn json(data: &MergeModData) -> String {
    String::from_utf8(data.serialize().unwrap()).unwrap()
}

fn find<'a>(builder: &'a Builder, name: &str) -> (i32, &'a TypeDefinition) {
    let class = builder.find_class("MyMod", name).unwrap();
    (class, builder.definition(class))
}

/// What il2cpp would read: the new file and the changed tables.
#[test]
fn adds_types() {
    let Some(game) = Game::load() else { return };
    merge_log::init("QMerge");
    let (registration, code) = game.registrations();
    let (base_modules, base_types) = unsafe { ((*code).module_count, (*registration).type_count) };
    let example = json(&example());
    let broken = example.replace("MyMod", "Broken");
    let broken = broken.replace("IDisposable", "NoSuchThing");
    // Only works after the one that it needs
    let mut dependent = MergeModData::new("First");
    add(&mut dependent, "GrandChild", |ty| {
        ty.parent("MyMod.Child");
        ty.field("x", "byte", 6);
    });
    let manifests = [
        ("first.json", json(&dependent)),
        ("broken.json", broken),
        ("mod.json", r#"{ "_QPVersion": "1.2.0" }"#.into()),
        ("mymod.json", example),
    ]
    .map(|(name, text)| (name.to_owned(), text));
    let file = unsafe { add_types(game.metadata(), &game.image, &manifests) };
    let builder = unsafe { read(file.unwrap().unwrap(), registration, code) };
    let metadata = &builder.metadata;

    assert_eq!(builder.find_class("Broken", "Base"), None);
    assert!(
        !metadata
            .images
            .iter()
            .any(|i| metadata.string(i.name) == "Broken.dll")
    );
    assert!(unsafe { (*registration).type_count } > base_types);

    let sizes = |class: i32| unsafe { **(*registration).sizes.add(class as usize) };
    let offsets = |class: i32, count: usize| unsafe {
        let start = *(*registration).field_offsets.add(class as usize);
        std::slice::from_raw_parts(start, count).to_vec()
    };
    let (pair, pair_type) = find(&builder, "Pair");
    assert_eq!(offsets(pair, 3), [16, 24, 0]);
    assert_eq!((sizes(pair).instance, sizes(pair).statics), (32, 16));
    let (base, base_type) = find(&builder, "Base");
    assert_eq!(offsets(base, 2), [16, 24]);
    // 28, aligned to 32, and 20 more, aligned
    assert_eq!(sizes(base).instance, 56);
    let (child, child_type) = find(&builder, "Child");
    // Nullable<Pair>: a bool, padding, and the pair
    assert_eq!(offsets(child, 3), [56, 64, 0]);
    assert_eq!((sizes(child).instance, sizes(child).statics), (88, 8));
    let grand_child = builder.find_class("", "GrandChild").unwrap();
    assert_eq!(
        (offsets(grand_child, 1), sizes(grand_child).instance),
        (vec![88], 96)
    );

    // Finalize is inherited, by the bit and by the vtable
    let slot = |ty: &TypeDefinition, slot: u16| {
        metadata.vtable_methods[ty.vtable_start as usize + slot as usize]
    };
    let method = |class: i32, name: &str| {
        let mut methods = builder.methods(class);
        methods
            .find(|(_, m)| metadata.string(m.name) == name)
            .unwrap()
    };
    let (finalize, info) = method(base, "Finalize");
    let grand_child_type = builder.definition(grand_child);
    for ty in [base_type, child_type, grand_child_type] {
        assert_eq!(slot(ty, info.slot), encode_method(finalize));
        assert_ne!(ty.bitfield & HAS_FINALIZER, 0);
    }
    assert_eq!(pair_type.bitfield & HAS_FINALIZER, 0);
    let (to_string, info) = method(child, "ToString");
    assert_eq!(slot(grand_child_type, info.slot), encode_method(to_string));
    let (mine, info) = method(base, "Mine");
    assert_eq!(slot(child_type, info.slot), encode_method(mine));

    // The interfaces that IEnumerator<T> extends came along
    let interfaces: Vec<String> = (0..child_type.interfaces_count as usize)
        .map(|i| metadata.interfaces[child_type.interfaces_start as usize + i].0)
        .map(|ty| builder.name(builder.class_of(ty).unwrap()))
        .collect();
    assert_eq!(
        interfaces,
        [
            "System.Collections.Generic.IEnumerator`1",
            "System.IDisposable",
            "System.Collections.IEnumerator"
        ]
    );
    let (move_next, info) = method(child, "MoveNext");
    assert_eq!(slot(child_type, info.slot), encode_method(move_next));

    // What the game already has is not made twice
    let nullable = builder.find_class("System", "Nullable`1").unwrap();
    let field = metadata.fields[child_type.field_start as usize + 1].ty;
    assert_eq!(builder.class_of(field), Ok(nullable));

    // The code: every method has a stub at the row of its token
    let modules = unsafe {
        let code = &*code;
        std::slice::from_raw_parts(code.modules, code.module_count as usize)
    };
    assert_eq!(modules.len() as u32, base_modules + 2);
    // MyMod is before First, which needs it
    let module = unsafe { &**modules.iter().rev().nth(1).unwrap() };
    assert_eq!(
        unsafe { std::ffi::CStr::from_ptr(module.name) },
        c"MyMod.dll"
    );
    assert_eq!(module.method_count, 6);
    for i in 0..6 {
        unsafe {
            assert!(!(*module.methods.add(i)).is_null());
            assert!((*module.invoker_indices.add(i) as u32) < (*code).invoker_count);
        }
    }
    // [Obsolete("old", true)] as il2cpp reads it
    let image = metadata.images.iter().rev().nth(1).unwrap();
    let ranges = &metadata.attribute_ranges[image.attribute_start as usize..];
    assert_eq!(
        (image.attribute_count, ranges[0].token),
        (1, base_type.token)
    );
    let data = &metadata.attribute_data.data[ranges[0].start as usize..ranges[1].start as usize];
    let constructor = i32::from_le_bytes(data[1..5].try_into().unwrap());
    let constructor = &metadata.methods[constructor as usize];
    assert_eq!(constructor.parameter_count, 2);
    assert_eq!(
        builder.name(constructor.declaring_type),
        "System.ObsoleteAttribute"
    );
    assert_eq!(
        data[5..],
        [2, 0, 0, kind::STRING, 6, b'o', b'l', b'd', kind::BOOLEAN, 1]
    );
}

#[test]
fn rejects_what_would_corrupt_the_game() {
    let Some(game) = Game::load() else { return };
    let mut builder = game.builder();
    let before = (builder.metadata.clone(), builder.types.len());
    let mut error = |fill: fn(&mut MergeModData)| {
        let mut data = MergeModData::new("A");
        data.code_file = Some("a.so".into());
        fill(&mut data);
        let mut errors = loader::load_all(&mut builder, &[data]);
        assert!(
            before == (builder.metadata.clone(), builder.types.len()),
            "not undone"
        );
        errors.pop().expect("an error").1
    };
    type Case = (&'static str, fn(&mut MergeModData));
    let cases: [Case; 19] = [
        ("its own parent", |data| {
            add(data, "A", |ty| ty.parent("B"));
            add(data, "B", |ty| ty.parent("A"));
        }),
        ("holds itself", |data| {
            add(data, "S", |ty| {
                ty.ty.bitfield = IS_VALUE_TYPE;
                ty.field("s", "S", 6);
            })
        }),
        ("No.Such not found", |data| {
            add(data, "A", |ty| ty.parent("No.Such"))
        }),
        ("System.String not found in Other.dll", |data| {
            add(data, "A", |ty| ty.field("a", "string", 6));
            data.image_descriptions.push(ImageDescription {
                name: "Other.dll".into(),
            });
            let mut types = data.type_def_descriptions.iter_mut();
            types.find(|ty| ty.name == "String").unwrap().image = Some(1);
        }),
        ("already is a type", |data| {
            add(data, "A", |_| {});
            add(data, "A", |_| {});
        }),
        ("already is a type", |data| {
            add(data, "System.String", |_| {})
        }),
        ("is no interface", |data| {
            add(data, "A", |ty| ty.interface("System.String"))
        }),
        ("takes 1 type", |data| {
            let ty_name = "System.Nullable`1<int32,int32>";
            add(data, "A", |ty| ty.field("a", ty_name, 6))
        }),
        ("no virtual method System.Object::GetType", |data| {
            add(data, "A", |ty| {
                ty.method("GetType", 0, "void", None, Some("System.Object"));
            })
        }),
        ("neither inherits nor", |data| {
            add(data, "A", |ty| {
                ty.method("Dispose", 0, "void", None, Some("System.IDisposable"));
            })
        }),
        ("no constructor", |data| {
            add(data, "A", |ty| {
                let one = AttributeValue::Number(1.into());
                ty.attribute("System.ObsoleteAttribute", vec![one]);
            })
        }),
        (
            "attribute System.ObsoleteAttribute: there is no field or settable",
            |data| {
                add(data, "A", |ty| {
                    let attribute = ty.attribute("System.ObsoleteAttribute", vec![]);
                    attribute.named.insert("No".into(), AttributeValue::Null);
                })
            },
        ),
        ("there is no type_description 99", |data| {
            add(data, "A", |ty| ty.ty.interfaces.push(99))
        }),
        ("there is no type_description 99", |data| {
            add(data, "A", |ty| {
                ty.field("a", "int32", 6);
                ty.ty.fields[0].ty = 99;
            })
        }),
        ("there is no method_description 99", |data| {
            add(data, "A", |ty| {
                ty.method("M", 0, "void", None, None).overrides = Some(99);
            })
        }),
        ("the type has no method System.String::get_Length", |data| {
            add(data, "A", |ty| {
                let length = MethodDescription {
                    defining_type: ty.data.type_def("System", "String"),
                    name: "get_Length".into(),
                    params: Vec::new(),
                    return_ty: ty.data.parse_type("int32"),
                    num_gen_params: 0,
                };
                ty.ty.properties.push(AddedProperty {
                    name: "Length".into(),
                    get: Some(ty.data.add_method(length)),
                    set: None,
                    attrs: 0,
                    token: 0,
                    custom_attributes: Vec::new(),
                });
            })
        }),
        ("there is no code_file", |data| {
            data.code_file = None;
            add(data, "A", |ty| {
                ty.method("M", 0, "void", Some("m"), None);
            })
        }),
        ("has to be A.dll", |data| {
            data.added_image.name = "B.dll".into()
        }),
        ("compiled from C# is not supported", |data| {
            data.added_string_literals.push("text".into())
        }),
    ];
    for (expected, fill) in cases {
        let error = error(fill);
        assert!(error.contains(expected), "{expected}\n{error}");
    }
}
