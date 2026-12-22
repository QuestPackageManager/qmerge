# qmerge: specification

Describes the code in `native/`. Version 0.1.0, `merge_data_version` 1.

qmerge lets a mod add C# types to a Unity game that was compiled with il2cpp. The types
are declared in Rust and added to il2cpp's metadata before il2cpp reads it, so C# sees them
as the game's own: `AddComponent`, Zenject, reflection and overrides work.

**Supported:** Android on arm64, il2cpp metadata version 39 (Unity 6), mods loaded by
scotland2. Other metadata versions are refused with a message in the log.

**Not verified:** nothing has run in a game on a headset yet. §8 lists what is tested.

## 1. Overview

```text
  ON YOUR PC                                      IN THE GAME

  merge_type! { class Panel .. }                  libqmerge.so: setup
        │                                               │  hooks one function of il2cpp
        │ cargo ndk build                               v
        v                                         il2cpp starts
  libmymod.so                                           │  qmerge reads all manifests, and
  (the methods, and a description of each type)         │  creates the types with stubs for
        │                                               │  their methods
        │ qmerge-gen libmymod.so                        v
        v                                         first scene: libmymod.so is opened
  libmymod.json ───────── in the qmod ────────>         │
  (everything qmerge has to know)                       v
                                                  first call of a method: its stub finds
                                                  it in libmymod.so
```

The manifest exists because the types have to be created long before most mods are opened.

| Directory | Crate | What it is |
| --- | --- | --- |
| `metadata` | `qmerge-metadata` | reads il2cpp's metadata v39, adds types and lays them out; knows nothing of mods |
| `runtime` | `qmerge-runtime` | `libqmerge.so`, the mod that creates the types |
| `api` | `qmerge-rs` | what mods depend on: `merge_type!`, `Field<T>`, `libil2cpp` |
| `macros` | `qmerge-macros` | the implementation of `merge_type!` |
| `gen` | `qmerge-gen` | the command that writes a library's manifest |
| [`../log`](../log) | `merge_log` | logging, through paper. The C# pipeline shares it |
| [`../data`](../data) | `merge_data` | the manifest format, as serde structs. The C# pipeline shares it |
| `examples/test_mod` | `test_mod` | an example, and the subject of the tests |

`native/` is a Cargo workspace with its own lockfile and a pinned nightly toolchain, which `libil2cpp` needs.

## 2. `merge_type!`

One block declares one type. Anything that C# should not see, such as a plain `impl`, is
ordinary Rust outside of the block.

```rust
merge_type! {
    #[merge("MyMod", "MyMod.UI")]
    pub class Panel : bs_cordl::Zenject::Context, bs_cordl::System::IDisposable {
        #[attribute(bs_cordl::Zenject::InjectAttribute(Id = "root"))]
        root: Gc<bs_cordl::UnityEngine::Transform>,
        speed: f32 = 1.5,
        static open_panels: i32 = 0,
        #[merge(native)] cache: HashMap<i32, String> = HashMap::new(),
    }
    export impl Panel {
        fn _ctor(&mut self, speed: f32) : base() { self.speed = speed; }
        fn Awake(&mut self) { .. }
        virtual fn Describe(&self) -> i32 { 1 }
    }
    trait impl IDisposable for Panel { fn Dispose(&self) { .. } }
}
impl Drop for Panel { fn drop(&mut self) { .. } }
```

### 2.1 Grammar

```text
block   = attrs vis ("class" | "struct") Name [":" base {"," base}] (fields | ";") {impl}
base    = path | "string"
fields  = "{" [field {"," field}] "}"
field   = attrs vis ["static"] name ":" type ["=" expression]
impl    = attrs "export" "impl" Name "{" {method} "}"
        | attrs "trait" "impl" Trait "for" Name "{" {method} "}"
method  = attrs vis ["virtual"] signature [":" "base" "(" arguments ")"] body
```

- `class` is a reference type, `struct` a value type. Declared types cannot be generic.
- The first base of a `class` is its parent, `System.Object` if there is none. The rest are
  interfaces. All bases of a `struct` are interfaces.
- Every interface needs its `trait impl`.
- The macro reports all errors that it finds in a block, not only the first.

### 2.2 Options

`#[merge(..)]` takes these:

