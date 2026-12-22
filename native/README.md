# qmerge, the Rust side

**A proof of concept**: tested on a PC and in an emulator, not on a headset yet.

Declare C# types in Rust, for mods of Unity 6 games (il2cpp metadata v39) on
Android. qmerge adds them to the game before it starts, so C# sees them as its
own: `AddComponent`, Zenject, reflection and overrides all work.

```rust
use qmerge_rs::{libil2cpp::Gc, merge_type};

merge_type! {
    #[merge("MyMod", "MyMod.UI")]                       // assembly, namespace
    pub class Panel : bs_cordl::Zenject::Context, bs_cordl::System::IDisposable {
        root: Gc<bs_cordl::UnityEngine::Transform>,
        speed: f32 = 1.5,
        static open_panels: i32 = 0,
        #[merge(native)] cache: HashMap<i32, String>,   // any Rust type, hidden from C#
    }
    export impl Panel {
        fn _ctor(&mut self, speed: f32) : base() { self.speed = speed; }
        fn Awake(&mut self) { .. }
    }
    trait impl IDisposable for Panel { fn Dispose(&self) { .. } }
}
impl Drop for Panel { fn drop(&mut self) { .. } }       // when the GC collects it
```

The [documentation of `qmerge-rs`](api/src/lib.rs) describes all of it, and
[test_mod](examples/test_mod/src/lib.rs) uses nearly all of it. [SPEC.md](SPEC.md) specifies the
whole of qmerge.

## Using it

1. Depend on `qmerge-rs`, and build the mod as a `cdylib` with `cargo ndk`.
2. After each build, write the manifest:

   ```sh
   cargo run -p qmerge-gen -- path/to/libmymod.so --out .
   ```

3. In the qmod, depend on `qmerge`. The library goes into `lateModFiles` (or
   `modFiles`), and the manifest through `fileCopies` to
   `/sdcard/ModData/<game>/Modloader/mods/`.

[`scripts/qmod.sh`](scripts/qmod.sh) does this for the example, and makes the qmod
of qmerge itself.

**Remove the Merge qmod first.** Both replace the same function of il2cpp.

## How it works

```text
  cargo build            qmerge-gen           il2cpp starts           first call
  ─────┬─────────────────────┬──────────────────────┬──────────────────────┬────> time
       │                     │                      │                      │
  merge_type! puts     reads them from the    qmerge reads all       the stub finds the
  a description of     library, and writes    manifests and adds     function in the mod's
  each type into       mymod.json             the types. Methods     library, which was
  the library                                 are stubs              opened long after
```

| Crate | |
| --- | --- |
| [`metadata`](metadata/src/lib.rs) (`qmerge-metadata`) | il2cpp's metadata v39: reading it, and adding types |
| `runtime` | `libqmerge.so`, the mod that adds the types of manifests |
| `api` (`qmerge-rs`), `macros` | `merge_type!`, and what its code needs |
| `gen` (`qmerge-gen`) | from the library to the manifest |
| [`../log`](../log/src/lib.rs) (`merge_log`) | logging through paper |
| [`../data`](../data/src/lib.rs) (`merge_data`) | the format of the manifest: `MergeModData` as JSON, which the C# pipeline writes too. Any language may write one |

- A manifest with an error creates none of its types. The others still load, and
  the log says what is wrong: `adb logcat -s QMerge`, or
  `/sdcard/ModData/<game>/logs2/QMerge.log`. Both come from
  [paper](https://github.com/Fernthedev/paperlog), which qmerge depends on.
- A manifest from another build of the library ends the game at the first call,
  with a message to run `qmerge-gen` again. Otherwise it would corrupt memory.
- So does a call before the library is open, which only happens if C# uses the type
  before the first scene. A mod in `modFiles` is open by then.

## Tests

```sh
cargo test                  # all but the crates that need libil2cpp
cargo test --workspace      # needs clang, qpm2 and g++
runtime/tests/arm64.sh      # the assembly, in an emulator. Needs Docker
```

Some tests need `global-metadata.dat` and `libil2cpp.so` of a real game with metadata
v39. They are skipped unless `QMERGE_FIXTURE` is their directory, or brocolib is
checked out next to this repository.

## Differences from merge-rs

- No `build.rs`: `qmerge-gen` runs on the finished library.
- Names come from the `Type` impls, so aliases and renamed imports work.
- `parent`, `implements`, `ty`, `attributes`, `type_enum` and so on are gone. The
  error messages say what to write instead.
- A class with fields needs its parent as a path, not as a string.
- `virtual fn` always gets a slot of its own, like in C#. There is no `new fn`.
- In a class, fields other than primitives are a `Field<T>`, written with `set`.

Not there yet: closures as delegates, coroutines, declaring interfaces and generic types
in Rust, and declaring types from code instead of a manifest.
