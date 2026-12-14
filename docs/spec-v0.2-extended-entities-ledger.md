# CADF Track 2A Final Plan Ledger — SpanLane Branding Cleanup & v0.2 Phase 2 Extended CAD Entities (`01M8GTQS39`)

- **Status**: Revised after Adversarial Zero-Gap Pass 1 (`G1`–`G8` resolved); ready for Pass 2 (`feat/track2a-v02-branding`, worktree `/Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a`)
- **Clean-Main Invariant**: `/Volumes/SSD-512G-Mac/business/cad/cadf` (`main`) MUST remain 100% unmodified throughout Track 2A execution.
- **Parent Specification**: `01M8GTQS2KXEB4YQ5AREA8K8XB` (`CADF v0.2 Format Extensions: Append-Log Writer, Archival Codecs, and Extended CAD Entities`)
- **Target Task**: `01M8GTQS394H32TCQ6BEP7A8XD` (`01M8GTQS39` — `v0.2: Extended CAD Entities (Dimension, DimStyle, Viewport, Leader, MLeader, Table, Ray, XLine)`)
- **Governance Basis**: Manager Dispatch #546 (user-ratified `app_spanlane` identifier root, Option A for `V02-D1`..`V02-D7`, and Memo #123 8-point technical locks)
- **Release Hold**: Crate versions bump to `0.2.0` on the Track 2A worktree branch; git tag `v0.2.0`, `crates.io` publication, and downstream `spanlane-cad` dependency bump are strictly held for explicit user sign-off. Historical tag `v0.1.1` MUST NEVER be moved or re-tagged.

---

## Surface Coverage Matrix

Every file tracked by `git ls-files` in `/Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a` (102 tracked files) plus this ledger file (103 surfaces total) is accounted for below.