| On | Option | Default |
| --- | --- | --- |
| type | `assembly`, `namespace`; the first two strings without a key mean these | the crate's name with `_` for `-`; none |
| | `name` | the Rust name |
| | `runtime_namespace = path`, a function that returns the namespace to look the class up in | `namespace` |
| | flags | `public beforefieldinit`; a `struct` adds `sequential_layout sealed` |
| field | `name`, `type` | the Rust name; from the Rust type |
| | flags | `public` |
| | `native` | a field that C# sees |
| method | `name` | the Rust name |
| | `overrides = "Ns.Type::Method"` | from the `trait impl` |
| | `constructor` | only `_ctor` is one |
| | flags | §2.5 |
| parameter | `type` | from the Rust type |

Flags are words (`sealed`, `private`, `final`, ..). They are added to the default, except that
an access word replaces the access. `flags = public | 0x20` replaces everything. An unknown
word is an error that lists the known ones.

`#[attribute(Type(1, "a", Name = value))]` puts a C# attribute on a type, field, method or
parameter. With `property:` in front, on a `get_X` or `set_X`, it goes on the property.
Values are literals, `null`, `typeof(Type)`, arrays of these, and `value as Type`, which an
`object` parameter may need.

### 2.3 Type names

A type's C# name comes from its `libil2cpp::Type` impl, which the types of `bs_cordl`,
`libil2cpp` and `merge_type!` have. The macro cannot see those names, so it writes constant
expressions and the compiler fills them in. Aliases and renamed imports therefore work.

| Rust | Type |
| --- | --- |
| `i32`, `f32`, `bool`, `usize`, .. | `int32`, `float`, `bool`, `uintptr`, .. |
| `Gc<T>`, `NonNullGc<T>` | the name of `T` |
| `Gc<Il2CppArray<T>>` | `T[]` |
| `ByRef<T>`, `ByRefMut<T>` | `T&` |
| `*const T`, `*mut T`; for `c_void` | `T*`; `void*` |
| `List_1<i32>` | ``System.Collections.Generic.List`1<int32>`` |
| `Self` | the declared type |
| anything with `#[merge(type = "Ns.Name")]`, or `type = path` | that name |

These are compile errors:

- a type without a `Type` impl or a `type` option
- a class held by value: it has to be a `Gc<T>`
- an alias that hides generic arguments, as only the source has them
- `&T`, Rust arrays, tuples, and `char`, which has 4 bytes in Rust and 2 in C#

### 2.4 Fields

```text
  an object:  │ parent, with the header │ C# fields │ native fields │ "are they set" │
              │<─────── il2cpp's size ─────────────>│<──────── native_size ────────>│
```

- The struct is `repr(C)` and starts with its parent, or with the object header. The other
  fields keep the order of the source. A class with fields needs its parent as a path, as
  Rust has to know its size.
- **C# fields.** In a class, all but primitives are stored as `Field<T>`: read with
  `*self.root` or `self.root.get()`, written with `self.root.set(value)`, which tells Unity's
  incremental GC. Primitives, and the fields of a `struct`, are plain.
- **Static fields** are il2cpp's. `static count: i32` makes `Panel::count()` and
  `Panel::set_count(value)`, both of which run the static constructor if it has not run.
- **Native fields** hold any Rust type, only in a class, and come after the C# fields. C# does
  not see them and the GC does not scan them, so an object in one has to be a `SafePtr<T>`.
- **Default values** are set by the constructor. Native fields without one get
  `Default::default()`. A `struct` with default values needs a `_ctor`.

### 2.5 Methods

| Written as | Flags besides `public hidebysig` |
| --- | --- |
| `fn` in an `export impl` | none |
| `virtual fn` | `virtual newslot` |
| `#[merge(overrides = "..")] fn` | `virtual` |
| `trait impl` of the parent | `virtual` |
| `trait impl` of an interface | `virtual final newslot` |

- A method without a `self` is static. In a class, `self` by value is an error.
- A `trait impl` belongs to the base with the same last name, ignoring a `_Methods` at the
  end. If none has the same number of generic arguments (`IList_1`), a base that only
  differs in that number is taken, if there is just one.
- `get_X() -> T` and `set_X(value: T)` also declare the property `X`, and get `specialname`.
- A method may return `libil2cpp::Result<T>`. C# sees a `T`, and an `Err` is thrown.
- A panic prints its message and ends the game, as it must not unwind into C#. Exceptions
  need the panic strategy `unwind`, Rust's default.
- Errors: methods that are generic, `async`, `unsafe` or variadic, and virtual ones without a
  `self`.

**Calls from Rust** to a virtual method of a class go through il2cpp, so an override in a
subclass runs, in whichever language:

