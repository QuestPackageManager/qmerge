//! From `merge_type!` to the tables of a real game. il2cpp has to lay the
//! objects out as Rust does.

#[path = "../../../metadata/tests/common/mod.rs"]
mod common;
mod library;

use common::{Game, read};
use qmerge::builder::HAS_FINALIZER;
use std::mem::{offset_of, size_of};
use test_mod::{BigCounter, Hit, ScoreCounter};

#[test]
fn il2cpp_and_rust_agree() {
    let Some(game) = Game::load() else { return };
    // The reason, if a type is missing
    merge_log::init("QMerge");
    let (registration, code) = game.registrations();
    let manifests: Vec<_> = library::manifests()
        .iter()
        .map(|m| {
            (
                m.added_assembly.name.clone(),
                serde_json::to_string(m).unwrap(),
            )
        })
        .collect();
    let file = unsafe { qmerge::add_types(game.metadata(), &game.image, &manifests) };
    let builder = unsafe { read(file.unwrap().unwrap(), registration, code) };

    let class = |namespace: &str, name: &str| {
        let class = builder.find_class(namespace, name);
        class.unwrap_or_else(|| panic!("no type was created for {name}"))
    };
    let size = |class: i32| unsafe { (**(*registration).sizes.add(class as usize)).instance };
    let offsets = |class: i32, count: usize| unsafe {
        let start = *(*registration).field_offsets.add(class as usize);
        std::slice::from_raw_parts(start, count).to_vec()
    };

    let counter = class("TestMod.Scoring", "ScoreCounter");
    assert_eq!(size(counter) as usize, size_of::<ScoreCounter>());
    let expected = [
        offset_of!(ScoreCounter, label),
        offset_of!(ScoreCounter, hits),
        offset_of!(ScoreCounter, last),
        offset_of!(ScoreCounter, rival),
        offset_of!(ScoreCounter, all),
        offset_of!(ScoreCounter, multiplier),
    ];
    assert_eq!(offsets(counter, 6), expected.map(|offset| offset as i32));

    let big = class("TestMod.Scoring", "BigCounter");
    assert_eq!(size(big) as usize, size_of::<BigCounter>());
    assert_eq!(offsets(big, 1), [offset_of!(BigCounter, factor) as i32]);

    // Those of a struct include the header that it has in a box
    let hit = class("TestMod.Scoring", "Hit");
    assert_eq!(size(hit) as usize, 16 + size_of::<Hit>());

    let finalized = |class: i32| builder.definition(class).bitfield & HAS_FINALIZER != 0;
    assert!(finalized(counter) && finalized(big));
    assert!(!finalized(class("", "Marker")) && !finalized(class("TestMod", "Component")));
}