| Surface | Status | Evidence / Rationale |
| --- | --- | --- |
| `.github/workflows/ci.yml` (`[.]github/workflows/ci.yml`) | Audited | [ci.yml](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/.github/workflows/ci.yml#L1-L126): Line 2 has stale `techton7/cadf` comment; S0 updates comment to `spanlane/cadf` and S1/S2 preserve all Rust/WASM/no_std/bench/lint jobs. |
| `.gitignore` (`[.]gitignore`) | Audited | [.gitignore](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/.gitignore#L1-L4): Ignore rules audited; no branding or v0.2 build artifact gaps. |
| `Cargo.toml` | Audited | [Cargo.toml](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/Cargo.toml#L1-L39): Lines 3, 5, 8, 9 hold `0.1.1`, `GoCoder <gocoder7@gmail.com>`, `techton7/cadf`, and redundant `homepage`. S0 updates branding, removes `homepage`, bumps to `0.2.0`; S1 adds zero new dependencies. |
| `LICENSE-APACHE` | Audited | [LICENSE-APACHE](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/LICENSE-APACHE#L1-L176): Standard Apache-2.0 boilerplate with zero Techton/GoCoder references; unchanged. |
| `LICENSE-MIT` | Audited | [LICENSE-MIT](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/LICENSE-MIT#L1-L21): Line 3 has `Copyright (c) 2026 Techton`; S0 updates to `Copyright (c) 2026 SpanLane`. |
| `README.md` | Audited | [README.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/README.md#L1-L94): Describes `0.1.0`/`0.1.1` only; S0/S1 update status and v0.2 extended entity / adaptive format overview. |
| `adapters/arx/CMakeLists.txt` | Audited | [CMakeLists.txt](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/CMakeLists.txt#L1-L261): Standalone C++17 ARX/BRX build matrix; S3 ensures new/updated source units and `cadf.h` ABI v2 compile cleanly on ARX and BRX. |
| `adapters/arx/README.md` | Audited | [README.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/README.md#L1-L42): Adapter build guide audited; S3 updates supported entity/ABI v2 notes if applicable without altering public CLI contracts. |
| `adapters/arx/packaging/PackageContents.xml.in` | Audited | [PackageContents.xml.in](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/PackageContents.xml.in#L1-L155): Lines 12-16 carry `UpgradeCode="{C4E19A72-8B35-4D1F-A6C2-1F9E4B8D2A73}"`, `Name="Techton7"`, `Url="https://github.com/techton7/cadf"`, `Email="gocoder7@gmail.com"`. S0 rebrands to SpanLane while preserving `UpgradeCode` and `ProductCode`. |
| `adapters/arx/packaging/macos/install_bricscad_autoload.sh` | Audited | [install_bricscad_autoload.sh](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/macos/install_bricscad_autoload.sh#L1-L134): Clean of old branding (`CADF.bundle` path); verified by `bash -n`. |
| `adapters/arx/packaging/macos/launcher/Info.plist.in` | Audited | [Info.plist.in](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/macos/launcher/Info.plist.in#L1-L64): Lines 13, 32, 59 use `org.techton7.cadf.launcher` and `org.techton7.cadf`; S0 updates to `app.spanlane.cadf.launcher` and UTI `app.spanlane.cadf`. |
| `adapters/arx/packaging/macos/launcher/main.mm` | Audited | [main.mm](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/macos/launcher/main.mm#L1-L327): macOS launcher binary; zero old branding tokens; unchanged. |
| `adapters/arx/packaging/macos/package_macos.sh` | Audited | [package_macos.sh](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/macos/package_macos.sh#L1-L333): Lines 255-289 use `org.techton7.cadf.adapter.bundle` and `org.techton7.cadf.adapter.launcher`; S0 updates all 10 occurrences to `app.spanlane.cadf.adapter.bundle` and `app.spanlane.cadf.adapter.launcher`. |
| `adapters/arx/packaging/windows/CADFAdapter.wxs` | Audited | [CADFAdapter.wxs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/windows/CADFAdapter.wxs#L1-L91): Lines 7, 9, 25 have `Manufacturer="Techton7"`, `UpgradeCode="C4E19A72-8B35-4D1F-A6C2-1F9E4B8D2A73"`, `Techton7Dir`. S0 rebrands to `SpanLane`/`SpanLaneDir` while preserving `UpgradeCode` and all 5 component GUIDs verbatim. |
| `adapters/arx/packaging/windows/launcher/CMakeLists.txt` | Audited | [CMakeLists.txt](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/windows/launcher/CMakeLists.txt#L1-L13): Windows launcher CMake config; zero old branding; unchanged. |
| `adapters/arx/packaging/windows/launcher/main.cpp` | Audited | [main.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/windows/launcher/main.cpp#L1-L274): Windows `.cadf` launcher; uses `CADF.AutoCAD.1`/`CADF.BricsCAD.1`; zero old branding; unchanged. |
| `adapters/arx/packaging/windows/launcher/register_file_assoc.ps1` | Audited | [register_file_assoc.ps1](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/windows/launcher/register_file_assoc.ps1#L1-L59): HKCU OpenWithProgids registration script; zero old branding; unchanged. |
| `adapters/arx/packaging/windows/package_windows.ps1` | Audited | [package_windows.ps1](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/windows/package_windows.ps1#L1-L176): Windows MSI/ZIP packager; invokes `CADFAdapter.wxs`; zero old branding; unchanged. |
| `adapters/arx/packaging/windows/register_bricscad_demandload.ps1` | Audited | [register_bricscad_demandload.ps1](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/packaging/windows/register_bricscad_demandload.ps1#L1-L69): BricsCAD DemandLoad script; zero old branding; unchanged. |
| `adapters/arx/resources/Info.plist` | Audited | [Info.plist](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/resources/Info.plist#L1-L22): Lines 10 and 18 contain `org.techton7.cadf.adapter` and stale `0.1.0`; S0 updates to `app.spanlane.cadf.adapter` and `0.2.0`. |
| `adapters/arx/scripts/build_macos.sh` | Audited | [build_macos.sh](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/scripts/build_macos.sh#L1-L98): macOS ARX/BRX build driver; S3 verifies ARX 25 and BRX 24/25 builds using NVMe `CARGO_TARGET_DIR` override. |
| `adapters/arx/scripts/build_windows.ps1` | Audited | [build_windows.ps1](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/scripts/build_windows.ps1#L1-L72): Windows ARX/BRX build driver; S3 invokes via `mutagen-remote` for ARX and BRX compilation. |
| `adapters/arx/scripts/run_4host_regression.py` | Audited | [run_4host_regression.py](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/scripts/run_4host_regression.py#L1-L190): 4-host round-trip verification harness; S3 extends fixture verification for v0.2 extended entities. |
| `adapters/arx/src/doc_lifecycle.cpp` | Audited | [doc_lifecycle.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/doc_lifecycle.cpp#L1-L485): MDI/QSAVE/SAVEAS/DBMOD lifecycle reactors; ABI-compatible with `cadf.h` v2; audited for zero breaking changes. |
| `adapters/arx/src/doc_lifecycle.hpp` | Audited | [doc_lifecycle.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/doc_lifecycle.hpp#L1-L31): Header for lifecycle reactors; unchanged. |
| `adapters/arx/src/entry.cpp` | Audited | [entry.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/entry.cpp#L1-L350): ARX/BRX entrypoint & command registration (`CADFOPEN`/`CADFSAVE`/`CADFSAVEAS`); currently has no `cadf_abi_version()` guard, so S3 adds `cadf_abi_version() == CADF_ABI_VERSION` (`2`) validation in `kInitAppMsg`. |
| `adapters/arx/src/exporter.cpp` | Audited | [exporter.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/exporter.cpp#L1-L1528): Host->CADF exporter; S3 adds `DimStyle`/`MLeaderStyle`/`TableStyle` export, 7 v0.2 entities, `AcDbTable`-before-`AcDbBlockReference` cast order, and `Viewport::number() == 1` skip. |
| `adapters/arx/src/exporter.hpp` | Audited | [exporter.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/exporter.hpp#L1-L17): Exporter interface header; audited, unchanged signature. |
| `adapters/arx/src/file_dialogs.cpp` | Audited | [file_dialogs.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/file_dialogs.cpp#L1-L143): Native file picker dialogs; unchanged. |
| `adapters/arx/src/file_dialogs.hpp` | Audited | [file_dialogs.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/file_dialogs.hpp#L1-L35): File dialog header; unchanged. |
| `adapters/arx/src/host_compat.cpp` | Audited | [host_compat.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/host_compat.cpp#L1-L71): ARX/BRX compatibility shims; S3 adds BRX `const` `CellEdgeMask` / `AcDbTableStyle` / `ACHAR*` helpers as needed. |
| `adapters/arx/src/host_compat.hpp` | Audited | [host_compat.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/host_compat.hpp#L1-L30): Compatibility header; S3 declares ARX/BRX table/mleader shim helpers. |
| `adapters/arx/src/host_headers.hpp` | Audited | [host_headers.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/host_headers.hpp#L1-L54): SDK include guard; S3 adds `dbdim.h`, `dbray.h`, `dbxline.h`, `dblead.h`, `dbmleader.h`, `dbmleaderstyle.h`, `dbtable.h`, and conditional `dbTableStyle.h` / `AcDb/AcDbTableStyle.h`. |
| `adapters/arx/src/importer.cpp` | Audited | [importer.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/importer.cpp#L1-L1415): CADF->Host importer; S3 adds `DimStyle`/`MLeaderStyle`/`TableStyle` import, 7 v0.2 batch readers, `suppressRegenerateTable`, and 2-pass post-linker for viewport clip/layer overrides & leader annotations. |
| `adapters/arx/src/importer.hpp` | Audited | [importer.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/importer.hpp#L1-L17): Importer interface header; unchanged signature. |
| `adapters/arx/src/session_store.cpp` | Audited | [session_store.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/session_store.cpp#L1-L192): Per-document session map; unchanged. |
| `adapters/arx/src/session_store.hpp` | Audited | [session_store.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/session_store.hpp#L1-L78): Session store header; unchanged. |
| `adapters/arx/src/sidecar.cpp` | Audited | [sidecar.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/sidecar.cpp#L1-L390): D2 Host-DB `CSDC` sidecar reader/writer; audited for v0.2 custom entity / handle compatibility. |
| `adapters/arx/src/sidecar.hpp` | Audited | [sidecar.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/sidecar.hpp#L1-L64): Sidecar header; unchanged. |
| `adapters/arx/src/utf8_conv.cpp` | Audited | [utf8_conv.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/utf8_conv.cpp#L1-L186): UTF-8 <-> `ACHAR*` conversions; reused for all v0.2 text/style names (`DIMPOST`, table cell text, mleader strings). |
| `adapters/arx/src/utf8_conv.hpp` | Audited | [utf8_conv.hpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/adapters/arx/src/utf8_conv.hpp#L1-L27): UTF-8 conversion header; unchanged. |
| `crates/cadf-adapter/Cargo.toml` | Audited | [Cargo.toml](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/Cargo.toml#L1-L16): Lines 3, 5, 8, 9 hold old branding/version/homepage; S0 rebrands, removes `homepage`, bumps to `0.2.0`. |
| `crates/cadf-adapter/src/capabilities.rs` | Audited | [capabilities.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/capabilities.rs#L1-L150): S2 adds 6 v0.2 capability flags (`supports_dimension`, `supports_viewport`, `supports_ray_xline`, `supports_leader`, `supports_mleader`, `supports_table`) to `HostCapabilities`. |
| `crates/cadf-adapter/src/conformance.rs` | Audited | [conformance.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/conformance.rs#L1-L158): Adapter conformance suite; S2 extends round-trip harness to cover extended tables and all 7 v0.2 entities. |
| `crates/cadf-adapter/src/error.rs` | Audited | [error.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/error.rs#L1-L197): Adapter errors and `DiagnosticCode`; S2 adds lowering diagnostic codes for the 7 v0.2 entity kinds. |
| `crates/cadf-adapter/src/fallback.rs` | Audited | [fallback.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/fallback.rs#L1-L618): Deterministic lowering engine; S2 adds lowerers for `Dimension`, `Viewport`, `Ray`, `XLine`, `Leader`, `MLeader`, and `Table`. |
| `crates/cadf-adapter/src/id_map.rs` | Audited | [id_map.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/id_map.rs#L1-L104): Bidirectional host handle <-> `EntityId` map; audited, works identically for v0.2 entities. |
| `crates/cadf-adapter/src/lib.rs` | Audited | [lib.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/lib.rs#L1-L56): Crate exports; S2 exports v0.2 math re-exports and extended fallback/capability types. |
| `crates/cadf-adapter/src/math.rs` | Audited | [math.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/math.rs#L1-L259): Currently implements `normalize_unit_extrusion`, `arbitrary_axis_basis`, `ocs_to_wcs`, `wcs_to_ocs`; S2 re-exports public geometry math directly from `cadf::math` to eliminate duplication. |
| `crates/cadf-adapter/src/pipeline.rs` | Audited | [pipeline.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/pipeline.rs#L1-L303): Export/import orchestration pipeline; S2 wires `ExtendedTables` read/write and clones a local mutable `StringPool` in `write_document_to_host` for v0.2 fallback lowering (`Dimension`->`Text`, `Ray`/`XLine` finite clipping). |
| `crates/cadf-adapter/src/ports.rs` | Audited | [ports.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/ports.rs#L1-L158): `HostReader`/`HostWriter` traits; S2 adds defaulted `read_extended_tables` / `write_extended_tables` methods for source-compatible v0.2 adoption. |
| `crates/cadf-adapter/src/units.rs` | Audited | [units.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/units.rs#L1-L53): `$INSUNITS` mapping; audited, unchanged. |
| `crates/cadf-adapter/src/validate.rs` | Audited | [validate.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/src/validate.rs#L1-L119): Topological block sort and pre-write validation; S2 extends `toposort_blocks` to traverse v0.2 block refs (`Dimension`, `MLeader`, `Table`) and validates extended table references (`DimStyle`, `MLeaderStyle`, `TableStyle`). |
| `crates/cadf-adapter/tests/adapter_tests.rs` | Audited | [adapter_tests.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-adapter/tests/adapter_tests.rs#L1-L764): Adapter unit/integration tests; S2 adds tests for all 6 capability flags, all 7 lowerers, and `cadf::math` re-export parity. |
| `crates/cadf-ffi/Cargo.toml` | Audited | [Cargo.toml](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/Cargo.toml#L1-L20): Lines 3, 5, 8, 9 hold old branding/version/homepage; S0 rebrands, removes `homepage`, bumps to `0.2.0`. |
| `crates/cadf-ffi/cbindgen.toml` | Audited | [cbindgen.toml](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/cbindgen.toml#L1-L47): Header export whitelist; S2 adds v0.2 constants (`CADF_ENTITY_FLAG_STALE_ASSOCIATIVITY`, `CADF_CUSTOM_ENTITY_FLAG_UNBOUNDED`, `CADF_ENTITY_KIND_*` 13..=19, `CADF_REF_KIND_*`) and v0.2 batch/table structs. |
| `crates/cadf-ffi/examples/cadf_bench.rs` | Audited | [cadf_bench.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/examples/cadf_bench.rs#L1-L718): Line 486 has `"com.techton7.bim-meta"`; S0 updates to `"app.spanlane.bim-meta"` and verifies CI 10k/100k JSON smoke gate. |
| `crates/cadf-ffi/include/cadf.h` | Audited | [cadf.h](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/include/cadf.h#L1-L1444): Generated C99/C++17 header; S2 regenerates via `cbindgen` for ABI v2 (`CADF_ABI_VERSION 2`) and enforces `header_drift` test. |
| `crates/cadf-ffi/src/entities.rs` | Audited | [entities.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/entities.rs#L1-L957): Batch SoA push entrypoints; S2 adds `cadf_doc_push_{dimensions,viewports,rays,xlines,leaders,mleaders,tables}` with `struct_size` validation and CSR offset checks. |
| `crates/cadf-ffi/src/error.rs` | Audited | [error.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/error.rs#L1-L242): `CadfStatus` and panic-safe FFI guards; audited, unchanged status enum values. |
| `crates/cadf-ffi/src/handles.rs` | Audited | [handles.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/handles.rs#L1-L254): Opaque handles (`CadfDoc`, `CadfIndexedReader`, `CadfSpaceReader`, etc.); audited for v0.2 extended table ownership on `CadfDoc`. |
| `crates/cadf-ffi/src/io.rs` | Audited | [io.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/io.rs#L1-L402): Document I/O and indexed spatial queries; S1 updates `SnapshotWriteOptions` literal at line 107 for `min_format_version: None`, and S2 verifies adaptive v0.1/v0.2 round-trip through FFI I/O entrypoints. |
| `crates/cadf-ffi/src/lib.rs` | Audited | [lib.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/lib.rs#L1-L35): Re-exports and `cadf_abi_version()`; S2 returns `2` via `CADF_ABI_VERSION`. |
| `crates/cadf-ffi/src/reader.rs` | Audited | [reader.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/reader.rs#L1-L892): `CadfReadBatchView` cursor reader; S2 freezes the 12 v1 inline batch fields and populates v0.2 backing vectors exposed via 7 opaque getter functions. |
| `crates/cadf-ffi/src/sidecar.rs` | Audited | [sidecar.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/sidecar.rs#L1-L1624): `CSDC` Host-DB sidecar and extension/blob FFI; S2 adds a backward-compatible `CSDC` v3 section storing/remapping `DimStyle`/`MLeaderStyle`/`TableStyle` ID<->name tables in `remap_typed_refs` and verifies `CUSTOM_ENTITY_FLAG_UNBOUNDED` round-trip. |
| `crates/cadf-ffi/src/tables.rs` | Audited | [tables.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/tables.rs#L1-L1020): Symbol table FFI; S2 adds `cadf_doc_upsert_{dim,mleader,table}_style`, `..._count`, and `cadf_doc_get_{dim,mleader,table}_style`. |
| `crates/cadf-ffi/src/types.rs` | Audited | [types.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/src/types.rs#L1-L1156): ABI constants & C-repr structs; S2 bumps `CADF_ABI_VERSION = 2`, keeps v1 `CadfReadBatchView` prefix frozen, and defines v0.2 table/batch C-ABI structs. |
| `crates/cadf-ffi/tests/abi_c99.c` | Audited | [abi_c99.c](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/tests/abi_c99.c#L1-L430): C99 ABI test; S2 adds ABI v2 struct layout, frozen v1 `CadfReadBatchView` field offsets, table upsert/get, and 7 v0.2 entity push/getter round-trip assertions. |
| `crates/cadf-ffi/tests/abi_cpp17.cpp` | Audited | [abi_cpp17.cpp](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/tests/abi_cpp17.cpp#L1-L99): C++17 ABI test; S2 verifies C++17 compilation and ABI v2 getter/push calls. |
| `crates/cadf-ffi/tests/abi_harness.rs` | Audited | [abi_harness.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/tests/abi_harness.rs#L1-L410): Rust-driven C99/C++17 ABI runner; S2 validates ABI v2 mismatch rejection and v0.2 batch round-trip. |
| `crates/cadf-ffi/tests/header_drift.rs` | Audited | [header_drift.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/crates/cadf-ffi/tests/header_drift.rs#L1-L49): Ensures `include/cadf.h` matches `cbindgen` output byte-for-byte (with CRLF normalization). |
| `docs/release-orchestrator/README.md` | Audited | [README.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/docs/release-orchestrator/README.md#L1-L66): Lines 5, 11, 17, 53, 66 reference `techton7/cadf` and `techton7/cadf-release`; S0 updates to `spanlane/cadf` and `spanlane/cadf-release` without creating any external repo. |
| `docs/release-orchestrator/release-adapters.yml` | Audited | [release-adapters.yml](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/docs/release-orchestrator/release-adapters.yml#L1-L211): Lines 2, 12, 24, 37, 40, 113, 116, 181, 206, 211 reference `techton7/cadf` and `techton7/cadf-release`; S0 updates to `spanlane/cadf` and `spanlane/cadf-release`. |
| `docs/spec-phase2-custom-adapters-ledger.md` | Out-of-Scope | [spec-phase2-custom-adapters-ledger.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/docs/spec-phase2-custom-adapters-ledger.md#L1-L220): Immutable historical specification ledger; explicitly excluded from branding edits per Manager Dispatch #546. |
| `docs/spec-phase3-official-adapters-ledger.md` | Out-of-Scope | [spec-phase3-official-adapters-ledger.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/docs/spec-phase3-official-adapters-ledger.md#L1-L133): Immutable historical specification ledger; explicitly excluded from branding edits per Manager Dispatch #546. |
| `docs/spec-v0.1-ledger.md` | Out-of-Scope | [spec-v0.1-ledger.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/docs/spec-v0.1-ledger.md#L1-L203): Immutable historical specification ledger; explicitly excluded from branding edits per Manager Dispatch #546. |
| `docs/spec-v0.2-storage-codecs-ledger.md` | Out-of-Scope | [spec-v0.2-storage-codecs-ledger.md](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/docs/spec-v0.2-storage-codecs-ledger.md#L1-L85): Immutable historical Phase 1 specification ledger; explicitly excluded from branding edits per Manager Dispatch #546. |
| `docs/spec-v0.2-extended-entities-ledger.md` | Audited | Track 2A Final Plan Ledger (this document), defining branding cleanup and v0.2 Phase 2 extended entities. |
| `src/append_log.rs` | Audited | [append_log.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/append_log.rs#L1-L911): Append-log writer; S1 ensures adaptive `FormatVersion` propagation (`max(active.version, required_version)`) and `CXTB` chunk emission on append/compaction. |
| `src/bin/cadf.rs` | Audited | [cadf.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/bin/cadf.rs#L1-L244): CLI (`verify`/`doctor`/`inspect`/`diff`); S1 verifies v0.2 container reporting, `CXTB` inspection, and semantic diffing of extended entities. |
| `src/codec.rs` | Audited | [codec.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/codec.rs#L1-L1492): Line 733 checks `ctil_version != ENTITY_TILE_VERSION`; S1 updates `parse_spatial_tile_soa` to accept both `CTIL v1` (`1`) and `CTIL v2` (`2`) so `Pcodec 0x10` works bijectively on v0.2 tiles. |
| `src/container.rs` | Audited | [container.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/container.rs#L1-L2048): Lines 178-183 enforce `FormatVersion` gating and lines 389-446 define `ChunkKind`; S1 adds `ChunkKind::ExtendedTables = 9`, `SuperblockSlot::with_version`, and v0.1/v0.2 version validation. |
| `src/document.rs` | Audited | [document.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/document.rs#L1-L2841): Lines 47-79 define chunk IDs/prefixes (`BLOB_CHUNK_PREFIX`, etc.) and line 850 defines `verify_container`; S1 adds `Document::extended_tables`, `CHUNK_ID_EXTENDED_TABLES = 5`, adaptive v0.1/v0.2 emit, public blob/proxy helpers, `finite_drawing_extents`, `prune_unused_viewport_overrides`, `verify_container` proxy/associativity checks, and `inspect_container` v0.2 output. |
| `src/error.rs` | Audited | [error.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/error.rs#L1-L162): `Error` variants (`UnsupportedVersion`, `InvalidData`, `BudgetExceeded`, etc.); audited for v0.2 error paths. |
| `src/extensions.rs` | Audited | [extensions.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/extensions.rs#L1-L2228): Lines 35-43 flags, 73-122 `RefKind`, 270-300 `apply_foreign_transform`, 371-396 `BindingKind`, 1447/1661/1806 `PURGE` and integrity; S1 adds `CUSTOM_ENTITY_FLAG_UNBOUNDED = 0x0004`, `RefKind::TableStyle = 8`, `RefKind::MLeaderStyle = 9`, strict `Rigid2D` validation, `canonical_custom_entity_fingerprint`, `SubElementRef`/`AssociativeBinding` reconciliation, and extended table/viewport/proxy `Hard` refs. |
| `src/hash.rs` | Audited | [hash.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/hash.rs#L1-L61): `xxh3_64` and `verify_xxh3_64`; reused directly by `CXTB`, `CTIL v2`, and `canonical_custom_entity_fingerprint`. |
| `src/indexed.rs` | Audited | [indexed.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/indexed.rs#L1-L602): Lazy reader; S1 eagerly loads `ExtendedTables`, adds `load_blob_by_chunk_id`, `read_proxy_geometry`, `finite_space_extents`, and exact ray/xline-vs-AABB slab intersection in `query_and_merge_filtered`. |
| `src/lib.rs` | Audited | [lib.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/lib.rs#L1-L207): Lines 161-187 define `FORMAT_VERSION_MINOR = 1` and crate exports; S1 bumps `FORMAT_VERSION_MINOR = 2`, adds `pub mod math` and `pub mod upgrade` (zero new deps), and re-exports all v0.2 types/helpers. |
| `src/limits.rs` | Audited | [limits.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/limits.rs#L1-L215): DoS caps and `WorkBudget`; reused for `Table` (`rows * cols <= 1_000_000`), `CXTB`, `CTIL v2`, and `upgrade` JSON decode budgets. |
| `src/safe_write.rs` | Audited | [safe_write.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/safe_write.rs#L1-L538): Atomic rename + durability; unchanged. |
| `src/schema.rs` | Audited | [schema.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/schema.rs#L1-L2763): Core 12 entities & `CTIL v1`; S1 adds `ENTITY_FLAG_STALE_ASSOCIATIVITY = 1 << 3`, `ENTITY_TILE_VERSION_V2 = 2`, `EntityKind` tags `13..=19`, 7 `EntityGeometry` variants, `DimStyleOverrides`, `ViewportClip`, `ViewportLayerOverride`, `TableCell`, `SubElementRef`, `AssociativeBinding`, `SpatialBounds`, `Entity::is_unbounded()`, `CTIL v1`/`v2` adaptive codec, and `canonical_geometry_fingerprint` for all 19 kinds. |
| `src/semantic_diff.rs` | Audited | [semantic_diff.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/semantic_diff.rs#L1-L2374): Host-neutral semantic diff; S1 adds name-based ID remapping for `DimStyle`/`MLeaderStyle`/`TableStyle` and semantic comparison for all 7 v0.2 entity kinds. |
| `src/spatial.rs` | Audited | [spatial.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/spatial.rs#L1-L1857): Line 286 `reserved` byte in `SpatialTileHeader`; S1 activates `TILE_FLAG_HAS_UNBOUNDED = 0x01`, routes unbounded `Ray`/`XLine` and `CUSTOM_ENTITY_FLAG_UNBOUNDED` envelopes unconditionally to Tier 0 without polluting finite extents, and updates `PackedRTree` / tile encoding. |
| `src/tables.rs` | Audited | [tables.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/tables.rs#L1-L1126): Core 7 tables (`CTBL`); S1 adds `EXTENDED_TABLES_MAGIC = *b"CXTB"`, `EXTENDED_TABLES_VERSION = 1`, `DimStyleId`, `DimStyle`, `MLeaderStyleId`, `MLeaderStyle`, `TableStyleId`, `TableStyle`, and `ExtendedTables` encode/decode. |
| `src/writer.rs` | Audited | [writer.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/src/writer.rs#L1-L632): Lines 86-104 `SnapshotWriteOptions`; S1 adds `min_format_version: Option<FormatVersion>` and propagates effective `FormatVersion` into `SuperblockSlot`. |
| `tests/s1_3_schema_spatial.rs` | Audited | [s1_3_schema_spatial.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/s1_3_schema_spatial.rs#L1-L676): Lines 25 and 39 contain `"TechtonCAD"`; S0 updates to `"SpanLaneCAD"`. |
| `tests/s1_4_extensions_integrity.rs` | Audited | [s1_4_extensions_integrity.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/s1_4_extensions_integrity.rs#L1-L780): Extension preservation & PURGE tests; audited, preserved alongside new v0.2 tests. |
| `tests/s2_1_conformance_fuzz.rs` | Audited | [s2_1_conformance_fuzz.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/s2_1_conformance_fuzz.rs#L1-L1383): Lines 363, 376, 687, 735, 813 contain `"techton.bim.wall"`; S0 updates to `"app.spanlane.bim.wall"`. |
| `tests/semantic_diff_cli.rs` | Audited | [semantic_diff_cli.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/semantic_diff_cli.rs#L1-L278): CLI integration tests; S1 extends with v0.2 CLI `verify`/`inspect`/`diff --semantic` checks. |
| `tests/v0_1_1_aabb_and_bucketing.rs` | Audited | [v0_1_1_aabb_and_bucketing.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/v0_1_1_aabb_and_bucketing.rs#L1-L658): v0.1.1 regression suite; must remain 100% green and byte-identical for core-only docs. |
| `tests/v0_1_1_indexed_reader.rs` | Audited | [v0_1_1_indexed_reader.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/v0_1_1_indexed_reader.rs#L1-L969): v0.1.1 lazy reader regression suite; must remain 100% green. |
| `tests/v0_2_append_log.rs` | Audited | [v0_2_append_log.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/v0_2_append_log.rs#L1-L668): Phase 1 append-log crash/compaction tests; S1 verifies adaptive v0.1->v0.2 upgrade during append-log writes. |
| `tests/v0_2_archival_codecs.rs` | Audited | [v0_2_archival_codecs.rs](file:///Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a/tests/v0_2_archival_codecs.rs#L1-L586): Phase 1 Pcodec/Zstd tests; S1 verifies `Pcodec 0x10` bijective round-trip on `CTIL v2` tiles. |

---

## External & Ecosystem Boundaries

| Boundary | Verified Empirical Finding |
| --- | --- |
| Default URLs / Endpoints | Git remote `origin` in the worktree is `git@github.com:spanlane/cadf.git` (verified via `git remote -v`). `https://github.com/spanlane/cadf` is the canonical public repository URL (`techton7/cadf` redirects to `spanlane/cadf`). Private release orchestrator reference files update to `spanlane/cadf` and `spanlane/cadf-release` in-place; no external repository is created. Windows remote builds execute strictly via the `mutagen-remote` named-pipe bridge (never raw SSH/schtasks). |
| Package / Registry Publish Status | `cadf` `0.1.1` is published on `crates.io` and git tag `v0.1.1` exists on `origin` (verified via `git tag -l`). `cadf-adapter` and `cadf-ffi` are workspace-internal (`exclude = ["/.ah", "/crates", "/adapters"]` in root `Cargo.toml:13`). Downstream `spanlane-cad/Cargo.toml:40` immutably pins `cadf = { git = "https://github.com/spanlane/cadf.git", tag = "v0.1.1" }`. Track 2A adds ZERO new Cargo dependencies to `cadf` (keeping `twox-hash`, optional `lz4_flex`, `pco`, `ruzstd`, non-wasm `zstd`), bumps workspace versions to `0.2.0` on the branch only, and holds `v0.2.0` tagging and `crates.io` publication for explicit user sign-off. |
| Sibling Entrypoints / Subcommands | Conformance CLI binary `src/bin/cadf.rs` exposes 4 subcommands (`verify`, `doctor`, `inspect`, `diff [--semantic] [--tol <eps>] [--ignore-unreferenced-tables]`). Benchmark binary `crates/cadf-ffi/examples/cadf_bench.rs` is gated in `.github/workflows/ci.yml` at 10k and 100k entities (`verify_issues == 0`, `semantic_diffs == 0`). Adapter tooling entrypoints include `adapters/arx/scripts/build_macos.sh`, `build_windows.ps1`, `run_4host_regression.py`, `packaging/macos/package_macos.sh`, `install_bricscad_autoload.sh`, `packaging/windows/package_windows.ps1`, `register_bricscad_demandload.ps1`, and `launcher/register_file_assoc.ps1`. |
| Host / Consumer Config Schema | Downstream consumer `spanlane-cad` (`Cargo.toml:40`) currently encodes draft extensions via `spanlane-cad-doc/src/draft_ext.rs:25-469` (`EXT_DRAFT_DIMENSION = "cadf.draft.dimension"`, `EXT_DRAFT_VIEWPORT = "cadf.draft.viewport"`, `EXT_DRAFT_UNBOUNDED = "cadf.draft.unbounded"`; `UnboundedPayloadV1`, `DimStylePayloadV1`, `DimensionPayloadV1`, `DimensionKindV1`, plus legacy `LegacyUnbounded`/`Probe`/`LegacyDwgDimension`), `spanlane-cad-interop-dxf/src/ext_payload.rs:99-147` (`DraftDimStylePayload`, `DraftDimensionPayload`, `DraftViewportPayload`, `DraftUnboundedPayload` with `RawTag` lists), and `spanlane-cad-interop-dwg/src/mapping.rs:66-84` (`ViewportPayload`). Packaging schemas: `PackageContents.xml.in` (`UpgradeCode="{C4E19A72-8B35-4D1F-A6C2-1F9E4B8D2A73}"`, `ProductCode="{8D5B62A1-4F2C-4E91-9A0E-7C1D8E3A5B21}"`), `CADFAdapter.wxs` (same `UpgradeCode` and 5 fixed component GUIDs), and macOS `Info.plist` / `Info.plist.in` (`app.spanlane.cadf*` identifiers and UTI `app.spanlane.cadf`). |
| Asset / Theme / Variant Matrix | Target CAD host matrix (4 primary hosts across 2 OSes): macOS AutoCAD 2024/2025 ARX (`arm64`, `.bundle`), macOS BricsCAD V24/V25/V26 BRX (`x86_64`, `.mrx`), Windows AutoCAD 2024/2025/2027 ARX (`x64`, `.arx`), and Windows BricsCAD V24/V25/V26 BRX (`x64`, `.brx`). Rust feature/target matrix: `--no-default-features` (`no_std + alloc`), `--features std,lz4` (default), `--features codec-pco`, `--no-default-features --features codec-zstd`, `--features codec-zstd-native`, `--all-features`, and `wasm32-unknown-unknown` (`--no-default-features --features lz4,codec-zstd`, `--features codec-pco,codec-zstd`, `--all-features`). |

---

## Locked Decisions

### A. SpanLane Branding Cleanup Locks (Severity 1 — Ratified `app_spanlane`)

- **BR-1 (Canonical Identifier Root `app_spanlane`)** *(Basis: Manager Dispatch #546; audited in `adapters/arx/resources/Info.plist:10`, `adapters/arx/packaging/macos/launcher/Info.plist.in:13,32,59`, `adapters/arx/packaging/macos/package_macos.sh:255-289`)*:
  - Bundle/App/Package IDs and UTI use `app.spanlane.cadf*`:
    - `adapters/arx/resources/Info.plist`: `CFBundleIdentifier = app.spanlane.cadf.adapter`, `CFBundleShortVersionString = 0.2.0` (fixing stale `0.1.0`).
    - `adapters/arx/packaging/macos/launcher/Info.plist.in`: `CFBundleIdentifier = app.spanlane.cadf.launcher`, `UTTypeIdentifier = app.spanlane.cadf`, `LSItemContentTypes[0] = app.spanlane.cadf`.
    - `adapters/arx/packaging/macos/package_macos.sh`: `app.spanlane.cadf.adapter.bundle` and `app.spanlane.cadf.adapter.launcher` across `pkgbuild`, `<choices-outline>`, `<choice>`, and `<pkg-ref>`.
- **BR-2 (Cargo Manifests & Hygiene)** *(Basis: `Cargo.toml:3-9`, `crates/cadf-adapter/Cargo.toml:3-9`, `crates/cadf-ffi/Cargo.toml:3-9`)*:
  - In all three `Cargo.toml` files: set `version = "0.2.0"`, `authors = ["SpanLane Contributors"]`, `repository = "https://github.com/spanlane/cadf"`, and remove the redundant `homepage` key (which emits Cargo's `redundant_homepage` warning when identical to `repository`).
- **BR-3 (Windows/AutoCAD Installer Upgrade Continuity)** *(Basis: `adapters/arx/packaging/PackageContents.xml.in:11-16`, `adapters/arx/packaging/windows/CADFAdapter.wxs:7-9,25-82`)*:
  - `PackageContents.xml.in`: `Name="SpanLane"`, `Url="https://github.com/spanlane/cadf"`, `Email="dev@spanlane.app"`. MUST preserve `ProductCode="{8D5B62A1-4F2C-4E91-9A0E-7C1D8E3A5B21}"` and `UpgradeCode="{C4E19A72-8B35-4D1F-A6C2-1F9E4B8D2A73}"` verbatim.
  - `CADFAdapter.wxs`: `Manufacturer="SpanLane"`, `<Directory Id="SpanLaneDir" Name="SpanLane">`. MUST preserve `UpgradeCode="C4E19A72-8B35-4D1F-A6C2-1F9E4B8D2A73"` and all 5 component GUIDs (`1F2A8C41-7C02-4B3D-9E71-3A61E9B4C101`, `9B4E2D13-5F8A-4D2E-B120-6C9F3A8E7D22`, `4E7B1C92-2A63-4F08-8D41-7E2C5B9A1F33`, `7D3A5E19-8C44-4A1E-9B62-2F4D8C1E9A44`, `8E4B6F20-9D55-4B2F-AC73-3E5E9D2F0B55`) verbatim so Windows MajorUpgrade replaces v0.1 installations cleanly.
- **BR-4 (License, CI, Release Orchestrator, Tests, Examples, README)** *(Basis: `LICENSE-MIT:3`, `.github/workflows/ci.yml:2`, `docs/release-orchestrator/{README.md,release-adapters.yml}`, `tests/s1_3_schema_spatial.rs:25,39`, `tests/s2_1_conformance_fuzz.rs:363,376,687,735,813`, `crates/cadf-ffi/examples/cadf_bench.rs:486`, `README.md:1-94`)*:
  - `LICENSE-MIT`: `Copyright (c) 2026 SpanLane`.
  - `.github/workflows/ci.yml`: comment updated to `spanlane/cadf`.
  - `docs/release-orchestrator/release-adapters.yml` and `docs/release-orchestrator/README.md`: replace `techton7/cadf` -> `spanlane/cadf` and `techton7/cadf-release` -> `spanlane/cadf-release` (do NOT create any external repository).
  - Tests & benchmark: `"TechtonCAD"` -> `"SpanLaneCAD"` (`tests/s1_3_schema_spatial.rs`), `"techton.bim.wall"` -> `"app.spanlane.bim.wall"` (`tests/s2_1_conformance_fuzz.rs`), `"com.techton7.bim-meta"` -> `"app.spanlane.bim-meta"` (`crates/cadf-ffi/examples/cadf_bench.rs`).
  - `README.md`: update status to cover v0.2 storage codecs + extended CAD entities and adaptive `0.1`/`0.2` container behavior.
- **BR-5 (Immutability & Historical Exclusions)** *(Basis: `spanlane-cad/Cargo.toml:40`, `docs/spec-*.md`)*:
  - NEVER re-tag or force-push `v0.1.1`.
  - Historical ledgers (`docs/spec-v0.1-ledger.md`, `docs/spec-v0.2-storage-codecs-ledger.md`, `docs/spec-phase2-custom-adapters-ledger.md`, `docs/spec-phase3-official-adapters-ledger.md`) are immutable historical records and MUST NOT be edited.

---

### B. Ratified CADF v0.2 Architecture Decisions (`V02-D1`..`V02-D7`, ALL Option A)

#### `V02-D1` (Option A): Adaptive FormatVersion, Tile-Level `CTIL v1`/`v2`, and Separate `CXTB` Chunk
*(Basis: `src/lib.rs:161-187`, `src/container.rs:175-184,389-446`, `src/schema.rs:22-26,1610-1727`, `src/codec.rs:704-805`, `src/document.rs:48-58,530-620`, `src/writer.rs:86-104`, `src/append_log.rs`)*

1. **Container `FormatVersion` Constants & Adaptive Emission**:
   - Bump `FORMAT_VERSION_MINOR: u16 = 2` (`FormatVersion::V0_1 = FormatVersion::new(0, 1)`, `FormatVersion::V0_2 = FormatVersion::new(0, 2)`, `FormatVersion::CURRENT = FormatVersion::V0_2`).
   - Add `SuperblockSlot::with_version(version, generation, toc_offset, toc_len, toc_checksum, flags, prev_toc_offset)` in `src/container.rs:123-141` (preserving `SuperblockSlot::new` using `FormatVersion::CURRENT` for direct callers).
   - `SuperblockSlot::from_bytes` accepts `version.major == 0 && (version.minor == 1 || version.minor == 2)`; all other versions return `Error::UnsupportedVersion(version)`. Existing v0.1.1 readers (with `FORMAT_VERSION_MINOR == 1`) fail closed in O(1) on `FormatVersion(0, 2)` with `Error::UnsupportedVersion(0.2)`.
   - Add `pub min_format_version: Option<FormatVersion>` to `SnapshotWriteOptions` (default `None`). Update existing workspace struct literals (`crates/cadf-ffi/src/io.rs:107`, `tests/s2_1_conformance_fuzz.rs:788`, `tests/v0_1_1_aabb_and_bucketing.rs:512,557`) in Slice S1 so the workspace compiles cleanly on every slice boundary.
   - `SnapshotWriter` (`src/writer.rs:269`) MUST default to `FormatVersion::V0_1` and emit via `SuperblockSlot::with_version(effective_version, ...)`, auto-upgrading `effective_version` to `FormatVersion::V0_2` whenever any input chunk is `ChunkKind::ExtendedTables`, any `SpatialTile` encodes `CTIL v2` or `TILE_FLAG_HAS_UNBOUNDED`, or `options.min_format_version == Some(FormatVersion::V0_2)`.
   - Adaptive version rule on `Document` (`Document::required_format_version(&self) -> FormatVersion`):
     - Returns `FormatVersion(0, 2)` if ANY of the following hold:
       1. `!self.extended_tables.is_empty()` (`dim_styles`, `mleader_styles`, or `table_styles` non-empty);
       2. Any entity in `self.spaces` has `EntityKind` tag in `13..=19` (`Dimension`, `Viewport`, `Ray`, `XLine`, `Leader`, `MLeader`, `Table`);
       3. Any entity has `ENTITY_FLAG_STALE_ASSOCIATIVITY` (`1 << 3`) set (including after overlay associativity reconciliation inside `build_canonical_chunks`);
       4. Any `CustomEntityEnvelope` has `CUSTOM_ENTITY_FLAG_UNBOUNDED` (`0x0004`) set;
       5. Any `TypedRef` in `extensions` uses `RefKind::TableStyle (8)` or `RefKind::MLeaderStyle (9)`.
     - Otherwise returns `FormatVersion(0, 1)`.
     - Effective emitted version = `max(required_version, options.min_format_version.unwrap_or(FormatVersion::V0_1))`.
     - Core-only documents with `min_format_version: None` emit byte-identical `FormatVersion(0, 1)` containers (100% identical to v0.1.1, zero `CXTB` chunk, `CTIL v1` tiles, `CSPT` flags byte `0`).
   - `AppendLogWriter` (`src/append_log.rs:586,658,736`) computes `effective_version = max(active_superblock.version, doc.required_format_version())` and writes `SuperblockSlot::with_version(effective_version, ...)` on both in-place append and fallback compaction, upgrading `0.1` -> `0.2` atomically when an append introduces v0.2 entities/tables and never downgrading an active `0.2` log unless compacted from a core-only document.
   - `Document` structural parity (`src/document.rs`):
     - Update manual `PartialEq for Document` (`src/document.rs:164-174`) to compare `self.extended_tables == other.extended_tables`.
     - Update `open_document_for_inspection` (`src/document.rs:2135`) to decode `ChunkKind::ExtendedTables`.
     - Update structural `diff_containers` (`src/document.rs:2391`) to diff `ChunkKind::ExtendedTables` (`extended_tables`).
     - Update `verify_container` step 6 (`src/document.rs:1443-1492`) to bounds-check every `StringId` in `ExtendedTables` (`DimStyle.{name,post_fix,alt_post_fix}`, `MLeaderStyle.name`, `TableStyle.name`) and all 7 v0.2 entity kinds (`Dimension.text_override`, `MLeaderContent::MText.text`, `MLeaderContent::Block.attributes`, `TableCellContent::Text`).
   - `verify_container` rejects any `FormatVersion(0, 1)` container that contains a `ChunkKind::ExtendedTables` chunk, a `CTIL v2` tile, `TILE_FLAG_HAS_UNBOUNDED`, `CUSTOM_ENTITY_FLAG_UNBOUNDED`, `ENTITY_FLAG_STALE_ASSOCIATIVITY`, or `RefKind::TableStyle`/`MLeaderStyle` (strict version-envelope consistency).

2. **Tile-Level `CTIL v1` vs `CTIL v2` & `Pcodec 0x10` Compatibility**:
   - Keep `ENTITY_TILE_VERSION: u16 = 1` (alias `ENTITY_TILE_VERSION_V1 = 1`) and add `ENTITY_TILE_VERSION_V2: u16 = 2`.
   - Per-tile selection: if a tile contains ONLY v0.1 entity kinds (`1..=12`) and zero v0.2 flags, encode as `CTIL v1` (preserving verbatim compressed-chunk reuse of untouched v0.1 tiles when a single tile gains a v0.2 entity). If a tile contains any entity kind `13..=19` (or `ENTITY_FLAG_STALE_ASSOCIATIVITY`), encode that tile as `CTIL v2`.
   - `CTIL v2` keeps the exact same binary section sequence as `CTIL v1` (`magic b"CTIL"`, `version = 2`, `reserved = 0`, `entity_count`, dense `entity_ids`/`draw_orders`/`layer_ids`/`flags`/`kinds`, 6 sparse override sidecars, `count_2d` + 8-lane split `xs_2d`/`ys_2d`, `count_3d` + 8-lane split `xs_3d`/`ys_3d`/`zs_3d`, `desc_len` + `descriptors`), differing ONLY in accepting `EntityKind` tags `13..=19` and encoding their coordinates into the shared 2D/3D SoA pools and scalar/topology payloads into `descriptors`.
   - `src/codec.rs::parse_spatial_tile_soa` accepts `ctil_version == 1 || ctil_version == 2`, so `Pcodec` (`0x10`, `SpatialTileSoA`) compresses and bijectively reconstructs BOTH `CTIL v1` and `CTIL v2` tiles with zero wire changes to `Pcodec`.

3. **Separate Extended Tables Chunk (`ChunkKind::ExtendedTables = 9`, `CXTB`)**:
   - Add `ChunkKind::ExtendedTables` with wire tag `9` (`to_u16() => 9`, `from_u16(9) => Self::ExtendedTables`).
   - Add canonical chunk ID `pub const CHUNK_ID_EXTENDED_TABLES: u64 = 5;` (dependencies: `[CHUNK_ID_STRINGS, CHUNK_ID_TABLES]`).
   - Wire header: `EXTENDED_TABLES_MAGIC: [u8; 4] = *b"CXTB"`, `EXTENDED_TABLES_VERSION: u16 = 1`, `reserved: u16 = 0`, followed by:
     - `dim_style_count: u32`, entries sorted ascending by `DimStyleId(u32)`
     - `mleader_style_count: u32`, entries sorted ascending by `MLeaderStyleId(u32)`
     - `table_style_count: u32`, entries sorted ascending by `TableStyleId(u32)`
   - Written ONLY when `!doc.extended_tables.is_empty()`; omitted completely when empty.
   - `CoreTables` (`CTBL` v1, chunk ID `3`) remains 100% byte-identical to v0.1.

#### `V02-D2` (Option A): PaperSpace Floating `Viewport` (`EntityKind = 14`)
*(Basis: `src/schema.rs:295-350`, `spanlane-cad-interop-dwg/src/mapping.rs:66-84`, ARX/BRX `AcDbViewport` semantics)*

- Add `EntityKind::Viewport` (`to_u8() => 14`).
- `EntityGeometry::Viewport` fields:
  - `center: [f64; 3]` — PaperSpace center point (WCS/PaperSpace)
  - `width: f64` (`> 0.0`, finite), `height: f64` (`> 0.0`, finite) — PaperSpace frame extents
  - `view_center: [f64; 2]` — DCS 2D view center offset (finite)
  - `view_target: [f64; 3]` — ModelSpace WCS camera target (finite)
  - `view_direction: [f64; 3]` — ModelSpace WCS view direction vector (non-zero finite; normalized/validated)
  - `view_height: f64` (`> 0.0`, finite) — ModelSpace view height in DCS
  - `twist_angle: f64` — view twist angle in radians (finite)
  - `lens_length: f64` — perspective lens length in mm (`> 0.0`, finite; default `50.0`)
  - `front_clip_z: f64`, `back_clip_z: f64` — finite clip plane distances
  - `viewport_number: i16` — PaperSpace viewport ID (`>= 2` for floating viewports; `<= 1` is invalid/rejected on validation unless `0` unassigned before host assignment, with adapters strictly excluding synthetic overall viewport `number() == 1`)
  - `status_flags: u32` — typed viewport flags (`VIEWPORT_FLAG_ON = 1 << 0`, `VIEWPORT_FLAG_LOCKED = 1 << 1`, `VIEWPORT_FLAG_PERSPECTIVE = 1 << 2`, `VIEWPORT_FLAG_FRONT_CLIP = 1 << 3`, `VIEWPORT_FLAG_BACK_CLIP = 1 << 4`, `VIEWPORT_FLAG_UCS_FOLLOW = 1 << 5`, `VIEWPORT_FLAG_NON_RECT_CLIP = 1 << 6`)
  - `clip: Option<ViewportClip>` — dual non-rectangular clip boundary:
    ```rust
    pub enum ViewportClip {
        /// References a closed planar entity (LwPolyline/Circle/Ellipse/Spline) in the same PaperSpace (`tag = 1`).
        EntityRef(EntityId),
        /// Self-contained closed 2D PaperSpace boundary loop (`tag = 2`, `vertices.len() >= 3`, sorted unique bulge indices).
        InlineLoop {
            vertices: Vec<[f64; 2]>,
            bulges: Vec<(u32, f64)>,
        },
    }
    ```
    (Wire tag `0` = `None` rectangular frame.)
  - `layer_overrides: Vec<ViewportLayerOverride>` — sorted strictly ascending by `layer_id` (duplicate `layer_id` rejected on validate/decode).
- Adapter contract: AutoCAD/BricsCAD always create a synthetic overall PaperSpace viewport (`AcDbViewport::number() == 1`). Exporters MUST skip `number() == 1` (modeling floating viewports `number() >= 2` only); importers create floating `AcDbViewport` entities in the PaperSpace block record without overwriting the host's synthetic `number() == 1` viewport.

#### `V02-D3` (Option A): `ViewportLayerOverride` `Hard` Refs + Opt-In Pruning
*(Basis: `src/extensions.rs:1447-1900`, `src/document.rs:224-226`)*

- Struct `ViewportLayerOverride`:
  - `layer_id: LayerId`
  - `frozen: bool`
  - `color: Option<Color>`
  - `linetype_id: Option<LinetypeId>`
  - `lineweight: Option<i16>`
  - `transparency: Option<u8>`
- Default semantics: Every `ViewportLayerOverride` on a live `Viewport` creates `Hard` references to `layer_id` (Layer table) and `linetype_id` (Linetype table, when `Some`). Both `PURGE` (`compute_hard_reachable_refs*` / `purge_unreferenced_tables*`) and `verify_referential_integrity` enforce these `Hard` refs so overridden layers/linetypes are never silently stripped.
- Opt-in helper: `Document::prune_unused_viewport_overrides(&mut self) -> usize` removes `ViewportLayerOverride` entries whose `layer_id` is neither referenced by any non-viewport entity in ModelSpace/PaperSpace/blocks nor by any `Hard` extension `TypedRef`, returning the total count of pruned override entries so callers can explicitly run `doc.prune_unused_viewport_overrides()` prior to `doc.purge()`.

#### `V02-D4` (Option A): `Dimension`, `DimStyle`, Compact Bitmask `DimStyleOverrides`, `Ray`, `XLine`, `Leader`, `MLeader`/`MLeaderStyle`, and `Table`/`TableStyle`
*(Basis: `01M8GTQS39` AC-1..AC-3, `src/tables.rs`, `src/schema.rs`)*

1. **Extended Table Types (`src/tables.rs`, encoded in `CXTB`)**:
   - `DimStyleId(pub u32)` & `DimStyle`:
     - `id: DimStyleId`, `name: StringId`
     - `text_style_id: TextStyleId` (`Hard` ref), `dim_linetype_id: Option<LinetypeId>`, `ext1_linetype_id: Option<LinetypeId>`, `ext2_linetype_id: Option<LinetypeId>` (`Hard` refs when `Some`)
     - `arrow_block_1: Option<BlockId>`, `arrow_block_2: Option<BlockId>`, `leader_arrow_block: Option<BlockId>` (`Hard` refs when `Some`)
     - `text_height: f64` (`DIMTXT`, `> 0.0`), `arrow_size: f64` (`DIMASZ`, `>= 0.0`), `ext_line_offset: f64` (`DIMEXO`, `>= 0.0`), `ext_line_extend: f64` (`DIMEXE`, `>= 0.0`), `text_gap: f64` (`DIMGAP`), `scale_factor: f64` (`DIMSCALE`, `>= 0.0`), `linear_scale: f64` (`DIMLFAC`, finite != 0.0), `tick_size: f64` (`DIMTSZ`, `>= 0.0`), `center_mark_size: f64` (`DIMCEN`), `dim_line_increment: f64` (`DIMDLI`, `>= 0.0`), `rounding: f64` (`DIMRND`, `>= 0.0`)
     - `dim_line_color: Color` (`DIMCLRD`), `ext_line_color: Color` (`DIMCLRE`), `text_color: Color` (`DIMCLRT`)
     - `dim_line_weight: i16` (`DIMLWD`), `ext_line_weight: i16` (`DIMLWE`)
     - `linear_precision: u8` (`DIMDEC`, `0..=12`), `angular_precision: u8` (`DIMADEC`, `0..=12`), `linear_unit_format: u8` (`DIMLUNIT`), `angular_unit_format: u8` (`DIMAUNIT`), `zero_suppression: u8` (`DIMZIN`), `angular_zero_suppression: u8` (`DIMAZIN`), `decimal_separator: u8` (`DIMDSEP`, e.g. `b'.'` or `b','`), `text_vertical_pos: u8` (`DIMTAD`), `text_horizontal_pos: u8` (`DIMJUST`), `text_alignment_flags: u8` (`DIMTIH`/`DIMTOH`), `suppress_flags: u8` (`DIMSD1`/`DIMSD2`/`DIMSE1`/`DIMSE2`)
     - `post_fix: StringId` (`DIMPOST`, empty string `""` when unused — prefix/suffix template such as `"<> mm"` or `"R<>"`)
     - `alt_units_enabled: bool` (`DIMALT`), `alt_scale: f64` (`DIMALTF`, `> 0.0`), `alt_precision: u8` (`DIMALTD`, `0..=12`), `alt_post_fix: StringId` (`DIMAPOST`)
   - `DimStyleOverrides` (zero JSON DOM, compact typed bitmask):
     - `pub struct DimStyleOverrides { pub mask: u64, pub values: Option<Box<DimStyleOverrideValues>> }`
     - Invariant: `mask == 0` iff `values.is_none()` (zero heap allocation and 8 wire bytes when no overrides exist; on wire, only fields whose bit in `mask` is `1` are serialized in ascending bit order `0..31`; unknown high bits `>= 32` rejected with `Error::InvalidData` in v0.2).
     - Bit assignments (`0..=31`): `0: text_style_id`, `1: text_height`, `2: arrow_size`, `3: ext_line_offset`, `4: ext_line_extend`, `5: text_gap`, `6: scale_factor`, `7: linear_scale`, `8: tick_size`, `9: center_mark_size`, `10: dim_line_color`, `11: ext_line_color`, `12: text_color`, `13: dim_line_weight`, `14: ext_line_weight`, `15: linear_precision`, `16: angular_precision`, `17: linear_unit_format`, `18: angular_unit_format`, `19: zero_suppression`, `20: angular_zero_suppression`, `21: decimal_separator`, `22: text_vertical_pos`, `23: text_horizontal_pos`, `24: text_alignment_flags`, `25: suppress_flags`, `26: post_fix`, `27: arrow_block_1`, `28: arrow_block_2`, `29: dim_linetype_id`, `30: ext1_linetype_id`, `31: ext2_linetype_id`.
   - `MLeaderStyleId(pub u32)` & `MLeaderStyle`:
     - `id: MLeaderStyleId`, `name: StringId`, `text_style_id: TextStyleId`, `arrow_block_id: Option<BlockId>`, `content_block_id: Option<BlockId>`, `leader_linetype_id: Option<LinetypeId>`, `leader_color: Color`, `text_color: Color`, `leader_lineweight: i16`, `leader_type: u8` (`0 = None`, `1 = Straight`, `2 = Spline`), `content_type: u8` (`0 = None`, `1 = Block`, `2 = MText`), `arrow_size: f64`, `text_height: f64`, `dogleg_length: f64`, `landing_gap: f64`, `enable_landing: bool`, `enable_dogleg: bool`, `scale: f64` (`> 0.0`).
   - `TableStyleId(pub u32)` & `TableStyle`:
     - `id: TableStyleId`, `name: StringId`, `text_style_id: TextStyleId`, `flow_direction: u8` (`0 = Down`, `1 = Up`), `horizontal_cell_margin: f64` (`>= 0.0`), `vertical_cell_margin: f64` (`>= 0.0`), `title_suppressed: bool`, `header_suppressed: bool`, `title_text_height: f64`, `header_text_height: f64`, `data_text_height: f64`, `grid_color: Color`, `text_color: Color`, `fill_color: Option<Color>`.

2. **7 Extended Entity Kinds (`EntityKind` tags `13..=19` in `src/schema.rs`)**:
   - **Tag `13` — `Dimension`**:
     - `dim_style_id: DimStyleId`, `overrides: DimStyleOverrides`, `kind: DimensionKind` (8 typed variants):
       1. `Linear { def_point_1: [f64; 3], def_point_2: [f64; 3], dim_line_point: [f64; 3], rotation: f64, oblique_angle: f64 }` (`tag = 0`)
       2. `Aligned { def_point_1: [f64; 3], def_point_2: [f64; 3], dim_line_point: [f64; 3], oblique_angle: f64 }` (`tag = 1`)
       3. `Angular { line1_start: [f64; 3], line1_end: [f64; 3], line2_start: [f64; 3], line2_end: [f64; 3], arc_point: [f64; 3] }` (`tag = 2`)
       4. `Angular3P { vertex: [f64; 3], point_1: [f64; 3], point_2: [f64; 3], arc_point: [f64; 3] }` (`tag = 3`)
       5. `Diameter { chord_point_1: [f64; 3], chord_point_2: [f64; 3], leader_length: f64 }` (`tag = 4`)
       6. `Radius { center: [f64; 3], chord_point: [f64; 3], leader_length: f64 }` (`tag = 5`)
       7. `Ordinate { feature_point: [f64; 3], leader_end: [f64; 3], is_x_datum: bool, origin: [f64; 3] }` (`tag = 6`)
       8. `ArcLength { center: [f64; 3], point_1: [f64; 3], point_2: [f64; 3], arc_point: [f64; 3], is_partial: bool }` (`tag = 7`)
     - Common `Dimension` fields: `text_midpoint: Option<[f64; 3]>`, `text_override: Option<StringId>`, `text_rotation: f64`, `attachment_point: u8` (`1..=9`), `actual_measurement: Option<f64>`, `assoc_block_id: Option<BlockId>` (`Hard` ref when `Some`), `associative: Option<AssociativeBinding>`, `extrusion: Option<[f64; 3]>`.
   - **Tag `14` — `Viewport`**: Specified in `V02-D2` and `V02-D3`.
   - **Tag `15` — `Ray`**: `origin: [f64; 3]` (WCS finite), `direction: [f64; 3]` (WCS finite non-zero; normalized on canonical check, rejected if `len <= 1e-12`).
   - **Tag `16` — `XLine`**: `origin: [f64; 3]` (WCS finite), `direction: [f64; 3]` (WCS finite non-zero; rejected if `len <= 1e-12`).
   - **Tag `17` — `Leader`**: `vertices: Vec<[f64; 3]>` (`>= 2` WCS points), `dim_style_id: DimStyleId`, `overrides: DimStyleOverrides`, `annotation_ref: Option<EntityId>` (`Hard` ref when `Some`), `annotation_type: u8` (`0 = Text`, `1 = Tolerance`, `2 = Block`, `3 = None`), `arrowhead_enabled: bool`, `hookline_enabled: bool`, `hookline_positive_x: bool`, `spline_path: bool`, `horizontal_dir: [f64; 3]`, `text_height: f64`, `text_width: f64`, `associative: Option<AssociativeBinding>`, `extrusion: Option<[f64; 3]>`.
   - **Tag `18` — `MLeader`**: `style_id: MLeaderStyleId`, `leader_clusters: Vec<MLeaderCluster>` (each cluster has `landing_point: [f64; 3]`, `dogleg_vector: [f64; 3]`, `dogleg_length: f64`, `lines: Vec<MLeaderLine>` where each line has `vertices: Vec<[f64; 3]>` with `>= 1` point), `content: MLeaderContent` (`None`, `MText { position: [f64; 3], direction: [f64; 3], text: StringId, text_style_id: TextStyleId, text_height: f64, width: f64, rotation: f64, attachment: u8, color: Color }`, `Block { block_id: BlockId, position: [f64; 3], scale: [f64; 3], rotation: f64, color: Color, attributes: Vec<(StringId, StringId)> }`), `scale: f64` (`> 0.0`), `leader_type: u8`, `enable_landing: bool`, `enable_dogleg: bool`, `associative: Option<AssociativeBinding>`, `extrusion: Option<[f64; 3]>`.
   - **Tag `19` — `Table`**: `style_id: TableStyleId`, `position: [f64; 3]` (WCS insertion corner), `direction: [f64; 3]` (WCS X-axis horizontal direction, non-zero finite), `rows: u32`, `cols: u32` (hard DoS cap: `u64::from(rows) * u64::from(cols) <= 1_000_000`, `rows >= 1`, `cols >= 1`), `row_heights: Vec<f64>` (`len == rows`, finite `> 0.0`), `col_widths: Vec<f64>` (`len == cols`, finite `> 0.0`), `flow_direction: u8` (`0 = Down`, `1 = Up`), `cells: Vec<TableCell>` (sparse, sorted strictly ascending by `(row, col)`, bounds-checked `row < rows && col < cols`), `merges: Vec<TableCellMerge>` (`top_row <= bottom_row < rows && left_col <= right_col < cols`), `extrusion: Option<[f64; 3]>`.
     - `TableCell`: `row: u32`, `col: u32`, `content: TableCellContent` (`Empty`, `Text(StringId)`, `Block { block_id: BlockId, scale: f64, rotation: f64, auto_fit: bool }`), `text_style_id: Option<TextStyleId>`, `text_height: Option<f64>`, `text_color: Option<Color>`, `background_color: Option<Color>`, `alignment: u8` (`1..=9`), `rotation: f64`, `margins: Option<[f64; 2]>`, `border_mask: u8` (bits 0..3 top/right/bottom/left visibility), `border_color: Option<Color>`, `border_lineweight: Option<i16>`.
     - Spreadsheet formulas, field expressions, and external data-links are explicitly deferred to optional `ExtensionRecord` payloads (never bloat the core binary `TableCell` schema).

#### `V02-D5` (Option A): Strict `TransformPolicy::Rigid2D` Matrix Validation
*(Basis: `src/extensions.rs:166-175,270-300`; [No upstream precedent — local synthesis])*

- Add `pub const RIGID_2D_EPS: f64 = 1e-9;` and `pub fn validate_rigid_2d_matrix(m: [f64; 16], eps: f64) -> Result<()>` in `cadf::math`.
- For row-major 4x4 matrix `m = [m0..m15]`:
  1. All 16 entries MUST be finite; `eps` MUST be finite and `>= 0.0`.
  2. Affine bottom row: `|m[12]| <= eps`, `|m[13]| <= eps`, `|m[14]| <= eps`, `|m[15] - 1.0| <= eps`.
  3. Planar Z invariance (no 3D tilt, no Z scale, no Z translation): `|m[2]| <= eps`, `|m[6]| <= eps`, `|m[8]| <= eps`, `|m[9]| <= eps`, `|m[11]| <= eps`, `|m[10] - 1.0| <= eps`.
  4. Orthonormal upper-left 2x2 `R = [[m0, m1], [m4, m5]]`:
     - `|(m0*m0 + m4*m4) - 1.0| <= eps` (column 0 unit length)
     - `|(m1*m1 + m5*m5) - 1.0| <= eps` (column 1 unit length)
     - `|m0*m1 + m4*m5| <= eps` (columns orthogonal)
  5. Proper rotation (reject reflections/mirrors): `|(m0*m5 - m1*m4) - 1.0| <= eps`.
- Enforcement:
  - `CustomEntityEnvelope::apply_foreign_transform` calls `validate_rigid_2d_matrix(matrix, RIGID_2D_EPS)` when `self.transform_policy == TransformPolicy::Rigid2D` and rejects non-rigid matrices (mirror `det = -1`, scale, shear, 3D tilt, Z elevation shift) with `Error::InvalidData` leaving `self` completely unmodified.
  - `CustomEntityEnvelope::validate` also verifies `validate_rigid_2d_matrix(self.envelope_transform, RIGID_2D_EPS)` when `self.transform_policy == TransformPolicy::Rigid2D`, catching tampered envelopes on decode and `verify_container`.

#### `V02-D6` (Option A): Public Blob/Disposable Chunk-ID Helpers & Validated Proxy-Geometry Blobs
*(Basis: `src/document.rs:60-79,850-950`, `src/indexed.rs:501-560`, `src/extensions.rs:224-225`)*

- Promote and expose in `cadf` root (`src/document.rs` + `src/lib.rs`):
  - Constants: `pub const BLOB_CHUNK_PREFIX: u64 = 0x2000_0000_0000_0000;`, `pub const DISPOSABLE_CHUNK_PREFIX: u64 = 0x3000_0000_0000_0000;`, `pub const CHUNK_PREFIX_MASK: u64 = 0xF000_0000_0000_0000;`, `pub const CHUNK_LOW60_MASK: u64 = 0x0FFF_FFFF_FFFF_FFFF;`.
  - Pure `const fn` helpers:
    - `pub const fn blob_chunk_id(blob_id: u64) -> u64` (`BLOB_CHUNK_PREFIX | (blob_id & CHUNK_LOW60_MASK)`)
    - `pub const fn is_blob_chunk_id(chunk_id: u64) -> bool` (`(chunk_id & CHUNK_PREFIX_MASK) == BLOB_CHUNK_PREFIX`)
    - `pub const fn blob_id_from_chunk_id(chunk_id: u64) -> Option<u64>`
    - `pub const fn disposable_cache_chunk_id(cache_id: u64) -> u64` (`DISPOSABLE_CHUNK_PREFIX | (cache_id & CHUNK_LOW60_MASK)`)
  - Proxy geometry API:
    - `pub fn encode_proxy_geometry(entities: &[Entity]) -> Result<Vec<u8>>` — encodes a `CTIL` (`v1` if core-only, `v2` if extended entities present) entity payload suitable for storage as a `CBLB` blob payload.
    - `pub fn decode_proxy_geometry(bytes: &[u8], limits: &Limits, budget: &mut WorkBudget) -> Result<Vec<Entity>>` — validates and decodes a `CTIL` proxy payload.
    - `Document::insert_proxy_geometry(&mut self, entities: &[Entity]) -> Result<u64>` — encodes proxy entities via `encode_proxy_geometry`, computes deterministic 60-bit content-addressed `blob_id = xxh3_64(&ctil_bytes) & CHUNK_LOW60_MASK` (never `0`, mapping `0 -> 1`), inserts into `self.blobs`, and returns `blob_chunk_id(blob_id)` for assignment to `CustomEntityEnvelope::proxy_geometry_ref`.
    - `IndexedReader::load_blob_by_chunk_id(&mut self, chunk_id: u64) -> Result<Vec<u8>>` — validates `is_blob_chunk_id(chunk_id)` and loads the unwrapped blob bytes.
    - `IndexedReader::read_proxy_geometry(&mut self, chunk_id: u64) -> Result<Vec<Entity>>` — loads the blob via `load_blob_by_chunk_id` and decodes its inner `CTIL` payload with `decode_proxy_geometry`.
- Integrity & `PURGE` enforcement:
  - `PURGE` (`compute_hard_reachable_refs*` / `Document::purge`) treats `CustomEntityEnvelope::proxy_geometry_ref` (via `blob_id_from_chunk_id`) as a `Hard` blob reference so proxy geometry blobs are never garbage-collected while their envelope is live.
  - `verify_container` validates for every `CustomEntityEnvelope` with `proxy_geometry_ref = Some(cid)`:
    1. `is_blob_chunk_id(cid)` and `cid` exists in the TOC with `ChunkKind::Blob` (error if missing or wrong kind);
    2. When the unwrapped `CBLB` blob payload begins with `ENTITY_TILE_MAGIC` (`b"CTIL"`), `verify_container` decodes it with `decode_proxy_geometry` and verifies all table references (`LayerId`, `LinetypeId`, `TextStyleId`, `BlockId`, `DimStyleId`, `MLeaderStyleId`, `TableStyleId`) inside the proxy entities against the document's `CoreTables` and `ExtendedTables`.

#### `V02-D7` (Option A): `cadf-ffi` ABI v2 (`CADF_ABI_VERSION = 2`) with Frozen v1 `CadfReadBatchView`
*(Basis: `crates/cadf-ffi/src/types.rs:18,979-1012`, `crates/cadf-ffi/src/reader.rs:22-145,718-885`, `crates/cadf-ffi/include/cadf.h`)*

- Bump `pub const CADF_ABI_VERSION: u32 = 2;` in `crates/cadf-ffi/src/types.rs`.
- **Frozen v1 Batch Struct Layout**: `CadfReadBatchView` MUST keep its exact v1 field list and ordering (`total_count`, `order_kinds`, `order_indices`, the 12 v1 inline typed batches `points`..`block_inserts`, and `_backing: *mut c_void`). `order_kinds` carries `CADF_ENTITY_KIND_*` tags `1..=19`, and `order_indices` indexes into either the v1 inline batch (tags `1..=12`) or the corresponding v0.2 batch (tags `13..=19`).
- **7 Additive Opaque Batch Getter Functions** (zero ABI bloat on `CadfReadBatchView`, all taking `const CadfReadBatchView *batch`, `size_t out_struct_size`, and typed `out_batch` pointer validated via `validate_struct_size`):
  1. `cadf_read_batch_dimensions(batch, out_struct_size, out_batch: *mut CadfDimensionBatch) -> CadfStatus`
  2. `cadf_read_batch_viewports(batch, out_struct_size, out_batch: *mut CadfViewportBatch) -> CadfStatus`
  3. `cadf_read_batch_rays(batch, out_struct_size, out_batch: *mut CadfRayBatch) -> CadfStatus`
  4. `cadf_read_batch_xlines(batch, out_struct_size, out_batch: *mut CadfXLineBatch) -> CadfStatus`
  5. `cadf_read_batch_leaders(batch, out_struct_size, out_batch: *mut CadfLeaderBatch) -> CadfStatus`
  6. `cadf_read_batch_mleaders(batch, out_struct_size, out_batch: *mut CadfMLeaderBatch) -> CadfStatus`
  7. `cadf_read_batch_tables(batch, out_struct_size, out_batch: *mut CadfTableBatch) -> CadfStatus`
  - Returned slice pointers remain valid for the lifetime of `batch` until `cadf_read_batch_free(batch)`.
- **Additive Extended Table Functions** (`crates/cadf-ffi/src/tables.rs`):
  - `cadf_doc_upsert_dim_style`, `cadf_doc_dim_style_count`, `cadf_doc_get_dim_style`
  - `cadf_doc_upsert_mleader_style`, `cadf_doc_mleader_style_count`, `cadf_doc_get_mleader_style`
  - `cadf_doc_upsert_table_style`, `cadf_doc_table_style_count`, `cadf_doc_get_table_style`
- **Additive v0.2 Entity Push Functions** (`crates/cadf-ffi/src/entities.rs`):
  - `cadf_doc_push_dimensions`, `cadf_doc_push_viewports`, `cadf_doc_push_rays`, `cadf_doc_push_xlines`, `cadf_doc_push_leaders`, `cadf_doc_push_mleaders`, `cadf_doc_push_tables`
- Regenerate `crates/cadf-ffi/include/cadf.h` via `cbindgen` and verify zero drift via `crates/cadf-ffi/tests/header_drift.rs` plus C99 (`abi_c99.c`) and C++17 (`abi_cpp17.cpp`) compilation/execution tests.

---

### C. Memo #123 Technical Locks & `spanlane-cad` M2.5 Migration (`M123-1`..`M123-8`)

#### `M123-1`: Public `cadf::math` & Per-Field WCS/OCS/DCS Coordinate Contracts
*(Basis: `crates/cadf-adapter/src/math.rs:1-259`, `src/schema.rs:31`)*

- Create `pub mod math` in `cadf` (`src/math.rs`, strictly `no_std + alloc`, `#![forbid(unsafe_code)]`, zero external deps) exporting:
  - `pub const AAA_THRESHOLD: f64 = 1.0 / 64.0;`
  - `pub const DEFAULT_NORMAL_EPS: f64 = 1e-12;`
  - `pub const RIGID_2D_EPS: f64 = 1e-9;`
  - `pub struct OcsBasis { pub u: [f64; 3], pub v: [f64; 3], pub w: [f64; 3] }`
  - `pub fn normalize_unit_extrusion(normal: [f64; 3], eps: f64) -> Option<[f64; 3]>`
  - `pub fn arbitrary_axis_basis(normal: [f64; 3]) -> OcsBasis` (with tuple conversion helper `as_tuple(self) -> ([f64; 3], [f64; 3], [f64; 3])`)
  - `pub fn ocs_to_wcs(point: [f64; 3], normal: [f64; 3]) -> [f64; 3]`
  - `pub fn wcs_to_ocs(point: [f64; 3], normal: [f64; 3]) -> [f64; 3]`
  - `pub fn validate_rigid_2d_matrix(matrix: [f64; 16], eps: f64) -> Result<()>`
- `crates/cadf-adapter/src/math.rs` re-exports `AAA_THRESHOLD`, `DEFAULT_NORMAL_EPS`, `RIGID_2D_EPS`, `OcsBasis`, `normalize_unit_extrusion`, `ocs_to_wcs`, `wcs_to_ocs`, `validate_rigid_2d_matrix` from `cadf::math` (keeping `arbitrary_axis_basis` tuple wrapper or delegating directly to `cadf::math::arbitrary_axis_basis(n).as_tuple()` to preserve existing `cadf-adapter` signature).
- **Exact Per-Field Coordinate System Contract** (all points stored in IEEE-754 `f64`):
  - `Dimension`: All definition points (`def_point_1`, `def_point_2`, `dim_line_point`, `line1_start/end`, `line2_start/end`, `vertex`, `point_1/2`, `arc_point`, `chord_point_1/2`, `center`, `feature_point`, `leader_end`, `origin`) and `text_midpoint` are **WCS 3D**; `extrusion` is **WCS unit normal** defining the dimension's OCS plane for `rotation` and `text_rotation` (in radians, CCW from OCS `+X`).
  - `Viewport`: `center`, `width`, `height`, and `ViewportClip::InlineLoop` vertices are **PaperSpace 2D/3D (WCS of the PaperSpace layout)**; `view_center` is **DCS 2D**; `view_target` and `view_direction` are **ModelSpace WCS 3D**; `view_height` is **DCS scalar**; `twist_angle` is **DCS CCW radians**.
  - `Ray` / `XLine`: `origin` and `direction` are **WCS 3D**.
  - `Leader`: `vertices` and `horizontal_dir` are **WCS 3D**; `extrusion` is **WCS unit normal**.
  - `MLeader`: `landing_point`, `dogleg_vector`, `lines[].vertices`, `MText.position`, `MText.direction`, and `Block.position` are **WCS 3D**; `extrusion` is **WCS unit normal**.
  - `Table`: `position` and `direction` are **WCS 3D**; `extrusion` is **WCS unit normal** (`row_heights`, `col_widths` are WCS/entity-space distances along `-Y_local` / `+X_local` derived from `(direction, extrusion)`).

#### `M123-2`: Unconditional Tier 0 Unbounded Routing, Exact Slab Intersection, and Finite Extents
*(Basis: `src/spatial.rs:56-63,248-346,892-905`, `src/indexed.rs:163-168,286-305,347-500`, `src/document.rs:1324-1342`, `src/schema.rs`)*

- Define `pub enum SpatialBounds { Finite(Aabb3), Unbounded { anchor: [f64; 3] } }` and `Entity::spatial_bounds(&self) -> Result<SpatialBounds>` + `Entity::is_unbounded(&self) -> bool` (`true` for `Ray` and `XLine`, `false` for all finite entities).
- `Entity::aabb(&self)` and `Entity::aabb_with_context(&self, ...)` return the degenerate finite anchor box `Aabb3::from_point(origin)` for `Ray` and `XLine` (never emitting `f64::INFINITY` or NaN), while `Entity::spatial_bounds()` classifies them explicitly as `SpatialBounds::Unbounded { anchor: origin }`.
- Add `pub const CUSTOM_ENTITY_FLAG_UNBOUNDED: u16 = 0x0004;` in `src/extensions.rs` and `pub const TILE_FLAG_HAS_UNBOUNDED: u8 = 0x01;` in `src/spatial.rs`.
- `SpatialTileHeader` gains `pub flags: u8` stored in the existing byte 7 (`reserved` slot at `src/spatial.rs:286`, keeping fixed header length at 114 bytes and `CSPT` version `1`; `flags == 0` is byte-identical to v0.1).
- Partitioner (`src/spatial.rs`):
  - Every `Ray`, `XLine`, and `CustomEntityEnvelope` with `CUSTOM_ENTITY_FLAG_UNBOUNDED` is routed **unconditionally** to Tier 0 (`SpatialTier::Oversized`), setting `TILE_FLAG_HAS_UNBOUNDED` on that space's Tier 0 tile header.
  - Anchor points of unbounded entities are NOT used to inflate Tier 1 grid bounds or finite drawing extents. Tier 0 tile `aabb` is the union of all finite entities/envelopes in Tier 0; if Tier 0 contains ONLY unbounded entities/envelopes, Tier 0 tile `aabb` is the union of their finite anchor points (`origin` / `env.aabb`) so `Aabb3::validate()` always holds.
- `verify_container` (`src/document.rs:1324-1342`):
  - Rejects any `Ray`, `XLine`, or `CUSTOM_ENTITY_FLAG_UNBOUNDED` envelope placed in a Tier 1 (`LocalHilbert`) tile (`Error` issue).
  - Verifies `(tile.header.flags & TILE_FLAG_HAS_UNBOUNDED != 0)` matches the exact presence of unbounded entities/envelopes in Tier 0 (rejecting missing or spurious `TILE_FLAG_HAS_UNBOUNDED`).
  - Recomputes expected Tier 0 tile AABB using the same finite-first / anchor-fallback rule as the partitioner so spaces mixing finite oversized entities and unbounded `Ray`/`XLine` entities never trigger false `tile_aabb_mismatch` errors.
- `IndexedReader` Lazy Queries & Exact Slab Intersection (`src/indexed.rs`):
  - `IndexedReader::query_space_tiles` (`src/indexed.rs:286-305`) preserves its zero-tile-I/O invariant: Tier 0 (`oversized_tiles`) remains unconditionally prepended without decoding any tile header or payload.
  - `IndexedReader::query_and_merge_filtered` decodes candidate tiles, skips tiles whose `layer_summary` has no visible layers, tests finite entities by AABB intersection, and tests each `Ray` (`t >= 0.0`) and `XLine` (`t in (-inf, +inf)`) against the query `bbox` using exact Kay-Kajiya 3D slab intersection (handling axis-parallel zero direction components cleanly with `origin[i] in [min[i], max[i]]`), returning only intersecting visible entities in `(draw_order, entity_id)` order.
  - `IndexedReader::custom_entity_owner_chunk_id` (`src/indexed.rs:347-372`) checks `(env.flags & CUSTOM_ENTITY_FLAG_UNBOUNDED) != 0` FIRST and routes directly to `self.oversized_tiles.get(&env.space_id).copied()` (never matching a Tier 1 R-tree leaf).
  - `IndexedReader::custom_entities_in_bbox` (`src/indexed.rs:414-436`) always includes `CUSTOM_ENTITY_FLAG_UNBOUNDED` envelopes matching `space_id` and `layer_visible` regardless of `env.aabb.intersects(bbox)`.
- Finite Extents APIs:
  - `Document::finite_drawing_extents(&self, space_id: SpaceId) -> Result<Option<Aabb3>>` — computes tight finite `Aabb3` over all finite core entities (excluding `Ray`/`XLine`) and finite custom entities (excluding `CUSTOM_ENTITY_FLAG_UNBOUNDED`) in `space_id`.
  - `IndexedReader::finite_rtree_extents(&self, space_id: SpaceId) -> Option<Aabb3>` — zero-tile-I/O union AABB over the Tier 1 `PackedRTree` leaves for `space_id`.
  - `IndexedReader::finite_space_extents(&mut self, space_id: SpaceId) -> Result<Option<Aabb3>>` — computes full finite extents matching `Document::finite_drawing_extents` by unioning `finite_rtree_extents(space_id)` with the finite entities/envelopes of the space's Tier 0 tile (loading Tier 0 only when present in `oversized_tiles`, excluding `Ray`/`XLine`/`CUSTOM_ENTITY_FLAG_UNBOUNDED`).

#### `M123-3`: Referential Integrity & `PURGE` for Extended Tables, Viewports, Leaders, Dimensions, and Proxies
*(Basis: `src/extensions.rs:73-122,1211-1237,1431-1900`, `spanlane-cad-doc/src/draft_ext.rs:600-606`, `tests/s1_4_extensions_integrity.rs:689,695`)*

- Extend `RefKind`:
  - `RefKind::DimStyle = 5` (already reserved at `src/extensions.rs:83`, now live against `ExtendedTables::dim_styles`)
  - `RefKind::TableStyle = 8` (live against `ExtendedTables::table_styles`)
  - `RefKind::MLeaderStyle = 9` (live against `ExtendedTables::mleader_styles`)
- **Backward-Compatible `RefKind::DimStyle` v0.1 Tolerance**: Pre-upgrade v0.1 `spanlane-cad` files emit `Hard` `RefKind::DimStyle` refs pointing to `ExtensionRecord::record_id` while `ExtendedTables::dim_styles` is empty. Therefore `verify_referential_integrity_with_extended` and `verify_container` retain v0.1 tolerance (do not flag missing `DimStyleId`) when `format_version == FormatVersion::V0_1 && extended_tables.dim_styles.is_empty()`, and enforce `RefKind::DimStyle` strictly against `ExtendedTables::dim_styles` whenever `format_version >= FormatVersion::V0_2 || !extended_tables.dim_styles.is_empty()`.
- **API & Type Compatibility (`src/extensions.rs`)**:
  - Preserve existing `ReachableRefs::dim_styles: BTreeSet<u64>` (`src/extensions.rs:1221`) for v0.1 source compatibility, and add `pub mleader_styles: BTreeSet<MLeaderStyleId>` and `pub table_styles: BTreeSet<TableStyleId>`.
  - Follow existing `PurgeReport` naming (`src/extensions.rs:1431-1442`): add `pub purged_dim_styles: Vec<DimStyleId>`, `pub purged_mleader_styles: Vec<MLeaderStyleId>`, `pub purged_table_styles: Vec<TableStyleId>`.
  - Preserve all 5 v0.1 public function signatures (`compute_hard_reachable_refs`, `compute_hard_reachable_refs_by_space`, `purge_unreferenced_tables`, `purge_unreferenced_tables_by_space`, `verify_referential_integrity`) delegating to new `*_with_extended` variants (`compute_hard_reachable_refs_with_extended`, `compute_hard_reachable_refs_by_space_with_extended`, `purge_unreferenced_tables_with_extended`, `purge_unreferenced_tables_by_space_with_extended`, `verify_referential_integrity_with_extended`) that accept `&ExtendedTables` / `&mut ExtendedTables` (and `format_version: FormatVersion` for integrity verification). `Document::purge(&mut self)` calls `purge_unreferenced_tables_by_space_with_extended`.
- Iterative BFS reachability & `verify_referential_integrity_with_extended` traverse:
  - `Dimension`: `dim_style_id`, `overrides` (`text_style_id`, `arrow_block_1/2`, `dim/ext1/ext2_linetype_id`), `assoc_block_id` (`Hard` BlockDef ref)
  - `DimStyle`: `text_style_id`, `dim/ext1/ext2_linetype_id`, `arrow_block_1/2`, `leader_arrow_block`
  - `Viewport`: `clip` (`ViewportClip::EntityRef` -> `Hard` Entity ref in same space), `layer_overrides` (`layer_id` -> `Hard` Layer ref, `linetype_id` -> `Hard` Linetype ref)
  - `Leader`: `dim_style_id`, `overrides`, `annotation_ref` (`Hard` Entity ref)
  - `MLeader`: `style_id`, `content::MText.text_style_id`, `content::Block.block_id`
  - `MLeaderStyle`: `text_style_id`, `arrow_block_id`, `content_block_id`, `leader_linetype_id`
  - `Table`: `style_id`, per-cell `text_style_id`, per-cell `Block.block_id`
  - `TableStyle`: `text_style_id`
  - `CustomEntityEnvelope`: `proxy_geometry_ref` -> `Hard` Blob ref (`blob_id_from_chunk_id`), plus `refs[]` with `DimStyle`/`TableStyle`/`MLeaderStyle`.

#### `M123-4`: Associativity (`BindingKind`, `SubElementRef`, `AssociativeBinding`, `ENTITY_FLAG_STALE_ASSOCIATIVITY`)
*(Basis: `src/schema.rs:34-40,1123`, `src/extensions.rs:371-396,1200-1445`, `src/document.rs:507-525`)*

- Add `pub const ENTITY_FLAG_STALE_ASSOCIATIVITY: u16 = 1 << 3;` on `CommonProps::flags`.
- Add `pub fn canonical_custom_entity_fingerprint(env: &CustomEntityEnvelope) -> u64` hashing `extension_id`, `space_id`, `aabb`, `envelope_transform`, `transform_policy`, `flags`, and `payload_bytes` deterministically via `xxh3_64`.
- Update `BindingKind` reconciliation (`reconcile_extensions_on_save_iter` / `detect_stale_bindings`) to resolve target `EntityId` across ALL live core entities (tags `1..=19`) AND live `CustomEntityEnvelope`s (using `canonical_geometry_fingerprint` for core/v0.2 entities and `canonical_custom_entity_fingerprint` for custom envelopes).
- Add native v0.2 associative binding structs on `Dimension`, `Leader`, and `MLeader` (serialized inside `CTIL v2` per-entity descriptors so entities carry self-contained associativity without requiring an `ExtensionRecord`):
  - `pub enum SubElementRef`: `WholeEntity (0)`, `Vertex(u32) (1)`, `Edge(u32) (2)`, `ArcCenter (3)`, `ArcStart (4)`, `ArcEnd (5)`, `Midpoint(u32) (6)`, `Custom { kind: u16, index: u32 } (7)`.
  - `pub struct AssociativeAnchor { pub target_id: EntityId, pub sub_element: SubElementRef, pub target_fingerprint: u64 }`.
  - `pub struct AssociativeBinding { pub anchors: Vec<AssociativeAnchor>, pub on_delete: OnDeletePolicy, pub on_target_modify: OnTargetModifyPolicy }`.
- Dual-mode save/reconcile contract:
  - **In-place mutation (`&mut self`)**: `Document::reconcile_associativity(&mut self, options: ReconcileOptions) -> Result<usize>` (also invoked by `Document::reconcile_extensions`) inspects every v0.2 entity with `associative = Some(binding)` across `self.spaces`, comparing each anchor against live entity/custom-entity fingerprints. If any anchor's target was deleted or its fingerprint changed and policy is `PreserveAndFlagStale`, set `ENTITY_FLAG_STALE_ASSOCIATIVITY` on `entity.common.flags` while preserving original `target_fingerprint`; if target deleted with `CascadeDelete`, clear `associative = None` and set `ENTITY_FLAG_STALE_ASSOCIATIVITY` (retaining visible annotation geometry); if `LockTargetGeometry`, return `Error::LockedTargetModified` unless `options.allow_locked_geometry_override` is set.
  - **Immutable save overlay (`&self` in `Document::build_canonical_chunks`, `src/document.rs:507-525`)**: `build_canonical_chunks(&self, ...)` MUST evaluate native entity `associative` bindings whenever ANY entity in `self.spaces` has `associative.is_some()` (completely independent of whether `self.extensions.records.is_empty()`), building a lightweight `BTreeMap<EntityId, (u16, bool)>` overlay (stale flags + cleared binding bit) applied during tile encoding and `required_format_version()` calculation without requiring `&mut self`.
- In `verify_container`: entities carrying `ENTITY_FLAG_STALE_ASSOCIATIVITY` emit an `IssueSeverity::Warning` (code `"stale_associativity"`), keeping `report.ok == true` while surfacing staleness to callers and `cadf verify`.

#### `M123-5`: Zero-Dependency `upgrade_draft_extensions_to_v02` (`spanlane-cad` M2.5 + Legacy DXF/DWG)
*(Basis: `spanlane-cad-doc/src/draft_ext.rs:25-469`, `spanlane-cad-interop-dxf/src/ext_payload.rs:51-147`, `spanlane-cad-interop-dwg/src/mapping.rs:66-84,1363-1374`; [No upstream precedent — local synthesis])*

- Add `pub mod upgrade` (`src/upgrade.rs`, `no_std + alloc`, `#![forbid(unsafe_code)]`, ZERO new Cargo dependencies, `PureValue`-pure with zero host/UI coupling) containing a strict, bounded recursive-descent JSON reader (depth cap 16, token/byte budget bound via `WorkBudget`) and public entrypoint:
  ```rust
  pub struct UpgradeV02Report {
      pub dim_styles_migrated: usize,
      pub dimensions_migrated: usize,
      pub viewports_migrated: usize,
      pub overall_viewports_dropped: usize,
      pub rays_migrated: usize,
      pub xlines_migrated: usize,
      pub associative_bindings_preserved: usize,
      pub skipped_envelopes: usize,
      pub stripped_extensions: Vec<String>,
  }

  pub fn upgrade_draft_extensions_to_v02(doc: &mut Document) -> Result<UpgradeV02Report>
  ```
- **Dual DXF Tag Array Decoding (Required)**: `src/upgrade.rs` MUST decode BOTH tag serialization shapes emitted by `spanlane-cad`:
  1. Pre-M2.5 DXF `raw_tags` (`spanlane-cad-interop-dxf/src/ext_payload.rs:51-75`): externally-tagged JSON objects `[{"code": 140, "value": {"Real": 2.5}}, ...]` supporting all 7 `RawTagValue` variants (`Str`, `Real`, `Int16`, `Int32`, `Int64`, `Bool`, `Hex`).
  2. M2.5 `raw_dxf_tags` (`spanlane-cad-doc/src/draft_ext.rs:112,239,364`): 2-element JSON tuple arrays `[[140, "2.5"], ...]` (`Vec<(i32, String)>`).
- **Foreign-Transformed / Invalidated Draft Envelope Handling**:
  - If `env.flags & CUSTOM_ENTITY_FLAG_INVALIDATED != 0`: leave the envelope untouched in `doc.extensions` and increment `skipped_envelopes` (never discard invalidated foreign edits).
  - If `env.flags & CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED != 0` and `env.envelope_transform != IDENTITY_TRANSFORM`:
    - For `Dimension`, `Ray`, and `XLine`: transform every extracted 3D point by `env.envelope_transform` and every direction vector by its upper-left 3x3 linear submatrix (rejecting non-finite or zero-length direction vectors by leaving the envelope untouched and incrementing `skipped_envelopes`).
    - For `Viewport` (which uses `TransformPolicy::Immutable`): leave untouched and increment `skipped_envelopes` if unexpectedly marked foreign-transformed.
- Exact decoding matrix for all three `cadf.draft.*` extensions:
  1. **`cadf.draft.dimension` (`DocumentScoped` `ExtensionRecord` -> `ExtendedTables::dim_styles`)**:
     - Decodes M2.5 `DimStylePayloadV1` (`name`, `text_height`, `arrow_size`, `ext_line_offset`, `ext_line_extend`, `precision`, `raw_dxf_tags`) AND legacy DWG aliases (`dimtxt`, `dimasz`, `dimexo`, `dimexe`) AND pre-M2.5 DXF `DraftDimStylePayload` (`name` + `raw_tags` extracting DXF codes `140`=`text_height`, `41`=`arrow_size`, `42`=`ext_line_offset`, `44`=`ext_line_extend`, `271`=`precision`, `3`=`post_fix`, `340`=`text_style`).
     - Resolves `TextStyleId` / `LinetypeId` from `rec.refs` (`RefKind::TextStyle`, `RefKind::Linetype`) or defaults to first valid `TextStyleId(0)`. Interns `name` and allocates deterministic `DimStyleId`, mapping old `record_id` -> new `DimStyleId` and `name` -> `DimStyleId`.
  2. **`cadf.draft.dimension` (`CustomEntityEnvelope` -> `EntityGeometry::Dimension`)**:
     - Decodes M2.5 `DimensionPayloadV1` (`kind`: `"Linear"`/`"Aligned"`/`"Radius"`/`"Diameter"`/`"Angular2Line"`/`"Angular3Point"`/`"Ordinate"`/`"ArcLength"`, `style_name`, `def_point_1`, `def_point_2`, `dim_line_point`, `text_midpoint`, `text_override`, `rotation_rad`, `text_height_override`, `arrow_size_override`, `raw_dxf_tags`) AND legacy DWG `LegacyDwgDimension` (`entity_type == "DIMENSION"`, `dim_style_name`, `kind`, `definition_point`, `text_middle_point`, `insertion_point`, `text`, `text_rotation`) AND pre-M2.5 DXF `DraftDimensionPayload` (`entity_type == "DIMENSION"`, `dim_style_name`, `raw_tags` extracting DXF codes `70` dim type bits `0..=6`, `10/20/30` dim line point, `11/21/31` text midpoint, `13/23/33` def_point_1, `14/24/34` def_point_2, `15/25/35` chord/angle point, `16/26/36` arc point, `1` text override, `50` rotation deg->rad, `52` oblique deg->rad, `40` leader_length).
     - Deterministic 3-point `DimensionPayloadV1` -> 4/5-point v0.2 variant mapping (when full DXF point groups `13/14/15/16` are absent from `raw_dxf_tags`):
       - `Angular2Line`: `line1_start = def_point_1`, `line1_end = dim_line_point`, `line2_start = def_point_2`, `line2_end = dim_line_point`, `arc_point = text_midpoint.unwrap_or(dim_line_point)` (overridden with exact `13`/`14`/`15`/`10`/`16` points whenever present in `raw_dxf_tags`).
       - `Angular3Point`: `vertex = dim_line_point`, `point_1 = def_point_1`, `point_2 = def_point_2`, `arc_point = text_midpoint.unwrap_or(dim_line_point)` (overridden with exact `15`/`13`/`14`/`10` points whenever present in `raw_dxf_tags`).
       - `Ordinate`: `feature_point = def_point_1`, `leader_end = def_point_2`, `origin = dim_line_point`, `is_x_datum =` DXF code `70` bit `64` if present in `raw_dxf_tags`, else `|def_point_2[0] - def_point_1[0]| <= |def_point_2[1] - def_point_1[1]|`.
       - `ArcLength`: `center = dim_line_point`, `point_1 = def_point_1`, `point_2 = def_point_2`, `arc_point = text_midpoint.unwrap_or(def_point_1)`, `is_partial = false` (overridden with exact `15`/`13`/`14`/`10` points whenever present in `raw_dxf_tags`).
     - Maps `text_height_override` / `arrow_size_override` into `DimStyleOverrides` bitmask (`bit 1`, `bit 2`).
     - Preserves original `EntityId`, `space_id`, `layer_id`, `draw_order`.
     - If an associative `ExtensionRecord` in `cadf.draft.dimension` binds to this envelope (`refs` contains `RefKind::Entity` -> `envelope.entity_id` with `BindingKind::EntityAttached` or `MultiEntityAttached`), converts its targets + fingerprints + policies into native `Dimension::associative: Some(AssociativeBinding { ... })`, increments `associative_bindings_preserved`, and consumes the migrated associative record.
  3. **`cadf.draft.viewport` (`CustomEntityEnvelope` -> `EntityGeometry::Viewport`)**:
     - Decodes DWG `ViewportPayload` (`center`, `width`, `height`, `view_center` `[x, y, _]` -> `[x, y]`, `view_direction`, `view_target`, `view_height`, `twist_angle`, `id`, `is_on` -> `VIEWPORT_FLAG_ON`) AND DXF `DraftViewportPayload` (`center`, `width`, `height`, `raw_tags` extracting DXF codes `12/22` view_center, `16/26/36` view_direction, `17/27/37` view_target, `45` view_height, `51` twist_angle deg->rad, `69` id, `68` status, `90` flags, `340` clip entity handle, `331` frozen layers).
     - **Consistent Synthetic Overall Viewport Handling (Resolves `V02-D2` Alignment)**: When decoded `id == 1` (synthetic PaperSpace overall viewport), consume and drop the redundant draft envelope without emitting a `Viewport` entity (incrementing `overall_viewports_dropped`), because `V02-D2` models floating viewports (`viewport_number >= 2` or `0`) only and the overall PaperSpace sheet is already represented in `CoreTables::layouts`. When `id <= 0`, normalize `viewport_number = 0` (unassigned floating viewport); when `id >= 2`, preserve `viewport_number = id`.
     - **Missing/Zero Legacy Field Clamping**: If `width <= 0.0 || height <= 0.0` or non-finite, leave envelope untouched and increment `skipped_envelopes`. If `view_height <= 0.0` (e.g. DWG `ViewportPayload` default `0.0` or missing DXF tag `45`), clamp/default to `height.max(1.0)`. If `view_direction` has length `<= 1e-12` (missing DXF tags `16/26/36`), default to `[0.0, 0.0, 1.0]`. Default `lens_length = 50.0`.
     - Preserves `EntityId`, `space_id`, `layer_id`, `draw_order`.
  4. **`cadf.draft.unbounded` (`CustomEntityEnvelope` -> `EntityGeometry::Ray` / `XLine`)**:
     - Decodes M2.5 `UnboundedPayloadV1` (`kind`: `"Ray"`/`"XLine"`, `origin`, `direction`, `raw_dxf_tags`) AND legacy `DraftUnboundedPayload`/`LegacyUnbounded` (`kind`: `"RAY"`/`"XLINE"` case-insensitive, `origin` or `base_point`, `direction`, `raw_tags`). Validates finite non-zero direction; preserves `EntityId`, `space_id`, `layer_id`, `draw_order`.
- **Safe Partial Migration & Declaration Stripping**:
  - Unparseable, invalid, or `INVALIDATED` payloads are NEVER deleted: they remain untouched in `doc.extensions` and increment `skipped_envelopes`.
  - When ALL envelopes and records belonging to a `cadf.draft.*` extension ID have been migrated (or dropped as synthetic overall `id == 1` viewports, leaving zero remaining references to that `extension_id`), remove its `ExtensionDecl` from `doc.extensions.extensions_used` (and `extensions_required` if present) and record its name in `report.stripped_extensions`.

#### `M123-6`: `semantic_diff` and CLI v0.2 Coverage
*(Basis: `src/semantic_diff.rs:1-120,161-169,955-1066`, `src/bin/cadf.rs:1-120`, `src/document.rs`)*

- `src/semantic_diff.rs`:
  - Remap `DimStyleId`, `MLeaderStyleId`, `TableStyleId` by canonical interned style name (parallel to existing `Layer`/`Linetype`/`TextStyle`/`Block` remapping) and diff `ExtendedTables` respecting `ignore_unreferenced_tables` via `compute_hard_reachable_refs_by_space_with_extended`.
  - Implement tolerance-aware semantic comparison for all 7 v0.2 entity kinds (`Dimension`, `Viewport`, `Ray`, `XLine`, `Leader`, `MLeader`, `Table`), including `DimStyleOverrides` equivalence, `ViewportClip::InlineLoop` equivalence, unit-direction collinearity for `Ray` (`+d`) and `XLine` (`+-d`), and sparse `TableCell` comparison.
  - **Deferred Cross-Entity `EntityId` Post-Pass**: Because `diff_space_entities` matches host-remapped entities via `entities_match_within_tol` before `id_remap` is populated (`src/semantic_diff.rs:955-1066`), matching MUST ignore raw `EntityId` values on `ViewportClip::EntityRef`, `Leader.annotation_ref`, and `AssociativeBinding.anchors[].target_id` during initial entity pairing, and MUST verify exact `id_remap[left_target_id] == right_target_id` in a dedicated post-pass once `id_remap` is complete (matching `diff_custom_entities` / `diff_extension_records`).
- `src/document.rs::inspect_container` & `src/bin/cadf.rs`: Print `FormatVersion`, `ExtendedTables` counts (`dim_styles`, `mleader_styles`, `table_styles`), entity kind histogram across all 19 kinds, `has_unbounded` tile flags, and `stale_associativity` warnings cleanly in `cadf inspect` and `cadf verify`.

#### `M123-7`: `cadf-adapter` Capabilities, Fallback Lowerers, Topological Sort, Pipeline, and `CSDC` v3 Sidecar
*(Basis: `crates/cadf-adapter/src/{capabilities.rs:82-150,fallback.rs:1-70,ports.rs:62-158,pipeline.rs:127-211,validate.rs:36-45}`, `crates/cadf-ffi/src/sidecar.rs:610-642,709-745`)*

- Add 6 capability booleans to `HostCapabilities` (`true` in `full()`, `false` in `minimal()`):
  - `supports_dimension: bool`
  - `supports_viewport: bool`
  - `supports_ray_xline: bool`
  - `supports_leader: bool`
  - `supports_mleader: bool`
  - `supports_table: bool`
- Add defaulted trait methods on `HostReader` / `HostWriter`:
  - `HostReader::read_extended_tables(&mut self, _strings: &mut StringPool) -> AdapterResult<ExtendedTables> { Ok(ExtendedTables::default()) }`
  - `HostWriter::write_extended_tables(&mut self, _tables: &ExtendedTables, _strings: &StringPool) -> AdapterResult<()> { Ok(()) }`
- **Extended Block Topological Sort (`crates/cadf-adapter/src/validate.rs:36-45`)**: `toposort_blocks` MUST traverse v0.2 block references (`Dimension.assoc_block_id`, `Dimension.overrides.arrow_block_1/2`, `MLeaderContent::Block.block_id`, `TableCellContent::Block.block_id`) in addition to `BlockInsert` so leaf-first ordering and cycle detection remain sound.
- **Mutable `StringPool` Context in Pipeline (`crates/cadf-adapter/src/pipeline.rs:127-211`)**: `write_document_to_host` takes `&Document` (immutable `StringPool`), so it MUST clone a local mutable `StringPool` (`let mut working_strings = doc.strings.clone();`), precompute per-space `finite_drawing_extents`, and pass `(&doc.tables, &doc.extended_tables, space_finite_extents, &mut working_strings)` into `apply_fallbacks_for_entity` before passing `&working_strings` to `HostWriter`.
- Deterministic fallback lowerers in `crates/cadf-adapter/src/fallback.rs` (emitting `DiagnosticCode` warnings under `DegradeWithWarning`, or returning `AdapterError::UnsupportedFeature` under `StrictReject`):
  - `Dimension` -> if `assoc_block_id` present and resolvable, emit `BlockInsert`; otherwise emit deterministic dimension lines + extension lines + ticks + `Text` primitives (interning formatted measurement text into `working_strings`)
  - `Viewport` -> closed `LwPolyline` frame (from `InlineLoop` or rectangular `center/width/height`)
  - `Ray` / `XLine` -> finite `Line` clipped to `space_finite_extents` (or deterministic fallback finite span centered on `origin` when a space has no finite entities)
  - `Leader` -> `Polyline3d` + arrowhead triangle `LwPolyline`/`Line`
  - `MLeader` -> leader `Polyline3d` segments + dogleg `Line` + `MText` or `BlockInsert` content
  - `Table` -> grid `Line`s + cell `MText` / `BlockInsert` content
- **`CSDC` v3 Sidecar Extended Style Remapping (`crates/cadf-ffi/src/sidecar.rs:610-642,709-745`)**: Add a backward-compatible `CSDC` v3 trailing/versioned section storing `DimStyle`, `MLeaderStyle`, and `TableStyle` `(id, name)` maps (retaining full v2 decode compatibility when reading older host files) and extend `remap_typed_refs` to remap `RefKind::DimStyle`, `RefKind::MLeaderStyle`, and `RefKind::TableStyle` by canonical style name across ARX/BRX round-trips.

#### `M123-8`: `adapters/arx` ARX 25 / BRX 25 SDK Parity
*(Basis: `adapters/arx/src/{host_headers.hpp:1-54,entry.cpp:1-350,exporter.cpp:463,1068,1487-1518,importer.cpp:203-206,1388-1393,host_compat.hpp}`)*

- SDK headers in `adapters/arx/src/host_headers.hpp`:
  - Include `dbdim.h`, `dbray.h`, `dbxline.h`, `dblead.h`, `dbmleader.h`, `dbmleaderstyle.h`, `dbtable.h`, and platform/host-guarded table style header (`#if defined(CAD_TARGET_BRX)` -> `#include "dbTableStyle.h"` or verified BRX path; ARX -> `#include "dbTableStyle.h"` / `#include "AcDb/AcDbTableStyle.h"` guarded via `__has_include`).
- Entrypoint ABI Guard (`adapters/arx/src/entry.cpp`):
  - Add an explicit `if (cadf_abi_version() != CADF_ABI_VERSION)` guard inside `kInitAppMsg` (currently absent in `entry.cpp:1-350`), aborting plugin initialization with a clear host command-line error if the linked `cadf_ffi` static/dynamic library ABI mismatches `cadf.h`.
- Export (`adapters/arx/src/exporter.cpp`):
  - **Strict Export Ordering (`exporter.cpp:1487-1518`)**: Export `AcDbDimStyleTable`, `ACAD_MLEADERSTYLE`, and `ACAD_TABLESTYLE` **AFTER** `export_layouts_and_blocks` (so all `BlockId`s referenced by `arrow_block_1/2` / `content_block_id` exist) and **BEFORE** `cadf_doc_import_sidecar_bytes` and `export_space_entities` (so `CSDC` v3 remapping and space entities resolve v0.2 style IDs).
  - **Mandatory Inheritance Cast Order**: Cast `AcDbTable::cast(ent)` **BEFORE** `AcDbBlockReference::cast(ent)` (because `AcDbTable` derives from `AcDbBlockReference` in both ObjectARX and BRX; casting `AcDbBlockReference` first would silently misclassify every table as a block insert).
  - **PaperSpace Overall Viewport Exclusion (`exporter.cpp:463,1068`)**: Narrow existing `job.skip_viewports` (which currently skips ALL `AcDbViewport` entities) to skip **ONLY** `vp->number() == 1` (the synthetic PaperSpace overall viewport); export all floating viewports (`vp->number() >= 2`) including clip boundary (`nonRectClipEntityId()`), frozen layers (`getFrozenLayerList`), twist angle, camera target/direction/height, and per-viewport layer property overrides where exposed by SDK.
  - Export all 8 `AcDbDimension` subclasses (`AcDbRotatedDimension`, `AcDbAlignedDimension`, `AcDb2LineAngularDimension`, `AcDb3PointAngularDimension`, `AcDbDiametricDimension`, `AcDbRadialDimension`, `AcDbOrdinateDimension`, `AcDbArcDimension`) including `dimBlockId()` (`assoc_block_id`) and typed `dim*` overrides; `AcDbRay`; `AcDbXline`; `AcDbLeader`; `AcDbMLeader`.
  - Use `ACHAR*` (`utf8_conv`) APIs consistently and wrap BRX `const` `CellEdgeMask` / `gridColor` overload differences in `host_compat.hpp`/`.cpp`.
- Import (`adapters/arx/src/importer.cpp`):
  - **PaperSpace Clear Narrowing (`importer.cpp:203-206`)**: Existing clear logic preserves ALL `AcDbViewport` entities, which creates phantom duplicate floating viewports on re-import. Update it to preserve **ONLY** `vp->number() == 1` (synthetic overall viewport) and erase all existing floating viewports (`vp->number() != 1`) before importing.
  - **4-Phase Mutual-Dependency Ordering (`importer.cpp:1388-1393`)**: Because `DimStyle`/`MLeaderStyle` reference `BlockId`s while block definitions can contain `Dimension`/`Leader`/`MLeader`/`Table` entities, split import into 4 strict phases:
    1. Create empty `AcDbBlockTableRecord` shells for every `tables.blocks` entry and record `BlockId -> AcDbObjectId`;
    2. Upsert `DimStyle`, `MLeaderStyle`, and `TableStyle` entries (binding their arrow/content block ObjectIds from phase 1);
    3. Populate block definition entities in leaf-first `toposort_blocks` order;
    4. Populate ModelSpace and PaperSpace layout entities in `(draw_order, entity_id)` order using all 7 v0.2 batch getters.
  - For `AcDbTable`: call `table->suppressRegenerateTable(true)` during bulk cell/merge/style population, then `table->suppressRegenerateTable(false)` and `table->generateLayout()` once complete to avoid O(N^2) host recomputation.
  - **2-Pass Post-Linker**: Pass 1 creates all entities in a space and records `EntityId -> AcDbObjectId`; Pass 2 links cross-entity references (`Viewport::clip` `EntityRef` via `setNonRectClipEntityId` + `setNonRectClipOn(true)`, `Viewport::layer_overrides` via `freezeLayersInViewport`, and `Leader::annotation_ref` via `attachAnnotation`) so forward-ordered entity references never fail regardless of `draw_order`.

---

### D. Operational, Build Hygiene & Release Hold Invariants

- **OP-1 (Zero New Cargo Dependencies in `cadf`)**: `Cargo.toml` dependencies list MUST remain unchanged (`twox-hash`, optional `lz4_flex`, `pco`, `ruzstd`, non-wasm `zstd`). `cadf` MUST continue to enforce `#![forbid(unsafe_code)]`, `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]`, `#![warn(missing_docs)]`, and `#![cfg_attr(not(feature = "std"), no_std)]`.
- **OP-2 (Rust Target & Windows Remote Execution Hygiene)**: All macOS `cargo` invocations MUST `cd` into `/Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a` (ensuring NVMe target routing via `.cargo/config.toml` rather than `/tmp` or USB). All Windows builds/tests MUST run strictly through `mutagen-remote` (never raw `ssh`/`schtasks`).
- **OP-3 (Clean Main & Worktree Isolation)**: Every commit in Track 2A lands on branch `feat/track2a-v02-branding` in `/Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a`. `/Volumes/SSD-512G-Mac/business/cad/cadf` remains untouched on `main`.
- **OP-4 (Release Hold Gate)**: Do NOT create or push git tag `v0.2.0`, do NOT run `cargo publish`, do NOT create `spanlane/cadf-release`, and do NOT modify `spanlane-cad/Cargo.toml` until explicit user sign-off after Wave Gate closure.

---

## Bounded Implementation Slices

### Slice S0 — SpanLane Branding Cleanup & Manifest/Packaging Hygiene

- **File Scope**:
  - `Cargo.toml`, `crates/cadf-adapter/Cargo.toml`, `crates/cadf-ffi/Cargo.toml`
  - `LICENSE-MIT`, `.github/workflows/ci.yml`, `README.md`
  - `docs/release-orchestrator/README.md`, `docs/release-orchestrator/release-adapters.yml`
  - `adapters/arx/resources/Info.plist`, `adapters/arx/packaging/macos/launcher/Info.plist.in`, `adapters/arx/packaging/macos/package_macos.sh`
  - `adapters/arx/packaging/PackageContents.xml.in`, `adapters/arx/packaging/windows/CADFAdapter.wxs`
  - `tests/s1_3_schema_spatial.rs`, `tests/s2_1_conformance_fuzz.rs`, `crates/cadf-ffi/examples/cadf_bench.rs`
- **Deliverables**:
  - Apply `BR-1`..`BR-5` exactly across every file in scope (bump crate versions to `0.2.0`, set `authors = ["SpanLane Contributors"]`, set `repository = "https://github.com/spanlane/cadf"`, remove `homepage`, update bundle/launcher/pkg/UTI identifiers to `app.spanlane.cadf*`, update `Info.plist` version `0.1.0` -> `0.2.0`, update `PackageContents.xml.in` and `CADFAdapter.wxs` company/directory names while preserving `UpgradeCode` and all component GUIDs, update `LICENSE-MIT`, CI comment, release orchestrator references, tests, benchmark, and `README.md`).
  - Leave all 4 historical ledgers (`docs/spec-v0.1-ledger.md`, `docs/spec-v0.2-storage-codecs-ledger.md`, `docs/spec-phase2-custom-adapters-ledger.md`, `docs/spec-phase3-official-adapters-ledger.md`) untouched.
- **Failure-Mode Verification Assertions (Inner Loop Gate)**:
  1. `rg --hidden --glob '!.git/**' -i "techton|gocoder|gmail" --glob '!docs/spec-*.md'` in the worktree returns zero matches (exit code 1), explicitly covering hidden files such as `.github/workflows/ci.yml`.
  2. `git diff docs/spec-v0.1-ledger.md docs/spec-v0.2-storage-codecs-ledger.md docs/spec-phase2-custom-adapters-ledger.md docs/spec-phase3-official-adapters-ledger.md` is empty.
  3. `UpgradeCode` (`C4E19A72-8B35-4D1F-A6C2-1F9E4B8D2A73`) and all 5 WiX component GUIDs in `CADFAdapter.wxs` plus `ProductCode` in `PackageContents.xml.in` match `main` verbatim.
  4. XML parse check (`ET.parse`) passes on `PackageContents.xml.in`, `Info.plist.in`, `adapters/arx/resources/Info.plist`, and `CADFAdapter.wxs`; `bash -n adapters/arx/packaging/macos/package_macos.sh` exits 0.
  5. `cargo check --workspace --all-targets` emits zero `redundant_homepage` warnings; `cargo test --test s1_3_schema_spatial --test s2_1_conformance_fuzz` passes.

### Slice S1 — `cadf` Core v0.2 (`math`, `CXTB`, `CTIL v2`, 7 Entities, Tier 0 Unbounded, Proxy, Ref/PURGE/Assoc/`Rigid2D`, `semantic_diff`, `upgrade`, CLI)

- **File Scope**:
  - New modules: `src/math.rs`, `src/upgrade.rs`
  - Modified modules: `src/lib.rs`, `src/container.rs`, `src/tables.rs`, `src/schema.rs`, `src/spatial.rs`, `src/codec.rs`, `src/extensions.rs`, `src/document.rs`, `src/writer.rs`, `src/append_log.rs`, `src/indexed.rs`, `src/semantic_diff.rs`, `src/bin/cadf.rs`
  - Workspace struct-literal sync for `SnapshotWriteOptions::min_format_version`: `crates/cadf-ffi/src/io.rs`, `tests/s2_1_conformance_fuzz.rs`, `tests/v0_1_1_aabb_and_bucketing.rs`
  - New tests: `tests/v0_2_extended_entities.rs`, `tests/v0_2_upgrade_and_math.rs`
  - Updated tests: `tests/semantic_diff_cli.rs`, `tests/v0_2_append_log.rs`, `tests/v0_2_archival_codecs.rs`
- **Deliverables**:
  - Implement `V02-D1`..`V02-D6` and `M123-1`..`M123-6` completely with zero new Cargo dependencies, `#![forbid(unsafe_code)]`, and full `no_std + alloc` compliance.
  - Implement adaptive `FormatVersion(0, 1)` vs `(0, 2)` emission via `SuperblockSlot::with_version` across `SnapshotWriter`, `Document`, and `AppendLogWriter`, `Document` `PartialEq`/`open_document_for_inspection`/`diff_containers`/`verify_container` step 6 `StringId` checks, `CXTB` chunk encode/decode, `CTIL v1`/`v2` adaptive tile codec + `Pcodec 0x10` v2 support, all 7 entity kinds + 3 extended tables + `DimStyleOverrides` bitmask + `Table` DoS cap, Tier 0 unbounded routing + `TILE_FLAG_HAS_UNBOUNDED` + zero-I/O `query_space_tiles` + exact slab intersection + `custom_entity_owner_chunk_id`/`custom_entities_in_bbox` unbounded routing + `finite_drawing_extents`/`finite_rtree_extents`/`finite_space_extents`, strict `Rigid2D` matrix validator, public blob/proxy helpers + `verify_container` proxy CTIL validation, v0.1-compatible `RefKind::DimStyle` tolerance + `*_with_extended` `PURGE`/integrity APIs + `prune_unused_viewport_overrides`, `AssociativeBinding` (both `&mut self` and immutable `build_canonical_chunks` overlay) + `ENTITY_FLAG_STALE_ASSOCIATIVITY`, `semantic_diff` v0.2 with deferred `id_remap` post-pass, CLI `verify`/`inspect`/`diff` updates, and zero-dependency `upgrade_draft_extensions_to_v02` (supporting both `raw_tags` and `raw_dxf_tags`, synthetic `id == 1` overall viewport drop, zero `view_height`/`view_direction` clamping, 3-point `DimensionPayloadV1` fallback, and foreign-transformed/invalidated envelope handling).
- **Failure-Mode Verification Assertions (Inner Loop Gate)**:
  1. **Adaptive Version & Backward Compatibility**: Core-only `Document` produces `FormatVersion(0, 1)` bytes identical to v0.1.1 (no `CXTB` chunk, `CTIL v1` tiles, `CSPT` flags = `0`) via both `SnapshotWriter` and `AppendLogWriter`. Adding any v0.2 entity/table or setting `min_format_version = Some(FormatVersion::V0_2)` emits `FormatVersion(0, 2)`; a simulated v0.1 reader rejects `0.2` in O(1) with `Error::UnsupportedVersion(0.2)`. Tampering a `0.1` header onto a `CXTB` or `CTIL v2` container fails `verify_container`. Out-of-bounds `StringId` in `ExtendedTables` or any of the 7 v0.2 entities fails `verify_container` step 6.
  2. **Verbatim Reuse & Pcodec v2**: Editing one tile in a mixed document to add a `Dimension` emits `CTIL v2` only for that tile while untouched v0.1 tiles reuse verbatim compressed bytes (`chunks_reused_verbatim > 0`); `CodecId::Pcodec` (`0x10`) round-trips `CTIL v2` tiles bit-identically (IEEE-754 `f64::to_bits()`).
  3. **All 7 Entities, 3 Tables, Bitmask & DoS Caps**: Round-trip every `DimensionKind` (all 8 variants), `DimStyle` (`DIMPOST`), `DimStyleOverrides` (empty 0-alloc path + populated bitmask + unknown bit rejection), `Viewport` (both `EntityRef` and `InlineLoop` clips + `ViewportLayerOverride`), `Ray`, `XLine`, `Leader`, `MLeader` (`None`/`MText`/`Block` contents), and `Table` (`Empty`/`Text`/`Block` cells + merges). Reject `Table` with `rows * cols > 1_000_000`, non-finite coordinates, zero `Ray`/`XLine` direction, duplicate `ViewportLayerOverride` `layer_id`, `viewport_number == 1`, or out-of-bounds cell/merge indices.
  4. **Unbounded Tier 0, Slab Intersection & Extents**: `Ray`/`XLine` and `CUSTOM_ENTITY_FLAG_UNBOUNDED` envelopes route unconditionally to Tier 0 with `TILE_FLAG_HAS_UNBOUNDED`, never inflate `finite_drawing_extents` / `finite_space_extents`, and `IndexedReader::finite_space_extents` equals `Document::finite_drawing_extents` even when Tier 0 holds both finite oversized entities and unbounded `Ray`/`XLine` entities. `IndexedReader::query_space_tiles` performs zero tile I/O; `query_and_merge_filtered` returns a `Ray`/`XLine` iff its half-line/full-line intersects `bbox` (verifying negative-t miss for `Ray` vs hit for `XLine`, axis-parallel inside/outside slabs, and hidden-layer skip); `custom_entities_in_bbox` returns `CUSTOM_ENTITY_FLAG_UNBOUNDED` envelopes matching layer regardless of `env.aabb`. `verify_container` rejects any unbounded entity in Tier 1 or missing/spurious `TILE_FLAG_HAS_UNBOUNDED`.
  5. **Strict `Rigid2D` Validation**: `apply_foreign_transform` under `TransformPolicy::Rigid2D` accepts pure 2D rotation + XY translation, and rejects reflection (`det = -1`), uniform/non-uniform scale, shear, 3D tilt, Z translation, and non-affine bottom row with `Error::InvalidData` while leaving `envelope_transform`, `aabb`, and `flags` unmodified.
  6. **Proxy Geometry, v0.1 Tolerance, `PURGE` & Associativity**: `insert_proxy_geometry` -> `read_proxy_geometry` round-trips cleanly; pre-upgrade v0.1 files with `Hard` `RefKind::DimStyle` targeting an `ExtensionRecord` and empty `ExtendedTables` pass `verify_container`, whereas v0.2 files with dangling `RefKind::DimStyle`/`MLeaderStyle`/`TableStyle` fail `verify_container`; `PURGE` retains `proxy_geometry_ref` blobs, `ViewportLayerOverride` layers/linetypes, `ViewportClip::EntityRef`, `Leader.annotation_ref`, `Dimension.assoc_block_id`, and all `DimStyle`/`MLeaderStyle`/`TableStyle` transitive deps; `prune_unused_viewport_overrides()` drops unused overrides so subsequent `purge()` removes the now-unreferenced layer; corrupting a proxy `CBLB`+`CTIL` blob's internal table ref fails `verify_container`; modifying an associated target on a document with zero `ExtensionRecord`s sets `ENTITY_FLAG_STALE_ASSOCIATIVITY` during `encode_to_vec` (`build_canonical_chunks` overlay) and triggers a `Warning` (not error) in `verify_container`.
  7. **`upgrade_draft_extensions_to_v02` & `semantic_diff` Post-Pass**: Migrates real JSON payloads matching `spanlane-cad` M2.5 `UnboundedPayloadV1`, `DimStylePayloadV1`, `DimensionPayloadV1` (including 3-point `Angular2Line`/`Angular3Point`/`Ordinate`/`ArcLength` + `raw_dxf_tags`), `DraftViewportPayload` (`raw_tags`), DWG `ViewportPayload` (including `view_height == 0.0` clamping and `id == 1` overall drop), and foreign-transformed/invalidated draft envelopes into native v0.2 entities/tables, preserves associative bindings, leaves malformed/invalidated envelopes intact (`skipped_envelopes >= 1`), strips fully migrated `cadf.draft.*` declarations from `extensions_used`, and passes `verify_container`. `diff_documents_semantic` passes with 0 diffs when `EntityId`s are remapped across `ViewportClip::EntityRef`, `Leader.annotation_ref`, and `AssociativeBinding.anchors[].target_id`, and fails when a remapped cross-entity reference points to a different entity.
  8. **Feature & Target Matrix**: `cargo check -p cadf --no-default-features`, `cargo check -p cadf --target wasm32-unknown-unknown --no-default-features --features lz4,codec-zstd`, `cargo check --workspace --all-targets`, and `cargo test -p cadf --all-features` all pass with zero warnings.

### Slice S2 — `cadf-adapter` v0.2 + `cadf-ffi` ABI v2 + `cadf.h` & C99/C++17 Tests

- **File Scope**:
  - `crates/cadf-adapter/src/{capabilities.rs,conformance.rs,error.rs,fallback.rs,lib.rs,math.rs,pipeline.rs,ports.rs,validate.rs}` and `crates/cadf-adapter/tests/adapter_tests.rs`
  - `crates/cadf-ffi/cbindgen.toml`, `crates/cadf-ffi/include/cadf.h`, `crates/cadf-ffi/src/{entities.rs,handles.rs,io.rs,lib.rs,reader.rs,sidecar.rs,tables.rs,types.rs}`
  - `crates/cadf-ffi/tests/{abi_c99.c,abi_cpp17.cpp,abi_harness.rs,header_drift.rs}`
- **Deliverables**:
  - Implement `M123-7` (`cadf-adapter` 6 capability flags, 7 deterministic fallback lowerers with mutable cloned `StringPool` and finite-extents clipping in `pipeline.rs`, `toposort_blocks` traversal of v0.2 block refs in `validate.rs`, `cadf::math` re-exports, defaulted `HostReader`/`HostWriter` extended table hooks, conformance updates; `CSDC` v3 extended style ID<->name remapping in `crates/cadf-ffi/src/sidecar.rs`).
  - Implement `V02-D7` (`CADF_ABI_VERSION = 2`, frozen 12-field `CadfReadBatchView`, 7 additive batch getters, 9 extended table upsert/count/get functions, 7 entity push functions, regenerated `cadf.h`, updated C99/C++17 ABI tests).
- **Failure-Mode Verification Assertions (Inner Loop Gate)**:
  1. `cadf-adapter`: Under `HostCapabilities::minimal()` with `DegradeWithWarning`, every one of the 7 v0.2 entity kinds lowers deterministically into v0.1 primitives (including `Dimension` interning formatted text into the cloned `StringPool` and `Ray`/`XLine` clipping against finite space extents) with explicit `DiagnosticCode` warnings; under `StrictReject`, each returns `AdapterError::UnsupportedFeature`. `toposort_blocks` orders blocks referenced by `Dimension`, `MLeader`, and `Table` leaf-first and detects cycles through v0.2 block refs. `cadf_adapter::math` functions match `cadf::math` bit-for-bit across edge normals (`AAA_THRESHOLD` boundary).
  2. `cadf-ffi`: `header_drift` test passes with zero diff against `cbindgen`; `abi_c99.c` and `abi_cpp17.cpp` compile and pass asserting `cadf_abi_version() == 2`, frozen v1 `CadfReadBatchView` field layout, `CADF_ERR_ABI_MISMATCH` on wrong `struct_size` for every new v0.2 getter/table/push struct, and full round-trip of all 3 extended tables and all 7 v0.2 entities in strict `(draw_order, entity_id)` order. `CSDC` sidecar round-trip remaps `RefKind::DimStyle`/`MLeaderStyle`/`TableStyle` across changed numeric style IDs and decodes legacy `CSDC` v2 blobs cleanly.
  3. `cargo check -p cadf-adapter --no-default-features` and `wasm32-unknown-unknown` pass; `cargo test -p cadf-adapter -p cadf-ffi` passes with zero warnings.

### Slice S3 — `adapters/arx` ARX/BRX R/W + macOS & Windows Builds (`mutagen-remote`) + Live Round-Trip

- **File Scope**:
  - `adapters/arx/src/{host_headers.hpp,host_compat.hpp,host_compat.cpp,entry.cpp,exporter.cpp,importer.cpp}`
  - `adapters/arx/CMakeLists.txt`, `adapters/arx/README.md`, `adapters/arx/scripts/run_4host_regression.py`
- **Deliverables**:
  - Implement `M123-8` across ARX and BRX (`kInitAppMsg` `cadf_abi_version() == CADF_ABI_VERSION` guard in `entry.cpp`; `AcDbDimStyleTable`, `ACAD_MLEADERSTYLE`, `ACAD_TABLESTYLE` exported after `export_layouts_and_blocks` and before `cadf_doc_import_sidecar_bytes`/`export_space_entities`; 4-phase import creating empty `AcDbBlockTableRecord` shells -> upserting v0.2 styles -> populating blocks leaf-first -> populating layouts; clearing only floating viewports `number() != 1` on import and skipping only `number() == 1` on export; all 8 `AcDbDimension` subclasses; `AcDbRay`; `AcDbXline`; `AcDbLeader`; `AcDbMLeader`; `AcDbTable` cast before `AcDbBlockReference` with `suppressRegenerateTable`; 2-pass post-linker for clip/frozen layers/leader annotations; BRX `const` `CellEdgeMask` and `ACHAR*` shims).
  - Build macOS ARX 25 (`.bundle`, arm64) and BRX 24/25 (`.mrx`, x86_64) locally using NVMe Cargo targets; build Windows ARX and BRX (`.arx`/`.brx`, x64) strictly via `mutagen-remote`.
  - Run live host round-trip fixture verification (`cadf verify` + `cadf diff --semantic`) across available macOS and Windows CAD hosts via `run_4host_regression.py`.
- **Failure-Mode Verification Assertions (Inner Loop Gate)**:
  1. **ABI Guard & Cast Ordering Regression Check**: `entry.cpp` verifies `cadf_abi_version() == CADF_ABI_VERSION` on `kInitAppMsg`. Exporting a drawing containing both `AcDbTable` and `AcDbBlockReference` produces `EntityKind::Table` for the table and `EntityKind::BlockInsert` for the block reference (never misclassifying `AcDbTable` as `BlockInsert`).
  2. **Overall Viewport Exclusion & Re-Import Hygiene**: Exporting a PaperSpace layout with its synthetic `number() == 1` overall viewport plus two floating viewports (`number() == 2, 3`) emits exactly 2 `EntityKind::Viewport` entities (`viewport_number` 2 and 3); re-importing into an already-populated PaperSpace erases prior floating viewports (`number() != 1`) while preserving `number() == 1`, leaving zero duplicate phantom viewports.
  3. **4-Phase Block/Style Mutual Dependency & 2-Pass Post-Linker Ordering**: Importing a `.cadf` containing a `DimStyle` referencing a custom arrow `BlockId` AND a `BlockDefinition` containing a `Dimension` using that `DimStyle` succeeds without missing block or style references; importing a clipped `Viewport` or annotated `Leader` with lower `draw_order` than its clip `LwPolyline` or annotation `MText` links cleanly in Pass 2.
  4. **Compile & Round-Trip Proof**: Clean zero-error CMake Release builds on macOS ARX, macOS BRX, Windows ARX (via `mutagen-remote`), and Windows BRX (via `mutagen-remote`), plus empirical `cadf verify` (`ok: true`, 0 errors) and `cadf diff --semantic` (`0 diffs`) on exported v0.2 fixtures.

### Slice S4 — Outer Wave Gate, Independent Conformance Audit & Release Hold Verification

- **File Scope**:
  - Read-only verification across the entire `/Volumes/SSD-512G-Mac/business/cad/scratch/cadf-track2a` workspace and `/Volumes/SSD-512G-Mac/business/cad/cadf` (`main` cleanliness check).
- **Deliverables**:
  - Run full Outer Loop Wave Gate:
    - `cargo fmt --all -- --check`
    - `cargo clippy --workspace --all-targets -- -D warnings`
    - `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
    - `cargo test --workspace --all-features`
    - `cargo check -p cadf --no-default-features` and `cargo check -p cadf-adapter --no-default-features`
    - `cargo check -p cadf --target wasm32-unknown-unknown --no-default-features --features lz4,codec-zstd`
    - `cargo check -p cadf --target wasm32-unknown-unknown --all-features`
    - `cargo check -p cadf-adapter --target wasm32-unknown-unknown --no-default-features`
    - `cargo package -p cadf --list` and `cargo package -p cadf --no-verify` (verify zero `redundant_homepage` or packaging warnings)
    - `cargo run --release -p cadf-ffi --example cadf_bench -- --bench 10000` (verify `verify_issues == 0`, `semantic_diffs == 0`)
    - Packaging XML/bash/Python lint matching `.github/workflows/ci.yml` `packaging-lint` job
  - Dispatch independent read-only conformance auditor verifying zero spec drift against every locked decision (`BR-1`..`BR-5`, `V02-D1`..`V02-D7`, `M123-1`..`M123-8`).
  - Record release hold verification receipt.
- **Failure-Mode Verification Assertions (Outer Wave Gate)**:
  1. Every Rust, WASM, `no_std`, rustdoc, clippy, ABI, benchmark, and packaging lint check exits 0 with zero warnings.
  2. `git -C /Volumes/SSD-512G-Mac/business/cad/cadf status --porcelain` is empty and `HEAD` equals original `main` SHA (`5ac215c`).
  3. `git tag -l v0.2.0` is empty (release tag held), `git rev-parse v0.1.1` is unchanged, and `/Volumes/SSD-512G-Mac/business/spanlane/spanlane-cad/Cargo.toml` is untouched.
  4. `Cargo.toml` dependency list in `cadf` matches pre-Track-2A dependencies identically (zero new crates added).

---

## Adversarial Zero-Gap Pass

- **Pass 1** (`zerogap-auditor-track2a`, `gemini-4-neon-high`, board `#4`): Independent read-only adversarial audit identified 8 material gaps (`G1`–`G8`) covering `upgrade_draft_extensions_to_v02` synthetic overall viewport alignment & dual JSON tag shapes, v0.1 `RefKind::DimStyle` tolerance & existing `ReachableRefs`/`PurgeReport`/function signature preservation, `IndexedReader` zero-tile-I/O & `CUSTOM_ENTITY_FLAG_UNBOUNDED` routing, `build_canonical_chunks(&self)` associativity overlay & `SuperblockSlot::with_version` adaptive `V0_1`/`V0_2` propagation, `semantic_diff.rs` deferred `id_remap` post-pass, `SnapshotWriteOptions` workspace struct-literal sync / `toposort_blocks` / `pipeline.rs` mutable `StringPool` / `CSDC` v3 sidecar remapping, `adapters/arx` `vp->number() == 1` viewport clear/skip narrowing & 4-phase import / style-after-blocks export ordering, and tracked file count / `entry.cpp` `cadf_abi_version()` guard / S0 `--hidden` `rg` gate. All 8 gaps were resolved in revision 2 (board `#6`).
- **Pass 2** (`zerogap-auditor-track2a`, `gemini-4-neon-high`, board `#8`): Re-audited all 102 tracked files (`103` matrix rows, `0` uncovered), all 5 External & Ecosystem Boundaries, all `G1`–`G8` resolutions, all file URI links (`0` dead), and all slice failure-mode assertions against live source files. Recorded **0 new material gaps** (`new_gaps: 0`). Non-blocking S1 implementer note recorded: include `DimStyleOverrides` bit 26 (`post_fix: StringId`) in `verify_container` step 6 `StringId` bounds checks.
