//! High-level CADF v0.1 [`Document`] API, conformance verification, doctor diagnostics,
//! deterministic `git textconv` inspection, and structural diffing.
//!
//! All core logic is `no_std + alloc` compatible and `#![forbid(unsafe_code)]`; desktop file
//! helpers are provided behind the `std` feature flag.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write as _;

use crate::codec::decode_chunk_payload;
use crate::container::{
    select_active_superblock, ChunkEntry, ChunkFlags, ChunkKind, ChunkSource, CodecId,
    CommitFooter, ContainerReader, SuperblockFlags, SuperblockSlot, Toc, COMMIT_FOOTER_LEN,
    SUPERBLOCK_SLOT_LEN, SUPERBLOCK_TOTAL_LEN,
};
use crate::error::{Error, Result};
use crate::extensions::{
    canonical_custom_entity_fingerprint, decode_extensions_chunk, detect_stale_bindings,
    encode_extensions_chunk, purge_unreferenced_tables_by_space_with_extended,
    reconcile_extensions_on_save_iter, verify_referential_integrity_with_extended, BindingKind,
    CustomEntityEnvelope, ExtensionRecord, ExtensionStore, IntegrityIssue, OnDeletePolicy,
    OnTargetModifyPolicy, PurgeReport, ReconcileOptions, ReconcileReport, RefKind, RefStrength,
    CUSTOM_ENTITY_FLAG_UNBOUNDED,
};
use crate::hash::{verify_xxh3_64, xxh3_64};
use crate::limits::{
    checked_add_u64, try_alloc_zeroed_bytes, try_u64_to_usize, try_vec_with_capacity, Limits,
    WorkBudget,
};
use crate::schema::{
    canonical_geometry_fingerprint, decode_proxy_geometry, encode_proxy_geometry, Aabb3,
    AssociativeBinding, Entity, EntityGeometry, EntityId, EntityKind, MLeaderContent,
    TableCellContent, ViewportClip, ENTITY_FLAG_STALE_ASSOCIATIVITY, ENTITY_TILE_MAGIC,
};
pub use crate::semantic_diff::{
    diff_containers_semantic, diff_documents_semantic, diff_sources_semantic, SemanticDiffEntry,
    SemanticDiffOptions, SemanticDiffReport,
};
use crate::spatial::{
    partition_space_refs_with_context, LayerSummary, PackedRTree, PartitionConfig, SpatialTier,
    SpatialTile, MAX_LOCAL_TILE_SLOTS, TILE_FLAG_HAS_UNBOUNDED,
};
use crate::tables::{
    BlockDefinition, BlockId, CoreTables, DimStyleOverrides, ExtendedTables, Layer, LayerId,
    Layout, Linetype, LinetypeId, Metadata, SpaceId, StringId, StringPool, TextStyle, TextStyleId,
    DIM_OVR_POST_FIX,
};
use crate::writer::{ChunkInput, SnapshotWriteOptions, SnapshotWriter, WriteStats};
use crate::FormatVersion;

/// Canonical chunk ID for the global UTF-8 [`StringPool`] chunk.
pub const CHUNK_ID_STRINGS: u64 = 1;

/// Canonical chunk ID for the [`Metadata`] chunk.
pub const CHUNK_ID_METADATA: u64 = 2;

/// Canonical chunk ID for the [`CoreTables`] chunk.
pub const CHUNK_ID_TABLES: u64 = 3;

/// Canonical chunk ID for the [`ExtensionStore`] chunk.
pub const CHUNK_ID_EXTENSIONS: u64 = 4;

/// Canonical chunk ID for the v0.2 [`ExtendedTables`] (`CXTB`) chunk.
pub const CHUNK_ID_EXTENDED_TABLES: u64 = 5;

/// High-nibble namespace prefix for space-scoped spatial chunks (R-trees and tiles).
pub(crate) const SPATIAL_CHUNK_PREFIX: u64 = 0x1000_0000_0000_0000;

/// High-nibble namespace prefix for authoritative blob chunks.
pub const BLOB_CHUNK_PREFIX: u64 = 0x2000_0000_0000_0000;

/// High-nibble namespace prefix for disposable cache chunks.
pub const DISPOSABLE_CHUNK_PREFIX: u64 = 0x3000_0000_0000_0000;

/// Mask isolating the top 4-bit chunk namespace prefix.
pub const CHUNK_PREFIX_MASK: u64 = 0xF000_0000_0000_0000;

/// Mask isolating the low 60-bit chunk namespace payload.
pub const CHUNK_LOW60_MASK: u64 = 0x0FFF_FFFF_FFFF_FFFF;

/// Four-byte magic prefix for an encoded CADF blob wrapper payload.
pub(crate) const BLOB_MAGIC: [u8; 4] = *b"CBLB";

/// Four-byte magic prefix for an encoded CADF disposable cache wrapper payload.
pub(crate) const DISPOSABLE_MAGIC: [u8; 4] = *b"CDSC";

/// Computes the deterministic `SpatialIndex` ([`PackedRTree`]) chunk ID for `space_id`.
#[must_use]
pub const fn spatial_index_chunk_id(space_id: SpaceId) -> u64 {
    SPATIAL_CHUNK_PREFIX | ((space_id.0 as u64) << 24)
}

/// Computes the deterministic Tier 0 (`Oversized`) tile chunk ID for `space_id`.
#[must_use]
pub const fn oversized_tile_chunk_id(space_id: SpaceId) -> u64 {
    SPATIAL_CHUNK_PREFIX | ((space_id.0 as u64) << 24) | 1
}

/// Computes the deterministic Tier 1 (`LocalHilbert`) tile chunk ID for `space_id` and `tile_index`.
#[must_use]
pub const fn local_tile_chunk_id(space_id: SpaceId, tile_index: u32) -> u64 {
    SPATIAL_CHUNK_PREFIX | ((space_id.0 as u64) << 24) | (2 + ((tile_index as u64) & 0x00FF_FFFF))
}

/// Computes the canonical `Blob` chunk ID for `blob_id` (low 60 bits).
#[must_use]
pub const fn blob_chunk_id(blob_id: u64) -> u64 {
    BLOB_CHUNK_PREFIX | (blob_id & CHUNK_LOW60_MASK)
}

/// Returns `true` if `chunk_id` falls in the [`BLOB_CHUNK_PREFIX`] namespace.
#[must_use]
pub const fn is_blob_chunk_id(chunk_id: u64) -> bool {
    (chunk_id & CHUNK_PREFIX_MASK) == BLOB_CHUNK_PREFIX
}

/// Extracts the 60-bit blob identifier from a canonical `Blob` chunk ID, if it matches.
#[must_use]
pub const fn blob_id_from_chunk_id(chunk_id: u64) -> Option<u64> {
    if is_blob_chunk_id(chunk_id) {
        Some(chunk_id & CHUNK_LOW60_MASK)
    } else {
        None
    }
}

/// Computes the canonical `DisposableCache` chunk ID for `cache_id` (low 60 bits).
#[must_use]
pub const fn disposable_cache_chunk_id(cache_id: u64) -> u64 {
    DISPOSABLE_CHUNK_PREFIX | (cache_id & CHUNK_LOW60_MASK)
}

/// Extracts the owning [`SpaceId`] from a canonical `SpatialIndex` chunk ID, if it matches.
#[must_use]
pub(crate) const fn space_id_from_spatial_index_chunk_id(chunk_id: u64) -> Option<SpaceId> {
    if (chunk_id & CHUNK_PREFIX_MASK) == SPATIAL_CHUNK_PREFIX && (chunk_id & 0x00FF_FFFF) == 0 {
        Some(SpaceId(((chunk_id >> 24) & 0xFFFF_FFFF) as u32))
    } else {
        None
    }
}

/// Extracts the owning [`SpaceId`] from a canonical Tier 0 (`Oversized`) tile chunk ID, if it matches.
#[must_use]
pub(crate) const fn space_id_from_oversized_tile_chunk_id(chunk_id: u64) -> Option<SpaceId> {
    if (chunk_id & CHUNK_PREFIX_MASK) == SPATIAL_CHUNK_PREFIX && (chunk_id & 0x00FF_FFFF) == 1 {
        Some(SpaceId(((chunk_id >> 24) & 0xFFFF_FFFF) as u32))
    } else {
        None
    }
}

/// Extracts the Tier 1 `tile_slot` from a canonical local tile chunk ID belonging to `space_id`.
#[must_use]
pub(crate) const fn local_tile_slot_from_chunk_id(chunk_id: u64, space_id: SpaceId) -> Option<u32> {
    let low24 = (chunk_id & 0x00FF_FFFF) as u32;
    if (chunk_id & CHUNK_PREFIX_MASK) == SPATIAL_CHUNK_PREFIX
        && (((chunk_id >> 24) & 0xFFFF_FFFF) as u32) == space_id.0
        && low24 >= 2
    {
        Some(low24 - 2)
    } else {
        None
    }
}

/// Provenance record for a chunk decoded from a previous container, enabling zero-recompression
/// verbatim chunk reuse on subsequent saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkProvenance {
    /// Original TOC directory entry from the source container.
    pub entry: ChunkEntry,
    /// `xxHash3-64` digest of the decoded uncompressed chunk bytes.
    pub uncompressed_hash: u64,
}

/// High-level in-memory CADF v0.1 document aggregating strings, metadata, core tables,
/// per-space core entities, extensions, authoritative blobs, and disposable caches.
#[derive(Debug, Clone, Default)]
pub struct Document {
    /// Interned UTF-8 symbol pool.
    pub strings: StringPool,
    /// Document-level metadata.
    pub metadata: Metadata,
    /// Core symbol tables (layers, linetypes, text styles, blocks, layouts).
    pub tables: CoreTables,
    /// v0.2 extended style tables (`DimStyle`, `MLeaderStyle`, `TableStyle`; omitted when empty).
    pub extended_tables: ExtendedTables,
    /// Core entities grouped by owning drawing space.
    pub spaces: BTreeMap<SpaceId, Vec<Entity>>,
    /// Extension declarations, custom entity envelopes, and extension records.
    pub extensions: ExtensionStore,
    /// Authoritative binary large objects keyed by blob ID (`RefKind::BlobHash`).
    pub blobs: BTreeMap<u64, Vec<u8>>,
    /// Disposable cache payloads (thumbnails, previews) excluded from canonical diffs.
    pub disposable_caches: BTreeMap<u64, Vec<u8>>,
    /// Source chunk provenance populated on [`Document::open`] for zero-recompression verbatim reuse.
    pub source_provenance: BTreeMap<u64, ChunkProvenance>,
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.strings == other.strings
            && self.metadata == other.metadata
            && self.tables == other.tables
            && self.extended_tables == other.extended_tables
            && self.spaces == other.spaces
            && self.extensions == other.extensions
            && self.blobs == other.blobs
            && self.disposable_caches == other.disposable_caches
    }
}

pub(crate) struct BuiltChunk {
    pub(crate) chunk_id: u64,
    pub(crate) kind: ChunkKind,
    pub(crate) flags: ChunkFlags,
    pub(crate) data: Vec<u8>,
    pub(crate) dependencies: Vec<u64>,
}

pub(crate) struct BuiltDocumentChunks {
    pub(crate) extensions_used: Vec<crate::container::ExtensionDecl>,
    pub(crate) extensions_required: Vec<u16>,
    pub(crate) chunks: Vec<BuiltChunk>,
    pub(crate) required_format_version: FormatVersion,
}

impl Document {
    /// Creates an empty [`Document`] with default metadata.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes the minimum [`FormatVersion`] required to serialize this document losslessly.
    ///
    /// Returns [`FormatVersion::V0_2`] if any extended table, v0.2 entity kind (`13..=19`),
    /// `ENTITY_FLAG_STALE_ASSOCIATIVITY`, `CUSTOM_ENTITY_FLAG_UNBOUNDED`, or v0.2 `RefKind`
    /// (`TableStyle`/`MLeaderStyle`) is present; otherwise returns [`FormatVersion::V0_1`].
    #[must_use]
    pub fn required_format_version(&self) -> FormatVersion {
        if !self.extended_tables.is_empty() {
            return FormatVersion::V0_2;
        }
        for entities in self.spaces.values() {
            for entity in entities {
                if entity.geometry.kind().is_v02()
                    || (entity.common.flags & ENTITY_FLAG_STALE_ASSOCIATIVITY) != 0
                {
                    return FormatVersion::V0_2;
                }
            }
        }
        for env in &self.extensions.custom_entities {
            if (env.flags & CUSTOM_ENTITY_FLAG_UNBOUNDED) != 0
                || env
                    .refs
                    .iter()
                    .any(|r| matches!(r.kind, RefKind::TableStyle | RefKind::MLeaderStyle))
            {
                return FormatVersion::V0_2;
            }
        }
        for rec in &self.extensions.records {
            if rec
                .refs
                .iter()
                .any(|r| matches!(r.kind, RefKind::TableStyle | RefKind::MLeaderStyle))
            {
                return FormatVersion::V0_2;
            }
        }
        FormatVersion::V0_1
    }

    /// Encodes proxy geometry entities via [`encode_proxy_geometry`], stores the resulting `CTIL`
    /// payload in `self.blobs` under a deterministic nonzero 60-bit content-addressed `blob_id`,
    /// and returns `(blob_id, blob_chunk_id(blob_id))` ready for assignment to
    /// [`CustomEntityEnvelope::proxy_geometry_ref`].
    pub fn insert_proxy_geometry(&mut self, entities: &[Entity]) -> Result<(u64, u64)> {
        let ctil_bytes = encode_proxy_geometry(entities)?;
        let raw_id = xxh3_64(&ctil_bytes) & CHUNK_LOW60_MASK;
        let blob_id = if raw_id == 0 { 1 } else { raw_id };
        self.blobs.insert(blob_id, ctil_bytes);
        Ok((blob_id, blob_chunk_id(blob_id)))
    }

    /// Reconciles native v0.2 [`AssociativeBinding`] headers on `Dimension`, `Leader`, and
    /// `MLeader` entities against current live entity/custom-entity fingerprints in-place.
    ///
    /// Returns the number of entities whose associativity state was updated.
    pub fn reconcile_associativity(&mut self, options: ReconcileOptions) -> Result<usize> {
        let overlay = compute_associativity_overlay(&self.spaces, &self.extensions, options)?;
        if overlay.is_empty() {
            return Ok(0);
        }
        let mut updated = 0usize;
        for entities in self.spaces.values_mut() {
            for entity in entities.iter_mut() {
                if let Some(&(add_flags, clear_binding)) = overlay.get(&entity.common.entity_id) {
                    entity.common.flags |= add_flags;
                    if clear_binding {
                        clear_entity_associative(&mut entity.geometry);
                    }
                    updated += 1;
                }
            }
        }
        Ok(updated)
    }

    /// Computes tight finite world extents for `space_id` across all finite core entities
    /// (excluding `Ray`/`XLine`) and finite custom entity envelopes (excluding
    /// [`CUSTOM_ENTITY_FLAG_UNBOUNDED`]).
    pub fn finite_drawing_extents(&self, space_id: SpaceId) -> Result<Option<Aabb3>> {
        self.finite_drawing_extents_filtered(space_id, |_| true)
    }

    /// Layer-filtered variant of [`Document::finite_drawing_extents`].
    pub fn finite_drawing_extents_filtered<F>(
        &self,
        space_id: SpaceId,
        layer_visible: F,
    ) -> Result<Option<Aabb3>>
    where
        F: Fn(LayerId) -> bool,
    {
        let mut acc: Option<Aabb3> = None;
        if let Some(entities) = self.spaces.get(&space_id) {
            for entity in entities {
                if entity.is_unbounded() || !layer_visible(entity.common.layer_id) {
                    continue;
                }
                let b = entity.aabb_with_context(&self.tables, &self.strings)?;
                acc = Some(match acc {
                    Some(cur) => cur.union(&b),
                    None => b,
                });
            }
        }
        for env in &self.extensions.custom_entities {
            if env.space_id != space_id
                || (env.flags & CUSTOM_ENTITY_FLAG_UNBOUNDED) != 0
                || !layer_visible(env.layer_id)
            {
                continue;
            }
            env.aabb.validate()?;
            acc = Some(match acc {
                Some(cur) => cur.union(&env.aabb),
                None => env.aabb,
            });
        }
        Ok(acc)
    }

