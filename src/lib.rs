//! Open CAD file format (`cadf`) container framing, checksums, and DoS-safe runtime foundations.
//!
//! This crate implements the CADF v0.1 binary container specification:
//! - Dual-Slot 4 KiB superblock header with O(1) crash-safe generation recovery
//! - Tail Table of Contents (TOC) with `xxHash3-64` integrity verification and O(1) required-extension gating
//! - Unified [`ChunkSource`] abstraction (`SliceSource` for `no_std`/WASM, [`FileSource`] for `std`)
//! - Multi-layered DoS limits, CPU work budgets, and 32-bit-safe checked allocation helpers
//!
//! # Quick Start
//!
//! ```rust
//! use cadf::{
//!     verify_container, CodecId, CommonProps, Document, Entity, EntityGeometry, IdGenerator,
//!     Layer, LayerFlags, LayerId, Limits, Linetype, LinetypeId, SliceSource, SnapshotWriteOptions,
//!     SpaceId, Color,
//! };
//!
//! let mut doc = Document::new();
//! let layer_name = doc.strings.intern("0")?;
//! let lt_name = doc.strings.intern("CONTINUOUS")?;
//! let lt_desc = doc.strings.intern("Solid")?;
//! doc.tables.linetypes.push(Linetype {
//!     id: LinetypeId(0),
//!     name: lt_name,
//!     description: lt_desc,
//!     dashes: Vec::new(),
//! });
//! doc.tables.layers.push(Layer {
//!     id: LayerId(0),
//!     name: layer_name,
//!     color: Color::Index(7),
//!     linetype_id: LinetypeId(0),
//!     lineweight: 25,
//!     flags: LayerFlags::PLOTTABLE,
//! });
//!
//! let mut ids = IdGenerator::new(1);
//! doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
//!     common: CommonProps::new(ids.next_id(), 10, LayerId(0)),
//!     geometry: EntityGeometry::Line {
//!         start: [0.0, 0.0, 0.0],
//!         end: [100.0, 50.0, 0.0],
//!     },
//! });
//!
//! let (bytes, _stats) = doc.encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())?;
//! let report = verify_container(&SliceSource::new(&bytes), Limits::default());
//! assert!(report.ok);
//!
//! let reopened = Document::open(SliceSource::new(&bytes), Limits::default(), &[])?;
//! assert_eq!(reopened.spaces[&SpaceId(0)].len(), 1);
//! # Ok::<(), cadf::Error>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
#![warn(missing_docs)]
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

#[cfg(feature = "std")]
pub mod append_log;
pub mod codec;
pub mod container;
pub mod document;
pub mod error;
pub mod extensions;
pub mod hash;
pub mod indexed;
pub mod limits;
pub mod math;
#[cfg(feature = "std")]
pub mod safe_write;
pub mod schema;
pub(crate) mod semantic_diff;
pub mod spatial;
pub mod tables;
pub mod upgrade;
pub mod writer;

use core::fmt;

