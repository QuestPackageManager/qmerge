# il2cpp metadata v39

[`qmerge-metadata`](metadata/src/lib.rs) reads the metadata of Unity 6 games, adds types to
it, and lays them out like Unity does. It does not load mods: that is up to its users.

```sh
cargo test
```

Most tests need `global-metadata.dat` and `libil2cpp.so` of a real game with metadata v39.
They are skipped unless `QMERGE_FIXTURE` is their directory, or brocolib is checked out next
to this repository.