    /// Opt-in `V02-D3` helper: removes [`crate::ViewportLayerOverride`] entries whose `layer_id`
    /// is neither referenced by any non-viewport entity across `self.spaces`, nor by any
    /// [`CustomEntityEnvelope::layer_id`], nor by any `Hard` `RefKind::Layer` extension ref.
    ///
    /// Returns the total number of removed override entries so callers can run
    /// `doc.prune_unused_viewport_overrides()` prior to `doc.purge()`.
    pub fn prune_unused_viewport_overrides(&mut self) -> usize {
        let mut used_layers: BTreeSet<LayerId> = BTreeSet::new();
        for entities in self.spaces.values() {
            for entity in entities {
                if !matches!(entity.geometry, EntityGeometry::Viewport { .. }) {
                    used_layers.insert(entity.common.layer_id);
                }
            }
        }
        for env in &self.extensions.custom_entities {
            used_layers.insert(env.layer_id);
            for r in &env.refs {
                if r.strength == RefStrength::Hard && r.kind == RefKind::Layer {
                    if let Ok(id) = u32::try_from(r.target_id) {
                        used_layers.insert(LayerId(id));
                    }
                }
            }
        }
        for rec in &self.extensions.records {
            for r in &rec.refs {
                if r.strength == RefStrength::Hard && r.kind == RefKind::Layer {
                    if let Ok(id) = u32::try_from(r.target_id) {
                        used_layers.insert(LayerId(id));
                    }
                }
            }
        }

        let mut pruned = 0usize;
        for entities in self.spaces.values_mut() {
            for entity in entities.iter_mut() {
                if let EntityGeometry::Viewport {
                    layer_overrides, ..
                } = &mut entity.geometry
                {
                    let before = layer_overrides.len();
                    layer_overrides.retain(|ovr| used_layers.contains(&ovr.layer_id));
                    pruned += before - layer_overrides.len();
                }
            }
        }
        pruned
    }

    /// Collects clones of all live core entities across all spaces in deterministic order.
    #[must_use]
    pub fn all_core_entities(&self) -> Vec<Entity> {
        let mut out = Vec::new();
        for entities in self.spaces.values() {
            out.extend(entities.iter().cloned());
        }
        out
    }

    /// Reconciles extension bindings and native v0.2 associativity against live entities and
    /// removes any blobs that became unreferenced after `CascadeDelete` or `DropExtension`.
    pub fn reconcile_extensions(&mut self, options: ReconcileOptions) -> Result<ReconcileReport> {
        let _ = self.reconcile_associativity(options)?;
        let report = reconcile_extensions_on_save_iter(
            self.spaces.values().flat_map(|v| v.iter()),
            &mut self.extensions,
            options,
        )?;
        for blob_id in &report.dropped_unreferenced_blob_ids {
            self.blobs.remove(blob_id);
        }
        Ok(report)
    }

    /// Runs space-aware `PURGE` over [`CoreTables`] and [`ExtendedTables`], seeding core
    /// reachability from layout spaces rather than unreferenced block definition spaces while
    /// retaining all table entries reachable from live layout entities or `Hard` references in
    /// unknown extensions.
    pub fn purge(&mut self) -> PurgeReport {
        purge_unreferenced_tables_by_space_with_extended(
            &mut self.tables,
            &mut self.extended_tables,
            &self.spaces,
            &self.extensions,
        )
    }

    /// Encodes this [`Document`] into a canonical deterministic `.cadf` byte vector using
    /// default [`PartitionConfig`] and [`ReconcileOptions`].
    pub fn encode_to_vec(
        &self,
        codec: CodecId,
        options: &SnapshotWriteOptions,
    ) -> Result<(Vec<u8>, WriteStats)> {
        self.encode_to_vec_with_config(
            codec,
            options,
            &PartitionConfig::default(),
            ReconcileOptions::default(),
        )
    }

    /// Encodes this [`Document`] into a canonical deterministic `.cadf` byte vector with
    /// explicit spatial partitioning and extension reconciliation configuration.
    pub fn encode_to_vec_with_config(
        &self,
        codec: CodecId,
        options: &SnapshotWriteOptions,
        partition_config: &PartitionConfig,
        reconcile_options: ReconcileOptions,
    ) -> Result<(Vec<u8>, WriteStats)> {
        let built = self.build_canonical_chunks(partition_config, reconcile_options)?;
        let effective_version = built
            .required_format_version
            .max(options.min_format_version.unwrap_or(FormatVersion::V0_1));
        let eff_options = SnapshotWriteOptions {
            generation: options.generation,
            max_disposable_bytes: options.max_disposable_bytes,
            min_format_version: Some(effective_version),
        };
        let mut writer = SnapshotWriter::with_options(eff_options);
        writer.set_extensions(built.extensions_used, built.extensions_required);
        for chunk in &built.chunks {
            writer.add_chunk(ChunkInput::New {
                chunk_id: chunk.chunk_id,
                kind: chunk.kind,
                flags: chunk.flags,
                codec_id: codec,
                split_width: 1,
                data: &chunk.data,
                dependencies: chunk.dependencies.clone(),
            });
        }
        writer.write_to_vec()
    }

    /// Encodes this [`Document`] while reusing untouched compressed chunks verbatim from `prev`
    /// without re-decompressing them.
    pub fn save_reusing_from_source<S: ChunkSource>(
        &self,
        prev: &ContainerReader<S>,
        codec: CodecId,
        options: &SnapshotWriteOptions,
    ) -> Result<(Vec<u8>, WriteStats)> {
        self.save_reusing_from_source_with_config(
            prev,
            codec,
            options,
            &PartitionConfig::default(),
            ReconcileOptions::default(),
        )
    }

    /// Encodes this [`Document`] while reusing untouched compressed chunks verbatim from `prev`,
    /// with explicit spatial partitioning and extension reconciliation configuration.
    pub fn save_reusing_from_source_with_config<S: ChunkSource>(
        &self,
        prev: &ContainerReader<S>,
        codec: CodecId,
        options: &SnapshotWriteOptions,
        partition_config: &PartitionConfig,
        reconcile_options: ReconcileOptions,
    ) -> Result<(Vec<u8>, WriteStats)> {
        let built = self.build_canonical_chunks(partition_config, reconcile_options)?;
        let effective_version = built
            .required_format_version
            .max(options.min_format_version.unwrap_or(FormatVersion::V0_1));
        let eff_options = SnapshotWriteOptions {
            generation: options.generation,
            max_disposable_bytes: options.max_disposable_bytes,
            min_format_version: Some(effective_version),
        };
        let mut writer = SnapshotWriter::with_options(eff_options);
        writer.set_extensions(built.extensions_used, built.extensions_required);

        for chunk in &built.chunks {
            let can_reuse = if let (Some(prev_entry), Some(prov)) = (
                prev.chunk_entry(chunk.chunk_id),
                self.source_provenance.get(&chunk.chunk_id),
            ) {
                prev_entry.kind == chunk.kind
                    && prev_entry.flags == chunk.flags
                    && prev_entry.codec_id == codec
                    && prev_entry.uncompressed_len == chunk.data.len() as u64
                    && prev_entry.dependencies == chunk.dependencies
                    && prov.entry.checksum == prev_entry.checksum
                    && prov.entry.compressed_len == prev_entry.compressed_len
                    && prov.uncompressed_hash == xxh3_64(&chunk.data)
            } else {
                false
            };

            if can_reuse {
                if let Some(prev_entry) = prev.chunk_entry(chunk.chunk_id) {
                    writer.add_chunk(ChunkInput::ReuseFromSource {
                        source: prev.source(),
                        entry: prev_entry.clone(),
                    });
                    continue;
                }
            }

            writer.add_chunk(ChunkInput::New {
                chunk_id: chunk.chunk_id,
                kind: chunk.kind,
                flags: chunk.flags,
                codec_id: codec,
                split_width: 1,
                data: &chunk.data,
                dependencies: chunk.dependencies.clone(),
            });
        }

        writer.write_to_vec()
    }

    /// Encodes this [`Document`] and atomically writes it to `path` via [`crate::safe_write::safe_write`].
    #[cfg(feature = "std")]
    pub fn save_to_path(
        &self,
        path: impl AsRef<std::path::Path>,
        codec: CodecId,
        options: &SnapshotWriteOptions,
        safe_options: &crate::safe_write::SafeWriteOptions<'_>,
    ) -> Result<WriteStats> {
        let (bytes, stats) = self.encode_to_vec(codec, options)?;
        crate::safe_write::safe_write(path, &bytes, safe_options)?;
        Ok(stats)
    }

    /// Saves this [`Document`] to `path` using the two-phase in-place append-log writer or
    /// automatic verbatim compaction (`std` feature).
    ///
    /// On success, updates `self.source_provenance` to match the committed container so
    /// subsequent saves reuse untouched chunks with zero re-compression.
    #[cfg(feature = "std")]
    pub fn save_append_or_compact(
        &mut self,
        path: impl AsRef<std::path::Path>,
        codec: CodecId,
        options: &crate::append_log::AppendWriteOptions,
    ) -> Result<crate::append_log::AppendWriteStats> {
        self.save_append_or_compact_with_config(
            path,
            codec,
            options,
            &PartitionConfig::default(),
            ReconcileOptions::default(),
        )
    }

    /// Saves this [`Document`] to `path` using the two-phase in-place append-log writer or
    /// automatic verbatim compaction with explicit spatial partitioning and extension
    /// reconciliation configuration (`std` feature).
    #[cfg(feature = "std")]
    pub fn save_append_or_compact_with_config(
        &mut self,
        path: impl AsRef<std::path::Path>,
        codec: CodecId,
        options: &crate::append_log::AppendWriteOptions,
        partition_config: &PartitionConfig,
        reconcile_options: ReconcileOptions,
    ) -> Result<crate::append_log::AppendWriteStats> {
        crate::append_log::save_document_impl(
            self,
            path.as_ref(),
            codec,
            options,
            partition_config,
            reconcile_options,
        )
    }

    /// Opens and decodes a full [`Document`] from any [`ChunkSource`], enforcing O(1)
    /// `extensions_required` gating and DoS limits.
    pub fn open<S: ChunkSource>(
        source: S,
        limits: Limits,
        supported_extensions: &[&str],
    ) -> Result<Self> {
        let mut reader = ContainerReader::open(source, limits, supported_extensions)?;
        Self::decode_from_reader(&mut reader)
    }

    /// Opens and decodes a full [`Document`] from a file on disk (`std` feature).
    #[cfg(feature = "std")]
    pub fn open_path(
        path: impl AsRef<std::path::Path>,
        limits: Limits,
        supported_extensions: &[&str],
    ) -> Result<Self> {
        let source = crate::container::FileSource::open(path)?;
        Self::open(source, limits, supported_extensions)
    }

    fn decode_from_reader<S: ChunkSource>(reader: &mut ContainerReader<S>) -> Result<Self> {
        let limits = *reader.limits();
        let mut budget = WorkBudget::new(limits.max_work_units);
        let chunks: Vec<ChunkEntry> = reader.toc().chunks.clone();

        let mut doc = Self::new();
        let mut saw_strings = false;
        let mut saw_metadata = false;
        let mut saw_tables = false;
        let mut saw_extended_tables = false;
        let mut saw_extensions = false;

        for entry in &chunks {
            let payload = reader.read_decoded_chunk(entry.chunk_id)?;
            doc.source_provenance.insert(
                entry.chunk_id,
                ChunkProvenance {
                    entry: entry.clone(),
                    uncompressed_hash: xxh3_64(&payload),
                },
            );
            match entry.kind {
                ChunkKind::Strings => {
                    if saw_strings {
                        return Err(Error::InvalidData("duplicate Strings chunk in container"));
                    }
                    doc.strings = StringPool::decode(&payload, &limits, &mut budget)?;
                    saw_strings = true;
                }
                ChunkKind::Metadata => {
                    if saw_metadata {
                        return Err(Error::InvalidData("duplicate Metadata chunk in container"));
                    }
                    doc.metadata = Metadata::decode(&payload, &limits, &mut budget)?;
                    saw_metadata = true;
                }
                ChunkKind::Tables => {
                    if saw_tables {
                        return Err(Error::InvalidData("duplicate Tables chunk in container"));
                    }
                    doc.tables = CoreTables::decode(&payload, &limits, &mut budget)?;
                    saw_tables = true;
                }
                ChunkKind::ExtendedTables => {
                    if saw_extended_tables {
                        return Err(Error::InvalidData(
                            "duplicate ExtendedTables chunk in container",
                        ));
                    }
                    doc.extended_tables = ExtendedTables::decode(&payload, &limits, &mut budget)?;
                    saw_extended_tables = true;
                }
                ChunkKind::Extension => {
                    if saw_extensions {
                        return Err(Error::InvalidData("duplicate Extension chunk in container"));
                    }
                    doc.extensions = decode_extensions_chunk(&payload, &limits, &mut budget)?;
                    saw_extensions = true;
                }
                ChunkKind::SpatialTile => {
                    let tile = SpatialTile::decode(&payload, &limits, &mut budget)?;
                    let space_entities = doc.spaces.entry(tile.header.space_id).or_default();
                    space_entities.extend(tile.entities);
                }
                ChunkKind::SpatialIndex => {
                    let _rtree = PackedRTree::decode(&payload, &limits, &mut budget)?;
                }
                ChunkKind::Blob => {
                    let (blob_id, raw) = decode_tagged_payload(
                        entry.chunk_id,
                        BLOB_CHUNK_PREFIX,
                        &BLOB_MAGIC,
                        &payload,
                    )?;
                    doc.blobs.insert(blob_id, raw);
                }
                ChunkKind::DisposableCache => {
                    let (cache_id, raw) = decode_tagged_payload(
                        entry.chunk_id,
                        DISPOSABLE_CHUNK_PREFIX,
                        &DISPOSABLE_MAGIC,
                        &payload,
                    )?;
                    doc.disposable_caches.insert(cache_id, raw);
                }
                ChunkKind::Toc | ChunkKind::Unknown(_) => {}
            }
        }

        // Canonical deterministic order inside every space.
        for entities in doc.spaces.values_mut() {
            entities.sort_unstable_by_key(|e| (e.common.draw_order, e.common.entity_id));
        }

        Ok(doc)
    }