| Call | Runs | Returns |
| --- | --- | --- |
| `panel.Describe()`, a `virtual` or overriding method of an `export impl` | the version of the object's own class | `Result<T>` |
| a method of a `trait impl` | the same | what the trait says; without a `Result`, an exception is a panic |
| `self.base_Name()`, made for each override of a parent's method | the parent's version | `Result<T>` |
| any other method | the body, directly | what you wrote |

### 2.6 Constructors and finalizers

`fn _ctor(&mut self, ..) : base(..)` is a constructor, and makes `Panel::New(..)`, which
returns `Result<Gc<Panel>>`, or `Result<Self>` for a `struct`. Any further ones need a name of
their own and `#[merge(constructor)]`: `fn with_size` makes `New_with_size`. A class without a
constructor gets one without parameters. In a class with a parent, a constructor does this:

1. native fields, then the default values of C# fields
2. the parent's constructor that takes the types of the `base(..)` arguments; `base()` may be
   left out
3. the body

`fn _cctor()` is the static constructor. Default values of static fields are set before its
body, and are enough to make one.

If the compiler says that a class has something to drop (`impl Drop`, or a native field that
does), it gets a `Finalize`. That drops the object as a Rust value, then calls the parent's
`Finalize`. Writing `Finalize` by hand is an error, and so is `Drop` on a `struct`, which C#
copies freely.

il2cpp can make an object without running its constructor. Every method and the finalizer
therefore set the native fields first if they are not set, also those of declared parents.

### 2.7 What else a type gets

- `MERGE_NAMESPACE`, `MERGE_NAME`, `merge_class()`, and `libil2cpp::Type`
- `Deref` to a parent given as a path; `AsRef` and `AsMut` to it, to `Il2CppObject`, and to
  the interfaces given as paths

### 2.8 What the library exports

`P` is `__qmerge_<assembly>_<namespace>_<name>`, with `_` for everything but letters and digits.

| Symbol | Contents |
| --- | --- |
| `P_<method>`, `P_<Trait>_<method>` | the `extern "C-unwind"` function that il2cpp calls |
| `P_Finalize` | the finalizer of any class, used only if there is something to drop |
| `P__info`, in the section `.qmerge` | the description: one line of JSON with the native size, whether to drop, and a manifest (§4) with only this type |
| `P__hash` | the FNV-1a 64 of that line without its end, as 16 hexadecimal digits and a NUL |

## 3. `qmerge-gen`

```sh
qmerge-gen target/aarch64-linux-android/release/libmymod.so --out <directory>
```

Run it after each build. It reads the section `.qmerge`, which survives stripping, and joins
the types' tables. It writes `libmymod.json`, or one `libmymod.<assembly>.json` per assembly
if there are several. Types are sorted by name, so the same source gives the same file. It
fails if the library declares no types, or comes from an incompatible version of
`qmerge-rs`.

## 4. The manifest

One JSON file with the types that one library adds to one assembly. It is the
`MergeModData` that the C# pipeline of qmerge uses too, in the crate `merge_data`:
[`data/src/lib.rs`](../data/src/lib.rs) is the reference. Unknown keys are errors.

Types, methods and generic instances are entries of tables, and refer to each other by
their position, from 0.

```json
{
  "merge_data_version": 1,
  "code_file": "libmymod.so",
  "image_descriptions": [{ "name": "MyMod.dll" }],
  "type_def_descriptions": [
    { "image": 0, "namespace": "MyMod", "name": "Panel" },
    { "namespace": "UnityEngine", "name": "MonoBehaviour" },
    { "namespace": "System", "name": "IDisposable" },
    { "namespace": "System", "name": "Int32" },
    { "namespace": "System", "name": "Void" }
  ],
  "type_descriptions": [
    { "data": { "TypeDefIdx": 0 } },
    { "data": { "TypeDefIdx": 0 }, "by_ref": true },
    { "data": { "TypeDefIdx": 1 } },
    { "data": { "TypeDefIdx": 2 } },
    { "data": { "TypeDefIdx": 3 }, "attrs": 6 },
    { "data": { "TypeDefIdx": 4 } }
  ],
  "method_descriptions": [{ "defining_type": 2, "name": "Dispose", "return_ty": 5 }],
  "added_assembly": { "name": "MyMod" },
  "added_image": { "name": "MyMod.dll" },
  "added_type_defintions": [{
    "namespace": "MyMod", "name": "Panel", "flags": 1048577,
    "byval_type": 0, "byref_type": 1, "element_type": 0,
    "parent_type": 2, "interfaces": [3],
    "fields": [{ "name": "count", "ty": 4 }],
    "methods": [{ "name": "Dispose", "declaring_type": 0, "return_ty": 5, "flags": 486,
                  "symbol": "panel_dispose", "overrides": 0 }]
  }]
}
```

