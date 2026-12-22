//! Declare C# types in Rust. qmerge adds them to the game before it starts, so
//! C# finds them like its own, even though the mod is opened much later.
//!
//! ```ignore
//! use qmerge_rs::{libil2cpp::Gc, merge_type};
//!
//! merge_type! {
//!     #[merge("MyMod", "MyMod.UI")]                    // assembly, namespace
//!     pub class Panel : bs_cordl::Zenject::Context, bs_cordl::System::IDisposable {
//!         #[attribute(bs_cordl::Zenject::InjectAttribute(Id = "root"))]
//!         root: Gc<bs_cordl::UnityEngine::Transform>,
//!         speed: f32 = 1.5,
//!         static open_panels: i32 = 0,
//!         #[merge(native)] cache: HashMap<i32, String> = HashMap::new(),
//!     }
//!     export impl Panel {
//!         fn _ctor(&mut self, speed: f32) : base() { self.speed = speed; }
//!         fn Awake(&mut self) { Self::set_open_panels(Self::open_panels() + 1); }
//!         virtual fn Describe(&self) -> i32 { 1 }
//!     }
//!     trait impl IDisposable for Panel { fn Dispose(&self) {} }
//! }
//! impl Drop for Panel { fn drop(&mut self) {} }     // when the GC collects it
//!
//! let panel: Gc<Panel> = Panel::New(2.0)?;
//! ```
//!
//! Ordinary Rust, such as a plain `impl Panel`, goes outside of the block. After
//! each build, `qmerge-gen libmymod.so` writes the manifest that has to be next
//! to the library in the qmod.
//!
//! # Types
//!
//! - `class` is a reference type, `struct` a value type. After the colon come the
//!   parent and the interfaces, as paths or as strings (`"System.IDisposable"`).
//!   A `struct` has interfaces only. A class with fields needs its parent as a
//!   path.
//! - An object is always held as [`Gc<T>`](libil2cpp::Gc). The name in C# comes
//!   from the [`Type`](libil2cpp::Type) impl. For a Rust type without one, name it:
//!   `#[merge(type = "Ns.Name")]`, on a field or a parameter.
//! - `#[merge("Assembly", "Namespace", name = "Name", sealed)]` on the type. The
//!   assembly is the crate's name by default.
//! - `#[merge(name = "..", private)]` on a field or a method. Flag words are added
//!   to the default, one for the access replaces `public`, and
//!   `flags = public | 0x20` replaces everything.
//! - `#[attribute(Path::To::Attribute(1, Name = value))]` is a C# attribute, on
//!   anything. With `property:` in front, on a `get_X` or `set_X`, it is one of the
//!   property.
//!
//! # Fields
//!
//! - In a class, a field that is not a primitive is stored as a [`Field<T>`]:
//!   read it with `*self.root`, write it with `self.root.set(value)`.
//! - `static count: i32` makes `Panel::count()` and `Panel::set_count(value)`.
//! - `#[merge(native)]` fields hold any Rust type, and C# does not see them. They
//!   come last. The GC does not see them either: put an object there in a
//!   [`SafePtr`](libil2cpp::SafePtr).
//! - Default values are set by the constructor. Native fields without one start
//!   as `Default::default()`.
//!
//! # Methods
//!
//! - `export impl` has the methods that C# can call. Without a `self` they are
//!   static. `get_X() -> T` and `set_X(value: T)` make the property `X`.
//! - `trait impl Name for Type` overrides methods of the parent, or implements an
//!   interface. The trait is matched with the base by its last name, and may end
//!   in `_Methods`. `#[merge(overrides = "Ns.Type::Method")]` does the same for
//!   one method in an `export impl`.
//! - `virtual fn` can be overridden, in Rust and in C#. Calling a virtual method
//!   from Rust runs the version of the object's own class, and returns a
//!   [`Result`](libil2cpp::Result), as it may throw. `self.base_Name()` runs the
//!   parent's version.
//! - A method may return a `Result<T>`: C# sees a `T`, and `Err` is thrown. A panic
//!   ends the game.
//! - `fn _ctor(&mut self, ..)` is the constructor, and makes `Type::New(..)`. More of
//!   them need a name and `#[merge(constructor)]`: `fn with_x` makes `New_with_x`. A
//!   class without any gets one without parameters. `fn _cctor()` is the static
//!   constructor.
//!
//! A mod has to be built with `panic = "unwind"`, which is the default.
//!
//! Before the mod's library is open, none of its methods can run. C# only gets
//! there if it uses the type before the first scene. For that, put the mod into
//! `early_mods`.

pub use libil2cpp;
pub use qmerge_macros::merge_type;

use std::ops::Deref;

/// A field of a C# object. Unity's incremental GC has to know when a reference is
/// written, so writing takes a function.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Field<T>(T);

impl<T> Field<T> {
    pub fn set(&mut self, value: T) {
        self.0 = value;
        libil2cpp::write_barrier(&mut self.0);
    }
}

impl<T: Copy> Field<T> {
    pub fn get(&self) -> T {
        self.0
    }
}

impl<T> Deref for Field<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// For the code that `merge_type!` writes.
#[doc(hidden)]
pub mod __private;