    pub(crate) fn build_canonical_chunks(
        &self,
        partition_config: &PartitionConfig,
        reconcile_options: ReconcileOptions,
    ) -> Result<BuiltDocumentChunks> {
        // Immutable overlay reconciliation for native v0.2 AssociativeBindings (runs whenever
        // ANY entity has associative.is_some(), independent of extensions.records.is_empty()).
        let assoc_overlay =
            compute_associativity_overlay(&self.spaces, &self.extensions, reconcile_options)?;
        let mut required_format_version = self.required_format_version();
        if !assoc_overlay.is_empty() {
            required_format_version = FormatVersion::V0_2;
        }

        let mut reconciled_extensions = self.extensions.clone();
        let dropped_blobs: BTreeSet<u64> = if reconciled_extensions.records.is_empty() {
            BTreeSet::new()
        } else {
            let reconcile_report = reconcile_extensions_on_save_iter(
                self.spaces.values().flat_map(|v| v.iter()),
                &mut reconciled_extensions,
                reconcile_options,
            )?;
            reconcile_report
                .dropped_unreferenced_blob_ids
                .into_iter()
                .collect()
        };

        let mut chunks = Vec::new();
        let mut used_ids = BTreeSet::new();

        // 1. Core singleton chunks: Strings, Metadata, Tables
        let strings_bytes = self.strings.encode()?;
        used_ids.insert(CHUNK_ID_STRINGS);
        chunks.push(BuiltChunk {
            chunk_id: CHUNK_ID_STRINGS,
            kind: ChunkKind::Strings,
            flags: ChunkFlags::NONE,
            data: strings_bytes,
            dependencies: Vec::new(),
        });

        let metadata_bytes = self.metadata.encode()?;
        used_ids.insert(CHUNK_ID_METADATA);
        chunks.push(BuiltChunk {
            chunk_id: CHUNK_ID_METADATA,
            kind: ChunkKind::Metadata,
            flags: ChunkFlags::NONE,
            data: metadata_bytes,
            dependencies: alloc::vec![CHUNK_ID_STRINGS],
        });

        let tables_bytes = self.tables.encode()?;
        used_ids.insert(CHUNK_ID_TABLES);
        chunks.push(BuiltChunk {
            chunk_id: CHUNK_ID_TABLES,
            kind: ChunkKind::Tables,
            flags: ChunkFlags::NONE,
            data: tables_bytes,
            dependencies: alloc::vec![CHUNK_ID_STRINGS],
        });

        // 1b. Optional v0.2 ExtendedTables (CXTB) chunk (omitted when empty)
        if !self.extended_tables.is_empty() {
            let ext_tables_bytes = self.extended_tables.encode()?;
            used_ids.insert(CHUNK_ID_EXTENDED_TABLES);
            chunks.push(BuiltChunk {
                chunk_id: CHUNK_ID_EXTENDED_TABLES,
                kind: ChunkKind::ExtendedTables,
                flags: ChunkFlags::NONE,
                data: ext_tables_bytes,
                dependencies: alloc::vec![CHUNK_ID_STRINGS, CHUNK_ID_TABLES],
            });
        }

        // 2. Extensions chunk (written whenever any extension metadata/envelopes/records exist)
        let has_extensions = !reconciled_extensions.extensions_used.is_empty()
            || !reconciled_extensions.extensions_required.is_empty()
            || !reconciled_extensions.custom_entities.is_empty()
            || !reconciled_extensions.records.is_empty();
        if has_extensions {
            let ext_bytes = encode_extensions_chunk(&reconciled_extensions)?;
            used_ids.insert(CHUNK_ID_EXTENSIONS);
            chunks.push(BuiltChunk {
                chunk_id: CHUNK_ID_EXTENSIONS,
                kind: ChunkKind::Extension,
                flags: ChunkFlags::NONE,
                data: ext_bytes,
                dependencies: alloc::vec![CHUNK_ID_TABLES],
            });
        }

        // 3. Per-space 2-Tier spatial partitioning + Packed Hilbert R-tree
        let mut all_spaces: BTreeSet<SpaceId> = self.spaces.keys().copied().collect();
        for env in &reconciled_extensions.custom_entities {
            all_spaces.insert(env.space_id);
        }

        for space_id in all_spaces {
            let raw_core: &[Entity] = self.spaces.get(&space_id).map_or(&[], Vec::as_slice);
            let overlaid_storage: Vec<Entity>;
            let core_for_space: &[Entity] = if !assoc_overlay.is_empty()
                && raw_core
                    .iter()
                    .any(|e| assoc_overlay.contains_key(&e.common.entity_id))
            {
                overlaid_storage = raw_core
                    .iter()
                    .map(|e| {
                        let mut cloned = e.clone();
                        if let Some(&(add_flags, clear_binding)) =
                            assoc_overlay.get(&cloned.common.entity_id)
                        {
                            cloned.common.flags |= add_flags;
                            if clear_binding {
                                clear_entity_associative(&mut cloned.geometry);
                            }
                        }
                        cloned
                    })
                    .collect();
                &overlaid_storage
            } else {
                raw_core
            };
            let has_custom = reconciled_extensions
                .custom_entities
                .iter()
                .any(|c| c.space_id == space_id);

            if core_for_space.is_empty() && !has_custom {
                continue;
            }

            let partitioned = partition_space_refs_with_context(
                space_id,
                core_for_space,
                &reconciled_extensions.custom_entities,
                &self.tables,
                &self.strings,
                partition_config,
            )?;

            let mut rtree_deps = Vec::new();

            if let Some(oversized) = &partitioned.oversized {
                let tile_id = oversized_tile_chunk_id(space_id);
                let tile_bytes = SpatialTile::encode_refs(&oversized.header, &oversized.entities)?;
                used_ids.insert(tile_id);
                rtree_deps.push(tile_id);
                chunks.push(BuiltChunk {
                    chunk_id: tile_id,
                    kind: ChunkKind::SpatialTile,
                    flags: ChunkFlags::NONE,
                    data: tile_bytes,
                    dependencies: alloc::vec![CHUNK_ID_TABLES],
                });
            }

            let base_local_id = local_tile_chunk_id(space_id, 0);
            for local in &partitioned.local_tiles {
                if local.tile_slot >= MAX_LOCAL_TILE_SLOTS {
                    return Err(Error::InvalidData(
                        "local tile slot exceeds 24-bit per-space namespace",
                    ));
                }
                let tile_id = local_tile_chunk_id(space_id, local.tile_slot);
                let tile_bytes = SpatialTile::encode_refs(&local.header, &local.entities)?;
                used_ids.insert(tile_id);
                rtree_deps.push(tile_id);
                chunks.push(BuiltChunk {
                    chunk_id: tile_id,
                    kind: ChunkKind::SpatialTile,
                    flags: ChunkFlags::NONE,
                    data: tile_bytes,
                    dependencies: alloc::vec![CHUNK_ID_TABLES],
                });
            }

            let rtree = partitioned.build_rtree(base_local_id)?;
            let rtree_bytes = rtree.encode()?;
            let rtree_id = spatial_index_chunk_id(space_id);
            used_ids.insert(rtree_id);
            chunks.push(BuiltChunk {
                chunk_id: rtree_id,
                kind: ChunkKind::SpatialIndex,
                flags: ChunkFlags::NONE,
                data: rtree_bytes,
                dependencies: rtree_deps,
            });
        }

        // 4. Authoritative blobs (excluding any garbage-collected blobs)
        for (&blob_id, payload) in &self.blobs {
            if dropped_blobs.contains(&blob_id) {
                continue;
            }
            let chunk_id = allocate_prefixed_chunk_id(BLOB_CHUNK_PREFIX, blob_id, &mut used_ids)?;
            let wrapped = encode_tagged_payload(&BLOB_MAGIC, blob_id, payload)?;
            chunks.push(BuiltChunk {
                chunk_id,
                kind: ChunkKind::Blob,
                flags: ChunkFlags::NONE,
                data: wrapped,
                dependencies: Vec::new(),
            });
        }

        // 5. Disposable cache chunks
        for (&cache_id, payload) in &self.disposable_caches {
            let chunk_id =
                allocate_prefixed_chunk_id(DISPOSABLE_CHUNK_PREFIX, cache_id, &mut used_ids)?;
            let wrapped = encode_tagged_payload(&DISPOSABLE_MAGIC, cache_id, payload)?;
            chunks.push(BuiltChunk {
                chunk_id,
                kind: ChunkKind::DisposableCache,
                flags: ChunkFlags::DISPOSABLE,
                data: wrapped,
                dependencies: Vec::new(),
            });
        }

        Ok(BuiltDocumentChunks {
            extensions_used: reconciled_extensions.extensions_used,
            extensions_required: reconciled_extensions.extensions_required,
            chunks,
            required_format_version,
        })
    }
}

fn entity_associative(geometry: &EntityGeometry) -> Option<&AssociativeBinding> {
    match geometry {
        EntityGeometry::Dimension { associative, .. }
        | EntityGeometry::Leader { associative, .. }
        | EntityGeometry::MLeader { associative, .. } => associative.as_ref(),
        _ => None,
    }
}

fn clear_entity_associative(geometry: &mut EntityGeometry) {
    match geometry {
        EntityGeometry::Dimension { associative, .. }
        | EntityGeometry::Leader { associative, .. }
        | EntityGeometry::MLeader { associative, .. } => {
            *associative = None;
        }
        _ => {}
    }
}

