//! An example of everything `merge_type!` can do. Real mods use the types of
//! `bs_cordl`; the ones in [`game`] stand in for it, so that this builds quickly.
//!
//! ```sh
//! cargo ndk -t arm64-v8a build --release -p test_mod
//! cargo run -p qmerge-gen -- target/aarch64-linux-android/release/libtest_mod.so
//! ```

#![allow(non_snake_case, non_camel_case_types)]

use game::{IComparable_1_Methods, IDisposable_Methods, List_1, Object_Methods};
use qmerge_rs::libil2cpp::{Gc, Il2CppArray, Il2CppException, Il2CppString, Result};
use qmerge_rs::merge_type;
use std::collections::HashMap;

pub mod game;

merge_type! {
    /// How well a note was hit.
    #[merge("TestMod", "TestMod.Scoring", serializable)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Hit : game::IComparable_1<Hit> {
        pub note: i32,
        pub accuracy: f32,
    }

    export impl Hit {
        fn _ctor(&mut self, note: i32) {
            self.note = note;
            self.accuracy = 1.0;
        }

        pub fn IsPerfect(&self) -> bool {
            self.accuracy >= 1.0
        }
    }

    trait impl IComparable_1_Methods<Hit> for Hit {
        fn CompareTo(&self, other: Hit) -> i32 {
            self.note.cmp(&other.note) as i32
        }
    }
}

merge_type! {
    #[merge("TestMod", "TestMod.Scoring")]
    pub class ScoreCounter : game::Object, game::IDisposable {
        pub label: Gc<Il2CppString>,
        pub hits: Gc<List_1<Hit>>,
        pub last: Hit,
        /// Two types may refer to each other
        pub rival: Gc<BigCounter>,
        pub all: Gc<Il2CppArray<Gc<Self>>>,
        #[attribute("UnityEngine.RangeAttribute"(0, 1.5))]
        pub multiplier: f32 = 1.5,
        #[merge(private)]
        combo: i32,
        pub static alive: i32 = 0,
        #[merge(native)]
        names: HashMap<i32, String> = HashMap::from([(0, "first".into())]),
        #[merge(native)]
        history: Vec<f32>,
    }

    export impl ScoreCounter {
        fn _ctor(&mut self, label: Gc<Il2CppString>) : base() {
            self.label.set(label);
            Self::set_alive(Self::alive() + 1);
        }

        #[merge(constructor)]
        fn with_combo(&mut self, combo: i32) {
            self.combo = combo;
            Self::set_alive(Self::alive() + 1);
        }

        pub fn OnHit(&mut self, accuracy: f32) -> i32 {
            self.combo += 1;
            self.history.push(accuracy);
            self.history.len() as i32
        }

        pub fn NameLength(&self, index: i32) -> Result<i32> {
            match self.names.get(&index) {
                Some(name) => Ok(name.len() as i32),
                None => Err(Il2CppException::argument("no such name")),
            }
        }

        /// The property `Combo`
        #[attribute(property: "System.ObsoleteAttribute"("use the event"))]
        pub fn get_Combo(&self) -> i32 {
            self.combo
        }

        pub fn set_Combo(&mut self, value: i32) {
            self.combo = value;
        }

        pub fn Largest(#[merge(type = "System.IntPtr")] _data: *const u8, count: i32) -> i64 {
            i64::from(count)
        }

        /// Runs the version of the other object's own class.
        pub fn Versus(&self, other: Gc<Self>) -> Result<i32> {
            Ok(other.Points(1)? - self.Points(1)?)
        }

        /// The same through the trait, which has no `Result`.
        pub fn SameHash(&self, other: Gc<Self>) -> bool {
            Object_Methods::GetHashCode(&*other) == Object_Methods::GetHashCode(self)
        }

        pub fn Create(factor: i32) -> Result<Gc<BigCounter>> {
            BigCounter::New(factor)
        }

        pub virtual fn Points(&self, bonus: i32) -> i32 {
            self.combo * 10 + bonus
        }
    }

    trait impl Object_Methods for ScoreCounter {
        fn GetHashCode(&self) -> i32 {
            self.combo
        }
    }

    trait impl IDisposable_Methods for ScoreCounter {
        fn Dispose(&self) {}
    }
}

impl Drop for ScoreCounter {
    fn drop(&mut self) {
        Self::set_alive(Self::alive() - 1);
    }
}

merge_type! {
    /// Inherits a declared type, and its native fields.
    #[merge("TestMod", "TestMod.Scoring", sealed)]
    pub class BigCounter : ScoreCounter {
        pub factor: i32 = 2,
        #[merge(native)]
        log: Option<String>,
    }

    export impl BigCounter {
        fn _ctor(&mut self, factor: i32) : base(factor * 100) {
            self.factor = factor;
        }

        #[merge(overrides = "TestMod.Scoring.ScoreCounter::Points")]
        pub fn Points(&self, bonus: i32) -> Result<i32> {
            Ok(self.base_Points(bonus)? * self.factor)
        }

        pub fn Log(&mut self) -> i32 {
            let log = self.log.get_or_insert_default();
            log.push('x');
            log.len() as i32
        }
    }
}

merge_type! {
    /// Into the assembly that is called like the crate. There is nothing to drop.
    pub class Marker;
}

merge_type! {
    #[merge(namespace = "TestMod")]
    pub class Component : "UnityEngine.MonoBehaviour";

    export impl Component {
        /// Unity finds this by its name.
        fn Awake(&mut self) {}
    }
}