### 4.1 Tables

| Table | An entry |
| --- | --- |
| `image_descriptions` | `name`\*, such as `mscorlib.dll` |
| `type_def_descriptions` | a class: `name`\*, `namespace`, `decl_type` (the class it is nested in), `image` |
| `type_descriptions` | a type: `data`\*, `ty`, `by_ref`, `attrs` (of the field or parameter that has this type) |
| `generic_class_insts` | `class`\*, and `context`\* with `class`, an index into `generic_instances` |
| `generic_instances` | `types`\*, the type arguments |
| `method_descriptions` | `defining_type`\* (a class), `name`\*, `params`, `return_ty`\* |

- A class without an `image` is looked for in all of them. `merge_type!` does not know the
  images of the game's types, so it only gives that of its own.
- `data` is `{"TypeDefIdx": class}`, `{"TypeIdx": type}` for a pointer (`ty` 15) or array
  (`ty` 29), or `{"GenericClass": instance}` (`ty` 21).

### 4.2 The rest

| Object | Keys |
| --- | --- |
| file | `merge_data_version`\* (1), `code_file`, the tables, `added_assembly`\*, `added_image`\* (`<assembly>.dll`), `added_type_defintions`\* |
| type | `namespace`, `name`\*, `byval_type`\*, `byref_type`\*, `element_type`\* (the type itself, and a `ref` to it), `parent_type`, `interfaces`, `flags`\*, `bitfield`, `native_size`, `hash`, `hash_symbol`, `fields`, `methods`, `properties`, `custom_attributes` |
| field | `name`\*, `ty`\*, `custom_attributes` |
| method | `name`\*, `declaring_type`\*, `return_ty`\*, `parameters`, `flags`\*, `iflags`, `symbol`, `overrides`, `custom_attributes` |
| parameter | `name`, `ty`\*, `custom_attributes` |
| property | `name`\*, `get`, `set` (methods of the type), `attrs`, `custom_attributes` |
| custom attribute | `ty`\*, `arguments`, `named` |

\* required. The others are none, zero or empty if left out.

- `flags`, `iflags` and `attrs` are the numbers of ECMA-335. An interface has 0x20 in its
  `flags`, a value type 1 in its `bitfield`.
- Without a `parent_type`, it is `System.Object`, `System.ValueType` for a value type, and
  none for an interface.
- `native_size` is a number of bytes to add to each object, for native fields.
- `hash_symbol` names a NUL-terminated string in the library that has to equal `hash` (§6).
- `symbol` needs a `code_file`. A method without a `symbol` has no body.
- `overrides` is an entry of `method_descriptions`.
- Values in a custom attribute are JSON values, `{"type_of": type}`, or
  `{"ty": type, "value": ..}` to give the type of a value.

### 4.3 What is left out

- Tokens, slots, vtables and interface offsets depend on the game. The runtime works them
  out. It numbers tokens itself, and ignores those in a file, as it does `slot`.
- `dependencies`, `load_before` and `load_after` are the C# pipeline's, and have no effect
  here: the order of manifests does not matter (§5.2).
- The runtime rejects a manifest with what it does not support instead of ignoring it:
  generic, nested and `enum` types, events, constants, finished vtables, and the usage lists
  and string literals of code that il2cpp compiled.

## 5. Creating the types

### 5.1 When

`setup` replaces the start of il2cpp's `LoadMetadataFile` with a jump, and keeps the original
callable. When il2cpp calls it, qmerge loads the file, adds the types, and returns the
changed copy. At that point il2cpp has only stored where its other tables are, so those are
changed in place, and one hook is enough.

None of this is exported. The function is found by its use of the string
`global-metadata.dat`, the tables by contents that agree with the counts in the metadata.
Each has to have exactly one match. The hook refuses a function whose first four instructions
cannot be moved, as after a hook by another mod.

If any of this fails, the error is logged and the game starts without added types.

### 5.2 Which manifests

All `*.json` files in `libs`, `early_mods` and `mods` of the modloader's directory
(`/sdcard/ModData/<game>/Modloader`), ordered by path. Files without a `"merge_data_version"` are
ignored, as mods have other JSON files too.

- **A manifest creates all of its types or none.** Its error is logged, and the others load.
- Types may refer to each other in any order, also across manifests: what fails is tried
  again as long as others succeed. References in both directions work only within one.
- An assembly name can be used once. A second manifest with it is rejected, also if it is
  that of a game's assembly.