#[cfg(feature = "std")]
pub use append_log::{
    AppendCommitMode, AppendCrashPoint, AppendLogWriter, AppendWriteOptions, AppendWriteStats,
    DEFAULT_MAX_DEAD_RATIO_PERCENT, DEFAULT_MIN_APPEND_FILE_BYTES,
};
pub use codec::{
    byte_stream_split, byte_stream_split_f64, byte_stream_unsplit, byte_stream_unsplit_f64,
    decode_chunk_payload, encode_chunk_payload,
};
#[cfg(all(feature = "codec-zstd-native", not(target_arch = "wasm32")))]
pub use codec::{decode_zstd_native, encode_zstd_native};
#[cfg(feature = "codec-zstd")]
pub use codec::{decode_zstd_ruzstd, encode_zstd_ruzstd};
#[cfg(feature = "codec-pco")]
pub use codec::{encode_pco_typed, PcoDtype};
#[cfg(feature = "std")]
pub use container::FileSource;
pub use container::{
    encode_dual_superblock, select_active_superblock, ChunkEntry, ChunkFlags, ChunkKind,
    ChunkSource, CodecId, CommitFooter, ContainerReader, ExtensionDecl, SliceSource,
    SuperblockFlags, SuperblockSlot, Toc, COMMIT_FOOTER_LEN, COMMIT_FOOTER_MAGIC,
    COMMIT_FOOTER_VERSION, SUPERBLOCK_SLOT_LEN, SUPERBLOCK_TOTAL_LEN, TOC_MAGIC, TOC_VERSION,
};
pub use document::{
    blob_chunk_id, blob_id_from_chunk_id, diff_containers, diff_containers_semantic,
    diff_documents_semantic, diff_sources_semantic, disposable_cache_chunk_id, doctor_container,
    inspect_container, is_blob_chunk_id, local_tile_chunk_id, oversized_tile_chunk_id,
    spatial_index_chunk_id, verify_container, ActiveSlot, ChunkProvenance, DiffReport,
    DoctorReport, Document, IssueSeverity, SemanticDiffEntry, SemanticDiffOptions,
    SemanticDiffReport, SlotHealth, VerifyIssue, VerifyReport, BLOB_CHUNK_PREFIX,
    CHUNK_ID_EXTENDED_TABLES, CHUNK_ID_EXTENSIONS, CHUNK_ID_METADATA, CHUNK_ID_STRINGS,
    CHUNK_ID_TABLES, CHUNK_LOW60_MASK, CHUNK_PREFIX_MASK, DISPOSABLE_CHUNK_PREFIX,
};
pub use error::{Error, Result};
pub use extensions::{
    canonical_custom_entity_fingerprint, compute_hard_reachable_refs,
    compute_hard_reachable_refs_by_space, compute_hard_reachable_refs_by_space_with_extended,
    compute_hard_reachable_refs_with_extended, decode_extensions_chunk, detect_stale_bindings,
    encode_extensions_chunk, purge_unreferenced_tables, purge_unreferenced_tables_by_space,
    purge_unreferenced_tables_by_space_with_extended, purge_unreferenced_tables_with_extended,
    reconcile_extensions_on_save, verify_referential_integrity,
    verify_referential_integrity_with_extended, BindingKind, CustomEntityEnvelope, ExtensionRecord,
    ExtensionStore, IntegrityIssue, OnDeletePolicy, OnTargetModifyPolicy, PurgeReport,
    ReachableRefs, ReconcileOptions, ReconcileReport, RefKind, RefStrength, TransformPolicy,
    TypedRef, CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED, CUSTOM_ENTITY_FLAG_INVALIDATED,
    CUSTOM_ENTITY_FLAG_UNBOUNDED, EXTENSIONS_MAGIC, EXTENSIONS_VERSION,
    EXTENSION_FLAG_STALE_BINDING, IDENTITY_TRANSFORM,
};
pub use hash::{verify_xxh3_64, xxh3_64};
pub use indexed::IndexedReader;
pub use limits::{
    checked_add_u64, checked_mul_bounded, checked_mul_usize, try_alloc_zeroed_bytes,
    try_u64_to_usize, try_vec_with_capacity, Limits, WorkBudget,
};
pub use math::{
    arbitrary_axis_basis, normalize_unit_extrusion, ocs_to_wcs, validate_rigid_2d_matrix,
    wcs_to_ocs, OcsBasis, AAA_THRESHOLD, DEFAULT_NORMAL_EPS, RIGID_2D_EPS,
};
#[cfg(feature = "std")]
pub use safe_write::{safe_write, CancelToken, CrashPoint, SafeWriteOptions};
pub use schema::{
    canonical_geometry_fingerprint, decode_proxy_geometry, decode_tile_entities,
    encode_proxy_geometry, encode_tile_entities, Aabb3, AssociativeAnchor, AssociativeBinding,
    CommonProps, DimensionKind, Entity, EntityGeometry, EntityId, EntityKind, HatchLoop,
    IdGenerator, MLeaderCluster, MLeaderContent, MLeaderLine, SpatialBounds, SubElementRef,
    TableCell, TableCellContent, TableCellMerge, ViewportClip, ViewportLayerOverride,
    DEFAULT_EXTRUSION_NORMAL, ENTITY_FLAG_BY_BLOCK, ENTITY_FLAG_BY_LAYER,
    ENTITY_FLAG_STALE_ASSOCIATIVITY, ENTITY_FLAG_VISIBLE, ENTITY_TILE_MAGIC, ENTITY_TILE_VERSION,
    ENTITY_TILE_VERSION_V1, ENTITY_TILE_VERSION_V2, MAX_SPLINE_DEGREE, MAX_TABLE_CELLS,
    VIEWPORT_FLAG_BACK_CLIP, VIEWPORT_FLAG_FRONT_CLIP, VIEWPORT_FLAG_LOCKED,
    VIEWPORT_FLAG_NON_RECT_CLIP, VIEWPORT_FLAG_ON, VIEWPORT_FLAG_PERSPECTIVE,
    VIEWPORT_FLAG_UCS_FOLLOW,
};
pub use spatial::{
    merge_visible_tiles, partition_space_entities, partition_space_entities_with_context,
    partition_space_with_custom_entities, partition_space_with_custom_entities_with_context,
    xy_to_hilbert, CombinedSpatialTile, LayerSummary, PackedRTree, PartitionConfig,
    PartitionedSpace, PartitionedSpaceWithCustom, RTreeLeafEntry, SpatialTier, SpatialTile,
    SpatialTileHeader, DEFAULT_MAX_TILE_ENTITIES, DEFAULT_OVERSIZED_MULTIPLIER,
    DEFAULT_TARGET_TILE_ENTITIES, RTREE_BRANCHING_FACTOR, RTREE_MAGIC, SPATIAL_SCHEMA_VERSION,
    SPATIAL_TILE_MAGIC, TILE_FLAG_HAS_UNBOUNDED,
};
pub use tables::{
    BlockDefinition, BlockId, Color, CoreTables, DimStyle, DimStyleId, DimStyleOverrideValues,
    DimStyleOverrides, ExtendedTables, Layer, LayerFlags, LayerId, Layout, LayoutKind, Linetype,
    LinetypeId, MLeaderStyle, MLeaderStyleId, Metadata, SpaceId, StringId, StringPool, TableStyle,
    TableStyleId, TextStyle, TextStyleId, Units, DIM_OVR_ANGULAR_PRECISION,
    DIM_OVR_ANGULAR_UNIT_FORMAT, DIM_OVR_ANGULAR_ZERO_SUPPRESSION, DIM_OVR_ARROW_BLOCK_1,
    DIM_OVR_ARROW_BLOCK_2, DIM_OVR_ARROW_SIZE, DIM_OVR_CENTER_MARK_SIZE, DIM_OVR_DECIMAL_SEPARATOR,
    DIM_OVR_DIM_LINETYPE_ID, DIM_OVR_DIM_LINE_COLOR, DIM_OVR_DIM_LINE_WEIGHT,
    DIM_OVR_EXT1_LINETYPE_ID, DIM_OVR_EXT2_LINETYPE_ID, DIM_OVR_EXT_LINE_COLOR,
    DIM_OVR_EXT_LINE_EXTEND, DIM_OVR_EXT_LINE_OFFSET, DIM_OVR_EXT_LINE_WEIGHT,
    DIM_OVR_LINEAR_PRECISION, DIM_OVR_LINEAR_SCALE, DIM_OVR_LINEAR_UNIT_FORMAT, DIM_OVR_POST_FIX,
    DIM_OVR_SCALE_FACTOR, DIM_OVR_SUPPRESS_FLAGS, DIM_OVR_TEXT_ALIGNMENT_FLAGS, DIM_OVR_TEXT_COLOR,
    DIM_OVR_TEXT_GAP, DIM_OVR_TEXT_HEIGHT, DIM_OVR_TEXT_HORIZONTAL_POS, DIM_OVR_TEXT_STYLE_ID,
    DIM_OVR_TEXT_VERTICAL_POS, DIM_OVR_TICK_SIZE, DIM_OVR_VALID_MASK, DIM_OVR_ZERO_SUPPRESSION,
    EXTENDED_TABLES_MAGIC, EXTENDED_TABLES_VERSION, METADATA_MAGIC, STRINGS_MAGIC, TABLES_MAGIC,
    TABLE_CHUNK_VERSION,
};
pub use upgrade::{
    upgrade_draft_extensions_to_v02, UpgradeV02Report, EXT_DRAFT_DIMENSION, EXT_DRAFT_UNBOUNDED,
    EXT_DRAFT_VIEWPORT,
};
pub use writer::{ChunkInput, SnapshotWriteOptions, SnapshotWriter, WriteStats};

