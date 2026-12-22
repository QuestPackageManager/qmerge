//! Against the files of a real game, see `common`. Without them these tests do
//! nothing.

mod common;

use common::{Game, read};
use qmerge_metadata::builder::Builder;
use qmerge_metadata::image::arm64;
use qmerge_metadata::layout;
use qmerge_metadata::raw::*;

#[test]
fn an_unchanged_file_is_written_the_same() {
    let Some(game) = Game::load() else { return };
    let builder = game.builder();
    let written = builder.metadata.write(builder.types.len());
    let original = unsafe { std::slice::from_raw_parts(game.metadata(), written.len()) };
    assert!(game.file.len() * 8 - written.len() < 8, "another length");
    assert!(written == original);
}

#[test]
fn finds_the_function_to_hook() {
    let Some(game) = Game::load() else { return };
    let function = unsafe { game.image.load_metadata_file() }.unwrap();
    let code = unsafe { std::slice::from_raw_parts(function, 128) };
    assert!(
        code[..4].iter().all(|&i| arm64::is_movable(i)),
        "{:x?}",
        &code[..4]
    );
    // It appends the directory "Metadata"
    let mentions = (0..64).filter_map(|i| arm64::address(&code[i..], function.addr() + i * 4));
    let texts = mentions.filter(|a| game.image.data.iter().any(|r| r.contains(a)));
    let is_directory = |a: usize| unsafe {
        let text = std::ptr::with_exposed_provenance::<[u8; 9]>(a);
        &text.read() == b"Metadata\0"
    };
    assert!(texts.into_iter().any(is_directory));
}

/// The rules are those of Unity, for all types that have a layout which added
/// types can have too.
#[test]
fn lays_the_games_own_types_out_like_unity() {
    let Some(game) = Game::load() else { return };
    let builder = game.builder();
    let registration = unsafe { &*game.registrations().0 };
    let (mut same, mut in_padding, mut different) = (0, 0, Vec::new());
    for class in 0..builder.metadata.type_definitions.len() as i32 {
        let ty = builder.definition(class);
        let special = ty.flags & attrs::TYPE_LAYOUT_MASK == attrs::TYPE_EXPLICIT_LAYOUT
            || ty.generic_container != -1
            || ty.flags & attrs::TYPE_INTERFACE != 0
            || ty.bitfield >> 10 & 3 != 3;
        let (unity_size, unity_offsets) = unsafe {
            let size = &**registration.sizes.add(class as usize);
            (
                size.instance,
                *registration.field_offsets.add(class as usize),
            )
        };
        if special || unity_size == 0 {
            continue;
        }
        let Ok((size, offsets)) = layout::recompute(&builder, registration, class) else {
            continue;
        };
        let instance_fields = (0..ty.field_count as usize).filter(|&i| {
            let field = &builder.metadata.fields[ty.field_start as usize + i];
            builder.ty(field.ty).attrs() & (attrs::FIELD_STATIC | attrs::FIELD_LITERAL) == 0
        });
        // Unity puts fields into the tail padding of the parent. Added types
        // do not: Rust cannot, for a struct with the parent as its first field.
        let parent_size = builder.parent(class).map_or(0, |parent| unsafe {
            (**registration.sizes.add(parent as usize)).instance
        });
        let mut positions = instance_fields
            .clone()
            .map(|i| unsafe { *unity_offsets.add(i) });
        if positions.any(|at| (at as u32) < parent_size) {
            in_padding += 1;
            continue;
        }
        let offsets_same = instance_fields
            .into_iter()
            .all(|i| unsafe { *unity_offsets.add(i) } == offsets[i]);
        if size == unity_size && offsets_same {
            same += 1;
        } else {
            let name = builder.name(class);
            if name != "<Module>" {
                let unity: Vec<i32> = (0..offsets.len())
                    .map(|i| unsafe { *unity_offsets.add(i) })
                    .collect();
                different.push(format!(
                    "{name}: {size} {offsets:?}, Unity {unity_size} {unity:?}"
                ));
            }
        }
    }
    eprintln!(
        "{same} the same, {in_padding} in padding, {} not: {:#?}",
        different.len(),
        &different[..different.len().min(15)]
    );
    // Those that il2cpp itself gives a size
    let special = ["System.Array:", "System.__Il2Cpp", "Unity.IL2CPP.Metadata."];
    different.retain(|d| !special.iter().any(|s| d.starts_with(s)));
    assert!(same > 5000 && different.is_empty());
}

#[test]
fn adds_a_type() {
    let Some(game) = Game::load() else { return };
    let (registration, code) = game.registrations();
    let mut builder = game.builder();
    let system = |builder: &Builder, name| {
        let class = builder.find_class("System", name).unwrap();
        builder.definition(class).byval_type
    };
    let object = system(&builder, "Object");
    let (byte, long) = (system(&builder, "Byte"), system(&builder, "Int64"));

    let module = builder.add_assembly("Added").unwrap();
    let class = builder.declare(module, "Added", "Type", false, 1).unwrap();
    builder.define(class, object, &[]).unwrap();
    builder.add_field(module, class, "small", byte);
    builder.add_field(module, class, "large", long);
    assert!(builder.declare(module, "Added", "Type", false, 1).is_err());
    // Without a trace
    let mark = builder.mark();
    let dropped = builder.add_assembly("Dropped").unwrap();
    builder.declare(dropped, "", "Dropped", false, 1).unwrap();
    builder.reset(&mark);

    let file = unsafe { builder.finish(registration, code) }.unwrap();
    let builder = unsafe { read(file, registration, code) };
    assert_eq!(builder.find_class("", "Dropped"), None);
    assert_eq!(builder.find_class("Added", "Type"), Some(class));
    let ty = builder.definition(class);
    let names = (0..ty.field_count as usize).map(|i| {
        let field = &builder.metadata.fields[ty.field_start as usize + i];
        builder.metadata.string(field.name)
    });
    assert_eq!(names.collect::<Vec<_>>(), ["small", "large"]);
    unsafe {
        let offsets = *(*registration).field_offsets.add(class as usize);
        assert_eq!((*offsets, *offsets.add(1)), (16, 24));
        let size = **(*registration).sizes.add(class as usize);
        assert_eq!(size.instance, 32);
    }
}
