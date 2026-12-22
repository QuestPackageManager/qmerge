# Merge Applier Mod for Android

Loaded by [scotland2](https://github.com/sc2ad/scotland2) as an early mod. QuestLoader is not
supported any more. Needs the mod [paper2_scotland2](https://github.com/Fernthedev/paperlog),
which writes its log to logcat and to `/sdcard/ModData/<game>/logs2`.

## Compiling

Requires ndk 22 or lower

The bindings are made from the headers of Unity 2019.4.28f1: set `UNITY_EDITORS` to the
directory with that editor, and `ANDROID_NDK_HOME`. `qpm2` downloads the library of
paper to link with.
```
cargo ndk -t arm64-v8a build
```

## Creating xref traces

```
xref_gen data/libil2cpp.dbg.2019.4.28f1.so --il2cpp-metadata data/global-metadata.2019.4.28f1.dat --ignore-sections il2cpp --graph --ghidra
```