# cadf

Open CAD file format (`.cadf`) specification, `no_std + alloc` runtime engine, and conformance CLI.

## Status

`0.2.0` builds on the ratified CADF v0.1 container specification ([docs/spec-v0.1-ledger.md](docs/spec-v0.1-ledger.md)) with v0.2 storage codecs ([docs/spec-v0.2-storage-codecs-ledger.md](docs/spec-v0.2-storage-codecs-ledger.md)) and extended CAD entities ([docs/spec-v0.2-extended-entities-ledger.md](docs/spec-v0.2-extended-entities-ledger.md)):

- **Dual-Slot 4 KiB Superblock & Tail TOC**: O(1) crash-safe generation recovery, `xxHash3-64` integrity verification, O(1) `extensions_required` capability gating, and layered DoS budgets (`try_reserve_exact`, `WorkBudget`, hydration caps, TOCTOU checks).
- **Adaptive `0.1` / `0.2` Container Format**: Core-only documents continue to emit byte-identical `FormatVersion(0, 1)` containers; documents using v0.2 extended tables or entities automatically emit `FormatVersion(0, 2)` (`CXTB` + `CTIL v2`).
- **Zero-Unsafe & Portable**: `#![forbid(unsafe_code)]`, `no_std + alloc` core (compiles for `wasm32-unknown-unknown`), optional `std` atomic `safe_write` + CLI, and optional pure-Rust `lz4_flex` (`ByteStreamSplit + LZ4`) compression with IEEE-754 bit-exactness.
- **v0.2 Storage & Archival Codecs**: Crash-safe incremental `AppendLogWriter`, optional lossless `Pcodec` (`0x10`) numerical tile compression, and `Zstd` (`0x03`) archival compression (`ruzstd` for `no_std`/WASM decode, native `zstd` for `std`).
- **2D/3D SoA Schema & 2-Tier Hilbert Spatial Tiling**: 7 core tables, UTF-8 `STRINGS` pool, 12 core CAD entities plus v0.2 extended tables (`DimStyle`, `MLeaderStyle`, `TableStyle`) and extended entities (`Dimension`, `Viewport`, `Ray`, `XLine`, `Leader`, `MLeader`, `Table`), Tier 0 oversized/unbounded + Tier 1 Hilbert-clustered tiles with intra-tile `(draw_order, entity_id)` sorting, `rtc_origin`, `LayerSummary` bitmasks, and flat `PackedRTree`.
- **Cross-Version Extension Safety**: `CustomEntityEnvelope` foreign-transform tracking, `BindingKind` / `OnDeletePolicy` GC, `target_fingerprint` stale-binding detection, and iterative cycle-safe `Hard`/`Soft` `refs[]` `PURGE` protection.
- **Conformance CLI**: Zero-dependency `cadf` binary providing `verify`, `doctor`, `inspect` (`git textconv`), and `diff` (structural and `--semantic`, ignoring disposable cache chunks).
- **Runtime Enhancements**:
  - **Context-Aware AABB**: `Entity::aabb_with_context` and `partition_space_*_with_context` expand `BlockInsert` (including `MINSERT` arrays) and `Text` bounds accurately using `CoreTables` and `StringPool`.
  - **Stable Hilbert Prefix Bucketing**: Power-of-2 quantized grid cells and deterministic `tile_slot` allocation keep unrelated tile chunk IDs stable across localized edits for verbatim compressed-chunk reuse.
  - **Lazy Partial Tile & Blob Loading**: `IndexedReader<S>` eagerly loads only structural metadata and per-space `PackedRTree` indices (`0` spatial tile, blob, or cache bytes read on open), then lazily decodes only intersecting visible tiles (`query_space_tiles`, `load_tile`, `load_combined_tile`, `query_and_merge`, `query_and_merge_filtered`) and requested blobs/caches (`load_blob`, `load_disposable_cache`).

## Feature Flags

- `default = ["std", "lz4"]`
- `std`: enables `FileSource`, crash-safe atomic `safe_write`, `Document::open_path`/`save_to_path`, and the `cadf` CLI binary.
- `lz4`: enables `CodecId::ByteStreamSplitLz4` via pure-Rust `lz4_flex` (zero transitive dependencies).
- `codec-pco`: enables `CodecId::Pcodec` (`0x10`) lossless numerical tile compression (`std`).
- `codec-zstd`: enables pure-Rust `Zstd` (`0x03`) decode via `ruzstd` (`no_std + alloc` / WASM compatible).
- `codec-zstd-native`: enables native `Zstd` (`0x03`) encode/decode via `zstd` (`std`, non-WASM).

## Rust Usage

```rust
use cadf::{
    diff_containers, verify_container, CodecId, Color, CommonProps, Document, Entity,
    EntityGeometry, IdGenerator, Layer, LayerFlags, LayerId, Limits, Linetype, LinetypeId,
    SliceSource, SnapshotWriteOptions, SpaceId,
};

let mut doc = Document::new();
let layer_name = doc.strings.intern("0").expect("intern");
let lt_name = doc.strings.intern("CONTINUOUS").expect("intern");
let lt_desc = doc.strings.intern("Solid").expect("intern");
doc.tables.linetypes.push(Linetype {
    id: LinetypeId(0),
    name: lt_name,
    description: lt_desc,
    dashes: Vec::new(),
});
doc.tables.layers.push(Layer {
    id: LayerId(0),
    name: layer_name,
    color: Color::Index(7),
    linetype_id: LinetypeId(0),
    lineweight: 25,
    flags: LayerFlags::PLOTTABLE,
});

let mut ids = IdGenerator::new(1);
doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
    common: CommonProps::new(ids.next_id(), 10, LayerId(0)),
    geometry: EntityGeometry::Line {
        start: [0.0, 0.0, 0.0],
        end: [100.0, 50.0, 0.0],
    },
});

let (bytes, _stats) = doc
    .encode_to_vec(CodecId::ByteStreamSplitLz4, &SnapshotWriteOptions::default())
    .expect("encode");

let report = verify_container(&SliceSource::new(&bytes), Limits::default());
assert!(report.ok);

let diff = diff_containers(
    &SliceSource::new(&bytes),
    &SliceSource::new(&bytes),
    Limits::default(),
)
.expect("diff");
assert!(diff.identical);
```

## Conformance CLI

```sh
cadf verify drawing.cadf
cadf doctor drawing.cadf
cadf inspect drawing.cadf
cadf diff before.cadf after.cadf
```

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