/// Evaluates all native v0.2 [`AssociativeBinding`] headers across `spaces` without mutating
/// the document. Returns a map `EntityId -> (flags_to_or, clear_binding)`.
fn compute_associativity_overlay(
    spaces: &BTreeMap<SpaceId, Vec<Entity>>,
    extensions: &ExtensionStore,
    options: ReconcileOptions,
) -> Result<BTreeMap<EntityId, (u16, bool)>> {
    let mut needed_ids: BTreeSet<EntityId> = BTreeSet::new();
    for entities in spaces.values() {
        for entity in entities {
            if let Some(binding) = entity_associative(&entity.geometry) {
                for anchor in &binding.anchors {
                    needed_ids.insert(anchor.target_id);
                }
            }
        }
    }
    if needed_ids.is_empty() {
        return Ok(BTreeMap::new());
    }

    let mut live_fps: BTreeMap<EntityId, u64> = BTreeMap::new();
    for entities in spaces.values() {
        for entity in entities {
            if needed_ids.contains(&entity.common.entity_id) {
                live_fps.insert(
                    entity.common.entity_id,
                    canonical_geometry_fingerprint(entity),
                );
            }
        }
    }
    for env in &extensions.custom_entities {
        if needed_ids.contains(&env.entity_id) {
            live_fps.insert(env.entity_id, canonical_custom_entity_fingerprint(env));
        }
    }

    let mut overlay: BTreeMap<EntityId, (u16, bool)> = BTreeMap::new();
    for entities in spaces.values() {
        for entity in entities {
            let Some(binding) = entity_associative(&entity.geometry) else {
                continue;
            };
            let mut any_deleted = false;
            let mut any_modified = false;
            for anchor in &binding.anchors {
                match live_fps.get(&anchor.target_id) {
                    Some(&fp) if fp != anchor.target_fingerprint => any_modified = true,
                    Some(_) => {}
                    None => any_deleted = true,
                }
            }
            if any_deleted {
                match binding.on_delete {
                    OnDeletePolicy::RejectDelete => {
                        return Err(Error::InvalidData(
                            "entity deletion blocked by RejectDelete associative binding policy",
                        ));
                    }
                    OnDeletePolicy::CascadeDelete => {
                        overlay.insert(
                            entity.common.entity_id,
                            (ENTITY_FLAG_STALE_ASSOCIATIVITY, true),
                        );
                    }
                    OnDeletePolicy::OrphanPreserve => {
                        overlay.insert(
                            entity.common.entity_id,
                            (ENTITY_FLAG_STALE_ASSOCIATIVITY, false),
                        );
                    }
                }
            } else if any_modified {
                match binding.on_target_modify {
                    OnTargetModifyPolicy::PreserveAndFlagStale => {
                        overlay.insert(
                            entity.common.entity_id,
                            (ENTITY_FLAG_STALE_ASSOCIATIVITY, false),
                        );
                    }
                    OnTargetModifyPolicy::DropExtension => {
                        overlay.insert(
                            entity.common.entity_id,
                            (ENTITY_FLAG_STALE_ASSOCIATIVITY, true),
                        );
                    }
                    OnTargetModifyPolicy::LockTargetGeometry => {
                        if options.override_locked_targets {
                            overlay.insert(
                                entity.common.entity_id,
                                (ENTITY_FLAG_STALE_ASSOCIATIVITY, false),
                            );
                        } else {
                            return Err(Error::InvalidData(
                                "target geometry modification blocked by LockTargetGeometry associative policy",
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(overlay)
}

fn allocate_prefixed_chunk_id(prefix: u64, key: u64, used_ids: &mut BTreeSet<u64>) -> Result<u64> {
    let mut low = key & CHUNK_LOW60_MASK;
    for _ in 0..4096 {
        let candidate = prefix | low;
        if used_ids.insert(candidate) {
            return Ok(candidate);
        }
        low = low.wrapping_add(1) & CHUNK_LOW60_MASK;
    }
    Err(Error::InvalidData("unable to allocate unique chunk_id"))
}

fn encode_tagged_payload(magic: &[u8; 4], id: u64, data: &[u8]) -> Result<Vec<u8>> {
    let total = data.len().checked_add(12).ok_or(Error::OutOfMemory {
        requested: usize::MAX,
    })?;
    let mut out = try_vec_with_capacity::<u8>(total)?;
    out.extend_from_slice(magic);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(data);
    Ok(out)
}

pub(crate) fn decode_tagged_payload(
    chunk_id: u64,
    expected_prefix: u64,
    magic: &[u8; 4],
    payload: &[u8],
) -> Result<(u64, Vec<u8>)> {
    if (chunk_id & CHUNK_PREFIX_MASK) == expected_prefix
        && payload.len() >= 12
        && &payload[0..4] == magic
    {
        let mut id_bytes = [0u8; 8];
        id_bytes.copy_from_slice(&payload[4..12]);
        let id = u64::from_le_bytes(id_bytes);
        let mut raw = try_vec_with_capacity::<u8>(payload.len() - 12)?;
        raw.extend_from_slice(&payload[12..]);
        Ok((id, raw))
    } else {
        let mut raw = try_vec_with_capacity::<u8>(payload.len())?;
        raw.extend_from_slice(payload);
        Ok((chunk_id, raw))
    }
}

/// Active superblock slot selected by the O(1) dual-slot recovery rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveSlot {
    /// Leading 4 KiB slot (`0x0000..0x1000`).
    SlotA,
    /// Secondary 4 KiB slot (`0x1000..0x2000`).
    SlotB,
}

impl core::fmt::Display for ActiveSlot {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::SlotA => f.write_str("SlotA"),
            Self::SlotB => f.write_str("SlotB"),
        }
    }
}

/// Severity of a diagnostic item returned by [`verify_container`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    /// Structural, cryptographic, spatial, or referential integrity violation.
    Error,
    /// Non-fatal diagnostic (such as a stale extension binding flag).
    Warning,
}

/// Single diagnostic finding produced by [`verify_container`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyIssue {
    /// Error or warning classification.
    pub severity: IssueSeverity,
    /// Stable machine-readable diagnostic code.
    pub code: &'static str,
    /// Human-readable description of the finding.
    pub message: String,
}

/// Structured conformance verification report returned by [`verify_container`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    /// `true` iff zero [`IssueSeverity::Error`] issues were found.
    pub ok: bool,
    /// Container format version from the active superblock, if valid.
    pub format_version: Option<FormatVersion>,
    /// Active superblock commit generation (`0` if superblock failed validation).
    pub generation: u64,
    /// Active superblock slot (`SlotA` or `SlotB`), if valid.
    pub active_slot: Option<ActiveSlot>,
    /// Active superblock flags.
    pub flags: SuperblockFlags,
    /// Number of chunk entries in the verified TOC.
    pub chunk_count: usize,
    /// Total number of decoded core entities across all spatial tiles.
    pub entity_count: usize,
    /// Total number of decoded [`CustomEntityEnvelope`] items.
    pub custom_entity_count: usize,
    /// Number of declared extensions in `extensions_used`.
    pub extension_count: usize,
    /// All error and warning diagnostics discovered during verification.
    pub issues: Vec<VerifyIssue>,
}

impl VerifyReport {
    fn push_error(&mut self, code: &'static str, message: impl Into<String>) {
        self.ok = false;
        self.issues.push(VerifyIssue {
            severity: IssueSeverity::Error,
            code,
            message: message.into(),
        });
    }

    fn push_warning(&mut self, code: &'static str, message: impl Into<String>) {
        self.issues.push(VerifyIssue {
            severity: IssueSeverity::Warning,
            code,
            message: message.into(),
        });
    }

    /// Formats this report as deterministic human-readable text.
    #[must_use]
    pub fn format_text(&self) -> String {
        let mut out = String::new();
        let status = if self.ok { "OK" } else { "FAILED" };
        let _ = writeln!(out, "status: {status}");
        if let Some(ver) = self.format_version {
            let _ = writeln!(out, "format_version: {ver}");
        }
        if let Some(slot) = self.active_slot {
            let _ = writeln!(out, "active_slot: {slot}");
        }
        let _ = writeln!(out, "generation: {}", self.generation);
        let _ = writeln!(out, "flags: 0x{:08x}", self.flags.bits());
        let _ = writeln!(out, "chunks: {}", self.chunk_count);
        let _ = writeln!(out, "entities: {}", self.entity_count);
        let _ = writeln!(out, "custom_entities: {}", self.custom_entity_count);
        let _ = writeln!(out, "extensions: {}", self.extension_count);
        for issue in &self.issues {
            let sev = match issue.severity {
                IssueSeverity::Error => "ERROR",
                IssueSeverity::Warning => "WARN",
            };
            let _ = writeln!(out, "[{sev}] {}: {}", issue.code, issue.message);
        }
        out
    }
}

/// Validates all CADF v0.1 container, codec, schema, spatial R-tree, draw-order,
/// and O(E) referential integrity invariants without panicking on malformed inputs.
#[must_use]
pub fn verify_container<S: ChunkSource>(source: &S, limits: Limits) -> VerifyReport {
    let mut report = VerifyReport {
        ok: true,
        format_version: None,
        generation: 0,
        active_slot: None,
        flags: SuperblockFlags::NONE,
        chunk_count: 0,
        entity_count: 0,
        custom_entity_count: 0,
        extension_count: 0,
        issues: Vec::new(),
    };

    let mut work_budget = WorkBudget::new(limits.max_work_units);
    let file_len = match source.len() {
        Ok(len) => len,
        Err(err) => {
            report.push_error(
                "source_len",
                format!("failed to query source length: {err}"),
            );
            return report;
        }
    };
    if file_len > limits.max_file_size {
        report.push_error(
            "file_size_limit",
            format!(
                "file length {file_len} exceeds limit {}",
                limits.max_file_size
            ),
        );
        return report;
    }
    if file_len < SUPERBLOCK_TOTAL_LEN as u64 {
        report.push_error(
            "truncated_header",
            format!(
                "container length {file_len} is smaller than 8 KiB superblock ({SUPERBLOCK_TOTAL_LEN} bytes)"
            ),
        );
        return report;
    }

    if let Err(err) = work_budget.pay(SUPERBLOCK_TOTAL_LEN as u64) {
        report.push_error("work_budget", format!("{err}"));
        return report;
    }

    let mut header_buf = [0u8; SUPERBLOCK_TOTAL_LEN];
    if let Err(err) = source.read_range(0, &mut header_buf) {
        report.push_error("header_read", format!("failed to read superblock: {err}"));
        return report;
    }

    let (slot_a_res, slot_b_res, slot_b_zeroed) = inspect_superblock_slots(&header_buf);
    let (active_slot, superblock) = match (&slot_a_res, &slot_b_res) {
        (Ok(a), Ok(b)) => {
            if b.generation > a.generation {
                (ActiveSlot::SlotB, *b)
            } else {
                (ActiveSlot::SlotA, *a)
            }
        }
        (Ok(a), Err(_)) => (ActiveSlot::SlotA, *a),
        (Err(_), Ok(b)) => (ActiveSlot::SlotB, *b),
        (Err(err_a), Err(err_b)) => {
            report.push_error(
                "corrupt_superblock",
                format!("both superblock slots invalid (SlotA: {err_a}; SlotB: {err_b})"),
            );
            return report;
        }
    };

    report.format_version = Some(superblock.version);
    report.generation = superblock.generation;
    report.active_slot = Some(active_slot);
    report.flags = superblock.flags;

    if superblock
        .flags
        .contains(SuperblockFlags::COMPACT_CANONICAL)
        && superblock.flags.contains(SuperblockFlags::APPEND_LOG)
    {
        report.push_error(
            "conflicting_superblock_flags",
            "superblock cannot set both COMPACT_CANONICAL and APPEND_LOG flags",
        );
    }

    if superblock
        .flags
        .contains(SuperblockFlags::COMPACT_CANONICAL)
        && (active_slot != ActiveSlot::SlotA || !slot_b_zeroed)
    {
        report.push_error(
            "non_canonical_superblock",
            "COMPACT_CANONICAL requires SlotA active and SlotB zeroed",
        );
    }

    // 2. Read & verify TOC
    if superblock.toc_len > limits.max_chunk_compressed_len {
        report.push_error(
            "toc_size_limit",
            format!(
                "TOC length {} exceeds max_chunk_compressed_len {}",
                superblock.toc_len, limits.max_chunk_compressed_len
            ),
        );
        return report;
    }
    let toc_end = match checked_add_u64(superblock.toc_offset, superblock.toc_len) {
        Ok(end) => end,
        Err(err) => {
            report.push_error("toc_offset_overflow", format!("{err}"));
            return report;
        }
    };
    if toc_end > file_len {
        report.push_error(
            "truncated_toc",
            format!("TOC end {toc_end} exceeds file length {file_len}"),
        );
        return report;
    }
    if let Err(err) = work_budget.pay(superblock.toc_len) {
        report.push_error("work_budget", format!("{err}"));
        return report;
    }
    let toc_len_usize = match try_u64_to_usize(superblock.toc_len) {
        Ok(n) => n,
        Err(err) => {
            report.push_error("toc_len_usize", format!("{err}"));
            return report;
        }
    };
    let mut toc_buf = match try_alloc_zeroed_bytes(toc_len_usize) {
        Ok(b) => b,
        Err(err) => {
            report.push_error("toc_alloc", format!("{err}"));
            return report;
        }
    };
    if let Err(err) = source.read_range(superblock.toc_offset, &mut toc_buf) {
        report.push_error("toc_read", format!("failed to read TOC: {err}"));
        return report;
    }
    if let Err(err) = verify_xxh3_64(&toc_buf, superblock.toc_checksum) {
        report.push_error("toc_checksum", format!("TOC checksum mismatch: {err}"));
        return report;
    }

    if superblock.flags.contains(SuperblockFlags::APPEND_LOG) {
        match checked_add_u64(toc_end, COMMIT_FOOTER_LEN as u64) {
            Err(err) => {
                report.push_error(
                    "commit_footer_offset_overflow",
                    format!("CommitFooter offset overflow: {err}"),
                );
            }
            Ok(footer_end) if footer_end > file_len => {
                report.push_error(
                    "missing_commit_footer",
                    format!(
                        "APPEND_LOG container truncated before 48-byte CommitFooter (need {footer_end}, file_len {file_len})"
                    ),
                );
            }
            Ok(_) => {
                if let Err(err) = work_budget.pay(COMMIT_FOOTER_LEN as u64) {
                    report.push_error("work_budget", format!("{err}"));
                    return report;
                }
                let mut footer_buf = [0u8; COMMIT_FOOTER_LEN];
                if let Err(err) = source.read_range(toc_end, &mut footer_buf) {
                    report.push_error(
                        "commit_footer_read",
                        format!("failed to read CommitFooter at offset {toc_end}: {err}"),
                    );
                } else {
                    match CommitFooter::from_bytes(&footer_buf) {
                        Err(err) => {
                            report.push_error(
                                "corrupt_commit_footer",
                                format!("CommitFooter validation failed: {err}"),
                            );
                        }
                        Ok(footer) => {
                            if footer.generation != superblock.generation {
                                report.push_error(
                                    "commit_footer_mismatch",
                                    format!(
                                        "CommitFooter generation {} does not match superblock generation {}",
                                        footer.generation, superblock.generation
                                    ),
                                );
                            }
                            if footer.prev_toc_offset != superblock.prev_toc_offset {
                                report.push_error(
                                    "commit_footer_mismatch",
                                    format!(
                                        "CommitFooter prev_toc_offset {} does not match superblock prev_toc_offset {}",
                                        footer.prev_toc_offset, superblock.prev_toc_offset
                                    ),
                                );
                            }
                            if footer.toc_offset != superblock.toc_offset {
                                report.push_error(
                                    "commit_footer_mismatch",
                                    format!(
                                        "CommitFooter toc_offset {} does not match superblock toc_offset {}",
                                        footer.toc_offset, superblock.toc_offset
                                    ),
                                );
                            }
                            if footer.toc_len != superblock.toc_len {
                                report.push_error(
                                    "commit_footer_mismatch",
                                    format!(
                                        "CommitFooter toc_len {} does not match superblock toc_len {}",
                                        footer.toc_len, superblock.toc_len
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    let toc = match Toc::decode(
        &toc_buf,
        file_len,
        superblock.toc_offset,
        &limits,
        &mut work_budget,
    ) {
        Ok(t) => t,
        Err(err) => {
            report.push_error("corrupt_toc", format!("TOC decode failed: {err}"));
            return report;
        }
    };

    report.chunk_count = toc.chunks.len();
    report.extension_count = toc.extensions_used.len();

    let toc_chunk_ids: BTreeSet<u64> = toc.chunks.iter().map(|c| c.chunk_id).collect();
    for entry in &toc.chunks {
        for &dep_id in &entry.dependencies {
            if !toc_chunk_ids.contains(&dep_id) {
                report.push_error(
                    "missing_chunk_dependency",
                    format!(
                        "chunk {} declares dependency on missing chunk {}",
                        entry.chunk_id, dep_id
                    ),
                );
            }
        }
    }

    // 3. Verify every chunk checksum, decompression, and decode schema payloads
    let mut hydrated_bytes: u64 = 0;
    let mut strings: Option<StringPool> = None;
    let mut metadata: Option<Metadata> = None;
    let mut tables: Option<CoreTables> = None;
    let mut extended_tables: Option<ExtendedTables> = None;
    let mut extensions: Option<ExtensionStore> = None;
    let mut decoded_tiles: BTreeMap<u64, SpatialTile> = BTreeMap::new();
    let mut decoded_rtrees: BTreeMap<u64, PackedRTree> = BTreeMap::new();
    let mut live_blobs: BTreeSet<u64> = BTreeSet::new();
    let mut blob_raw_by_chunk: BTreeMap<u64, Vec<u8>> = BTreeMap::new();

    for entry in &toc.chunks {
        let len_usize = match try_u64_to_usize(entry.compressed_len) {
            Ok(n) => n,
            Err(err) => {
                report.push_error(
                    "chunk_len_usize",
                    format!("chunk {}: {err}", entry.chunk_id),
                );
                continue;
            }
        };
        let next_hydrated = match checked_add_u64(
            hydrated_bytes,
            entry.compressed_len.max(entry.uncompressed_len),
        ) {
            Ok(n) => n,
            Err(err) => {
                report.push_error(
                    "hydration_overflow",
                    format!("chunk {}: {err}", entry.chunk_id),
                );
                break;
            }
        };
        if next_hydrated > limits.max_hydrated_bytes {
            report.push_error(
                "hydration_budget",
                format!(
                    "cumulative hydrated bytes {next_hydrated} exceeds limit {}",
                    limits.max_hydrated_bytes
                ),
            );
            break;
        }
        hydrated_bytes = next_hydrated;

        let mut raw = match try_alloc_zeroed_bytes(len_usize) {
            Ok(b) => b,
            Err(err) => {
                report.push_error("chunk_alloc", format!("chunk {}: {err}", entry.chunk_id));
                continue;
            }
        };
        if let Err(err) = source.read_range(entry.offset, &mut raw) {
            report.push_error("chunk_read", format!("chunk {}: {err}", entry.chunk_id));
            continue;
        }
        if let Err(err) = verify_xxh3_64(&raw, entry.checksum) {
            report.push_error("chunk_checksum", format!("chunk {}: {err}", entry.chunk_id));
            continue;
        }

        let decoded = match decode_chunk_payload(
            entry.codec_id,
            &raw,
            entry.uncompressed_len,
            &limits,
            &mut work_budget,
        ) {
            Ok(d) => d,
            Err(err) => {
                report.push_error("chunk_decode", format!("chunk {}: {err}", entry.chunk_id));
                continue;
            }
        };

        match entry.kind {
            ChunkKind::Strings => match StringPool::decode(&decoded, &limits, &mut work_budget) {
                Ok(pool) => {
                    if strings.replace(pool).is_some() {
                        report.push_error("duplicate_strings_chunk", "duplicate Strings chunk");
                    }
                }
                Err(err) => {
                    report.push_error("strings_decode", format!("chunk {}: {err}", entry.chunk_id));
                }
            },
            ChunkKind::Metadata => match Metadata::decode(&decoded, &limits, &mut work_budget) {
                Ok(meta) => {
                    if metadata.replace(meta).is_some() {
                        report.push_error("duplicate_metadata_chunk", "duplicate Metadata chunk");
                    }
                }
                Err(err) => {
                    report.push_error(
                        "metadata_decode",
                        format!("chunk {}: {err}", entry.chunk_id),
                    );
                }
            },
            ChunkKind::Tables => match CoreTables::decode(&decoded, &limits, &mut work_budget) {
                Ok(tbl) => {
                    if tables.replace(tbl).is_some() {
                        report.push_error("duplicate_tables_chunk", "duplicate Tables chunk");
                    }
                }
                Err(err) => {
                    report.push_error("tables_decode", format!("chunk {}: {err}", entry.chunk_id));
                }
            },
            ChunkKind::ExtendedTables => {
                if superblock.version == FormatVersion::V0_1 {
                    report.push_error(
                        "v01_version_envelope_violation",
                        format!(
                            "chunk {}: ExtendedTables (CXTB) is not permitted in FormatVersion 0.1",
                            entry.chunk_id
                        ),
                    );
                }
                match ExtendedTables::decode(&decoded, &limits, &mut work_budget) {
                    Ok(ext_tbl) => {
                        if extended_tables.replace(ext_tbl).is_some() {
                            report.push_error(
                                "duplicate_extended_tables_chunk",
                                "duplicate ExtendedTables chunk",
                            );
                        }
                    }
                    Err(err) => {
                        report.push_error(
                            "extended_tables_decode",
                            format!("chunk {}: {err}", entry.chunk_id),
                        );
                    }
                }
            }
            ChunkKind::Extension => {
                match decode_extensions_chunk(&decoded, &limits, &mut work_budget) {
                    Ok(ext) => {
                        if extensions.replace(ext).is_some() {
                            report.push_error(
                                "duplicate_extension_chunk",
                                "duplicate Extension chunk",
                            );
                        }
                    }
                    Err(err) => {
                        report.push_error(
                            "extensions_decode",
                            format!("chunk {}: {err}", entry.chunk_id),
                        );
                    }
                }
            }
            ChunkKind::SpatialTile => {
                if superblock.version == FormatVersion::V0_1
                    && crate::writer::spatial_tile_requires_v02(&decoded)
                {
                    report.push_error(
                        "v01_version_envelope_violation",
                        format!(
                            "tile chunk {} uses v0.2 CSPT/CTIL framing in FormatVersion 0.1",
                            entry.chunk_id
                        ),
                    );
                }
                match SpatialTile::decode(&decoded, &limits, &mut work_budget) {
                    Ok(tile) => {
                        decoded_tiles.insert(entry.chunk_id, tile);
                    }
                    Err(err) => {
                        report.push_error(
                            "spatial_tile_decode",
                            format!("chunk {}: {err}", entry.chunk_id),
                        );
                    }
                }
            }
            ChunkKind::SpatialIndex => {
                match PackedRTree::decode(&decoded, &limits, &mut work_budget) {
                    Ok(rtree) => {
                        decoded_rtrees.insert(entry.chunk_id, rtree);
                    }
                    Err(err) => {
                        report.push_error(
                            "spatial_index_decode",
                            format!("chunk {}: {err}", entry.chunk_id),
                        );
                    }
                }
            }
            ChunkKind::Blob => {
                match decode_tagged_payload(
                    entry.chunk_id,
                    BLOB_CHUNK_PREFIX,
                    &BLOB_MAGIC,
                    &decoded,
                ) {
                    Ok((blob_id, raw_blob)) => {
                        live_blobs.insert(blob_id);
                        blob_raw_by_chunk.insert(entry.chunk_id, raw_blob);
                    }
                    Err(err) => {
                        report
                            .push_error("blob_decode", format!("chunk {}: {err}", entry.chunk_id));
                    }
                }
            }
            ChunkKind::DisposableCache | ChunkKind::Toc | ChunkKind::Unknown(_) => {}
        }
    }

    // 4. Verify intra-tile monotonic (draw_order, entity_id), tile AABBs, layer summaries, and collect entities
    let mut all_core_entities: Vec<Entity> = Vec::new();
    let mut seen_core_entity_ids: BTreeSet<EntityId> = BTreeSet::new();
    let mut entity_space_map: BTreeMap<EntityId, SpaceId> = BTreeMap::new();
    let mut tier0_has_unbounded_core: BTreeMap<SpaceId, bool> = BTreeMap::new();
    let default_tables = CoreTables::default();
    let default_ext_tables = ExtendedTables::default();
    let default_strings = StringPool::new();
    let verify_tables = tables.as_ref().unwrap_or(&default_tables);
    let verify_ext_tables = extended_tables.as_ref().unwrap_or(&default_ext_tables);
    let verify_strings = strings.as_ref().unwrap_or(&default_strings);

    for (&chunk_id, tile) in &decoded_tiles {
        if superblock.version == FormatVersion::V0_1
            && (tile.header.flags & TILE_FLAG_HAS_UNBOUNDED) != 0
        {
            report.push_error(
                "v01_version_envelope_violation",
                format!("tile chunk {chunk_id} sets TILE_FLAG_HAS_UNBOUNDED in FormatVersion 0.1"),
            );
        }
        for pair in tile.entities.windows(2) {
            let a = (pair[0].common.draw_order, pair[0].common.entity_id);
            let b = (pair[1].common.draw_order, pair[1].common.entity_id);
            if a >= b {
                report.push_error(
                    "tile_draw_order",
                    format!(
                        "tile chunk {chunk_id} violates monotonic (draw_order, entity_id) ordering: ({}, {}) >= ({}, {})",
                        a.0, a.1.0, b.0, b.1.0
                    ),
                );
                break;
            }
        }

        let tile_has_finite_core = tile.entities.iter().any(|e| !e.is_unbounded());
        let tile_has_finite_custom = tile.header.tier == SpatialTier::Oversized
            && extensions.as_ref().is_some_and(|ext| {
                ext.custom_entities.iter().any(|env| {
                    env.space_id == tile.header.space_id
                        && (env.flags & CUSTOM_ENTITY_FLAG_UNBOUNDED) == 0
                        && aabb_encloses(&tile.header.aabb, &env.aabb)
                })
            });
        let tile_has_finite_item = tile_has_finite_core || tile_has_finite_custom;
        for entity in &tile.entities {
            if !seen_core_entity_ids.insert(entity.common.entity_id) {
                report.push_error(
                    "duplicate_entity_id",
                    format!(
                        "duplicate core entity_id {} across spatial tiles",
                        entity.common.entity_id.0
                    ),
                );
            }
            entity_space_map.insert(entity.common.entity_id, tile.header.space_id);

            if superblock.version == FormatVersion::V0_1
                && (entity.geometry.kind().is_v02()
                    || (entity.common.flags & ENTITY_FLAG_STALE_ASSOCIATIVITY) != 0)
            {
                report.push_error(
                    "v01_version_envelope_violation",
                    format!(
                        "entity {} uses v0.2 kind {:?} or stale-associativity flag in FormatVersion 0.1",
                        entity.common.entity_id.0,
                        entity.geometry.kind()
                    ),
                );
            }
            if (entity.common.flags & ENTITY_FLAG_STALE_ASSOCIATIVITY) != 0 {
                report.push_warning(
                    "stale_associativity",
                    format!(
                        "entity {} has ENTITY_FLAG_STALE_ASSOCIATIVITY set",
                        entity.common.entity_id.0
                    ),
                );
            }
            if entity.is_unbounded() {
                if tile.header.tier == SpatialTier::LocalHilbert {
                    report.push_error(
                        "unbounded_in_tier1",
                        format!(
                            "unbounded entity {} ({:?}) placed in Tier 1 tile chunk {chunk_id}",
                            entity.common.entity_id.0,
                            entity.geometry.kind()
                        ),
                    );
                } else {
                    tier0_has_unbounded_core.insert(tile.header.space_id, true);
                }
            }
            match entity.aabb_with_context(verify_tables, verify_strings) {
                Ok(ent_aabb) => {
                    // For Tier 0 tiles mixing finite entities (core or custom) and unbounded
                    // entities, tile.header.aabb is the union of finite items only; only check
                    // anchor enclosure when no finite items exist in the tile.
                    let check_enclosure = !entity.is_unbounded() || !tile_has_finite_item;
                    if check_enclosure && !aabb_encloses(&tile.header.aabb, &ent_aabb) {
                        report.push_error(
                            "tile_aabb_mismatch",
                            format!(
                                "tile chunk {chunk_id} header AABB does not enclose entity {}",
                                entity.common.entity_id.0
                            ),
                        );
                    }
                }
                Err(err) => {
                    report.push_error(
                        "entity_aabb_invalid",
                        format!("entity {}: {err}", entity.common.entity_id.0),
                    );
                }
            }
            if !tile.header.layer_summary.contains(entity.common.layer_id) {
                report.push_error(
                    "tile_layer_summary_missing",
                    format!(
                        "tile chunk {chunk_id} layer_summary missing layer {} for entity {}",
                        entity.common.layer_id.0, entity.common.entity_id.0
                    ),
                );
            }
            all_core_entities.push(entity.clone());
        }
    }

    report.entity_count = all_core_entities.len();

    // 5. Verify PackedRTree internal consistency, leaf MBRs against decoded tiles, and CustomEntityEnvelope coverage
    let mut rtree_leaves_by_space: BTreeMap<SpaceId, Vec<(Aabb3, LayerSummary)>> = BTreeMap::new();
    let mut indexed_tile_chunks: BTreeSet<u64> = BTreeSet::new();

    for (&rtree_chunk_id, rtree) in &decoded_rtrees {
        if let Err(err) = rtree.verify_internal_consistency() {
            report.push_error(
                "rtree_internal_inconsistency",
                format!("SpatialIndex chunk {rtree_chunk_id}: {err}"),
            );
        }
        let expected_space = space_id_from_spatial_index_chunk_id(rtree_chunk_id);
        for leaf in rtree.leaves() {
            indexed_tile_chunks.insert(leaf.chunk_id);
            if let Some(tile) = decoded_tiles.get(&leaf.chunk_id) {
                if leaf.aabb != tile.header.aabb {
                    report.push_error(
                        "rtree_leaf_aabb_mismatch",
                        format!(
                            "SpatialIndex chunk {rtree_chunk_id} leaf for tile {} AABB does not match tile header AABB",
                            leaf.chunk_id
                        ),
                    );
                }
                if leaf.layer_summary != tile.header.layer_summary {
                    report.push_error(
                        "rtree_leaf_layer_mismatch",
                        format!(
                            "SpatialIndex chunk {rtree_chunk_id} leaf for tile {} layer_summary does not match tile header",
                            leaf.chunk_id
                        ),
                    );
                }
                if let Some(sp) = expected_space {
                    if tile.header.space_id != sp {
                        report.push_error(
                            "rtree_space_mismatch",
                            format!(
                                "SpatialIndex chunk {rtree_chunk_id} (space {}) references tile {} in space {}",
                                sp.0, leaf.chunk_id, tile.header.space_id.0
                            ),
                        );
                    }
                }
                rtree_leaves_by_space
                    .entry(tile.header.space_id)
                    .or_default()
                    .push((leaf.aabb, leaf.layer_summary));
            } else {
                report.push_error(
                    "rtree_dangling_leaf",
                    format!(
                        "SpatialIndex chunk {rtree_chunk_id} references missing SpatialTile chunk {}",
                        leaf.chunk_id
                    ),
                );
            }
        }
    }

    // Verify all Tier 1 local tiles are indexed in an R-tree.
    let mut oversized_by_space: BTreeMap<SpaceId, Vec<(Aabb3, LayerSummary)>> = BTreeMap::new();
    for (&tile_chunk_id, tile) in &decoded_tiles {
        match tile.header.tier {
            SpatialTier::Oversized => {
                oversized_by_space
                    .entry(tile.header.space_id)
                    .or_default()
                    .push((tile.header.aabb, tile.header.layer_summary.clone()));
            }
            SpatialTier::LocalHilbert => {
                if !indexed_tile_chunks.contains(&tile_chunk_id) {
                    report.push_error(
                        "unindexed_local_tile",
                        format!(
                            "Tier 1 SpatialTile chunk {tile_chunk_id} (space {}) is not indexed by any PackedRTree",
                            tile.header.space_id.0
                        ),
                    );
                }
            }
        }
    }

    // 6. Verify Strings bounds across Metadata, CoreTables, and Entities
    if let Some(pool) = &strings {
        let check_sid = |report: &mut VerifyReport, sid: StringId, ctx: &'static str| {
            if pool.get(sid).is_none() {
                report.push_error(
                    "dangling_string_id",
                    format!("{ctx} references out-of-bounds StringId({})", sid.0),
                );
            }
        };

        if let Some(meta) = &metadata {
            for (&k, &v) in &meta.properties {
                check_sid(&mut report, k, "metadata.property.key");
                check_sid(&mut report, v, "metadata.property.value");
            }
        }
        if let Some(tbl) = &tables {
            for layer in &tbl.layers {
                check_sid(&mut report, layer.name, "layer.name");
            }
            for lt in &tbl.linetypes {
                check_sid(&mut report, lt.name, "linetype.name");
                check_sid(&mut report, lt.description, "linetype.description");
            }
            for ts in &tbl.text_styles {
                check_sid(&mut report, ts.name, "text_style.name");
                check_sid(&mut report, ts.font, "text_style.font");
            }
            for blk in &tbl.blocks {
                check_sid(&mut report, blk.name, "block.name");
            }
            for layout in &tbl.layouts {
                check_sid(&mut report, layout.name, "layout.name");
            }
        }
        if let Some(ext_tbl) = &extended_tables {
            for ds in &ext_tbl.dim_styles {
                check_sid(&mut report, ds.name, "dim_style.name");
                check_sid(&mut report, ds.post_fix, "dim_style.post_fix");
                check_sid(&mut report, ds.alt_post_fix, "dim_style.alt_post_fix");
            }
            for ms in &ext_tbl.mleader_styles {
                check_sid(&mut report, ms.name, "mleader_style.name");
            }
            for ts in &ext_tbl.table_styles {
                check_sid(&mut report, ts.name, "table_style.name");
            }
        }
        let check_dim_ovr_strings = |report: &mut VerifyReport, overrides: &DimStyleOverrides| {
            if (overrides.mask & DIM_OVR_POST_FIX) != 0 {
                if let Some(v) = overrides.values.as_deref() {
                    check_sid(report, v.post_fix, "dim_style_overrides.post_fix");
                }
            }
        };
        for entity in &all_core_entities {
            match &entity.geometry {
                EntityGeometry::Hatch { pattern_name, .. } => {
                    check_sid(&mut report, *pattern_name, "hatch.pattern_name");
                }
                EntityGeometry::Text { text, .. } => {
                    check_sid(&mut report, *text, "text.text");
                }
                EntityGeometry::MText { text, .. } => {
                    check_sid(&mut report, *text, "mtext.text");
                }
                EntityGeometry::Dimension {
                    overrides,
                    text_override,
                    ..
                } => {
                    check_dim_ovr_strings(&mut report, overrides);
                    if let Some(sid) = text_override {
                        check_sid(&mut report, *sid, "dimension.text_override");
                    }
                }
                EntityGeometry::Leader { overrides, .. } => {
                    check_dim_ovr_strings(&mut report, overrides);
                }
                EntityGeometry::MLeader { content, .. } => match content {
                    MLeaderContent::None => {}
                    MLeaderContent::MText { text, .. } => {
                        check_sid(&mut report, *text, "mleader.mtext.text");
                    }
                    MLeaderContent::Block { attributes, .. } => {
                        for &(tag, val) in attributes {
                            check_sid(&mut report, tag, "mleader.block.attr.tag");
                            check_sid(&mut report, val, "mleader.block.attr.val");
                        }
                    }
                },
                EntityGeometry::Table { cells, .. } => {
                    for cell in cells {
                        if let TableCellContent::Text(sid) = cell.content {
                            check_sid(&mut report, sid, "table.cell.text");
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // 7. Verify extension store consistency, CustomEntityEnvelope R-tree coverage, O(E) referential integrity, and stale bindings
    let ext_store = extensions.unwrap_or_default();
    report.custom_entity_count = ext_store.custom_entities.len();

    if !ext_store.extensions_used.is_empty() || !toc.extensions_used.is_empty() {
        let mut toc_used = toc.extensions_used.clone();
        toc_used.sort_by_key(|e| e.id);
        let mut ext_used = ext_store.extensions_used.clone();
        ext_used.sort_by_key(|e| e.id);
        if toc_used != ext_used {
            report.push_error(
                "toc_extensions_mismatch",
                "TOC extensions_used does not match Extension chunk extensions_used",
            );
        }
        let mut toc_req = toc.extensions_required.clone();
        toc_req.sort_unstable();
        let mut ext_req = ext_store.extensions_required.clone();
        ext_req.sort_unstable();
        if toc_req != ext_req {
            report.push_error(
                "toc_required_extensions_mismatch",
                "TOC extensions_required does not match Extension chunk extensions_required",
            );
        }
    }

    let mut tier0_has_unbounded_custom: BTreeMap<SpaceId, bool> = BTreeMap::new();
    for env in &ext_store.custom_entities {
        let env_unbounded = (env.flags & CUSTOM_ENTITY_FLAG_UNBOUNDED) != 0;
        if env_unbounded {
            tier0_has_unbounded_custom.insert(env.space_id, true);
            if superblock.version == FormatVersion::V0_1 {
                report.push_error(
                    "v01_version_envelope_violation",
                    format!(
                        "CustomEntityEnvelope {} sets CUSTOM_ENTITY_FLAG_UNBOUNDED in FormatVersion 0.1",
                        env.entity_id.0
                    ),
                );
            }
        }
        if superblock.version == FormatVersion::V0_1
            && env
                .refs
                .iter()
                .any(|r| matches!(r.kind, RefKind::TableStyle | RefKind::MLeaderStyle))
        {
            report.push_error(
                "v01_version_envelope_violation",
                format!(
                    "CustomEntityEnvelope {} uses v0.2 RefKind in FormatVersion 0.1",
                    env.entity_id.0
                ),
            );
        }
        if seen_core_entity_ids.contains(&env.entity_id) {
            report.push_error(
                "core_custom_entity_id_collision",
                format!(
                    "CustomEntityEnvelope {} collides with an existing core entity_id",
                    env.entity_id.0
                ),
            );
        }
        if let Some(proxy_chunk_id) = env.proxy_geometry_ref {
            let is_blob_toc_entry = toc
                .chunks
                .iter()
                .any(|c| c.chunk_id == proxy_chunk_id && c.kind == ChunkKind::Blob);
            if !is_blob_chunk_id(proxy_chunk_id) || !is_blob_toc_entry {
                report.push_error(
                    "custom_entity_missing_proxy_chunk",
                    format!(
                        "CustomEntityEnvelope {} references missing or non-blob proxy_geometry_ref chunk {}",
                        env.entity_id.0, proxy_chunk_id
                    ),
                );
            } else if let Some(raw_proxy) = blob_raw_by_chunk.get(&proxy_chunk_id) {
                if raw_proxy.starts_with(&ENTITY_TILE_MAGIC) {
                    match decode_proxy_geometry(raw_proxy, &limits, &mut work_budget) {
                        Ok(proxy_entities) => {
                            if let Some(pool) = &strings {
                                for pe in &proxy_entities {
                                    match &pe.geometry {
                                        EntityGeometry::Hatch { pattern_name, .. }
                                            if pool.get(*pattern_name).is_none() =>
                                        {
                                            report.push_error(
                                                "proxy_geometry_dangling_string_id",
                                                format!(
                                                    "proxy chunk {proxy_chunk_id} entity {} references out-of-bounds StringId({})",
                                                    pe.common.entity_id.0, pattern_name.0
                                                ),
                                            );
                                        }
                                        EntityGeometry::Text { text, .. }
                                        | EntityGeometry::MText { text, .. }
                                            if pool.get(*text).is_none() =>
                                        {
                                            report.push_error(
                                                "proxy_geometry_dangling_string_id",
                                                format!(
                                                    "proxy chunk {proxy_chunk_id} entity {} references out-of-bounds StringId({})",
                                                    pe.common.entity_id.0, text.0
                                                ),
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            if let Some(tbl) = &tables {
                                let proxy_issues = verify_referential_integrity_with_extended(
                                    tbl,
                                    verify_ext_tables,
                                    &proxy_entities,
                                    &ExtensionStore::default(),
                                    &live_blobs,
                                    superblock.version,
                                );
                                for issue in proxy_issues {
                                    report.push_error(
                                        "proxy_geometry_referential_integrity",
                                        format!(
                                            "proxy chunk {proxy_chunk_id}: {}",
                                            format_integrity_issue(&issue)
                                        ),
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            report.push_error(
                                "proxy_geometry_decode",
                                format!("proxy chunk {proxy_chunk_id}: {err}"),
                            );
                        }
                    }
                }
            }
        }
        let covered_by_rtree = !env_unbounded
            && rtree_leaves_by_space
                .get(&env.space_id)
                .is_some_and(|leaves| {
                    leaves.iter().any(|(aabb, layers)| {
                        aabb_encloses(aabb, &env.aabb) && layers.contains(env.layer_id)
                    })
                });
        let covered_by_oversized = oversized_by_space.get(&env.space_id).is_some_and(|tiles| {
            tiles.iter().any(|(aabb, layers)| {
                (env_unbounded || aabb_encloses(aabb, &env.aabb)) && layers.contains(env.layer_id)
            })
        });
        if !covered_by_rtree && !covered_by_oversized {
            report.push_error(
                "stale_rtree_custom_entity",
                format!(
                    "CustomEntityEnvelope {} in space {} is not covered by any Tier 0 tile or PackedRTree leaf AABB/layer_summary",
                    env.entity_id.0, env.space_id.0
                ),
            );
        }
    }

    if superblock.version == FormatVersion::V0_1 {
        for rec in &ext_store.records {
            if rec
                .refs
                .iter()
                .any(|r| matches!(r.kind, RefKind::TableStyle | RefKind::MLeaderStyle))
            {
                report.push_error(
                    "v01_version_envelope_violation",
                    format!(
                        "ExtensionRecord {} uses v0.2 RefKind in FormatVersion 0.1",
                        rec.record_id
                    ),
                );
            }
        }
    }

    // Verify TILE_FLAG_HAS_UNBOUNDED consistency on every Tier 0 tile.
    for (&tile_chunk_id, tile) in &decoded_tiles {
        if tile.header.tier == SpatialTier::Oversized {
            let expected_unbounded = tier0_has_unbounded_core
                .get(&tile.header.space_id)
                .copied()
                .unwrap_or(false)
                || tier0_has_unbounded_custom
                    .get(&tile.header.space_id)
                    .copied()
                    .unwrap_or(false);
            let actual_unbounded = (tile.header.flags & TILE_FLAG_HAS_UNBOUNDED) != 0;
            if expected_unbounded != actual_unbounded {
                report.push_error(
                    "tile_unbounded_flag_mismatch",
                    format!(
                        "Tier 0 tile chunk {tile_chunk_id} (space {}) TILE_FLAG_HAS_UNBOUNDED={actual_unbounded}, expected {expected_unbounded}",
                        tile.header.space_id.0
                    ),
                );
            }
        }
    }

    // Verify ViewportClip::EntityRef targets live in the same space as the Viewport.
    for entity in &all_core_entities {
        if let EntityGeometry::Viewport {
            clip: Some(ViewportClip::EntityRef(target_id)),
            ..
        } = &entity.geometry
        {
            let vp_space = entity_space_map.get(&entity.common.entity_id).copied();
            let target_space = entity_space_map.get(target_id).copied();
            if vp_space.is_some() && target_space.is_some() && vp_space != target_space {
                report.push_error(
                    "viewport_clip_cross_space",
                    format!(
                        "Viewport {} references clip entity {} in a different space",
                        entity.common.entity_id.0, target_id.0
                    ),
                );
            }
        }
    }

    if let Some(tbl) = &tables {
        let integrity_issues = verify_referential_integrity_with_extended(
            tbl,
            verify_ext_tables,
            &all_core_entities,
            &ext_store,
            &live_blobs,
            superblock.version,
        );
        for issue in integrity_issues {
            report.push_error("referential_integrity", format_integrity_issue(&issue));
        }
    } else if !all_core_entities.is_empty()
        || !ext_store.custom_entities.is_empty()
        || !ext_store.records.is_empty()
    {
        report.push_error(
            "missing_tables_chunk",
            "container has entities or extensions but no Tables chunk",
        );
    }

    let stale_records = detect_stale_bindings(&all_core_entities, &ext_store);
    for record_id in stale_records {
        report.push_warning(
            "stale_extension_binding",
            format!(
                "extension record {record_id} has stored target_fingerprint differing from live entity geometry"
            ),
        );
    }

    report
}

fn inspect_superblock_slots(
    header: &[u8; SUPERBLOCK_TOTAL_LEN],
) -> (Result<SuperblockSlot>, Result<SuperblockSlot>, bool) {
    let mut slot_a_arr = [0u8; SUPERBLOCK_SLOT_LEN];
    slot_a_arr.copy_from_slice(&header[0..SUPERBLOCK_SLOT_LEN]);
    let mut slot_b_arr = [0u8; SUPERBLOCK_SLOT_LEN];
    slot_b_arr.copy_from_slice(&header[SUPERBLOCK_SLOT_LEN..SUPERBLOCK_TOTAL_LEN]);

    let slot_b_zeroed = slot_b_arr.iter().all(|&b| b == 0);
    (
        SuperblockSlot::from_bytes(&slot_a_arr),
        SuperblockSlot::from_bytes(&slot_b_arr),
        slot_b_zeroed,
    )
}

fn aabb_encloses(outer: &Aabb3, inner: &Aabb3) -> bool {
    outer.min[0] <= inner.min[0]
        && outer.min[1] <= inner.min[1]
        && outer.min[2] <= inner.min[2]
        && outer.max[0] >= inner.max[0]
        && outer.max[1] >= inner.max[1]
        && outer.max[2] >= inner.max[2]
}

fn format_integrity_issue(issue: &IntegrityIssue) -> String {
    match issue {
        IntegrityIssue::LayerMissingLinetype {
            layer_id,
            linetype_id,
        } => format!(
            "Layer({}) references missing Linetype({})",
            layer_id.0, linetype_id.0
        ),
        IntegrityIssue::CoreEntityMissingLayer {
            entity_id,
            layer_id,
        } => format!(
            "Entity({}) references missing Layer({})",
            entity_id.0, layer_id.0
        ),
        IntegrityIssue::CoreEntityMissingLinetype {
            entity_id,
            linetype_id,
        } => format!(
            "Entity({}) references missing Linetype({})",
            entity_id.0, linetype_id.0
        ),
        IntegrityIssue::CoreEntityMissingTextStyle {
            entity_id,
            style_id,
        } => format!(
            "Entity({}) references missing TextStyle({})",
            entity_id.0, style_id.0
        ),
        IntegrityIssue::CoreEntityMissingBlock {
            entity_id,
            block_id,
        } => format!(
            "Entity({}) references missing BlockDefinition({})",
            entity_id.0, block_id.0
        ),
        IntegrityIssue::UndeclaredRequiredExtension { extension_id } => format!(
            "extensions_required references undeclared extension_id {extension_id}"
        ),
        IntegrityIssue::CustomEntityUndeclaredExtension {
            entity_id,
            extension_id,
        } => format!(
            "CustomEntity({}) references undeclared extension_id {extension_id}",
            entity_id.0
        ),
        IntegrityIssue::CustomEntityMissingLayer {
            entity_id,
            layer_id,
        } => format!(
            "CustomEntity({}) references missing Layer({})",
            entity_id.0, layer_id.0
        ),
        IntegrityIssue::CustomEntityDanglingHardRef {
            entity_id,
            typed_ref,
        } => format!(
            "CustomEntity({}) has dangling Hard ref ({:?}, {})",
            entity_id.0, typed_ref.kind, typed_ref.target_id
        ),
        IntegrityIssue::ExtensionRecordUndeclaredExtension {
            record_id,
            extension_id,
        } => format!(
            "ExtensionRecord({record_id}) references undeclared extension_id {extension_id}"
        ),
        IntegrityIssue::ExtensionRecordDanglingBinding {
            record_id,
            target_id,
        } => format!(
            "ExtensionRecord({record_id}) has dangling binding to deleted Entity({})",
            target_id.0
        ),
        IntegrityIssue::ExtensionRecordMalformedMultiBinding { record_id } => format!(
            "ExtensionRecord({record_id}) has malformed MultiEntityAttached target/fingerprint lengths"
        ),
        IntegrityIssue::ExtensionRecordDanglingHardRef {
            record_id,
            typed_ref,
        } => format!(
            "ExtensionRecord({record_id}) has dangling Hard ref ({:?}, {})",
            typed_ref.kind, typed_ref.target_id
        ),
        IntegrityIssue::CoreEntityMissingDimStyle {
            entity_id,
            dim_style_id,
        } => format!(
            "Entity({}) references missing DimStyle({})",
            entity_id.0, dim_style_id.0
        ),
        IntegrityIssue::CoreEntityMissingMLeaderStyle {
            entity_id,
            style_id,
        } => format!(
            "Entity({}) references missing MLeaderStyle({})",
            entity_id.0, style_id.0
        ),
        IntegrityIssue::CoreEntityMissingTableStyle {
            entity_id,
            style_id,
        } => format!(
            "Entity({}) references missing TableStyle({})",
            entity_id.0, style_id.0
        ),
        IntegrityIssue::CoreEntityMissingEntityRef {
            entity_id,
            target_id,
        } => format!(
            "Entity({}) references missing Entity({})",
            entity_id.0, target_id.0
        ),
        IntegrityIssue::ExtendedStyleMissingCoreRef {
            style_kind,
            style_id,
            typed_ref,
        } => format!(
            "{style_kind}({style_id}) references missing ({:?}, {})",
            typed_ref.kind, typed_ref.target_id
        ),
    }
}

/// Health status of a single 4 KiB superblock slot inspected by [`doctor_container`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotHealth {
    /// Slot checksum and invariants passed.
    Valid {
        /// Monotonic commit generation.
        generation: u64,
        /// Format version stored in this slot.
        version: FormatVersion,
        /// Superblock flags stored in this slot.
        flags: SuperblockFlags,
    },
    /// Slot is completely zeroed (expected for Slot B in canonical compact snapshots).
    Empty,
    /// Slot contains non-zero bytes that failed checksum or structural validation.
    Corrupt(String),
}

/// Actionable container health diagnostics returned by [`doctor_container`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    /// `true` iff the container passes verification with no fatal integrity errors.
    pub healthy: bool,
    /// Health status of Superblock Slot A (`0x0000..0x1000`).
    pub slot_a: SlotHealth,
    /// Health status of Superblock Slot B (`0x1000..0x2000`).
    pub slot_b: SlotHealth,
    /// Active superblock slot selected by O(1) recovery.
    pub active_slot: Option<ActiveSlot>,
    /// Total file byte length.
    pub file_len: u64,
    /// Number of `CHUNK_FLAG_DISPOSABLE` cache chunks present.
    pub disposable_chunk_count: usize,
    /// Total compressed byte size of disposable cache chunks.
    pub disposable_bytes: u64,
    /// Estimated dead / unreferenced bytes outside live chunks, alignment padding, and TOC.
    pub dead_bytes: u64,
    /// Extension record IDs flagged with stale bindings.
    pub stale_binding_records: Vec<u64>,
    /// Full conformance verification report.
    pub verify: VerifyReport,
    /// Concrete remediation recommendations for the operator.
    pub recommendations: Vec<String>,
}

impl DoctorReport {
    /// Formats this [`DoctorReport`] as deterministic human-readable text.
    #[must_use]
    pub fn format_text(&self) -> String {
        let mut out = String::new();
        let status = if self.healthy { "HEALTHY" } else { "UNHEALTHY" };
        let _ = writeln!(out, "doctor_status: {status}");
        let _ = writeln!(out, "file_len: {} bytes", self.file_len);
        let _ = writeln!(out, "slot_a: {}", format_slot_health(&self.slot_a));
        let _ = writeln!(out, "slot_b: {}", format_slot_health(&self.slot_b));
        if let Some(slot) = self.active_slot {
            let _ = writeln!(out, "active_slot: {slot}");
        }
        let _ = writeln!(
            out,
            "disposable_caches: {} chunks ({} bytes)",
            self.disposable_chunk_count, self.disposable_bytes
        );
        let _ = writeln!(out, "dead_bytes: {}", self.dead_bytes);
        let _ = writeln!(out, "stale_bindings: {}", self.stale_binding_records.len());
        let _ = writeln!(out, "verify_ok: {}", self.verify.ok);
        for issue in &self.verify.issues {
            let sev = match issue.severity {
                IssueSeverity::Error => "ERROR",
                IssueSeverity::Warning => "WARN",
            };
            let _ = writeln!(out, "  [{sev}] {}: {}", issue.code, issue.message);
        }
        if !self.recommendations.is_empty() {
            let _ = writeln!(out, "recommendations:");
            for rec in &self.recommendations {
                let _ = writeln!(out, "  - {rec}");
            }
        }
        out
    }
}

fn format_slot_health(health: &SlotHealth) -> String {
    match health {
        SlotHealth::Valid {
            generation,
            version,
            flags,
        } => format!(
            "Valid(version={version}, generation={generation}, flags=0x{:08x})",
            flags.bits()
        ),
        SlotHealth::Empty => "Empty(zeroed)".to_string(),
        SlotHealth::Corrupt(reason) => format!("Corrupt({reason})"),
    }
}

/// Runs comprehensive health diagnostics on a `.cadf` container, inspecting Slot A vs Slot B,
/// disposable cache overhead, dead/unreferenced space, stale bindings, and full verification.
#[must_use]
pub fn doctor_container<S: ChunkSource>(source: &S, limits: Limits) -> DoctorReport {
    let file_len = source.len().unwrap_or(0);
    let mut slot_a = SlotHealth::Corrupt("header unreadable".to_string());
    let mut slot_b = SlotHealth::Corrupt("header unreadable".to_string());
    let mut disposable_chunk_count = 0usize;
    let mut disposable_bytes = 0u64;
    let mut dead_bytes = 0u64;

    if file_len >= SUPERBLOCK_TOTAL_LEN as u64 {
        let mut header_buf = [0u8; SUPERBLOCK_TOTAL_LEN];
        if source.read_range(0, &mut header_buf).is_ok() {
            let a_zero = header_buf[0..SUPERBLOCK_SLOT_LEN].iter().all(|&b| b == 0);
            let b_zero = header_buf[SUPERBLOCK_SLOT_LEN..SUPERBLOCK_TOTAL_LEN]
                .iter()
                .all(|&b| b == 0);

            let (a_res, b_res, _) = inspect_superblock_slots(&header_buf);
            slot_a = if a_zero {
                SlotHealth::Empty
            } else {
                match a_res {
                    Ok(s) => SlotHealth::Valid {
                        generation: s.generation,
                        version: s.version,
                        flags: s.flags,
                    },
                    Err(e) => SlotHealth::Corrupt(e.to_string()),
                }
            };
            slot_b = if b_zero {
                SlotHealth::Empty
            } else {
                match b_res {
                    Ok(s) => SlotHealth::Valid {
                        generation: s.generation,
                        version: s.version,
                        flags: s.flags,
                    },
                    Err(e) => SlotHealth::Corrupt(e.to_string()),
                }
            };

            if let Ok(sb) = select_active_superblock(&header_buf) {
                if let (Ok(toc_end), Ok(toc_len_usize)) = (
                    checked_add_u64(sb.toc_offset, sb.toc_len),
                    try_u64_to_usize(sb.toc_len),
                ) {
                    if toc_end <= file_len && sb.toc_len <= limits.max_chunk_compressed_len {
                        if let Ok(mut toc_buf) = try_alloc_zeroed_bytes(toc_len_usize) {
                            if source.read_range(sb.toc_offset, &mut toc_buf).is_ok()
                                && verify_xxh3_64(&toc_buf, sb.toc_checksum).is_ok()
                            {
                                let mut budget = WorkBudget::new(limits.max_work_units);
                                if let Ok(toc) = Toc::decode(
                                    &toc_buf,
                                    file_len,
                                    sb.toc_offset,
                                    &limits,
                                    &mut budget,
                                ) {
                                    for c in &toc.chunks {
                                        if c.flags.is_disposable() {
                                            disposable_chunk_count += 1;
                                            disposable_bytes =
                                                disposable_bytes.saturating_add(c.compressed_len);
                                        }
                                    }
                                    let has_valid_commit_footer = has_valid_append_commit_footer(
                                        source, file_len, &sb, toc_end,
                                    );
                                    if let Ok(computed) = compute_dead_bytes(
                                        file_len,
                                        &toc.chunks,
                                        sb.toc_offset,
                                        sb.toc_len,
                                        has_valid_commit_footer,
                                    ) {
                                        dead_bytes = computed;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let verify = verify_container(source, limits);
    let stale_binding_records: Vec<u64> = verify
        .issues
        .iter()
        .filter(|i| i.code == "stale_extension_binding")
        .filter_map(|i| {
            i.message
                .strip_prefix("extension record ")
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|num| num.parse::<u64>().ok())
        })
        .collect();

    let mut recommendations = Vec::new();
    if matches!(slot_a, SlotHealth::Corrupt(_)) || matches!(slot_b, SlotHealth::Corrupt(_)) {
        if verify.ok {
            recommendations.push(
                "One superblock slot is corrupt while the active slot is valid; re-save as a canonical compact snapshot to clear the corrupt slot.".to_string(),
            );
        } else {
            recommendations.push(
                "Superblock corruption detected; restore from sibling `.bak` backup if available."
                    .to_string(),
            );
        }
    }
    let payload_len = file_len.saturating_sub(SUPERBLOCK_TOTAL_LEN as u64);
    if dead_bytes > 0 {
        if payload_len > 0 && dead_bytes.saturating_mul(100) > payload_len.saturating_mul(25) {
            let pct = dead_bytes.saturating_mul(100) / payload_len;
            recommendations.push(format!(
                "Compaction recommended: dead bytes ({dead_bytes} bytes, {pct}% of payload) exceed 25% threshold; compact container via canonical snapshot re-save."
            ));
        } else {
            recommendations.push(format!(
                "Compact container via canonical snapshot re-save to reclaim {dead_bytes} unreferenced bytes."
            ));
        }
    }
    if !stale_binding_records.is_empty() {
        recommendations.push(format!(
            "Reopen in owning extension editor to reconcile {} stale extension binding(s).",
            stale_binding_records.len()
        ));
    }
    if disposable_bytes > 0 {
        recommendations.push(format!(
            "Optional: save with max_disposable_bytes=Some(0) to strip {disposable_bytes} bytes of disposable cache chunks."
        ));
    }
    if !verify.ok {
        recommendations.push(
            "Container failed conformance verification; inspect ERROR diagnostics above before editing."
                .to_string(),
        );
    }

    DoctorReport {
        healthy: verify.ok,
        slot_a,
        slot_b,
        active_slot: verify.active_slot,
        file_len,
        disposable_chunk_count,
        disposable_bytes,
        dead_bytes,
        stale_binding_records,
        verify,
        recommendations,
    }
}

fn has_valid_append_commit_footer<S: ChunkSource>(
    source: &S,
    file_len: u64,
    sb: &SuperblockSlot,
    toc_end: u64,
) -> bool {
    if !sb.flags.contains(SuperblockFlags::APPEND_LOG) {
        return false;
    }
    let Ok(footer_end) = checked_add_u64(toc_end, COMMIT_FOOTER_LEN as u64) else {
        return false;
    };
    if footer_end > file_len {
        return false;
    }
    let mut footer_buf = [0u8; COMMIT_FOOTER_LEN];
    if source.read_range(toc_end, &mut footer_buf).is_err() {
        return false;
    }
    let Ok(footer) = CommitFooter::from_bytes(&footer_buf) else {
        return false;
    };
    footer.generation == sb.generation
        && footer.prev_toc_offset == sb.prev_toc_offset
        && footer.toc_offset == sb.toc_offset
        && footer.toc_len == sb.toc_len
}

pub(crate) fn compute_dead_bytes(
    file_len: u64,
    chunks: &[ChunkEntry],
    toc_offset: u64,
    toc_len: u64,
    has_valid_commit_footer: bool,
) -> Result<u64> {
    let mut ranges = try_vec_with_capacity::<(u64, u64)>(chunks.len())?;
    for c in chunks {
        ranges.push((c.offset, c.offset.saturating_add(c.compressed_len)));
    }
    ranges.sort_unstable_by_key(|&(start, _)| start);

    let mut dead_bytes = 0u64;
    let mut cursor = SUPERBLOCK_TOTAL_LEN as u64;
    for (start, end) in ranges {
        // Allow up to 7 bytes of 8-byte alignment padding before each chunk.
        let aligned = (cursor.saturating_add(7)) & !7u64;
        if start > aligned {
            dead_bytes = dead_bytes.saturating_add(start - aligned);
        }
        cursor = end;
    }
    let aligned_toc = (cursor.saturating_add(7)) & !7u64;
    if toc_offset > aligned_toc {
        dead_bytes = dead_bytes.saturating_add(toc_offset - aligned_toc);
    }
    let toc_end = toc_offset.saturating_add(toc_len);
    let live_end = if has_valid_commit_footer {
        toc_end.saturating_add(COMMIT_FOOTER_LEN as u64)
    } else {
        toc_end
    };
    if file_len > live_end {
        dead_bytes = dead_bytes.saturating_add(file_len - live_end);
    }
    Ok(dead_bytes)
}

/// Opens a container for inspection/diffing without rejecting unknown `extensions_required`.
pub(crate) fn open_document_for_inspection<S: ChunkSource>(
    source: &S,
    limits: Limits,
) -> Result<(SuperblockSlot, ActiveSlot, Toc, Document)> {
    let mut work_budget = WorkBudget::new(limits.max_work_units);
    let file_len = source.len()?;
    if file_len > limits.max_file_size {
        return Err(Error::BudgetExceeded {
            resource: "file_size",
            limit: limits.max_file_size,
            requested: file_len,
        });
    }
    if file_len < SUPERBLOCK_TOTAL_LEN as u64 {
        return Err(Error::UnexpectedEof {
            expected: SUPERBLOCK_TOTAL_LEN as u64,
            actual: file_len,
        });
    }
    work_budget.pay(SUPERBLOCK_TOTAL_LEN as u64)?;
    let mut header_buf = [0u8; SUPERBLOCK_TOTAL_LEN];
    source.read_range(0, &mut header_buf)?;

    let (slot_a_res, slot_b_res, _) = inspect_superblock_slots(&header_buf);
    let (active_slot, superblock) = match (slot_a_res, slot_b_res) {
        (Ok(a), Ok(b)) => {
            if b.generation > a.generation {
                (ActiveSlot::SlotB, b)
            } else {
                (ActiveSlot::SlotA, a)
            }
        }
        (Ok(a), Err(_)) => (ActiveSlot::SlotA, a),
        (Err(_), Ok(b)) => (ActiveSlot::SlotB, b),
        (Err(Error::UnsupportedVersion(v)), Err(_))
        | (Err(_), Err(Error::UnsupportedVersion(v))) => return Err(Error::UnsupportedVersion(v)),
        (Err(_), Err(_)) => {
            return Err(Error::CorruptSuperblock(
                "both superblock slots failed validation",
            ));
        }
    };

    if superblock.toc_len > limits.max_chunk_compressed_len {
        return Err(Error::BudgetExceeded {
            resource: "toc_len",
            limit: limits.max_chunk_compressed_len,
            requested: superblock.toc_len,
        });
    }
    let toc_end = checked_add_u64(superblock.toc_offset, superblock.toc_len)?;
    if toc_end > file_len {
        return Err(Error::UnexpectedEof {
            expected: toc_end,
            actual: file_len,
        });
    }
    work_budget.pay(superblock.toc_len)?;
    let toc_len_usize = try_u64_to_usize(superblock.toc_len)?;
    let mut toc_buf = try_alloc_zeroed_bytes(toc_len_usize)?;
    source.read_range(superblock.toc_offset, &mut toc_buf)?;
    verify_xxh3_64(&toc_buf, superblock.toc_checksum)?;

    let toc = Toc::decode(
        &toc_buf,
        file_len,
        superblock.toc_offset,
        &limits,
        &mut work_budget,
    )?;

    let mut doc = Document::new();
    let mut hydrated_bytes: u64 = 0;

    for entry in &toc.chunks {
        let len_usize = try_u64_to_usize(entry.compressed_len)?;
        let next_hydrated = checked_add_u64(
            hydrated_bytes,
            entry.compressed_len.max(entry.uncompressed_len),
        )?;
        if next_hydrated > limits.max_hydrated_bytes {
            return Err(Error::BudgetExceeded {
                resource: "hydrated_bytes",
                limit: limits.max_hydrated_bytes,
                requested: next_hydrated,
            });
        }
        hydrated_bytes = next_hydrated;

        let mut raw = try_alloc_zeroed_bytes(len_usize)?;
        source.read_range(entry.offset, &mut raw)?;
        verify_xxh3_64(&raw, entry.checksum)?;
        let payload = decode_chunk_payload(
            entry.codec_id,
            &raw,
            entry.uncompressed_len,
            &limits,
            &mut work_budget,
        )?;

        match entry.kind {
            ChunkKind::Strings => {
                doc.strings = StringPool::decode(&payload, &limits, &mut work_budget)?;
            }
            ChunkKind::Metadata => {
                doc.metadata = Metadata::decode(&payload, &limits, &mut work_budget)?;
            }
            ChunkKind::Tables => {
                doc.tables = CoreTables::decode(&payload, &limits, &mut work_budget)?;
            }
            ChunkKind::ExtendedTables => {
                doc.extended_tables = ExtendedTables::decode(&payload, &limits, &mut work_budget)?;
            }
            ChunkKind::Extension => {
                doc.extensions = decode_extensions_chunk(&payload, &limits, &mut work_budget)?;
            }
            ChunkKind::SpatialTile => {
                let tile = SpatialTile::decode(&payload, &limits, &mut work_budget)?;
                doc.spaces
                    .entry(tile.header.space_id)
                    .or_default()
                    .extend(tile.entities);
            }
            ChunkKind::SpatialIndex => {
                let _rtree = PackedRTree::decode(&payload, &limits, &mut work_budget)?;
            }
            ChunkKind::Blob => {
                let (blob_id, raw_blob) = decode_tagged_payload(
                    entry.chunk_id,
                    BLOB_CHUNK_PREFIX,
                    &BLOB_MAGIC,
                    &payload,
                )?;
                doc.blobs.insert(blob_id, raw_blob);
            }
            ChunkKind::DisposableCache => {
                let (cache_id, raw_cache) = decode_tagged_payload(
                    entry.chunk_id,
                    DISPOSABLE_CHUNK_PREFIX,
                    &DISPOSABLE_MAGIC,
                    &payload,
                )?;
                doc.disposable_caches.insert(cache_id, raw_cache);
            }
            ChunkKind::Toc | ChunkKind::Unknown(_) => {}
        }
    }

    for entities in doc.spaces.values_mut() {
        entities.sort_unstable_by_key(|e| (e.common.draw_order, e.common.entity_id));
    }

    Ok((superblock, active_slot, toc, doc))
}

/// Produces a deterministic, panic-free, `git textconv`-friendly human-readable summary
/// of a `.cadf` container.
///
/// Volatile `CHUNK_FLAG_DISPOSABLE` payload bytes are omitted; opaque extension and blob
/// payloads are summarized by byte length and `xxHash3-64` digest.
pub fn inspect_container<S: ChunkSource>(source: &S, limits: Limits) -> Result<String> {
    let (sb, active_slot, toc, doc) = open_document_for_inspection(source, limits)?;
    let mut out = String::new();

    let _ = writeln!(out, "CADF {}", sb.version);
    let _ = writeln!(
        out,
        "header: slot={active_slot} generation={} flags=0x{:08x}",
        sb.generation,
        sb.flags.bits()
    );

    // Metadata
    let _ = writeln!(
        out,
        "metadata: units={:?} linear_prec={} angular_prec={} ltscale={} text_height={}",
        doc.metadata.units,
        doc.metadata.linear_precision,
        doc.metadata.angular_precision,
        doc.metadata.default_ltscale,
        doc.metadata.default_text_height
    );
    for (&k, &v) in &doc.metadata.properties {
        let ks = doc.strings.get(k).unwrap_or("<missing>");
        let vs = doc.strings.get(v).unwrap_or("<missing>");
        let _ = writeln!(out, "  prop: {ks:?} = {vs:?}");
    }

    // Tables
    let _ = writeln!(
        out,
        "tables: strings={} layers={} linetypes={} text_styles={} blocks={} layouts={}",
        doc.strings.len(),
        doc.tables.layers.len(),
        doc.tables.linetypes.len(),
        doc.tables.text_styles.len(),
        doc.tables.blocks.len(),
        doc.tables.layouts.len()
    );
    if !doc.extended_tables.is_empty() {
        let _ = writeln!(
            out,
            "extended_tables: dim_styles={} mleader_styles={} table_styles={}",
            doc.extended_tables.dim_styles.len(),
            doc.extended_tables.mleader_styles.len(),
            doc.extended_tables.table_styles.len()
        );
    }
    let mut layers: Vec<&Layer> = doc.tables.layers.iter().collect();
    layers.sort_unstable_by_key(|l| l.id);
    for layer in layers {
        let name = doc.strings.get(layer.name).unwrap_or("<missing>");
        let _ = writeln!(
            out,
            "  layer {}: name={name:?} color={:?} linetype={} flags=0x{:04x}",
            layer.id.0,
            layer.color,
            layer.linetype_id.0,
            layer.flags.bits()
        );
    }

    // Spaces & Entities
    let total_entities: usize = doc.spaces.values().map(Vec::len).sum();
    let _ = writeln!(
        out,
        "spaces: {} (total_entities={total_entities})",
        doc.spaces.len()
    );
    for (&space_id, entities) in &doc.spaces {
        let mut by_kind: BTreeMap<u8, (EntityKind, usize)> = BTreeMap::new();
        for e in entities {
            let kind = e.geometry.kind();
            let entry = by_kind.entry(kind.to_u8()).or_insert((kind, 0));
            entry.1 += 1;
        }
        let _ = write!(out, "  space {}: count={}", space_id.0, entities.len());
        for (_, (kind, count)) in by_kind {
            let _ = write!(out, " {kind:?}={count}");
        }
        let _ = writeln!(out);
    }

    // Extensions
    let mut ext_used = toc.extensions_used.clone();
    ext_used.sort_by_key(|e| e.id);
    let mut ext_req = toc.extensions_required.clone();
    ext_req.sort_unstable();
    let _ = writeln!(
        out,
        "extensions: used={} required={:?} custom_entities={} records={}",
        ext_used.len(),
        ext_req,
        doc.extensions.custom_entities.len(),
        doc.extensions.records.len()
    );
    for ext in &ext_used {
        let req_tag = if ext_req.binary_search(&ext.id).is_ok() {
            "required"
        } else {
            "optional"
        };
        let _ = writeln!(
            out,
            "  ext {}: {:?} v{}.{} ({req_tag})",
            ext.id, ext.name, ext.version_major, ext.version_minor
        );
    }
    let mut custom_entities: Vec<&CustomEntityEnvelope> =
        doc.extensions.custom_entities.iter().collect();
    custom_entities.sort_unstable_by_key(|c| c.entity_id);
    for env in custom_entities {
        let _ = writeln!(
            out,
            "  custom_entity {}: ext={} space={} layer={} flags=0x{:04x} payload_bytes={} payload_xxh3=0x{:016x}",
            env.entity_id.0,
            env.extension_id,
            env.space_id.0,
            env.layer_id.0,
            env.flags,
            env.payload_bytes.len(),
            xxh3_64(&env.payload_bytes)
        );
    }
    let mut records: Vec<&ExtensionRecord> = doc.extensions.records.iter().collect();
    records.sort_unstable_by_key(|r| r.record_id);
    for rec in records {
        let binding_tag = match &rec.binding {
            BindingKind::DocumentScoped => "DocumentScoped",
            BindingKind::EntityAttached { .. } => "EntityAttached",
            BindingKind::MultiEntityAttached { .. } => "MultiEntityAttached",
        };
        let _ = writeln!(
            out,
            "  ext_record {}: ext={} binding={binding_tag} flags=0x{:04x} payload_bytes={} payload_xxh3=0x{:016x}",
            rec.record_id,
            rec.extension_id,
            rec.flags,
            rec.payload_bytes.len(),
            xxh3_64(&rec.payload_bytes)
        );
    }

    // Blobs
    if !doc.blobs.is_empty() {
        let _ = writeln!(out, "blobs: {}", doc.blobs.len());
        for (&blob_id, data) in &doc.blobs {
            let _ = writeln!(
                out,
                "  blob {}: len={} xxh3=0x{:016x}",
                blob_id,
                data.len(),
                xxh3_64(data)
            );
        }
    }

    // Chunk table (disposable payloads omitted from canonical summary)
    let mut chunks: Vec<&ChunkEntry> = toc.chunks.iter().collect();
    chunks.sort_unstable_by_key(|c| c.chunk_id);
    let _ = writeln!(out, "chunks: {}", chunks.len());
    for c in chunks {
        if c.flags.is_disposable() {
            let _ = writeln!(
                out,
                "  chunk 0x{:x}: kind={:?} codec={:?} flags=DISPOSABLE (volatile payload omitted)",
                c.chunk_id, c.kind, c.codec_id
            );
        } else {
            let _ = writeln!(
                out,
                "  chunk 0x{:x}: kind={:?} codec={:?} uncomp={} comp={} xxh3=0x{:016x}",
                c.chunk_id, c.kind, c.codec_id, c.uncompressed_len, c.compressed_len, c.checksum
            );
        }
    }

    Ok(out)
}

/// Deterministic structural diff report returned by [`diff_containers`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffReport {
    /// `true` iff both containers are semantically identical (ignoring disposable cache chunks).
    pub identical: bool,
    /// Deterministic sorted list of human-readable diff lines (`+`, `-`, `~`).
    pub lines: Vec<String>,
}

impl DiffReport {
    /// Formats this [`DiffReport`] as newline-delimited text.
    #[must_use]
    pub fn format_text(&self) -> String {
        if self.identical {
            "identical (ignoring disposable cache chunks)\n".to_string()
        } else {
            let mut out = String::new();
            for line in &self.lines {
                let _ = writeln!(out, "{line}");
            }
            out
        }
    }
}

/// Computes a deterministic, panic-free structural diff between two `.cadf` containers,
/// comparing metadata, tables, spaces/entities, custom entities, extensions, and blobs while
/// ignoring volatile `CHUNK_FLAG_DISPOSABLE` cache chunks.
pub fn diff_containers<S1: ChunkSource, S2: ChunkSource>(
    source_a: &S1,
    source_b: &S2,
    limits: Limits,
) -> Result<DiffReport> {
    let (_, _, _, doc_a) = open_document_for_inspection(source_a, limits)?;
    let (_, _, _, doc_b) = open_document_for_inspection(source_b, limits)?;

    let mut lines = Vec::new();

    // 1. Metadata diff
    if doc_a.metadata.units != doc_b.metadata.units {
        lines.push(format!(
            "~ metadata.units: {:?} -> {:?}",
            doc_a.metadata.units, doc_b.metadata.units
        ));
    }
    if doc_a.metadata.linear_precision != doc_b.metadata.linear_precision {
        lines.push(format!(
            "~ metadata.linear_precision: {} -> {}",
            doc_a.metadata.linear_precision, doc_b.metadata.linear_precision
        ));
    }
    if doc_a.metadata.angular_precision != doc_b.metadata.angular_precision {
        lines.push(format!(
            "~ metadata.angular_precision: {} -> {}",
            doc_a.metadata.angular_precision, doc_b.metadata.angular_precision
        ));
    }
    if doc_a.metadata.default_ltscale.to_bits() != doc_b.metadata.default_ltscale.to_bits() {
        lines.push(format!(
            "~ metadata.default_ltscale: {} -> {}",
            doc_a.metadata.default_ltscale, doc_b.metadata.default_ltscale
        ));
    }
    if doc_a.metadata.default_text_height.to_bits() != doc_b.metadata.default_text_height.to_bits()
    {
        lines.push(format!(
            "~ metadata.default_text_height: {} -> {}",
            doc_a.metadata.default_text_height, doc_b.metadata.default_text_height
        ));
    }

    let props_a: BTreeMap<String, String> = doc_a
        .metadata
        .properties
        .iter()
        .map(|(&k, &v)| {
            (
                doc_a.strings.get(k).unwrap_or("<missing>").to_string(),
                doc_a.strings.get(v).unwrap_or("<missing>").to_string(),
            )
        })
        .collect();
    let props_b: BTreeMap<String, String> = doc_b
        .metadata
        .properties
        .iter()
        .map(|(&k, &v)| {
            (
                doc_b.strings.get(k).unwrap_or("<missing>").to_string(),
                doc_b.strings.get(v).unwrap_or("<missing>").to_string(),
            )
        })
        .collect();
    diff_btree_maps(
        &props_a,
        &props_b,
        &mut lines,
        |k, _| format!("- metadata.prop {k:?}"),
        |k, _| format!("+ metadata.prop {k:?}"),
        |k, a, b| format!("~ metadata.prop {k:?}: {a:?} -> {b:?}"),
    );

    // 2. CoreTables diff
    let layers_a: BTreeMap<LayerId, &Layer> =
        doc_a.tables.layers.iter().map(|l| (l.id, l)).collect();
    let layers_b: BTreeMap<LayerId, &Layer> =
        doc_b.tables.layers.iter().map(|l| (l.id, l)).collect();
    if doc_a.extended_tables != doc_b.extended_tables {
        if doc_a.extended_tables.dim_styles != doc_b.extended_tables.dim_styles {
            lines.push(format!(
                "~ extended_tables.dim_styles: {} -> {}",
                doc_a.extended_tables.dim_styles.len(),
                doc_b.extended_tables.dim_styles.len()
            ));
        }
        if doc_a.extended_tables.mleader_styles != doc_b.extended_tables.mleader_styles {
            lines.push(format!(
                "~ extended_tables.mleader_styles: {} -> {}",
                doc_a.extended_tables.mleader_styles.len(),
                doc_b.extended_tables.mleader_styles.len()
            ));
        }
        if doc_a.extended_tables.table_styles != doc_b.extended_tables.table_styles {
            lines.push(format!(
                "~ extended_tables.table_styles: {} -> {}",
                doc_a.extended_tables.table_styles.len(),
                doc_b.extended_tables.table_styles.len()
            ));
        }
    }
    diff_btree_maps_with_eq(
        &layers_a,
        &layers_b,
        |a, b| {
            a.color == b.color
                && a.linetype_id == b.linetype_id
                && a.lineweight == b.lineweight
                && a.flags == b.flags
                && doc_a.strings.get(a.name) == doc_b.strings.get(b.name)
        },
        &mut lines,
        |id, _| format!("- table.layer {}", id.0),
        |id, _| format!("+ table.layer {}", id.0),
        |id, _, _| format!("~ table.layer {}", id.0),
    );

    let lts_a: BTreeMap<LinetypeId, &Linetype> =
        doc_a.tables.linetypes.iter().map(|l| (l.id, l)).collect();
    let lts_b: BTreeMap<LinetypeId, &Linetype> =
        doc_b.tables.linetypes.iter().map(|l| (l.id, l)).collect();
    diff_btree_maps_with_eq(
        &lts_a,
        &lts_b,
        |a, b| {
            a.dashes == b.dashes
                && doc_a.strings.get(a.name) == doc_b.strings.get(b.name)
                && doc_a.strings.get(a.description) == doc_b.strings.get(b.description)
        },
        &mut lines,
        |id, _| format!("- table.linetype {}", id.0),
        |id, _| format!("+ table.linetype {}", id.0),
        |id, _, _| format!("~ table.linetype {}", id.0),
    );

    let ts_a: BTreeMap<TextStyleId, &TextStyle> =
        doc_a.tables.text_styles.iter().map(|t| (t.id, t)).collect();
    let ts_b: BTreeMap<TextStyleId, &TextStyle> =
        doc_b.tables.text_styles.iter().map(|t| (t.id, t)).collect();
    diff_btree_maps_with_eq(
        &ts_a,
        &ts_b,
        |a, b| {
            a.fixed_height.to_bits() == b.fixed_height.to_bits()
                && a.width_factor.to_bits() == b.width_factor.to_bits()
                && a.oblique_angle.to_bits() == b.oblique_angle.to_bits()
                && doc_a.strings.get(a.name) == doc_b.strings.get(b.name)
                && doc_a.strings.get(a.font) == doc_b.strings.get(b.font)
        },
        &mut lines,
        |id, _| format!("- table.text_style {}", id.0),
        |id, _| format!("+ table.text_style {}", id.0),
        |id, _, _| format!("~ table.text_style {}", id.0),
    );

    let blks_a: BTreeMap<BlockId, &BlockDefinition> =
        doc_a.tables.blocks.iter().map(|b| (b.id, b)).collect();
    let blks_b: BTreeMap<BlockId, &BlockDefinition> =
        doc_b.tables.blocks.iter().map(|b| (b.id, b)).collect();
    diff_btree_maps_with_eq(
        &blks_a,
        &blks_b,
        |a, b| {
            a.base_point == b.base_point
                && a.local_aabb == b.local_aabb
                && a.space_id == b.space_id
                && doc_a.strings.get(a.name) == doc_b.strings.get(b.name)
        },
        &mut lines,
        |id, _| format!("- table.block {}", id.0),
        |id, _| format!("+ table.block {}", id.0),
        |id, _, _| format!("~ table.block {}", id.0),
    );

    let layouts_a: BTreeMap<SpaceId, &Layout> = doc_a
        .tables
        .layouts
        .iter()
        .map(|l| (l.space_id, l))
        .collect();
    let layouts_b: BTreeMap<SpaceId, &Layout> = doc_b
        .tables
        .layouts
        .iter()
        .map(|l| (l.space_id, l))
        .collect();
    diff_btree_maps_with_eq(
        &layouts_a,
        &layouts_b,
        |a, b| {
            a.kind == b.kind
                && a.extents == b.extents
                && a.active == b.active
                && doc_a.strings.get(a.name) == doc_b.strings.get(b.name)
        },
        &mut lines,
        |id, _| format!("- table.layout space={}", id.0),
        |id, _| format!("+ table.layout space={}", id.0),
        |id, _, _| format!("~ table.layout space={}", id.0),
    );

    // 3. Spaces & Core Entities diff
    let mut ents_a: BTreeMap<(SpaceId, EntityId), &Entity> = BTreeMap::new();
    for (&sp, list) in &doc_a.spaces {
        for e in list {
            ents_a.insert((sp, e.common.entity_id), e);
        }
    }
    let mut ents_b: BTreeMap<(SpaceId, EntityId), &Entity> = BTreeMap::new();
    for (&sp, list) in &doc_b.spaces {
        for e in list {
            ents_b.insert((sp, e.common.entity_id), e);
        }
    }
    diff_btree_maps_with_eq(
        &ents_a,
        &ents_b,
        |a, b| entities_semantically_equal(a, &doc_a.strings, b, &doc_b.strings),
        &mut lines,
        |(sp, eid), e| {
            format!(
                "- entity space={} id={} kind={:?}",
                sp.0,
                eid.0,
                e.geometry.kind()
            )
        },
        |(sp, eid), e| {
            format!(
                "+ entity space={} id={} kind={:?}",
                sp.0,
                eid.0,
                e.geometry.kind()
            )
        },
        |(sp, eid), a, b| {
            format!(
                "~ entity space={} id={} ({:?} -> {:?})",
                sp.0,
                eid.0,
                a.geometry.kind(),
                b.geometry.kind()
            )
        },
    );

    // 4. CustomEntityEnvelopes diff
    let custom_a: BTreeMap<EntityId, &CustomEntityEnvelope> = doc_a
        .extensions
        .custom_entities
        .iter()
        .map(|c| (c.entity_id, c))
        .collect();
    let custom_b: BTreeMap<EntityId, &CustomEntityEnvelope> = doc_b
        .extensions
        .custom_entities
        .iter()
        .map(|c| (c.entity_id, c))
        .collect();
    diff_btree_maps(
        &custom_a,
        &custom_b,
        &mut lines,
        |eid, c| format!("- custom_entity id={} ext={}", eid.0, c.extension_id),
        |eid, c| format!("+ custom_entity id={} ext={}", eid.0, c.extension_id),
        |eid, a, b| {
            format!(
                "~ custom_entity id={} ext={} flags=0x{:04x}->0x{:04x}",
                eid.0, b.extension_id, a.flags, b.flags
            )
        },
    );

    // 5. ExtensionRecords diff
    let rec_a: BTreeMap<u64, &ExtensionRecord> = doc_a
        .extensions
        .records
        .iter()
        .map(|r| (r.record_id, r))
        .collect();
    let rec_b: BTreeMap<u64, &ExtensionRecord> = doc_b
        .extensions
        .records
        .iter()
        .map(|r| (r.record_id, r))
        .collect();
    diff_btree_maps(
        &rec_a,
        &rec_b,
        &mut lines,
        |rid, r| format!("- ext_record id={} ext={}", rid, r.extension_id),
        |rid, r| format!("+ ext_record id={} ext={}", rid, r.extension_id),
        |rid, a, b| {
            format!(
                "~ ext_record id={} ext={} flags=0x{:04x}->0x{:04x}",
                rid, b.extension_id, a.flags, b.flags
            )
        },
    );

    // 6. Authoritative Blobs diff (disposable caches are intentionally ignored)
    diff_btree_maps(
        &doc_a.blobs,
        &doc_b.blobs,
        &mut lines,
        |bid, data| format!("- blob id={bid} len={}", data.len()),
        |bid, data| format!("+ blob id={bid} len={}", data.len()),
        |bid, a, b| {
            format!(
                "~ blob id={bid} len={}->{} xxh3=0x{:016x}->0x{:016x}",
                a.len(),
                b.len(),
                xxh3_64(a),
                xxh3_64(b)
            )
        },
    );

    let identical = lines.is_empty();
    Ok(DiffReport { identical, lines })
}

fn entities_semantically_equal(
    a: &Entity,
    strings_a: &StringPool,
    b: &Entity,
    strings_b: &StringPool,
) -> bool {
    if a.common != b.common {
        return false;
    }
    match (&a.geometry, &b.geometry) {
        (
            EntityGeometry::Hatch {
                loops: la,
                pattern_name: pa,
                solid: sa,
                angle: aa,
                scale: sca,
                elevation: ea,
                extrusion: exa,
            },
            EntityGeometry::Hatch {
                loops: lb,
                pattern_name: pb,
                solid: sb,
                angle: ab,
                scale: scb,
                elevation: eb,
                extrusion: exb,
            },
        ) => {
            la == lb
                && strings_a.get(*pa) == strings_b.get(*pb)
                && sa == sb
                && aa.to_bits() == ab.to_bits()
                && sca.to_bits() == scb.to_bits()
                && ea.to_bits() == eb.to_bits()
                && exa == exb
        }
        (
            EntityGeometry::Text {
                position: pa,
                align_point: apa,
                height: ha,
                rotation: ra,
                text: ta,
                style_id: sa,
                h_align: haa,
                v_align: vaa,
                extrusion: exa,
            },
            EntityGeometry::Text {
                position: pb,
                align_point: apb,
                height: hb,
                rotation: rb,
                text: tb,
                style_id: sb,
                h_align: hab,
                v_align: vab,
                extrusion: exb,
            },
        ) => {
            pa == pb
                && apa == apb
                && ha.to_bits() == hb.to_bits()
                && ra.to_bits() == rb.to_bits()
                && strings_a.get(*ta) == strings_b.get(*tb)
                && sa == sb
                && haa == hab
                && vaa == vab
                && exa == exb
        }
        (
            EntityGeometry::MText {
                position: pa,
                width: wa,
                height: ha,
                rotation: ra,
                text: ta,
                style_id: sa,
                attachment: ata,
                extrusion: exa,
            },
            EntityGeometry::MText {
                position: pb,
                width: wb,
                height: hb,
                rotation: rb,
                text: tb,
                style_id: sb,
                attachment: atb,
                extrusion: exb,
            },
        ) => {
            pa == pb
                && wa.to_bits() == wb.to_bits()
                && ha.to_bits() == hb.to_bits()
                && ra.to_bits() == rb.to_bits()
                && strings_a.get(*ta) == strings_b.get(*tb)
                && sa == sb
                && ata == atb
                && exa == exb
        }
        _ => a.geometry == b.geometry,
    }
}

fn diff_btree_maps<K: Ord, V: PartialEq>(
    map_a: &BTreeMap<K, V>,
    map_b: &BTreeMap<K, V>,
    out: &mut Vec<String>,
    on_removed: impl Fn(&K, &V) -> String,
    on_added: impl Fn(&K, &V) -> String,
    on_modified: impl Fn(&K, &V, &V) -> String,
) {
    diff_btree_maps_with_eq(
        map_a,
        map_b,
        |a, b| a == b,
        out,
        on_removed,
        on_added,
        on_modified,
    );
}

fn diff_btree_maps_with_eq<K: Ord, V>(
    map_a: &BTreeMap<K, V>,
    map_b: &BTreeMap<K, V>,
    is_eq: impl Fn(&V, &V) -> bool,
    out: &mut Vec<String>,
    on_removed: impl Fn(&K, &V) -> String,
    on_added: impl Fn(&K, &V) -> String,
    on_modified: impl Fn(&K, &V, &V) -> String,
) {
    let mut keys: BTreeSet<&K> = BTreeSet::new();
    keys.extend(map_a.keys());
    keys.extend(map_b.keys());
    for key in keys {
        match (map_a.get(key), map_b.get(key)) {
            (Some(va), None) => out.push(on_removed(key, va)),
            (None, Some(vb)) => out.push(on_added(key, vb)),
            (Some(va), Some(vb)) => {
                if !is_eq(va, vb) {
                    out.push(on_modified(key, va, vb));
                }
            }
            (None, None) => {}
        }
    }
}