/// Four-byte magic prefix identifying a `.cadf` binary container.
pub const MAGIC: [u8; 4] = *b"CADF";

/// Current major format version supported by this crate.
pub const FORMAT_VERSION_MAJOR: u16 = 0;

/// Current minor format version supported by this crate.
pub const FORMAT_VERSION_MINOR: u16 = 2;

/// Semantic version of the `.cadf` binary container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FormatVersion {
    /// Breaking format revision.
    pub major: u16,
    /// Backwards-compatible format revision.
    pub minor: u16,
}

impl FormatVersion {
    /// CADF v0.1 format version.
    pub const V0_1: Self = Self { major: 0, minor: 1 };

    /// CADF v0.2 format version.
    pub const V0_2: Self = Self { major: 0, minor: 2 };

    /// Format version implemented by this crate release.
    pub const CURRENT: Self = Self::V0_2;

    /// Creates a new [`FormatVersion`].
    #[must_use]
    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }
}

impl fmt::Display for FormatVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use super::*;

    #[test]
    fn formats_version_display() {
        assert_eq!(FormatVersion::V0_1.to_string(), "0.1");
        assert_eq!(FormatVersion::V0_2.to_string(), "0.2");
        assert_eq!(FormatVersion::CURRENT, FormatVersion::V0_2);
        assert_eq!(MAGIC, *b"CADF");
    }
}