A manifest is rejected for, among others: a type that exists already or is not found, a parent
that is the type itself, a `struct` that holds itself, a parent that is a generic instance, an
interface that is none, an override of a method that is not virtual or not inherited, and an
attribute without a fitting constructor.

### 5.3 What a type gets

- The interfaces of its parent, its own, and all that those extend.
- The parent's vtable, then slots for new interfaces, then one for each virtual method without
  `overrides`. An override takes the slot of the closest ancestor's method with that name and
  number of parameters, and with several, the same types.
- Finalization by il2cpp, if it or an ancestor overrides `System.Object::Finalize`.
- Fields in the order of the manifest, aligned as in C, starting after the parent's whole
  size. That is where Rust puts them. Objects are a multiple of 8 bytes.

A generic instance that the game has already is reused, so that `List<int>` stays one class.

## 6. Calling the methods

il2cpp copies method pointers at the start, when the library is not open yet. Each method
therefore gets a stub, which jumps to an address that is replaced on the first call:

```text
  first call:   stub ──> resolve: find the library, compare the hash, find the symbol ──> method
  later calls:  stub ──> method
```

- The library is looked for among the open ones, by its file name. qmerge never opens it, as a
  second copy would have its own variables.
- All registers that can hold an argument are kept, so any signature works.
- **These end the game**, with a message that names the method, as there is no result to
  return: the library is not open, the hash differs, or the symbol is missing.
- A different hash means that the manifest is from another build, and that sizes may be wrong.

C# only calls a method before the library is open if it uses the type before the first scene.
A mod for which that matters goes into `early_mods`.

Virtual calls on a `struct` pass the boxed object, so their vtable entry goes through a
second stub that passes the value. Reflection, Unity messages and Zenject call through an
invoker, which reads the signature from the method and places the arguments by the arm64
calling convention. One invoker serves all added methods, and exceptions pass through it.

## 7. Packaging

| qmod | Files |
| --- | --- |
| qmerge | `libqmerge.so` in `modFiles`, so that it is set up before il2cpp starts; a dependency on `paper2_scotland2`, whose library it links with |
| a mod | its library in `lateModFiles` or `modFiles`; its manifests through `fileCopies` to `/sdcard/ModData/<game>/Modloader/mods/`; a dependency on `qmerge` |

`scripts/qmod.sh` makes both for the example, in `target/qmod`. `GAME` sets the package, by
default Beat Saber's.

qmerge cannot be installed together with the Merge qmod, as both hook `LoadMetadataFile`.

Messages go through [paper](https://github.com/Fernthedev/paperlog) under the tag `QMerge`: each
created type, and every error. They are in logcat, and in `/sdcard/ModData/<game>/logs2/QMerge.log`.
Before qmerge ends the game, it waits until paper has written the reason.

## 8. Tests

| Part | How it is tested |
| --- | --- |
| tables | an unchanged metadata file of a real game is written back byte for byte; the hook's target and the tables are found in its `libil2cpp.so` |
| layout | sizes and offsets computed for the game's own types equal Unity's, except types that use their parent's tail padding, which Rust does not do either, and four special types of il2cpp |
| loader | interfaces, vtables, finalizers, attributes and layouts are read back from the result; bad manifests are rejected and undone |
| macro | a table of wrong blocks and their messages |
| from macro to loader | the example's manifests load into the real game's metadata, with the offsets and sizes that Rust has |
| generated code | the example runs on the PC in a stand-in for il2cpp: constructors, default values, exceptions, virtual and base calls, finalizers, structs |
| stubs, invoker, hook | run in an arm64 emulator, with a library opened after its stubs were made |

```sh
cargo test                  # without the crates that need libil2cpp
cargo test --workspace      # needs clang, qpm2 and g++
runtime/tests/arm64.sh      # needs Docker, and rustup target add aarch64-unknown-linux-gnu
```

Tests with the real game need its `global-metadata.dat` and `libil2cpp.so`, from brocolib next to
this repository or from `QMERGE_FIXTURE`. **Without them they pass without testing anything**,
which they only say with `-- --nocapture`.

To be checked on a headset:

1. qmerge's `setup` finds and hooks the function, and the game starts.
2. Added types are found by C#, and `AddComponent` works on one.
3. Methods of a mod in `mods`, and of one in `early_mods`, are called.
4. Finalizers run, and references in fields survive the incremental GC.

## 9. Limits

- No declared generic types, generic methods, or generic parents.
- `merge_type!` cannot declare interfaces or events. A manifest can declare interfaces.
- There is no help for passing a Rust closure as a delegate or an iterator as a coroutine.
- Types come from manifests only. A mod cannot add one from code.
