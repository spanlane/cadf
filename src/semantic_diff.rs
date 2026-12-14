//! Host-neutral semantic diffing for CADF v0.1 documents and containers.
//!
//! Unlike [`crate::document::diff_containers`], which performs strict bit-exact structural
//! comparison, semantic diffing tolerates host-neutral representation variations:
//! - Numeric table IDs (`LayerId`, `LinetypeId`, `TextStyleId`, `BlockId`, `SpaceId`) remapped
//!   while canonical table names and semantics are preserved.
//! - Floating-point coordinates, radii, angles, and parameters within a caller-supplied
//!   tolerance `tol` (with `-0.0 == +0.0`).
//! - Canonical geometry equivalences (`extrusion: None` vs `Some([0.0, 0.0, 1.0])`, arc/ellipse
//!   angle wrap-around modulo `2*pi`, circular ellipse axis orientation).
//! - Monotonic `draw_order` re-indexing that preserves relative draw order within each space.
//! - Optional ignoring of timestamp metadata keys and unreferenced table entries.
//!
//! Opaque [`CustomEntityEnvelope`] and [`ExtensionRecord`] payloads and authoritative blobs are
//! always compared **byte-for-byte** and are never approximated by `tol`.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::f64::consts::TAU;
use core::fmt::{self, Write as _};

use crate::container::{ChunkSource, SliceSource};
use crate::document::{open_document_for_inspection, Document};
use crate::error::{Error, Result};
use crate::extensions::{
    compute_hard_reachable_refs_by_space_with_extended, BindingKind, CustomEntityEnvelope,
    ExtensionRecord, RefKind, TypedRef,
};
use crate::limits::Limits;
use crate::schema::{
    abs_f64, floor_f64, sin_cos_f64, sqrt_f64, Aabb3, AssociativeBinding, CommonProps,
    DimensionKind, Entity, EntityGeometry, EntityId, HatchLoop, MLeaderContent, TableCellContent,
    ViewportClip, DEFAULT_EXTRUSION_NORMAL,
};
use crate::tables::{
    BlockDefinition, BlockId, DimStyle, DimStyleId, DimStyleOverrides, Layer, LayerId, Layout,
    LayoutKind, Linetype, LinetypeId, MLeaderStyle, MLeaderStyleId, SpaceId, TableStyle,
    TableStyleId, TextStyle, TextStyleId, DIM_OVR_ANGULAR_PRECISION, DIM_OVR_ANGULAR_UNIT_FORMAT,
    DIM_OVR_ANGULAR_ZERO_SUPPRESSION, DIM_OVR_ARROW_BLOCK_1, DIM_OVR_ARROW_BLOCK_2,
    DIM_OVR_ARROW_SIZE, DIM_OVR_CENTER_MARK_SIZE, DIM_OVR_DECIMAL_SEPARATOR,
    DIM_OVR_DIM_LINETYPE_ID, DIM_OVR_DIM_LINE_COLOR, DIM_OVR_DIM_LINE_WEIGHT,
    DIM_OVR_EXT1_LINETYPE_ID, DIM_OVR_EXT2_LINETYPE_ID, DIM_OVR_EXT_LINE_COLOR,
    DIM_OVR_EXT_LINE_EXTEND, DIM_OVR_EXT_LINE_OFFSET, DIM_OVR_EXT_LINE_WEIGHT,
    DIM_OVR_LINEAR_PRECISION, DIM_OVR_LINEAR_SCALE, DIM_OVR_LINEAR_UNIT_FORMAT, DIM_OVR_POST_FIX,
    DIM_OVR_SCALE_FACTOR, DIM_OVR_SUPPRESS_FLAGS, DIM_OVR_TEXT_ALIGNMENT_FLAGS, DIM_OVR_TEXT_COLOR,
    DIM_OVR_TEXT_GAP, DIM_OVR_TEXT_HEIGHT, DIM_OVR_TEXT_HORIZONTAL_POS, DIM_OVR_TEXT_STYLE_ID,
    DIM_OVR_TEXT_VERTICAL_POS, DIM_OVR_TICK_SIZE, DIM_OVR_ZERO_SUPPRESSION,
};

/// Metadata property keys treated as volatile timestamps when
/// [`SemanticDiffOptions::ignore_metadata_timestamps`] is `true`.
const TIMESTAMP_METADATA_KEYS: &[&str] = &["created_at_unix_ms", "modified_at_unix_ms"];

/// Options controlling host-neutral semantic comparison of CADF documents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SemanticDiffOptions {
    /// Absolute floating-point tolerance (`>= 0.0`, finite). Defaults to `1e-9`.
    pub tol: f64,
    /// When `true`, skips volatile timestamp metadata properties (`created_at_unix_ms`,
    /// `modified_at_unix_ms`). Defaults to `true`.
    pub ignore_metadata_timestamps: bool,
    /// When `true`, ignores extra table entries that are not referenced by any entity,
    /// space, or extension on the side where they appear. Defaults to `false`.
    pub ignore_unreferenced_tables: bool,
}

impl Default for SemanticDiffOptions {
    fn default() -> Self {
        Self {
            tol: 1e-9,
            ignore_metadata_timestamps: true,
            ignore_unreferenced_tables: false,
        }
    }
}

/// Single semantic difference reported by [`diff_documents_semantic`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticDiffEntry {
    /// Deterministic hierarchical path identifying the differing item.
    pub path: String,
    /// Human-readable description of the difference.
    pub detail: String,
}

impl fmt::Display for SemanticDiffEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.detail)
    }
}

/// Semantic diff report returned by [`diff_documents_semantic`] and [`diff_containers_semantic`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticDiffReport {
    /// Deterministic list of semantic differences.
    pub entries: Vec<SemanticDiffEntry>,
}

impl SemanticDiffReport {
    /// Returns `true` when zero semantic differences were found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Formats this report as deterministic newline-delimited text.
    #[must_use]
    pub fn format_text(&self) -> String {
        if self.entries.is_empty() {
            "semantically identical\n".to_string()
        } else {
            let mut out = String::new();
            for entry in &self.entries {
                let _ = writeln!(out, "{entry}");
            }
            out
        }
    }
}

/// Performs a host-neutral semantic diff between two raw `.cadf` container byte slices.
pub fn diff_containers_semantic(
    left: &[u8],
    right: &[u8],
    limits: &Limits,
    options: &SemanticDiffOptions,
) -> Result<SemanticDiffReport> {
    validate_options(options)?;
    let src_l = SliceSource::new(left);
    let src_r = SliceSource::new(right);
    diff_sources_semantic(&src_l, &src_r, limits, options)
}

/// Performs a host-neutral semantic diff between two [`ChunkSource`] containers.
pub fn diff_sources_semantic<S1: ChunkSource, S2: ChunkSource>(
    left: &S1,
    right: &S2,
    limits: &Limits,
    options: &SemanticDiffOptions,
) -> Result<SemanticDiffReport> {
    validate_options(options)?;
    let (_, _, _, doc_l) = open_document_for_inspection(left, *limits)?;
    let (_, _, _, doc_r) = open_document_for_inspection(right, *limits)?;
    diff_documents_semantic(&doc_l, &doc_r, options)
}

/// Performs a host-neutral semantic diff between two in-memory [`Document`] instances.
pub fn diff_documents_semantic(
    left: &Document,
    right: &Document,
    options: &SemanticDiffOptions,
) -> Result<SemanticDiffReport> {
    validate_options(options)?;
    let tol = options.tol;
    let mut entries = Vec::new();

    let ctx_l = DocContext::build(left);
    let ctx_r = DocContext::build(right);

    // 1. Metadata
    diff_metadata(left, right, options, &mut entries);

    // 2. Core tables (matched by canonical name)
    diff_linetypes(&ctx_l, &ctx_r, options, &mut entries);
    diff_layers(&ctx_l, &ctx_r, options, &mut entries);
    diff_text_styles(&ctx_l, &ctx_r, options, &mut entries);
    diff_blocks(&ctx_l, &ctx_r, options, &mut entries);
    diff_layouts(&ctx_l, &ctx_r, options, &mut entries);

    // 2b. Extended v0.2 style tables (matched by canonical name)
    diff_extended_tables(&ctx_l, &ctx_r, options, &mut entries);

    // 3. Spaces & Entities + DrawOrder
    let id_remap = diff_spaces(&ctx_l, &ctx_r, options, &mut entries);

    // 3b. Deferred cross-entity EntityId post-pass (ViewportClip::EntityRef, Leader.annotation_ref, AssociativeBinding)
    verify_remapped_entity_refs(&ctx_l, &ctx_r, &id_remap, &mut entries);

    // 4. CustomEntityEnvelopes (payload byte-for-byte)
    diff_custom_entities(&ctx_l, &ctx_r, &id_remap, tol, &mut entries);

    // 5. ExtensionRecords (payload byte-for-byte)
    diff_extension_records(&ctx_l, &ctx_r, &id_remap, &mut entries);

    // 6. Authoritative Blobs (byte-for-byte)
    diff_blobs(left, right, &mut entries);

    Ok(SemanticDiffReport { entries })
}

fn validate_options(options: &SemanticDiffOptions) -> Result<()> {
    if !options.tol.is_finite() || options.tol < 0.0 {
        return Err(Error::InvalidData(
            "semantic diff tolerance must be finite and >= 0",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CanonicalSpace {
    ModelSpace(String),
    PaperSpace(String),
    BlockSpace(String),
    Unregistered(u32),
}

impl fmt::Display for CanonicalSpace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModelSpace(name) => write!(f, "ModelSpace:{name:?}"),
            Self::PaperSpace(name) => write!(f, "PaperSpace:{name:?}"),
            Self::BlockSpace(name) => write!(f, "BlockSpace:{name:?}"),
            Self::Unregistered(id) => write!(f, "Space({id})"),
        }
    }
}

struct DocContext<'a> {
    doc: &'a Document,
    layer_names: BTreeMap<LayerId, String>,
    linetype_names: BTreeMap<LinetypeId, String>,
    text_style_names: BTreeMap<TextStyleId, String>,
    block_names: BTreeMap<BlockId, String>,
    dim_style_names: BTreeMap<DimStyleId, String>,
    mleader_style_names: BTreeMap<MLeaderStyleId, String>,
    table_style_names: BTreeMap<TableStyleId, String>,
    space_keys: BTreeMap<SpaceId, CanonicalSpace>,
    ext_decls: BTreeMap<u16, (String, u16, u16)>,
    ref_layers: BTreeSet<LayerId>,
    ref_linetypes: BTreeSet<LinetypeId>,
    ref_text_styles: BTreeSet<TextStyleId>,
    ref_blocks: BTreeSet<BlockId>,
    ref_dim_styles: BTreeSet<u64>,
    ref_mleader_styles: BTreeSet<MLeaderStyleId>,
    ref_table_styles: BTreeSet<TableStyleId>,
    ref_layout_spaces: BTreeSet<SpaceId>,
}

impl<'a> DocContext<'a> {
    fn build(doc: &'a Document) -> Self {
        let mut layer_names = BTreeMap::new();
        for l in &doc.tables.layers {
            layer_names.insert(l.id, resolve_str(doc, l.name));
        }
        let mut linetype_names = BTreeMap::new();
        for lt in &doc.tables.linetypes {
            linetype_names.insert(lt.id, resolve_str(doc, lt.name));
        }
        let mut text_style_names = BTreeMap::new();
        for ts in &doc.tables.text_styles {
            text_style_names.insert(ts.id, resolve_str(doc, ts.name));
        }
        let mut block_names = BTreeMap::new();
        let mut space_keys = BTreeMap::new();
        for blk in &doc.tables.blocks {
            let name = resolve_str(doc, blk.name);
            block_names.insert(blk.id, name.clone());
            space_keys.insert(blk.space_id, CanonicalSpace::BlockSpace(name));
        }
        for layout in &doc.tables.layouts {
            let name = resolve_str(doc, layout.name);
            let key = match layout.kind {
                LayoutKind::ModelSpace => CanonicalSpace::ModelSpace(name),
                LayoutKind::PaperSpace => CanonicalSpace::PaperSpace(name),
            };
            space_keys.insert(layout.space_id, key);
        }
        for &sp in doc.spaces.keys() {
            space_keys
                .entry(sp)
                .or_insert_with(|| CanonicalSpace::Unregistered(sp.0));
        }

        let mut ext_decls = BTreeMap::new();
        for ext in &doc.extensions.extensions_used {
            ext_decls.insert(
                ext.id,
                (ext.name.clone(), ext.version_major, ext.version_minor),
            );
        }

        let mut dim_style_names = BTreeMap::new();
        for ds in &doc.extended_tables.dim_styles {
            dim_style_names.insert(ds.id, resolve_str(doc, ds.name));
        }
        let mut mleader_style_names = BTreeMap::new();
        for ms in &doc.extended_tables.mleader_styles {
            mleader_style_names.insert(ms.id, resolve_str(doc, ms.name));
        }
        let mut table_style_names = BTreeMap::new();
        for ts in &doc.extended_tables.table_styles {
            table_style_names.insert(ts.id, resolve_str(doc, ts.name));
        }

        let reachable = compute_hard_reachable_refs_by_space_with_extended(
            &doc.tables,
            &doc.extended_tables,
            &doc.spaces,
            &doc.extensions,
        );
        let mut ref_layers = reachable.layers;
        let mut ref_linetypes = reachable.linetypes;
        let mut ref_text_styles = reachable.text_styles;
        let mut ref_blocks = reachable.blocks;
        let ref_dim_styles = reachable.dim_styles;
        let ref_mleader_styles = reachable.mleader_styles;
        let ref_table_styles = reachable.table_styles;

        // Also include soft refs and all spaces with entities.
        let mut ref_layout_spaces = BTreeSet::new();
        for (&sp, ents) in &doc.spaces {
            if !ents.is_empty() {
                ref_layout_spaces.insert(sp);
            }
            for e in ents {
                ref_layers.insert(e.common.layer_id);
                if let Some(lt) = e.common.linetype_id {
                    ref_linetypes.insert(lt);
                }
                match &e.geometry {
                    EntityGeometry::Text { style_id, .. }
                    | EntityGeometry::MText { style_id, .. } => {
                        ref_text_styles.insert(*style_id);
                    }
                    EntityGeometry::BlockInsert { block_id, .. } => {
                        ref_blocks.insert(*block_id);
                    }
                    _ => {}
                }
            }
        }
        for ce in &doc.extensions.custom_entities {
            ref_layers.insert(ce.layer_id);
            ref_layout_spaces.insert(ce.space_id);
        }
        for layer in &doc.tables.layers {
            if ref_layers.contains(&layer.id) {
                ref_linetypes.insert(layer.linetype_id);
            }
        }

        Self {
            doc,
            layer_names,
            linetype_names,
            text_style_names,
            block_names,
            dim_style_names,
            mleader_style_names,
            table_style_names,
            space_keys,
            ext_decls,
            ref_layers,
            ref_linetypes,
            ref_text_styles,
            ref_blocks,
            ref_dim_styles,
            ref_mleader_styles,
            ref_table_styles,
            ref_layout_spaces,
        }
    }

    fn dim_style_name(&self, id: DimStyleId) -> String {
        self.dim_style_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<dim_style:{}>", id.0))
    }

    fn mleader_style_name(&self, id: MLeaderStyleId) -> String {
        self.mleader_style_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<mleader_style:{}>", id.0))
    }

    fn table_style_name(&self, id: TableStyleId) -> String {
        self.table_style_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<table_style:{}>", id.0))
    }

    fn layer_name(&self, id: LayerId) -> String {
        self.layer_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<layer:{}>", id.0))
    }

    fn linetype_name(&self, id: LinetypeId) -> String {
        self.linetype_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<linetype:{}>", id.0))
    }

    fn text_style_name(&self, id: TextStyleId) -> String {
        self.text_style_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<text_style:{}>", id.0))
    }

    fn block_name(&self, id: BlockId) -> String {
        self.block_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("<block:{}>", id.0))
    }

    fn space_key(&self, id: SpaceId) -> CanonicalSpace {
        self.space_keys
            .get(&id)
            .cloned()
            .unwrap_or(CanonicalSpace::Unregistered(id.0))
    }

    fn ext_name_ver(&self, id: u16) -> (String, u16, u16) {
        self.ext_decls
            .get(&id)
            .cloned()
            .unwrap_or_else(|| (format!("<ext:{id}>"), 0, 0))
    }
}

fn resolve_str(doc: &Document, id: crate::tables::StringId) -> String {
    doc.strings
        .get(id)
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("<str:{}>", id.0))
}

fn push_diff(entries: &mut Vec<SemanticDiffEntry>, path: impl Into<String>, detail: String) {
    entries.push(SemanticDiffEntry {
        path: path.into(),
        detail,
    });
}

fn approx_eq(a: f64, b: f64, tol: f64) -> bool {
    if a == b {
        return true;
    }
    if !a.is_finite() || !b.is_finite() {
        return false;
    }
    abs_f64(a - b) <= tol
}

fn approx_eq_pt2(a: [f64; 2], b: [f64; 2], tol: f64) -> bool {
    approx_eq(a[0], b[0], tol) && approx_eq(a[1], b[1], tol)
}

fn approx_eq_pt3(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    approx_eq(a[0], b[0], tol) && approx_eq(a[1], b[1], tol) && approx_eq(a[2], b[2], tol)
}

fn approx_eq_aabb(a: &Aabb3, b: &Aabb3, tol: f64) -> bool {
    approx_eq_pt3(a.min, b.min, tol) && approx_eq_pt3(a.max, b.max, tol)
}

fn approx_eq_angle(a: f64, b: f64, tol: f64) -> bool {
    if !a.is_finite() || !b.is_finite() {
        return false;
    }
    let diff = a - b;
    let wrapped = diff - TAU * floor_f64((diff + core::f64::consts::PI) / TAU);
    abs_f64(wrapped) <= tol
}

fn canonical_unit_normal(extrusion: Option<[f64; 3]>) -> [f64; 3] {
    let raw = extrusion.unwrap_or(DEFAULT_EXTRUSION_NORMAL);
    let len = sqrt_f64(raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]);
    if len == 0.0 || !len.is_finite() {
        DEFAULT_EXTRUSION_NORMAL
    } else {
        [raw[0] / len, raw[1] / len, raw[2] / len]
    }
}

fn approx_eq_extrusion(a: Option<[f64; 3]>, b: Option<[f64; 3]>, tol: f64) -> bool {
    let na = canonical_unit_normal(a);
    let nb = canonical_unit_normal(b);
    approx_eq_pt3(na, nb, tol)
}

fn diff_metadata(
    left: &Document,
    right: &Document,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let tol = options.tol;
    if left.metadata.units != right.metadata.units {
        push_diff(
            entries,
            "metadata.units",
            format!("{:?} -> {:?}", left.metadata.units, right.metadata.units),
        );
    }
    if left.metadata.linear_precision != right.metadata.linear_precision {
        push_diff(
            entries,
            "metadata.linear_precision",
            format!(
                "{} -> {}",
                left.metadata.linear_precision, right.metadata.linear_precision
            ),
        );
    }
    if left.metadata.angular_precision != right.metadata.angular_precision {
        push_diff(
            entries,
            "metadata.angular_precision",
            format!(
                "{} -> {}",
                left.metadata.angular_precision, right.metadata.angular_precision
            ),
        );
    }
    if !approx_eq(
        left.metadata.default_ltscale,
        right.metadata.default_ltscale,
        tol,
    ) {
        push_diff(
            entries,
            "metadata.default_ltscale",
            format!(
                "{} -> {}",
                left.metadata.default_ltscale, right.metadata.default_ltscale
            ),
        );
    }
    if !approx_eq(
        left.metadata.default_text_height,
        right.metadata.default_text_height,
        tol,
    ) {
        push_diff(
            entries,
            "metadata.default_text_height",
            format!(
                "{} -> {}",
                left.metadata.default_text_height, right.metadata.default_text_height
            ),
        );
    }

    let mut props_l = BTreeMap::new();
    for (&k, &v) in &left.metadata.properties {
        let key = resolve_str(left, k);
        if options.ignore_metadata_timestamps && TIMESTAMP_METADATA_KEYS.contains(&key.as_str()) {
            continue;
        }
        props_l.insert(key, resolve_str(left, v));
    }
    let mut props_r = BTreeMap::new();
    for (&k, &v) in &right.metadata.properties {
        let key = resolve_str(right, k);
        if options.ignore_metadata_timestamps && TIMESTAMP_METADATA_KEYS.contains(&key.as_str()) {
            continue;
        }
        props_r.insert(key, resolve_str(right, v));
    }

    let mut all_keys = BTreeSet::new();
    all_keys.extend(props_l.keys().cloned());
    all_keys.extend(props_r.keys().cloned());
    for key in all_keys {
        match (props_l.get(&key), props_r.get(&key)) {
            (Some(vl), None) => push_diff(
                entries,
                format!("metadata.properties[{key:?}]"),
                format!("removed (was {vl:?})"),
            ),
            (None, Some(vr)) => push_diff(
                entries,
                format!("metadata.properties[{key:?}]"),
                format!("added ({vr:?})"),
            ),
            (Some(vl), Some(vr)) if vl != vr => push_diff(
                entries,
                format!("metadata.properties[{key:?}]"),
                format!("{vl:?} -> {vr:?}"),
            ),
            _ => {}
        }
    }
}

fn diff_linetypes(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let map_l: BTreeMap<String, &Linetype> = ctx_l
        .doc
        .tables
        .linetypes
        .iter()
        .map(|lt| (resolve_str(ctx_l.doc, lt.name), lt))
        .collect();
    let map_r: BTreeMap<String, &Linetype> = ctx_r
        .doc
        .tables
        .linetypes
        .iter()
        .map(|lt| (resolve_str(ctx_r.doc, lt.name), lt))
        .collect();

    let mut names = BTreeSet::new();
    names.extend(map_l.keys().cloned());
    names.extend(map_r.keys().cloned());

    for name in names {
        match (map_l.get(&name), map_r.get(&name)) {
            (Some(lt_l), None) => {
                if options.ignore_unreferenced_tables && !ctx_l.ref_linetypes.contains(&lt_l.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.linetype[{name:?}]"),
                    "removed".to_string(),
                );
            }
            (None, Some(lt_r)) => {
                if options.ignore_unreferenced_tables && !ctx_r.ref_linetypes.contains(&lt_r.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.linetype[{name:?}]"),
                    "added".to_string(),
                );
            }
            (Some(lt_l), Some(lt_r)) => {
                let desc_l = resolve_str(ctx_l.doc, lt_l.description);
                let desc_r = resolve_str(ctx_r.doc, lt_r.description);
                if desc_l != desc_r {
                    push_diff(
                        entries,
                        format!("table.linetype[{name:?}].description"),
                        format!("{desc_l:?} -> {desc_r:?}"),
                    );
                }
                if lt_l.dashes.len() != lt_r.dashes.len()
                    || !lt_l
                        .dashes
                        .iter()
                        .zip(&lt_r.dashes)
                        .all(|(&a, &b)| approx_eq(a, b, options.tol))
                {
                    push_diff(
                        entries,
                        format!("table.linetype[{name:?}].dashes"),
                        format!("{:?} -> {:?}", lt_l.dashes, lt_r.dashes),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_layers(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let map_l: BTreeMap<String, &Layer> = ctx_l
        .doc
        .tables
        .layers
        .iter()
        .map(|l| (resolve_str(ctx_l.doc, l.name), l))
        .collect();
    let map_r: BTreeMap<String, &Layer> = ctx_r
        .doc
        .tables
        .layers
        .iter()
        .map(|l| (resolve_str(ctx_r.doc, l.name), l))
        .collect();

    let mut names = BTreeSet::new();
    names.extend(map_l.keys().cloned());
    names.extend(map_r.keys().cloned());

    for name in names {
        match (map_l.get(&name), map_r.get(&name)) {
            (Some(l_l), None) => {
                if options.ignore_unreferenced_tables && !ctx_l.ref_layers.contains(&l_l.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.layer[{name:?}]"),
                    "removed".to_string(),
                );
            }
            (None, Some(l_r)) => {
                if options.ignore_unreferenced_tables && !ctx_r.ref_layers.contains(&l_r.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.layer[{name:?}]"),
                    "added".to_string(),
                );
            }
            (Some(l_l), Some(l_r)) => {
                if l_l.color != l_r.color {
                    push_diff(
                        entries,
                        format!("table.layer[{name:?}].color"),
                        format!("{:?} -> {:?}", l_l.color, l_r.color),
                    );
                }
                let lt_l = ctx_l.linetype_name(l_l.linetype_id);
                let lt_r = ctx_r.linetype_name(l_r.linetype_id);
                if lt_l != lt_r {
                    push_diff(
                        entries,
                        format!("table.layer[{name:?}].linetype"),
                        format!("{lt_l:?} -> {lt_r:?}"),
                    );
                }
                if l_l.lineweight != l_r.lineweight {
                    push_diff(
                        entries,
                        format!("table.layer[{name:?}].lineweight"),
                        format!("{} -> {}", l_l.lineweight, l_r.lineweight),
                    );
                }
                if l_l.flags != l_r.flags {
                    push_diff(
                        entries,
                        format!("table.layer[{name:?}].flags"),
                        format!("0x{:04x} -> 0x{:04x}", l_l.flags.bits(), l_r.flags.bits()),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_text_styles(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let map_l: BTreeMap<String, &TextStyle> = ctx_l
        .doc
        .tables
        .text_styles
        .iter()
        .map(|ts| (resolve_str(ctx_l.doc, ts.name), ts))
        .collect();
    let map_r: BTreeMap<String, &TextStyle> = ctx_r
        .doc
        .tables
        .text_styles
        .iter()
        .map(|ts| (resolve_str(ctx_r.doc, ts.name), ts))
        .collect();

    let mut names = BTreeSet::new();
    names.extend(map_l.keys().cloned());
    names.extend(map_r.keys().cloned());

    for name in names {
        match (map_l.get(&name), map_r.get(&name)) {
            (Some(ts_l), None) => {
                if options.ignore_unreferenced_tables && !ctx_l.ref_text_styles.contains(&ts_l.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.text_style[{name:?}]"),
                    "removed".to_string(),
                );
            }
            (None, Some(ts_r)) => {
                if options.ignore_unreferenced_tables && !ctx_r.ref_text_styles.contains(&ts_r.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.text_style[{name:?}]"),
                    "added".to_string(),
                );
            }
            (Some(ts_l), Some(ts_r)) => {
                let font_l = resolve_str(ctx_l.doc, ts_l.font);
                let font_r = resolve_str(ctx_r.doc, ts_r.font);
                if font_l != font_r {
                    push_diff(
                        entries,
                        format!("table.text_style[{name:?}].font"),
                        format!("{font_l:?} -> {font_r:?}"),
                    );
                }
                if !approx_eq(ts_l.fixed_height, ts_r.fixed_height, options.tol) {
                    push_diff(
                        entries,
                        format!("table.text_style[{name:?}].fixed_height"),
                        format!("{} -> {}", ts_l.fixed_height, ts_r.fixed_height),
                    );
                }
                if !approx_eq(ts_l.width_factor, ts_r.width_factor, options.tol) {
                    push_diff(
                        entries,
                        format!("table.text_style[{name:?}].width_factor"),
                        format!("{} -> {}", ts_l.width_factor, ts_r.width_factor),
                    );
                }
                if !approx_eq(ts_l.oblique_angle, ts_r.oblique_angle, options.tol) {
                    push_diff(
                        entries,
                        format!("table.text_style[{name:?}].oblique_angle"),
                        format!("{} -> {}", ts_l.oblique_angle, ts_r.oblique_angle),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_blocks(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let map_l: BTreeMap<String, &BlockDefinition> = ctx_l
        .doc
        .tables
        .blocks
        .iter()
        .map(|b| (resolve_str(ctx_l.doc, b.name), b))
        .collect();
    let map_r: BTreeMap<String, &BlockDefinition> = ctx_r
        .doc
        .tables
        .blocks
        .iter()
        .map(|b| (resolve_str(ctx_r.doc, b.name), b))
        .collect();

    let mut names = BTreeSet::new();
    names.extend(map_l.keys().cloned());
    names.extend(map_r.keys().cloned());

    for name in names {
        match (map_l.get(&name), map_r.get(&name)) {
            (Some(b_l), None) => {
                if options.ignore_unreferenced_tables && !ctx_l.ref_blocks.contains(&b_l.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.block[{name:?}]"),
                    "removed".to_string(),
                );
            }
            (None, Some(b_r)) => {
                if options.ignore_unreferenced_tables && !ctx_r.ref_blocks.contains(&b_r.id) {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.block[{name:?}]"),
                    "added".to_string(),
                );
            }
            (Some(b_l), Some(b_r)) => {
                if !approx_eq_pt3(b_l.base_point, b_r.base_point, options.tol) {
                    push_diff(
                        entries,
                        format!("table.block[{name:?}].base_point"),
                        format!("{:?} -> {:?}", b_l.base_point, b_r.base_point),
                    );
                }
                if !approx_eq_aabb(&b_l.local_aabb, &b_r.local_aabb, options.tol) {
                    push_diff(
                        entries,
                        format!("table.block[{name:?}].local_aabb"),
                        format!("{:?} -> {:?}", b_l.local_aabb, b_r.local_aabb),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_layouts(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let map_l: BTreeMap<(u8, String), &Layout> = ctx_l
        .doc
        .tables
        .layouts
        .iter()
        .map(|l| ((l.kind.to_u8(), resolve_str(ctx_l.doc, l.name)), l))
        .collect();
    let map_r: BTreeMap<(u8, String), &Layout> = ctx_r
        .doc
        .tables
        .layouts
        .iter()
        .map(|l| ((l.kind.to_u8(), resolve_str(ctx_r.doc, l.name)), l))
        .collect();

    let mut keys = BTreeSet::new();
    keys.extend(map_l.keys().cloned());
    keys.extend(map_r.keys().cloned());

    for key in keys {
        let label = format!("{:?}:{:?}", LayoutKind::from_u8(key.0), key.1);
        match (map_l.get(&key), map_r.get(&key)) {
            (Some(l_l), None) => {
                if options.ignore_unreferenced_tables
                    && !ctx_l.ref_layout_spaces.contains(&l_l.space_id)
                {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.layout[{label}]"),
                    "removed".to_string(),
                );
            }
            (None, Some(l_r)) => {
                if options.ignore_unreferenced_tables
                    && !ctx_r.ref_layout_spaces.contains(&l_r.space_id)
                {
                    continue;
                }
                push_diff(
                    entries,
                    format!("table.layout[{label}]"),
                    "added".to_string(),
                );
            }
            (Some(l_l), Some(l_r)) => {
                if !approx_eq_aabb(&l_l.extents, &l_r.extents, options.tol) {
                    push_diff(
                        entries,
                        format!("table.layout[{label}].extents"),
                        format!("{:?} -> {:?}", l_l.extents, l_r.extents),
                    );
                }
                if l_l.active != l_r.active {
                    push_diff(
                        entries,
                        format!("table.layout[{label}].active"),
                        format!("{} -> {}", l_l.active, l_r.active),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_spaces(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) -> BTreeMap<EntityId, EntityId> {
    let mut spaces_l: BTreeMap<CanonicalSpace, &[Entity]> = BTreeMap::new();
    for (&sp, ents) in &ctx_l.doc.spaces {
        spaces_l.insert(ctx_l.space_key(sp), ents.as_slice());
    }
    let mut spaces_r: BTreeMap<CanonicalSpace, &[Entity]> = BTreeMap::new();
    for (&sp, ents) in &ctx_r.doc.spaces {
        spaces_r.insert(ctx_r.space_key(sp), ents.as_slice());
    }

    let mut all_spaces = BTreeSet::new();
    all_spaces.extend(spaces_l.keys().cloned());
    all_spaces.extend(spaces_r.keys().cloned());

    let mut id_remap: BTreeMap<EntityId, EntityId> = BTreeMap::new();

    for space_key in all_spaces {
        let ents_l = spaces_l.get(&space_key).copied().unwrap_or(&[]);
        let ents_r = spaces_r.get(&space_key).copied().unwrap_or(&[]);
        if ents_l.is_empty() && ents_r.is_empty() {
            continue;
        }
        diff_space_entities(
            &space_key,
            ents_l,
            ents_r,
            ctx_l,
            ctx_r,
            options.tol,
            &mut id_remap,
            entries,
        );
    }

    id_remap
}

#[allow(clippy::too_many_arguments)]
fn diff_space_entities(
    space_key: &CanonicalSpace,
    ents_l: &[Entity],
    ents_r: &[Entity],
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
    id_remap: &mut BTreeMap<EntityId, EntityId>,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let by_id_l: BTreeMap<EntityId, &Entity> =
        ents_l.iter().map(|e| (e.common.entity_id, e)).collect();
    let by_id_r: BTreeMap<EntityId, &Entity> =
        ents_r.iter().map(|e| (e.common.entity_id, e)).collect();

    let mut matched_pairs: Vec<(&Entity, &Entity)> = Vec::new();
    let mut unmatched_l: Vec<&Entity> = Vec::new();
    let mut unmatched_r: Vec<&Entity> = Vec::new();

    for (&eid, &el) in &by_id_l {
        if let Some(&er) = by_id_r.get(&eid) {
            matched_pairs.push((el, er));
            id_remap.insert(el.common.entity_id, er.common.entity_id);
            compare_entity_pair(space_key, el, er, ctx_l, ctx_r, tol, entries);
        } else {
            unmatched_l.push(el);
        }
    }
    for (&eid, &er) in &by_id_r {
        if !by_id_l.contains_key(&eid) {
            unmatched_r.push(er);
        }
    }

    // Deterministic matching for remapped entity IDs within the space.
    unmatched_l.sort_by_key(|e| (e.common.draw_order, e.common.entity_id));
    unmatched_r.sort_by_key(|e| (e.common.draw_order, e.common.entity_id));
    let mut used_r = BTreeSet::new();

    for el in unmatched_l {
        let mut found_idx = None;
        for (idx, er) in unmatched_r.iter().enumerate() {
            if used_r.contains(&idx) {
                continue;
            }
            if entities_match_within_tol(el, er, ctx_l, ctx_r, tol) {
                found_idx = Some(idx);
                break;
            }
        }
        if let Some(idx) = found_idx {
            used_r.insert(idx);
            let er = unmatched_r[idx];
            matched_pairs.push((el, er));
            id_remap.insert(el.common.entity_id, er.common.entity_id);
        } else {
            push_diff(
                entries,
                format!("space[{space_key}].entity[{}]", el.common.entity_id.0),
                format!("removed (kind={:?})", el.geometry.kind()),
            );
        }
    }

    for (idx, er) in unmatched_r.iter().enumerate() {
        if !used_r.contains(&idx) {
            push_diff(
                entries,
                format!("space[{space_key}].entity[{}]", er.common.entity_id.0),
                format!("added (kind={:?})", er.geometry.kind()),
            );
        }
    }

    // Relative draw_order check over matched entities.
    if matched_pairs.len() > 1 {
        let mut left_order: Vec<(usize, u32, EntityId)> = matched_pairs
            .iter()
            .enumerate()
            .map(|(idx, (el, _))| (idx, el.common.draw_order, el.common.entity_id))
            .collect();
        left_order.sort_by_key(|&(_, order, eid)| (order, eid));

        let mut right_order: Vec<(usize, u32, EntityId)> = matched_pairs
            .iter()
            .enumerate()
            .map(|(idx, (_, er))| (idx, er.common.draw_order, er.common.entity_id))
            .collect();
        right_order.sort_by_key(|&(_, order, eid)| (order, eid));

        let seq_l: Vec<usize> = left_order.iter().map(|&(idx, _, _)| idx).collect();
        let seq_r: Vec<usize> = right_order.iter().map(|&(idx, _, _)| idx).collect();
        if seq_l != seq_r {
            push_diff(
                entries,
                format!("space[{space_key}].draw_order"),
                "relative draw_order permutation changed".to_string(),
            );
        }
    }
}

fn entities_match_within_tol(
    el: &Entity,
    er: &Entity,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
) -> bool {
    common_props_equal(&el.common, &er.common, ctx_l, ctx_r, tol)
        && geometry_equal(&el.geometry, &er.geometry, ctx_l, ctx_r, tol)
}

fn compare_entity_pair(
    space_key: &CanonicalSpace,
    el: &Entity,
    er: &Entity,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let base = format!("space[{space_key}].entity[{}]", el.common.entity_id.0);
    if !common_props_equal(&el.common, &er.common, ctx_l, ctx_r, tol) {
        push_diff(
            entries,
            format!("{base}.common"),
            "common properties differ".to_string(),
        );
    }
    if el.geometry.kind() != er.geometry.kind() {
        push_diff(
            entries,
            format!("{base}.kind"),
            format!("{:?} -> {:?}", el.geometry.kind(), er.geometry.kind()),
        );
    } else if !geometry_equal(&el.geometry, &er.geometry, ctx_l, ctx_r, tol) {
        push_diff(
            entries,
            format!("{base}.geometry"),
            format!(
                "{:?} geometry differs beyond tol={tol:e}",
                el.geometry.kind()
            ),
        );
    }
}

fn common_props_equal(
    a: &CommonProps,
    b: &CommonProps,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
) -> bool {
    if ctx_l.layer_name(a.layer_id) != ctx_r.layer_name(b.layer_id) {
        return false;
    }
    let inherit_hint_mask =
        crate::schema::ENTITY_FLAG_BY_LAYER | crate::schema::ENTITY_FLAG_BY_BLOCK;
    if (a.flags & !inherit_hint_mask) != (b.flags & !inherit_hint_mask)
        || a.color != b.color
        || a.lineweight != b.lineweight
        || a.transparency != b.transparency
    {
        return false;
    }
    let lt_a = a.linetype_id.map(|id| ctx_l.linetype_name(id));
    let lt_b = b.linetype_id.map(|id| ctx_r.linetype_name(id));
    if lt_a != lt_b {
        return false;
    }
    let scale_a = a.ltscale.unwrap_or(1.0);
    let scale_b = b.ltscale.unwrap_or(1.0);
    approx_eq(scale_a, scale_b, tol)
}

fn geometry_equal(
    a: &EntityGeometry,
    b: &EntityGeometry,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
) -> bool {
    match (a, b) {
        (EntityGeometry::Point(pa), EntityGeometry::Point(pb)) => approx_eq_pt3(*pa, *pb, tol),
        (
            EntityGeometry::Line { start: sa, end: ea },
            EntityGeometry::Line { start: sb, end: eb },
        ) => approx_eq_pt3(*sa, *sb, tol) && approx_eq_pt3(*ea, *eb, tol),
        (
            EntityGeometry::Circle {
                center: ca,
                radius: ra,
                extrusion: exa,
            },
            EntityGeometry::Circle {
                center: cb,
                radius: rb,
                extrusion: exb,
            },
        ) => {
            approx_eq_pt3(*ca, *cb, tol)
                && approx_eq(*ra, *rb, tol)
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::Arc {
                center: ca,
                radius: ra,
                start_angle: saa,
                end_angle: eaa,
                extrusion: exa,
            },
            EntityGeometry::Arc {
                center: cb,
                radius: rb,
                start_angle: sab,
                end_angle: eab,
                extrusion: exb,
            },
        ) => {
            approx_eq_pt3(*ca, *cb, tol)
                && approx_eq(*ra, *rb, tol)
                && approx_eq_angle(*saa, *sab, tol)
                && approx_eq_angle(*eaa, *eab, tol)
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::Ellipse {
                center: ca,
                major_axis: ma,
                minor_ratio: mra,
                start_param: spa,
                end_param: epa,
                extrusion: exa,
            },
            EntityGeometry::Ellipse {
                center: cb,
                major_axis: mb,
                minor_ratio: mrb,
                start_param: spb,
                end_param: epb,
                extrusion: exb,
            },
        ) => {
            if !approx_eq_pt3(*ca, *cb, tol)
                || !approx_eq(*mra, *mrb, tol)
                || !approx_eq_extrusion(*exa, *exb, tol)
            {
                return false;
            }
            let params_match = approx_eq_angle(*spa, *spb, tol) && approx_eq_angle(*epa, *epb, tol);
            if approx_eq_pt3(*ma, *mb, tol) && params_match {
                return true;
            }
            // Circular ellipse (`minor_ratio == 1.0`): axis orientation equivalence for full circle.
            if approx_eq(*mra, 1.0, tol) {
                let len_a = sqrt_f64(ma[0] * ma[0] + ma[1] * ma[1] + ma[2] * ma[2]);
                let len_b = sqrt_f64(mb[0] * mb[0] + mb[1] * mb[1] + mb[2] * mb[2]);
                let full_a = approx_eq(abs_f64(epa - spa), TAU, tol);
                let full_b = approx_eq(abs_f64(epb - spb), TAU, tol);
                if approx_eq(len_a, len_b, tol) && full_a && full_b {
                    return true;
                }
            }
            false
        }
        (
            EntityGeometry::LwPolyline {
                vertices: va,
                bulges: ba,
                widths: wa,
                closed: ca,
                elevation: ea,
                extrusion: exa,
            },
            EntityGeometry::LwPolyline {
                vertices: vb,
                bulges: bb,
                widths: wb,
                closed: cb,
                elevation: eb,
                extrusion: exb,
            },
        ) => {
            ca == cb
                && approx_eq(*ea, *eb, tol)
                && approx_eq_extrusion(*exa, *exb, tol)
                && va.len() == vb.len()
                && va.iter().zip(vb).all(|(&p, &q)| approx_eq_pt2(p, q, tol))
                && sparse_bulges_equal(ba, bb, tol)
                && sparse_widths_equal(wa, wb, tol)
        }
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
            sa == sb
                && resolve_str(ctx_l.doc, *pa) == resolve_str(ctx_r.doc, *pb)
                && approx_eq_angle(*aa, *ab, tol)
                && approx_eq(*sca, *scb, tol)
                && approx_eq(*ea, *eb, tol)
                && approx_eq_extrusion(*exa, *exb, tol)
                && la.len() == lb.len()
                && la.iter().zip(lb).all(|(x, y)| hatch_loop_equal(x, y, tol))
        }
        (
            EntityGeometry::Polyline3d {
                vertices: va,
                closed: ca,
            },
            EntityGeometry::Polyline3d {
                vertices: vb,
                closed: cb,
            },
        ) => {
            ca == cb
                && va.len() == vb.len()
                && va.iter().zip(vb).all(|(&p, &q)| approx_eq_pt3(p, q, tol))
        }
        (
            EntityGeometry::Spline {
                degree: da,
                knots: ka,
                control_points: cpa,
                weights: wa,
                closed: ca,
            },
            EntityGeometry::Spline {
                degree: db,
                knots: kb,
                control_points: cpb,
                weights: wb,
                closed: cb,
            },
        ) => {
            da == db
                && ca == cb
                && ka.len() == kb.len()
                && ka.iter().zip(kb).all(|(&x, &y)| approx_eq(x, y, tol))
                && cpa.len() == cpb.len()
                && cpa.iter().zip(cpb).all(|(&p, &q)| approx_eq_pt3(p, q, tol))
                && wa.len() == wb.len()
                && wa.iter().zip(wb).all(|(&x, &y)| approx_eq(x, y, tol))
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
            if haa != hab || vaa != vab {
                return false;
            }
            let anchor_ok = if *haa == 0 && *vaa == 0 {
                // Left-baseline text: `position` is the anchor; `align_point` is unused.
                approx_eq_pt3(*pa, *pb, tol)
            } else {
                // Aligned text: `align_point` is the primary anchor while `position` is
                // font-metric-derived by renderers.
                match (apa, apb) {
                    (Some(x), Some(y)) => approx_eq_pt3(*x, *y, tol),
                    (None, None) => approx_eq_pt3(*pa, *pb, tol),
                    _ => false,
                }
            };
            anchor_ok
                && approx_eq(*ha, *hb, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && resolve_str(ctx_l.doc, *ta) == resolve_str(ctx_r.doc, *tb)
                && ctx_l.text_style_name(*sa) == ctx_r.text_style_name(*sb)
                && approx_eq_extrusion(*exa, *exb, tol)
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
            approx_eq_pt3(*pa, *pb, tol)
                && approx_eq(*wa, *wb, tol)
                && approx_eq(*ha, *hb, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && resolve_str(ctx_l.doc, *ta) == resolve_str(ctx_r.doc, *tb)
                && ctx_l.text_style_name(*sa) == ctx_r.text_style_name(*sb)
                && ata == atb
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::BlockInsert {
                block_id: bia,
                position: pa,
                scale: sca,
                rotation: ra,
                rows: rowa,
                cols: cola,
                row_spacing: rsa,
                col_spacing: csa,
                extrusion: exa,
            },
            EntityGeometry::BlockInsert {
                block_id: bib,
                position: pb,
                scale: scb,
                rotation: rb,
                rows: rowb,
                cols: colb,
                row_spacing: rsb,
                col_spacing: csb,
                extrusion: exb,
            },
        ) => {
            ctx_l.block_name(*bia) == ctx_r.block_name(*bib)
                && approx_eq_pt3(*pa, *pb, tol)
                && approx_eq_pt3(*sca, *scb, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && rowa == rowb
                && cola == colb
                && approx_eq(*rsa, *rsb, tol)
                && approx_eq(*csa, *csb, tol)
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::Dimension {
                dim_style_id: dsa,
                overrides: oa,
                kind: ka,
                text_midpoint: mpa,
                text_override: toa,
                text_rotation: tra,
                attachment_point: apa,
                actual_measurement: ama,
                assoc_block_id: aba,
                associative: asa,
                extrusion: exa,
            },
            EntityGeometry::Dimension {
                dim_style_id: dsb,
                overrides: ob,
                kind: kb,
                text_midpoint: mpb,
                text_override: tob,
                text_rotation: trb,
                attachment_point: apb,
                actual_measurement: amb,
                assoc_block_id: abb,
                associative: asb,
                extrusion: exb,
            },
        ) => {
            ctx_l.dim_style_name(*dsa) == ctx_r.dim_style_name(*dsb)
                && dim_overrides_equal(oa, ob, ctx_l, ctx_r, tol)
                && dim_kind_equal(ka, kb, mpa.is_none() || mpb.is_none(), tol)
                && match (*mpa, *mpb) {
                    (Some(a), Some(b)) => approx_eq_pt3(a, b, tol),
                    _ => true,
                }
                && toa.map(|s| resolve_str(ctx_l.doc, s)) == tob.map(|s| resolve_str(ctx_r.doc, s))
                && approx_eq_angle(*tra, *trb, tol)
                && apa == apb
                && match (*ama, *amb) {
                    (Some(a), Some(b)) => approx_eq(a, b, tol),
                    _ => true,
                }
                && aba.map(|b| ctx_l.block_name(b)) == abb.map(|b| ctx_r.block_name(b))
                && associative_shape_equal(asa.as_ref(), asb.as_ref())
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::Viewport {
                center: ca,
                width: wa,
                height: ha,
                view_center: vca,
                view_target: vta,
                view_direction: vda,
                view_height: vha,
                twist_angle: taa,
                lens_length: lla,
                front_clip_z: fca,
                back_clip_z: bca,
                viewport_number: _,
                status_flags: sfa,
                clip: cla,
                layer_overrides: loa,
            },
            EntityGeometry::Viewport {
                center: cb,
                width: wb,
                height: hb,
                view_center: vcb,
                view_target: vtb,
                view_direction: vdb,
                view_height: vhb,
                twist_angle: tab,
                lens_length: llb,
                front_clip_z: fcb,
                back_clip_z: bcb,
                viewport_number: _,
                status_flags: sfb,
                clip: clb,
                layer_overrides: lob,
            },
        ) => {
            approx_eq_pt3(*ca, *cb, tol)
                && approx_eq(*wa, *wb, tol)
                && approx_eq(*ha, *hb, tol)
                && approx_eq_pt2(*vca, *vcb, tol)
                && approx_eq_pt3(*vta, *vtb, tol)
                && approx_eq_unit_dir3(*vda, *vdb, tol, false)
                && approx_eq(*vha, *vhb, tol)
                && approx_eq_angle(*taa, *tab, tol)
                && approx_eq(*lla, *llb, tol)
                && approx_eq(*fca, *fcb, tol)
                && approx_eq(*bca, *bcb, tol)
                // `viewport_number` is a read-only host-assigned runtime slot (0 when inactive,
                // sequential 1..N or 2..N depending on whether host synthesized overall VP #1).
                && sfa == sfb
                && viewport_clip_equal_ignoring_id(cla.as_ref(), clb.as_ref(), tol)
                && viewport_layer_overrides_equal(loa, lob, ctx_l, ctx_r)
        }
        (
            EntityGeometry::Ray {
                origin: oa,
                direction: da,
            },
            EntityGeometry::Ray {
                origin: ob,
                direction: db,
            },
        ) => approx_eq_pt3(*oa, *ob, tol) && approx_eq_unit_dir3(*da, *db, tol, false),
        (
            EntityGeometry::XLine {
                origin: oa,
                direction: da,
            },
            EntityGeometry::XLine {
                origin: ob,
                direction: db,
            },
        ) => approx_eq_pt3(*oa, *ob, tol) && approx_eq_unit_dir3(*da, *db, tol, true),
        (
            EntityGeometry::Leader {
                vertices: va,
                dim_style_id: dsa,
                overrides: oa,
                annotation_ref: ara,
                annotation_type: ata,
                arrowhead_enabled: aha,
                hookline_enabled: hla,
                hookline_positive_x: hpa,
                spline_path: spa,
                horizontal_dir: hda,
                text_height: tha,
                text_width: twa,
                associative: asa,
                extrusion: exa,
            },
            EntityGeometry::Leader {
                vertices: vb,
                dim_style_id: dsb,
                overrides: ob,
                annotation_ref: arb,
                annotation_type: atb,
                arrowhead_enabled: ahb,
                hookline_enabled: hlb,
                hookline_positive_x: hpb,
                spline_path: spb,
                horizontal_dir: hdb,
                text_height: thb,
                text_width: twb,
                associative: asb,
                extrusion: exb,
            },
        ) => {
            // Host CAD engines snap the final hookline vertex and recompute hookline state +
            // annoHeight/annoWidth from the attached annotation entity (e.g. AcDbLeader::attachAnnotation).
            let host_snapped_annotation = ara.is_some() && arb.is_some();
            let verts_match = if host_snapped_annotation && va.len() == vb.len() && va.len() >= 2 {
                va[..va.len() - 1]
                    .iter()
                    .zip(vb[..vb.len() - 1].iter())
                    .all(|(p, q)| approx_eq_pt3(*p, *q, tol))
                    && approx_eq(va[va.len() - 1][2], vb[vb.len() - 1][2], tol)
            } else {
                va.len() == vb.len()
                    && va
                        .iter()
                        .zip(vb.iter())
                        .all(|(p, q)| approx_eq_pt3(*p, *q, tol))
            };
            let text_box_match = if host_snapped_annotation {
                tha.is_finite() && thb.is_finite() && twa.is_finite() && twb.is_finite()
            } else {
                approx_eq(*tha, *thb, tol) && approx_eq(*twa, *twb, tol)
            };
            let hookline_match = host_snapped_annotation || hla == hlb;
            verts_match
                && ctx_l.dim_style_name(*dsa) == ctx_r.dim_style_name(*dsb)
                && dim_overrides_equal(oa, ob, ctx_l, ctx_r, tol)
                && ara.is_some() == arb.is_some()
                && ata == atb
                && aha == ahb
                && hookline_match
                && hpa == hpb
                && spa == spb
                && approx_eq_pt3(*hda, *hdb, tol)
                && text_box_match
                && associative_shape_equal(asa.as_ref(), asb.as_ref())
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::MLeader {
                style_id: sia,
                leader_clusters: lca,
                content: cta,
                scale: sca,
                leader_type: lta,
                enable_landing: ela,
                enable_dogleg: eda,
                associative: asa,
                extrusion: exa,
            },
            EntityGeometry::MLeader {
                style_id: sib,
                leader_clusters: lcb,
                content: ctb,
                scale: scb,
                leader_type: ltb,
                enable_landing: elb,
                enable_dogleg: edb,
                associative: asb,
                extrusion: exb,
            },
        ) => {
            ctx_l.mleader_style_name(*sia) == ctx_r.mleader_style_name(*sib)
                && lca.len() == lcb.len()
                && lca.iter().zip(lcb.iter()).all(|(ca, cb)| {
                    approx_eq_pt3(ca.landing_point, cb.landing_point, tol)
                        && approx_eq_pt3(ca.dogleg_vector, cb.dogleg_vector, tol)
                        && approx_eq(ca.dogleg_length, cb.dogleg_length, tol)
                        && ca.lines.len() == cb.lines.len()
                        && ca.lines.iter().zip(cb.lines.iter()).all(|(la, lb)| {
                            la.vertices.len() == lb.vertices.len()
                                && la
                                    .vertices
                                    .iter()
                                    .zip(lb.vertices.iter())
                                    .all(|(p, q)| approx_eq_pt3(*p, *q, tol))
                        })
                })
                && mleader_content_equal(
                    cta,
                    ctb,
                    if *ela && *elb { lca.first() } else { None },
                    ctx_l,
                    ctx_r,
                    tol,
                )
                && approx_eq(*sca, *scb, tol)
                && lta == ltb
                && ela == elb
                && eda == edb
                && associative_shape_equal(asa.as_ref(), asb.as_ref())
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        (
            EntityGeometry::Table {
                style_id: sia,
                position: pa,
                direction: da,
                rows: ra,
                cols: ca,
                row_heights: rha,
                col_widths: cwa,
                flow_direction: fda,
                cells: csa,
                merges: msa,
                extrusion: exa,
            },
            EntityGeometry::Table {
                style_id: sib,
                position: pb,
                direction: db,
                rows: rb,
                cols: cb,
                row_heights: rhb,
                col_widths: cwb,
                flow_direction: fdb,
                cells: csb,
                merges: msb,
                extrusion: exb,
            },
        ) => {
            ctx_l.table_style_name(*sia) == ctx_r.table_style_name(*sib)
                && approx_eq_pt3(*pa, *pb, tol)
                && approx_eq_unit_dir3(*da, *db, tol, false)
                && ra == rb
                && ca == cb
                && rha.len() == rhb.len()
                && rha
                    .iter()
                    .zip(rhb.iter())
                    .all(|(x, y)| approx_eq(*x, *y, tol))
                && cwa.len() == cwb.len()
                && cwa
                    .iter()
                    .zip(cwb.iter())
                    .all(|(x, y)| approx_eq(*x, *y, tol))
                && fda == fdb
                && csa.len() == csb.len()
                && csa.iter().zip(csb.iter()).all(|(a, b)| {
                    a.row == b.row
                        && a.col == b.col
                        && table_cell_content_equal(&a.content, &b.content, ctx_l, ctx_r, tol)
                        && a.text_style_id.map(|s| ctx_l.text_style_name(s))
                            == b.text_style_id.map(|s| ctx_r.text_style_name(s))
                        && approx_eq_opt_f64(a.text_height, b.text_height, tol)
                        && a.text_color == b.text_color
                        && a.background_color == b.background_color
                        && a.alignment == b.alignment
                        && approx_eq_angle(a.rotation, b.rotation, tol)
                        && match (a.margins, b.margins) {
                            (None, None) => true,
                            (Some(ma), Some(mb)) => approx_eq_pt2(ma, mb, tol),
                            _ => false,
                        }
                        && a.border_mask == b.border_mask
                        && a.border_color == b.border_color
                        && a.border_lineweight == b.border_lineweight
                })
                && msa == msb
                && approx_eq_extrusion(*exa, *exb, tol)
        }
        _ => false,
    }
}

fn diff_extended_tables(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    options: &SemanticDiffOptions,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let tol = options.tol;

    // 1. DimStyles
    let mut ds_l: BTreeMap<String, &DimStyle> = BTreeMap::new();
    for ds in &ctx_l.doc.extended_tables.dim_styles {
        if options.ignore_unreferenced_tables && !ctx_l.ref_dim_styles.contains(&u64::from(ds.id.0))
        {
            continue;
        }
        ds_l.insert(resolve_str(ctx_l.doc, ds.name), ds);
    }
    let mut ds_r: BTreeMap<String, &DimStyle> = BTreeMap::new();
    for ds in &ctx_r.doc.extended_tables.dim_styles {
        if options.ignore_unreferenced_tables && !ctx_r.ref_dim_styles.contains(&u64::from(ds.id.0))
        {
            continue;
        }
        ds_r.insert(resolve_str(ctx_r.doc, ds.name), ds);
    }
    let mut ds_names = BTreeSet::new();
    ds_names.extend(ds_l.keys().cloned());
    ds_names.extend(ds_r.keys().cloned());
    for name in ds_names {
        match (ds_l.get(&name), ds_r.get(&name)) {
            (Some(_), None) => push_diff(
                entries,
                format!("extended_tables.dim_style[{name:?}]"),
                "removed".to_string(),
            ),
            (None, Some(_)) => push_diff(
                entries,
                format!("extended_tables.dim_style[{name:?}]"),
                "added".to_string(),
            ),
            (Some(a), Some(b)) => {
                let eq = ctx_l.text_style_name(a.text_style_id)
                    == ctx_r.text_style_name(b.text_style_id)
                    && a.dim_linetype_id.map(|id| ctx_l.linetype_name(id))
                        == b.dim_linetype_id.map(|id| ctx_r.linetype_name(id))
                    && a.ext1_linetype_id.map(|id| ctx_l.linetype_name(id))
                        == b.ext1_linetype_id.map(|id| ctx_r.linetype_name(id))
                    && a.ext2_linetype_id.map(|id| ctx_l.linetype_name(id))
                        == b.ext2_linetype_id.map(|id| ctx_r.linetype_name(id))
                    && a.arrow_block_1.map(|id| ctx_l.block_name(id))
                        == b.arrow_block_1.map(|id| ctx_r.block_name(id))
                    && a.arrow_block_2.map(|id| ctx_l.block_name(id))
                        == b.arrow_block_2.map(|id| ctx_r.block_name(id))
                    && a.leader_arrow_block.map(|id| ctx_l.block_name(id))
                        == b.leader_arrow_block.map(|id| ctx_r.block_name(id))
                    && approx_eq(a.text_height, b.text_height, tol)
                    && approx_eq(a.arrow_size, b.arrow_size, tol)
                    && approx_eq(a.ext_line_offset, b.ext_line_offset, tol)
                    && approx_eq(a.ext_line_extend, b.ext_line_extend, tol)
                    && approx_eq(a.text_gap, b.text_gap, tol)
                    && approx_eq(a.scale_factor, b.scale_factor, tol)
                    && approx_eq(a.linear_scale, b.linear_scale, tol)
                    && approx_eq(a.tick_size, b.tick_size, tol)
                    && approx_eq(a.center_mark_size, b.center_mark_size, tol)
                    && approx_eq(a.dim_line_increment, b.dim_line_increment, tol)
                    && approx_eq(a.rounding, b.rounding, tol)
                    && a.dim_line_color == b.dim_line_color
                    && a.ext_line_color == b.ext_line_color
                    && a.text_color == b.text_color
                    && a.dim_line_weight == b.dim_line_weight
                    && a.ext_line_weight == b.ext_line_weight
                    && a.linear_precision == b.linear_precision
                    && a.angular_precision == b.angular_precision
                    && a.linear_unit_format == b.linear_unit_format
                    && a.angular_unit_format == b.angular_unit_format
                    && a.zero_suppression == b.zero_suppression
                    && a.angular_zero_suppression == b.angular_zero_suppression
                    && a.decimal_separator == b.decimal_separator
                    && a.text_vertical_pos == b.text_vertical_pos
                    && a.text_horizontal_pos == b.text_horizontal_pos
                    && a.text_alignment_flags == b.text_alignment_flags
                    && a.suppress_flags == b.suppress_flags
                    && resolve_str(ctx_l.doc, a.post_fix) == resolve_str(ctx_r.doc, b.post_fix)
                    && a.alt_units_enabled == b.alt_units_enabled
                    && approx_eq(a.alt_scale, b.alt_scale, tol)
                    && a.alt_precision == b.alt_precision
                    && resolve_str(ctx_l.doc, a.alt_post_fix)
                        == resolve_str(ctx_r.doc, b.alt_post_fix);
                if !eq {
                    push_diff(
                        entries,
                        format!("extended_tables.dim_style[{name:?}]"),
                        "properties differ".to_string(),
                    );
                }
            }
            (None, None) => {}
        }
    }

    // 2. MLeaderStyles
    let mut ms_l: BTreeMap<String, &MLeaderStyle> = BTreeMap::new();
    for ms in &ctx_l.doc.extended_tables.mleader_styles {
        if options.ignore_unreferenced_tables && !ctx_l.ref_mleader_styles.contains(&ms.id) {
            continue;
        }
        ms_l.insert(resolve_str(ctx_l.doc, ms.name), ms);
    }
    let mut ms_r: BTreeMap<String, &MLeaderStyle> = BTreeMap::new();
    for ms in &ctx_r.doc.extended_tables.mleader_styles {
        if options.ignore_unreferenced_tables && !ctx_r.ref_mleader_styles.contains(&ms.id) {
            continue;
        }
        ms_r.insert(resolve_str(ctx_r.doc, ms.name), ms);
    }
    let mut ms_names = BTreeSet::new();
    ms_names.extend(ms_l.keys().cloned());
    ms_names.extend(ms_r.keys().cloned());
    for name in ms_names {
        match (ms_l.get(&name), ms_r.get(&name)) {
            (Some(_), None) => push_diff(
                entries,
                format!("extended_tables.mleader_style[{name:?}]"),
                "removed".to_string(),
            ),
            (None, Some(_)) => push_diff(
                entries,
                format!("extended_tables.mleader_style[{name:?}]"),
                "added".to_string(),
            ),
            (Some(a), Some(b)) => {
                let eq = ctx_l.text_style_name(a.text_style_id)
                    == ctx_r.text_style_name(b.text_style_id)
                    && a.arrow_block_id.map(|id| ctx_l.block_name(id))
                        == b.arrow_block_id.map(|id| ctx_r.block_name(id))
                    && a.content_block_id.map(|id| ctx_l.block_name(id))
                        == b.content_block_id.map(|id| ctx_r.block_name(id))
                    && a.leader_linetype_id.map(|id| ctx_l.linetype_name(id))
                        == b.leader_linetype_id.map(|id| ctx_r.linetype_name(id))
                    && a.leader_color == b.leader_color
                    && a.text_color == b.text_color
                    && a.leader_lineweight == b.leader_lineweight
                    && a.leader_type == b.leader_type
                    && a.content_type == b.content_type
                    && approx_eq(a.arrow_size, b.arrow_size, tol)
                    && approx_eq(a.text_height, b.text_height, tol)
                    && approx_eq(a.dogleg_length, b.dogleg_length, tol)
                    && approx_eq(a.landing_gap, b.landing_gap, tol)
                    && a.enable_landing == b.enable_landing
                    && a.enable_dogleg == b.enable_dogleg
                    && approx_eq(a.scale, b.scale, tol);
                if !eq {
                    push_diff(
                        entries,
                        format!("extended_tables.mleader_style[{name:?}]"),
                        "properties differ".to_string(),
                    );
                }
            }
            (None, None) => {}
        }
    }

    // 3. TableStyles
    let mut ts_l: BTreeMap<String, &TableStyle> = BTreeMap::new();
    for ts in &ctx_l.doc.extended_tables.table_styles {
        if options.ignore_unreferenced_tables && !ctx_l.ref_table_styles.contains(&ts.id) {
            continue;
        }
        ts_l.insert(resolve_str(ctx_l.doc, ts.name), ts);
    }
    let mut ts_r: BTreeMap<String, &TableStyle> = BTreeMap::new();
    for ts in &ctx_r.doc.extended_tables.table_styles {
        if options.ignore_unreferenced_tables && !ctx_r.ref_table_styles.contains(&ts.id) {
            continue;
        }
        ts_r.insert(resolve_str(ctx_r.doc, ts.name), ts);
    }
    let mut ts_names = BTreeSet::new();
    ts_names.extend(ts_l.keys().cloned());
    ts_names.extend(ts_r.keys().cloned());
    for name in ts_names {
        match (ts_l.get(&name), ts_r.get(&name)) {
            (Some(_), None) => push_diff(
                entries,
                format!("extended_tables.table_style[{name:?}]"),
                "removed".to_string(),
            ),
            (None, Some(_)) => push_diff(
                entries,
                format!("extended_tables.table_style[{name:?}]"),
                "added".to_string(),
            ),
            (Some(a), Some(b)) => {
                let eq = ctx_l.text_style_name(a.text_style_id)
                    == ctx_r.text_style_name(b.text_style_id)
                    && a.flow_direction == b.flow_direction
                    && approx_eq(a.horizontal_cell_margin, b.horizontal_cell_margin, tol)
                    && approx_eq(a.vertical_cell_margin, b.vertical_cell_margin, tol)
                    && a.title_suppressed == b.title_suppressed
                    && a.header_suppressed == b.header_suppressed
                    && approx_eq(a.title_text_height, b.title_text_height, tol)
                    && approx_eq(a.header_text_height, b.header_text_height, tol)
                    && approx_eq(a.data_text_height, b.data_text_height, tol)
                    && a.grid_color == b.grid_color
                    && a.text_color == b.text_color
                    && a.fill_color == b.fill_color;
                if !eq {
                    push_diff(
                        entries,
                        format!("extended_tables.table_style[{name:?}]"),
                        "properties differ".to_string(),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

/// Deferred post-pass verifying cross-entity `EntityId` references on matched v0.2 entities
/// (`ViewportClip::EntityRef`, `Leader.annotation_ref`, and `AssociativeBinding.anchors[].target_id`)
/// using the completed `id_remap` table.
fn verify_remapped_entity_refs(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    id_remap: &BTreeMap<EntityId, EntityId>,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    let mut left_by_id: BTreeMap<EntityId, &Entity> = BTreeMap::new();
    for ents in ctx_l.doc.spaces.values() {
        for e in ents {
            left_by_id.insert(e.common.entity_id, e);
        }
    }
    let mut right_by_id: BTreeMap<EntityId, &Entity> = BTreeMap::new();
    for ents in ctx_r.doc.spaces.values() {
        for e in ents {
            right_by_id.insert(e.common.entity_id, e);
        }
    }

    let remap_id = |lid: EntityId| -> EntityId { id_remap.get(&lid).copied().unwrap_or(lid) };

    for (&lid, &rid) in id_remap {
        let (Some(el), Some(er)) = (left_by_id.get(&lid), right_by_id.get(&rid)) else {
            continue;
        };
        match (&el.geometry, &er.geometry) {
            (
                EntityGeometry::Viewport {
                    clip: Some(ViewportClip::EntityRef(tl)),
                    ..
                },
                EntityGeometry::Viewport {
                    clip: Some(ViewportClip::EntityRef(tr)),
                    ..
                },
            ) => {
                if remap_id(*tl) != *tr {
                    push_diff(
                        entries,
                        format!("entity[{}].viewport.clip", lid.0),
                        format!(
                            "remapped clip entity mismatch: expected {}, got {}",
                            remap_id(*tl).0,
                            tr.0
                        ),
                    );
                }
            }
            (
                EntityGeometry::Leader {
                    annotation_ref: Some(tl),
                    associative: al,
                    ..
                },
                EntityGeometry::Leader {
                    annotation_ref: Some(tr),
                    associative: ar,
                    ..
                },
            ) => {
                if remap_id(*tl) != *tr {
                    push_diff(
                        entries,
                        format!("entity[{}].leader.annotation_ref", lid.0),
                        format!(
                            "remapped annotation_ref mismatch: expected {}, got {}",
                            remap_id(*tl).0,
                            tr.0
                        ),
                    );
                }
                check_remapped_associative(lid, al.as_ref(), ar.as_ref(), &remap_id, entries);
            }
            (
                EntityGeometry::Dimension {
                    associative: al, ..
                },
                EntityGeometry::Dimension {
                    associative: ar, ..
                },
            )
            | (
                EntityGeometry::Leader {
                    associative: al, ..
                },
                EntityGeometry::Leader {
                    associative: ar, ..
                },
            )
            | (
                EntityGeometry::MLeader {
                    associative: al, ..
                },
                EntityGeometry::MLeader {
                    associative: ar, ..
                },
            ) => {
                check_remapped_associative(lid, al.as_ref(), ar.as_ref(), &remap_id, entries);
            }
            _ => {}
        }
    }
}

fn check_remapped_associative(
    entity_id: EntityId,
    al: Option<&AssociativeBinding>,
    ar: Option<&AssociativeBinding>,
    remap_id: &impl Fn(EntityId) -> EntityId,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    if let (Some(bl), Some(br)) = (al, ar) {
        if bl.anchors.len() != br.anchors.len() {
            push_diff(
                entries,
                format!("entity[{}].associative", entity_id.0),
                format!(
                    "anchor count mismatch: {} vs {}",
                    bl.anchors.len(),
                    br.anchors.len()
                ),
            );
            return;
        }
        for (idx, (anc_l, anc_r)) in bl.anchors.iter().zip(br.anchors.iter()).enumerate() {
            if remap_id(anc_l.target_id) != anc_r.target_id {
                push_diff(
                    entries,
                    format!("entity[{}].associative.anchor[{idx}]", entity_id.0),
                    format!(
                        "remapped target_id mismatch: expected {}, got {}",
                        remap_id(anc_l.target_id).0,
                        anc_r.target_id.0
                    ),
                );
            }
        }
    }
}

fn approx_eq_opt_f64(a: Option<f64>, b: Option<f64>, tol: f64) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => approx_eq(x, y, tol),
        _ => false,
    }
}

fn approx_eq_unit_dir3(a: [f64; 3], b: [f64; 3], tol: f64, allow_opposite: bool) -> bool {
    let la = sqrt_f64(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
    let lb = sqrt_f64(b[0] * b[0] + b[1] * b[1] + b[2] * b[2]);
    if la <= 1e-12 || lb <= 1e-12 {
        return false;
    }
    let ua = [a[0] / la, a[1] / la, a[2] / la];
    let ub = [b[0] / lb, b[1] / lb, b[2] / lb];
    let same = approx_eq_pt3(ua, ub, tol);
    if same || !allow_opposite {
        same
    } else {
        approx_eq_pt3(ua, [-ub[0], -ub[1], -ub[2]], tol)
    }
}

fn associative_shape_equal(a: Option<&AssociativeBinding>, b: Option<&AssociativeBinding>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(al), Some(ar)) => {
            al.on_delete == ar.on_delete
                && al.on_target_modify == ar.on_target_modify
                && al.anchors.len() == ar.anchors.len()
                && al
                    .anchors
                    .iter()
                    .zip(ar.anchors.iter())
                    .all(|(x, y)| x.sub_element == y.sub_element)
        }
        _ => false,
    }
}

fn dim_overrides_equal(
    a: &DimStyleOverrides,
    b: &DimStyleOverrides,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
) -> bool {
    if a.mask != b.mask {
        return false;
    }
    let (Some(va), Some(vb)) = (a.values.as_deref(), b.values.as_deref()) else {
        return a.mask == 0 && b.mask == 0;
    };
    let m = a.mask;
    if (m & DIM_OVR_TEXT_STYLE_ID) != 0
        && ctx_l.text_style_name(va.text_style_id) != ctx_r.text_style_name(vb.text_style_id)
    {
        return false;
    }
    if (m & DIM_OVR_TEXT_HEIGHT) != 0 && !approx_eq(va.text_height, vb.text_height, tol) {
        return false;
    }
    if (m & DIM_OVR_ARROW_SIZE) != 0 && !approx_eq(va.arrow_size, vb.arrow_size, tol) {
        return false;
    }
    if (m & DIM_OVR_EXT_LINE_OFFSET) != 0 && !approx_eq(va.ext_line_offset, vb.ext_line_offset, tol)
    {
        return false;
    }
    if (m & DIM_OVR_EXT_LINE_EXTEND) != 0 && !approx_eq(va.ext_line_extend, vb.ext_line_extend, tol)
    {
        return false;
    }
    if (m & DIM_OVR_TEXT_GAP) != 0 && !approx_eq(va.text_gap, vb.text_gap, tol) {
        return false;
    }
    if (m & DIM_OVR_SCALE_FACTOR) != 0 && !approx_eq(va.scale_factor, vb.scale_factor, tol) {
        return false;
    }
    if (m & DIM_OVR_LINEAR_SCALE) != 0 && !approx_eq(va.linear_scale, vb.linear_scale, tol) {
        return false;
    }
    if (m & DIM_OVR_TICK_SIZE) != 0 && !approx_eq(va.tick_size, vb.tick_size, tol) {
        return false;
    }
    if (m & DIM_OVR_CENTER_MARK_SIZE) != 0
        && !approx_eq(va.center_mark_size, vb.center_mark_size, tol)
    {
        return false;
    }
    if (m & DIM_OVR_DIM_LINE_COLOR) != 0 && va.dim_line_color != vb.dim_line_color {
        return false;
    }
    if (m & DIM_OVR_EXT_LINE_COLOR) != 0 && va.ext_line_color != vb.ext_line_color {
        return false;
    }
    if (m & DIM_OVR_TEXT_COLOR) != 0 && va.text_color != vb.text_color {
        return false;
    }
    if (m & DIM_OVR_DIM_LINE_WEIGHT) != 0 && va.dim_line_weight != vb.dim_line_weight {
        return false;
    }
    if (m & DIM_OVR_EXT_LINE_WEIGHT) != 0 && va.ext_line_weight != vb.ext_line_weight {
        return false;
    }
    if (m & DIM_OVR_LINEAR_PRECISION) != 0 && va.linear_precision != vb.linear_precision {
        return false;
    }
    if (m & DIM_OVR_ANGULAR_PRECISION) != 0 && va.angular_precision != vb.angular_precision {
        return false;
    }
    if (m & DIM_OVR_LINEAR_UNIT_FORMAT) != 0 && va.linear_unit_format != vb.linear_unit_format {
        return false;
    }
    if (m & DIM_OVR_ANGULAR_UNIT_FORMAT) != 0 && va.angular_unit_format != vb.angular_unit_format {
        return false;
    }
    if (m & DIM_OVR_ZERO_SUPPRESSION) != 0 && va.zero_suppression != vb.zero_suppression {
        return false;
    }
    if (m & DIM_OVR_ANGULAR_ZERO_SUPPRESSION) != 0
        && va.angular_zero_suppression != vb.angular_zero_suppression
    {
        return false;
    }
    if (m & DIM_OVR_DECIMAL_SEPARATOR) != 0 && va.decimal_separator != vb.decimal_separator {
        return false;
    }
    if (m & DIM_OVR_TEXT_VERTICAL_POS) != 0 && va.text_vertical_pos != vb.text_vertical_pos {
        return false;
    }
    if (m & DIM_OVR_TEXT_HORIZONTAL_POS) != 0 && va.text_horizontal_pos != vb.text_horizontal_pos {
        return false;
    }
    if (m & DIM_OVR_TEXT_ALIGNMENT_FLAGS) != 0 && va.text_alignment_flags != vb.text_alignment_flags
    {
        return false;
    }
    if (m & DIM_OVR_SUPPRESS_FLAGS) != 0 && va.suppress_flags != vb.suppress_flags {
        return false;
    }
    if (m & DIM_OVR_POST_FIX) != 0
        && resolve_str(ctx_l.doc, va.post_fix) != resolve_str(ctx_r.doc, vb.post_fix)
    {
        return false;
    }
    if (m & DIM_OVR_ARROW_BLOCK_1) != 0
        && va.arrow_block_1.map(|id| ctx_l.block_name(id))
            != vb.arrow_block_1.map(|id| ctx_r.block_name(id))
    {
        return false;
    }
    if (m & DIM_OVR_ARROW_BLOCK_2) != 0
        && va.arrow_block_2.map(|id| ctx_l.block_name(id))
            != vb.arrow_block_2.map(|id| ctx_r.block_name(id))
    {
        return false;
    }
    if (m & DIM_OVR_DIM_LINETYPE_ID) != 0
        && va.dim_linetype_id.map(|id| ctx_l.linetype_name(id))
            != vb.dim_linetype_id.map(|id| ctx_r.linetype_name(id))
    {
        return false;
    }
    if (m & DIM_OVR_EXT1_LINETYPE_ID) != 0
        && va.ext1_linetype_id.map(|id| ctx_l.linetype_name(id))
            != vb.ext1_linetype_id.map(|id| ctx_r.linetype_name(id))
    {
        return false;
    }
    if (m & DIM_OVR_EXT2_LINETYPE_ID) != 0
        && va.ext2_linetype_id.map(|id| ctx_l.linetype_name(id))
            != vb.ext2_linetype_id.map(|id| ctx_r.linetype_name(id))
    {
        return false;
    }
    true
}

fn same_dim_line_xy(
    p_ref: [f64; 3],
    dla: [f64; 3],
    dlb: [f64; 3],
    nx: f64,
    ny: f64,
    tol: f64,
) -> bool {
    if !approx_eq(dla[2], dlb[2], tol) {
        return false;
    }
    let da = (dla[0] - p_ref[0]) * nx + (dla[1] - p_ref[1]) * ny;
    let db = (dlb[0] - p_ref[0]) * nx + (dlb[1] - p_ref[1]) * ny;
    approx_eq(da, db, tol)
}

fn same_arc_radius_xy(center: [f64; 3], apa: [f64; 3], apb: [f64; 3], tol: f64) -> bool {
    if !approx_eq(apa[2], apb[2], tol) {
        return false;
    }
    let ra = sqrt_f64(
        (apa[0] - center[0]) * (apa[0] - center[0]) + (apa[1] - center[1]) * (apa[1] - center[1]),
    );
    let rb = sqrt_f64(
        (apb[0] - center[0]) * (apb[0] - center[0]) + (apb[1] - center[1]) * (apb[1] - center[1]),
    );
    approx_eq(ra, rb, tol)
}

fn intersect_lines_xy(a1: [f64; 3], a2: [f64; 3], b1: [f64; 3], b2: [f64; 3]) -> Option<[f64; 3]> {
    let dax = a2[0] - a1[0];
    let day = a2[1] - a1[1];
    let dbx = b2[0] - b1[0];
    let dby = b2[1] - b1[1];
    let denom = dax * dby - day * dbx;
    if abs_f64(denom) <= 1e-12 {
        return None;
    }
    let t = ((b1[0] - a1[0]) * dby - (b1[1] - a1[1]) * dbx) / denom;
    Some([a1[0] + t * dax, a1[1] + t * day, a1[2]])
}

fn dim_kind_equal(a: &DimensionKind, b: &DimensionKind, auto_text_pos: bool, tol: f64) -> bool {
    match (a, b) {
        (
            DimensionKind::Linear {
                def_point_1: p1a,
                def_point_2: p2a,
                dim_line_point: dla,
                rotation: ra,
                oblique_angle: oa,
            },
            DimensionKind::Linear {
                def_point_1: p1b,
                def_point_2: p2b,
                dim_line_point: dlb,
                rotation: rb,
                oblique_angle: ob,
            },
        ) => {
            let (sr, cr) = sin_cos_f64(*ra);
            approx_eq_pt3(*p1a, *p1b, tol)
                && approx_eq_pt3(*p2a, *p2b, tol)
                && same_dim_line_xy(*p2a, *dla, *dlb, -sr, cr, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && approx_eq_angle(*oa, *ob, tol)
        }
        (
            DimensionKind::Aligned {
                def_point_1: p1a,
                def_point_2: p2a,
                dim_line_point: dla,
                oblique_angle: oa,
            },
            DimensionKind::Aligned {
                def_point_1: p1b,
                def_point_2: p2b,
                dim_line_point: dlb,
                oblique_angle: ob,
            },
        ) => {
            let dx = p2a[0] - p1a[0];
            let dy = p2a[1] - p1a[1];
            let len = sqrt_f64(dx * dx + dy * dy);
            let dl_match = if len > 1e-12 {
                same_dim_line_xy(*p1a, *dla, *dlb, -dy / len, dx / len, tol)
            } else {
                approx_eq_pt3(*dla, *dlb, tol)
            };
            approx_eq_pt3(*p1a, *p1b, tol)
                && approx_eq_pt3(*p2a, *p2b, tol)
                && dl_match
                && approx_eq_angle(*oa, *ob, tol)
        }
        (
            DimensionKind::Angular {
                line1_start: a1,
                line1_end: a2,
                line2_start: a3,
                line2_end: a4,
                arc_point: a5,
            },
            DimensionKind::Angular {
                line1_start: b1,
                line1_end: b2,
                line2_start: b3,
                line2_end: b4,
                arc_point: b5,
            },
        ) => {
            let arc_match = match intersect_lines_xy(*a1, *a2, *a3, *a4) {
                Some(center) => same_arc_radius_xy(center, *a5, *b5, tol),
                None => approx_eq_pt3(*a5, *b5, tol),
            };
            approx_eq_pt3(*a1, *b1, tol)
                && approx_eq_pt3(*a2, *b2, tol)
                && approx_eq_pt3(*a3, *b3, tol)
                && approx_eq_pt3(*a4, *b4, tol)
                && arc_match
        }
        (
            DimensionKind::Angular3P {
                vertex: va,
                point_1: p1a,
                point_2: p2a,
                arc_point: apa,
            },
            DimensionKind::Angular3P {
                vertex: vb,
                point_1: p1b,
                point_2: p2b,
                arc_point: apb,
            },
        ) => {
            approx_eq_pt3(*va, *vb, tol)
                && approx_eq_pt3(*p1a, *p1b, tol)
                && approx_eq_pt3(*p2a, *p2b, tol)
                && same_arc_radius_xy(*va, *apa, *apb, tol)
        }
        (
            DimensionKind::Diameter {
                chord_point_1: a1,
                chord_point_2: a2,
                leader_length: la,
            },
            DimensionKind::Diameter {
                chord_point_1: b1,
                chord_point_2: b2,
                leader_length: lb,
            },
        ) => {
            let ll_match = approx_eq(*la, *lb, tol)
                || (auto_text_pos && (abs_f64(*la) <= tol || abs_f64(*lb) <= tol));
            approx_eq_pt3(*a1, *b1, tol) && approx_eq_pt3(*a2, *b2, tol) && ll_match
        }
        (
            DimensionKind::Radius {
                center: ca,
                chord_point: pa,
                leader_length: la,
            },
            DimensionKind::Radius {
                center: cb,
                chord_point: pb,
                leader_length: lb,
            },
        ) => {
            let ll_match = approx_eq(*la, *lb, tol)
                || (auto_text_pos && (abs_f64(*la) <= tol || abs_f64(*lb) <= tol));
            approx_eq_pt3(*ca, *cb, tol) && approx_eq_pt3(*pa, *pb, tol) && ll_match
        }
        (
            DimensionKind::Ordinate {
                feature_point: fa,
                leader_end: la,
                is_x_datum: xa,
                origin: oa,
            },
            DimensionKind::Ordinate {
                feature_point: fb,
                leader_end: lb,
                is_x_datum: xb,
                origin: ob,
            },
        ) => {
            approx_eq_pt3(*fa, *fb, tol)
                && approx_eq_pt3(*la, *lb, tol)
                && xa == xb
                && approx_eq_pt3(*oa, *ob, tol)
        }
        (
            DimensionKind::ArcLength {
                center: ca,
                point_1: p1a,
                point_2: p2a,
                arc_point: apa,
                is_partial: ipa,
            },
            DimensionKind::ArcLength {
                center: cb,
                point_1: p1b,
                point_2: p2b,
                arc_point: apb,
                is_partial: ipb,
            },
        ) => {
            approx_eq_pt3(*ca, *cb, tol)
                && approx_eq_pt3(*p1a, *p1b, tol)
                && approx_eq_pt3(*p2a, *p2b, tol)
                && same_arc_radius_xy(*ca, *apa, *apb, tol)
                && ipa == ipb
        }
        _ => false,
    }
}

fn viewport_clip_equal_ignoring_id(
    a: Option<&ViewportClip>,
    b: Option<&ViewportClip>,
    tol: f64,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(ViewportClip::EntityRef(_)), Some(ViewportClip::EntityRef(_))) => true,
        (
            Some(ViewportClip::InlineLoop {
                vertices: va,
                bulges: ba,
            }),
            Some(ViewportClip::InlineLoop {
                vertices: vb,
                bulges: bb,
            }),
        ) => {
            va.len() == vb.len()
                && va
                    .iter()
                    .zip(vb.iter())
                    .all(|(p, q)| approx_eq_pt2(*p, *q, tol))
                && sparse_bulges_equal(ba, bb, tol)
        }
        _ => false,
    }
}

fn viewport_layer_overrides_equal(
    a: &[crate::schema::ViewportLayerOverride],
    b: &[crate::schema::ViewportLayerOverride],
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let map_a: BTreeMap<String, &crate::schema::ViewportLayerOverride> = a
        .iter()
        .map(|o| (ctx_l.layer_name(o.layer_id), o))
        .collect();
    let map_b: BTreeMap<String, &crate::schema::ViewportLayerOverride> = b
        .iter()
        .map(|o| (ctx_r.layer_name(o.layer_id), o))
        .collect();
    map_a.len() == map_b.len()
        && map_a.iter().zip(map_b.iter()).all(|((ka, oa), (kb, ob))| {
            ka == kb
                && oa.frozen == ob.frozen
                && oa.color == ob.color
                && oa.linetype_id.map(|id| ctx_l.linetype_name(id))
                    == ob.linetype_id.map(|id| ctx_r.linetype_name(id))
                && oa.lineweight == ob.lineweight
                && oa.transparency == ob.transparency
        })
}

fn mleader_content_equal(
    a: &MLeaderContent,
    b: &MLeaderContent,
    landing_cluster: Option<&crate::schema::MLeaderCluster>,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
) -> bool {
    match (a, b) {
        (MLeaderContent::None, MLeaderContent::None) => true,
        (
            MLeaderContent::MText {
                position: pa,
                direction: da,
                text: ta,
                text_style_id: tsa,
                text_height: tha,
                width: wa,
                rotation: ra,
                attachment: aa,
                color: ca,
            },
            MLeaderContent::MText {
                position: pb,
                direction: db,
                text: tb,
                text_style_id: tsb,
                text_height: thb,
                width: wb,
                rotation: rb,
                attachment: ab,
                color: cb,
            },
        ) => {
            // Host CAD engines rigidly derive MLeader MText anchor from
            // landing_point + dogleg + landing_gap + font vertical attachment when landing is enabled.
            let pos_match = match landing_cluster {
                Some(cl) => {
                    let bound = abs_f64(cl.dogleg_length)
                        + (abs_f64(*tha).max(abs_f64(*thb)) * 4.0).max(10.0)
                        + tol;
                    let da_xy = sqrt_f64(
                        (pa[0] - cl.landing_point[0]) * (pa[0] - cl.landing_point[0])
                            + (pa[1] - cl.landing_point[1]) * (pa[1] - cl.landing_point[1]),
                    );
                    let db_xy = sqrt_f64(
                        (pb[0] - cl.landing_point[0]) * (pb[0] - cl.landing_point[0])
                            + (pb[1] - cl.landing_point[1]) * (pb[1] - cl.landing_point[1]),
                    );
                    approx_eq(pa[2], pb[2], tol) && da_xy <= bound && db_xy <= bound
                }
                None => approx_eq_pt3(*pa, *pb, tol),
            };
            pos_match
                && approx_eq_pt3(*da, *db, tol)
                && resolve_str(ctx_l.doc, *ta) == resolve_str(ctx_r.doc, *tb)
                && ctx_l.text_style_name(*tsa) == ctx_r.text_style_name(*tsb)
                && approx_eq(*tha, *thb, tol)
                && approx_eq(*wa, *wb, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && aa == ab
                && ca == cb
        }
        (
            MLeaderContent::Block {
                block_id: bia,
                position: pa,
                scale: sca,
                rotation: ra,
                color: ca,
                attributes: ata,
            },
            MLeaderContent::Block {
                block_id: bib,
                position: pb,
                scale: scb,
                rotation: rb,
                color: cb,
                attributes: atb,
            },
        ) => {
            ctx_l.block_name(*bia) == ctx_r.block_name(*bib)
                && approx_eq_pt3(*pa, *pb, tol)
                && approx_eq_pt3(*sca, *scb, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && ca == cb
                && ata.len() == atb.len()
                && ata.iter().zip(atb.iter()).all(|(&(t1, v1), &(t2, v2))| {
                    resolve_str(ctx_l.doc, t1) == resolve_str(ctx_r.doc, t2)
                        && resolve_str(ctx_l.doc, v1) == resolve_str(ctx_r.doc, v2)
                })
        }
        _ => false,
    }
}

fn table_cell_content_equal(
    a: &TableCellContent,
    b: &TableCellContent,
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    tol: f64,
) -> bool {
    match (a, b) {
        (TableCellContent::Empty, TableCellContent::Empty) => true,
        (TableCellContent::Text(ta), TableCellContent::Text(tb)) => {
            resolve_str(ctx_l.doc, *ta) == resolve_str(ctx_r.doc, *tb)
        }
        (
            TableCellContent::Block {
                block_id: bia,
                scale: sa,
                rotation: ra,
                auto_fit: afa,
            },
            TableCellContent::Block {
                block_id: bib,
                scale: sb,
                rotation: rb,
                auto_fit: afb,
            },
        ) => {
            ctx_l.block_name(*bia) == ctx_r.block_name(*bib)
                && approx_eq(*sa, *sb, tol)
                && approx_eq_angle(*ra, *rb, tol)
                && afa == afb
        }
        _ => false,
    }
}

fn sparse_bulges_equal(a: &[(u32, f64)], b: &[(u32, f64)], tol: f64) -> bool {
    let mut map_a = BTreeMap::new();
    for &(idx, val) in a {
        if !approx_eq(val, 0.0, tol) {
            map_a.insert(idx, val);
        }
    }
    let mut map_b = BTreeMap::new();
    for &(idx, val) in b {
        if !approx_eq(val, 0.0, tol) {
            map_b.insert(idx, val);
        }
    }
    map_a.len() == map_b.len()
        && map_a
            .iter()
            .zip(&map_b)
            .all(|((ka, va), (kb, vb))| ka == kb && approx_eq(*va, *vb, tol))
}

fn sparse_widths_equal(a: &[(u32, f64, f64)], b: &[(u32, f64, f64)], tol: f64) -> bool {
    let mut map_a = BTreeMap::new();
    for &(idx, sw, ew) in a {
        if !approx_eq(sw, 0.0, tol) || !approx_eq(ew, 0.0, tol) {
            map_a.insert(idx, (sw, ew));
        }
    }
    let mut map_b = BTreeMap::new();
    for &(idx, sw, ew) in b {
        if !approx_eq(sw, 0.0, tol) || !approx_eq(ew, 0.0, tol) {
            map_b.insert(idx, (sw, ew));
        }
    }
    map_a.len() == map_b.len()
        && map_a
            .iter()
            .zip(&map_b)
            .all(|((ka, (sa, ea)), (kb, (sb, eb)))| {
                ka == kb && approx_eq(*sa, *sb, tol) && approx_eq(*ea, *eb, tol)
            })
}

fn hatch_loop_equal(a: &HatchLoop, b: &HatchLoop, tol: f64) -> bool {
    a.vertices.len() == b.vertices.len()
        && a.vertices
            .iter()
            .zip(&b.vertices)
            .all(|(&p, &q)| approx_eq_pt2(p, q, tol))
        && sparse_bulges_equal(&a.bulges, &b.bulges, tol)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CanonicalRef {
    Layer(String, u8),
    BlockDef(String, u8),
    Linetype(String, u8),
    TextStyle(String, u8),
    DimStyle(String, u8),
    TableStyle(String, u8),
    MLeaderStyle(String, u8),
    Entity(u64, u8),
    Raw(u8, u8, u64),
}

fn canonicalize_refs(
    refs: &[TypedRef],
    ctx: &DocContext<'_>,
    id_remap: Option<&BTreeMap<EntityId, EntityId>>,
) -> Vec<CanonicalRef> {
    let mut out: Vec<CanonicalRef> = refs
        .iter()
        .map(|r| {
            let s = r.strength.to_u8();
            match r.kind {
                RefKind::Layer => {
                    CanonicalRef::Layer(ctx.layer_name(LayerId(r.target_id as u32)), s)
                }
                RefKind::BlockDef => {
                    CanonicalRef::BlockDef(ctx.block_name(BlockId(r.target_id as u32)), s)
                }
                RefKind::Linetype => {
                    CanonicalRef::Linetype(ctx.linetype_name(LinetypeId(r.target_id as u32)), s)
                }
                RefKind::TextStyle => {
                    CanonicalRef::TextStyle(ctx.text_style_name(TextStyleId(r.target_id as u32)), s)
                }
                RefKind::DimStyle => {
                    if let Ok(raw) = u32::try_from(r.target_id) {
                        if let Some(name) = ctx.dim_style_names.get(&DimStyleId(raw)) {
                            return CanonicalRef::DimStyle(name.clone(), s);
                        }
                    }
                    CanonicalRef::Raw(r.kind.to_u8(), s, r.target_id)
                }
                RefKind::TableStyle => CanonicalRef::TableStyle(
                    ctx.table_style_name(TableStyleId(r.target_id as u32)),
                    s,
                ),
                RefKind::MLeaderStyle => CanonicalRef::MLeaderStyle(
                    ctx.mleader_style_name(MLeaderStyleId(r.target_id as u32)),
                    s,
                ),
                RefKind::Entity => {
                    let mapped = id_remap
                        .and_then(|m| m.get(&EntityId(r.target_id)).copied())
                        .map_or(r.target_id, EntityId::get);
                    CanonicalRef::Entity(mapped, s)
                }
                other => CanonicalRef::Raw(other.to_u8(), s, r.target_id),
            }
        })
        .collect();
    out.sort();
    out
}

fn diff_custom_entities(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    id_remap: &BTreeMap<EntityId, EntityId>,
    tol: f64,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    type Key = (String, u16, u16, CanonicalSpace, u64);
    let mut map_l: BTreeMap<Key, &CustomEntityEnvelope> = BTreeMap::new();
    for ce in &ctx_l.doc.extensions.custom_entities {
        let (name, vmaj, vmin) = ctx_l.ext_name_ver(ce.extension_id);
        let mapped_eid = id_remap.get(&ce.entity_id).copied().unwrap_or(ce.entity_id);
        let key = (name, vmaj, vmin, ctx_l.space_key(ce.space_id), mapped_eid.0);
        map_l.insert(key, ce);
    }

    let mut map_r: BTreeMap<Key, &CustomEntityEnvelope> = BTreeMap::new();
    for ce in &ctx_r.doc.extensions.custom_entities {
        let (name, vmaj, vmin) = ctx_r.ext_name_ver(ce.extension_id);
        let key = (
            name,
            vmaj,
            vmin,
            ctx_r.space_key(ce.space_id),
            ce.entity_id.0,
        );
        map_r.insert(key, ce);
    }

    let mut keys = BTreeSet::new();
    keys.extend(map_l.keys().cloned());
    keys.extend(map_r.keys().cloned());

    for key in keys {
        let path = format!(
            "custom_entity[{}@v{}.{}:{}:{}]",
            key.0, key.1, key.2, key.3, key.4
        );
        match (map_l.get(&key), map_r.get(&key)) {
            (Some(_), None) => push_diff(entries, path, "removed".to_string()),
            (None, Some(_)) => push_diff(entries, path, "added".to_string()),
            (Some(a), Some(b)) => {
                // Byte-for-byte payload comparison (never approximated by tol).
                if a.payload_bytes != b.payload_bytes {
                    push_diff(
                        entries,
                        format!("{path}.payload_bytes"),
                        format!(
                            "byte payload mismatch (len {} vs {})",
                            a.payload_bytes.len(),
                            b.payload_bytes.len()
                        ),
                    );
                }
                if ctx_l.layer_name(a.layer_id) != ctx_r.layer_name(b.layer_id) {
                    push_diff(
                        entries,
                        format!("{path}.layer"),
                        format!(
                            "{:?} -> {:?}",
                            ctx_l.layer_name(a.layer_id),
                            ctx_r.layer_name(b.layer_id)
                        ),
                    );
                }
                if a.flags != b.flags {
                    push_diff(
                        entries,
                        format!("{path}.flags"),
                        format!("0x{:04x} -> 0x{:04x}", a.flags, b.flags),
                    );
                }
                if a.transform_policy != b.transform_policy {
                    push_diff(
                        entries,
                        format!("{path}.transform_policy"),
                        format!("{:?} -> {:?}", a.transform_policy, b.transform_policy),
                    );
                }
                if a.proxy_geometry_ref != b.proxy_geometry_ref {
                    push_diff(
                        entries,
                        format!("{path}.proxy_geometry_ref"),
                        format!("{:?} -> {:?}", a.proxy_geometry_ref, b.proxy_geometry_ref),
                    );
                }
                if !approx_eq_aabb(&a.aabb, &b.aabb, tol) {
                    push_diff(
                        entries,
                        format!("{path}.aabb"),
                        format!("{:?} -> {:?}", a.aabb, b.aabb),
                    );
                }
                if !a
                    .envelope_transform
                    .iter()
                    .zip(&b.envelope_transform)
                    .all(|(&x, &y)| approx_eq(x, y, tol))
                {
                    push_diff(
                        entries,
                        format!("{path}.envelope_transform"),
                        "transform matrix differs".to_string(),
                    );
                }
                let refs_a = canonicalize_refs(&a.refs, ctx_l, Some(id_remap));
                let refs_b = canonicalize_refs(&b.refs, ctx_r, None);
                if refs_a != refs_b {
                    push_diff(
                        entries,
                        format!("{path}.refs"),
                        "typed references differ".to_string(),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CanonicalBindingKey {
    DocumentScoped,
    EntityAttached(u64),
    MultiEntityAttached(Vec<u64>),
}

fn canonical_binding_key(
    binding: &BindingKind,
    id_remap: Option<&BTreeMap<EntityId, EntityId>>,
) -> CanonicalBindingKey {
    match binding {
        BindingKind::DocumentScoped => CanonicalBindingKey::DocumentScoped,
        BindingKind::EntityAttached { target_id, .. } => {
            let mapped = id_remap
                .and_then(|m| m.get(target_id).copied())
                .unwrap_or(*target_id);
            CanonicalBindingKey::EntityAttached(mapped.0)
        }
        BindingKind::MultiEntityAttached { target_ids, .. } => {
            let mapped = target_ids
                .iter()
                .map(|id| id_remap.and_then(|m| m.get(id).copied()).unwrap_or(*id).0)
                .collect();
            CanonicalBindingKey::MultiEntityAttached(mapped)
        }
    }
}

fn diff_extension_records(
    ctx_l: &DocContext<'_>,
    ctx_r: &DocContext<'_>,
    id_remap: &BTreeMap<EntityId, EntityId>,
    entries: &mut Vec<SemanticDiffEntry>,
) {
    type Key = (String, u16, u16, CanonicalBindingKey, u64);
    let mut map_l: BTreeMap<Key, &ExtensionRecord> = BTreeMap::new();
    for rec in &ctx_l.doc.extensions.records {
        let (name, vmaj, vmin) = ctx_l.ext_name_ver(rec.extension_id);
        let bkey = canonical_binding_key(&rec.binding, Some(id_remap));
        map_l.insert((name, vmaj, vmin, bkey, rec.record_id), rec);
    }

    let mut map_r: BTreeMap<Key, &ExtensionRecord> = BTreeMap::new();
    for rec in &ctx_r.doc.extensions.records {
        let (name, vmaj, vmin) = ctx_r.ext_name_ver(rec.extension_id);
        let bkey = canonical_binding_key(&rec.binding, None);
        map_r.insert((name, vmaj, vmin, bkey, rec.record_id), rec);
    }

    let mut keys = BTreeSet::new();
    keys.extend(map_l.keys().cloned());
    keys.extend(map_r.keys().cloned());

    for key in keys {
        let path = format!("extension_record[{}@v{}.{}:{}]", key.0, key.1, key.2, key.4);
        match (map_l.get(&key), map_r.get(&key)) {
            (Some(_), None) => push_diff(entries, path, "removed".to_string()),
            (None, Some(_)) => push_diff(entries, path, "added".to_string()),
            (Some(a), Some(b)) => {
                match (&a.binding, &b.binding) {
                    (
                        BindingKind::EntityAttached {
                            on_delete: od_a,
                            on_target_modify: om_a,
                            target_fingerprint: fp_a,
                            ..
                        },
                        BindingKind::EntityAttached {
                            on_delete: od_b,
                            on_target_modify: om_b,
                            target_fingerprint: fp_b,
                            ..
                        },
                    ) => {
                        if od_a != od_b {
                            push_diff(
                                entries,
                                format!("{path}.binding.on_delete"),
                                format!("{od_a:?} -> {od_b:?}"),
                            );
                        }
                        if om_a != om_b {
                            push_diff(
                                entries,
                                format!("{path}.binding.on_target_modify"),
                                format!("{om_a:?} -> {om_b:?}"),
                            );
                        }
                        if fp_a != fp_b {
                            push_diff(
                                entries,
                                format!("{path}.binding.target_fingerprint"),
                                format!("0x{fp_a:016x} -> 0x{fp_b:016x}"),
                            );
                        }
                    }
                    (
                        BindingKind::MultiEntityAttached {
                            on_any_delete: od_a,
                            on_target_modify: om_a,
                            target_fingerprints: fp_a,
                            ..
                        },
                        BindingKind::MultiEntityAttached {
                            on_any_delete: od_b,
                            on_target_modify: om_b,
                            target_fingerprints: fp_b,
                            ..
                        },
                    ) => {
                        if od_a != od_b {
                            push_diff(
                                entries,
                                format!("{path}.binding.on_any_delete"),
                                format!("{od_a:?} -> {od_b:?}"),
                            );
                        }
                        if om_a != om_b {
                            push_diff(
                                entries,
                                format!("{path}.binding.on_target_modify"),
                                format!("{om_a:?} -> {om_b:?}"),
                            );
                        }
                        if fp_a != fp_b {
                            push_diff(
                                entries,
                                format!("{path}.binding.target_fingerprints"),
                                format!("{fp_a:?} -> {fp_b:?}"),
                            );
                        }
                    }
                    (BindingKind::DocumentScoped, BindingKind::DocumentScoped) => {}
                    _ => {
                        push_diff(
                            entries,
                            format!("{path}.binding"),
                            "binding kind mismatch".to_string(),
                        );
                    }
                }
                // Byte-for-byte payload comparison (never approximated by tol).
                if a.payload_bytes != b.payload_bytes {
                    push_diff(
                        entries,
                        format!("{path}.payload_bytes"),
                        format!(
                            "byte payload mismatch (len {} vs {})",
                            a.payload_bytes.len(),
                            b.payload_bytes.len()
                        ),
                    );
                }
                if a.flags != b.flags {
                    push_diff(
                        entries,
                        format!("{path}.flags"),
                        format!("0x{:04x} -> 0x{:04x}", a.flags, b.flags),
                    );
                }
                let refs_a = canonicalize_refs(&a.refs, ctx_l, Some(id_remap));
                let refs_b = canonicalize_refs(&b.refs, ctx_r, None);
                if refs_a != refs_b {
                    push_diff(
                        entries,
                        format!("{path}.refs"),
                        "typed references differ".to_string(),
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_blobs(left: &Document, right: &Document, entries: &mut Vec<SemanticDiffEntry>) {
    let mut keys = BTreeSet::new();
    keys.extend(left.blobs.keys().copied());
    keys.extend(right.blobs.keys().copied());
    for bid in keys {
        match (left.blobs.get(&bid), right.blobs.get(&bid)) {
            (Some(a), None) => push_diff(
                entries,
                format!("blob[{bid}]"),
                format!("removed (len={})", a.len()),
            ),
            (None, Some(b)) => push_diff(
                entries,
                format!("blob[{bid}]"),
                format!("added (len={})", b.len()),
            ),
            (Some(a), Some(b)) if a != b => push_diff(
                entries,
                format!("blob[{bid}]"),
                format!("byte payload mismatch (len {} vs {})", a.len(), b.len()),
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::container::{CodecId, ExtensionDecl};
    use crate::extensions::{OnDeletePolicy, OnTargetModifyPolicy, TransformPolicy};
    use crate::schema::IdGenerator;
    use crate::tables::{Color, LayerFlags, Units};
    use crate::writer::SnapshotWriteOptions;

    fn make_base_doc() -> Document {
        let mut doc = Document::new();
        doc.metadata.units = Units::Millimeters;
        let l0 = doc.strings.intern("0").unwrap();
        let lt0 = doc.strings.intern("CONTINUOUS").unwrap();
        let ltd = doc.strings.intern("Solid").unwrap();
        let model = doc.strings.intern("Model").unwrap();
        doc.tables.linetypes.push(Linetype {
            id: LinetypeId(0),
            name: lt0,
            description: ltd,
            dashes: Vec::new(),
        });
        doc.tables.layers.push(Layer {
            id: LayerId(0),
            name: l0,
            color: Color::Index(7),
            linetype_id: LinetypeId(0),
            lineweight: 25,
            flags: LayerFlags::PLOTTABLE,
        });
        doc.tables.layouts.push(Layout {
            space_id: SpaceId(0),
            name: model,
            kind: LayoutKind::ModelSpace,
            extents: Aabb3::new([0.0, 0.0, 0.0], [100.0, 100.0, 0.0]).unwrap(),
            active: true,
        });
        doc
    }

    #[test]
    fn rejects_invalid_tolerance() {
        let a = make_base_doc();
        let b = make_base_doc();
        for bad in [-1e-9, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let opts = SemanticDiffOptions {
                tol: bad,
                ..SemanticDiffOptions::default()
            };
            assert!(diff_documents_semantic(&a, &b, &opts).is_err());
        }
    }

    #[test]
    fn passes_on_permuted_table_ids_extrusion_angles_tol_and_monotonic_draw_order() {
        let mut left = make_base_doc();
        let mut right = Document::new();
        right.metadata.units = Units::Millimeters;

        // Permute table IDs on right: LinetypeId(42), LayerId(99), SpaceId(7).
        let r_lt = right.strings.intern("CONTINUOUS").unwrap();
        let r_ltd = right.strings.intern("Solid").unwrap();
        let r_l0 = right.strings.intern("0").unwrap();
        let r_model = right.strings.intern("Model").unwrap();
        right.tables.linetypes.push(Linetype {
            id: LinetypeId(42),
            name: r_lt,
            description: r_ltd,
            dashes: Vec::new(),
        });
        right.tables.layers.push(Layer {
            id: LayerId(99),
            name: r_l0,
            color: Color::Index(7),
            linetype_id: LinetypeId(42),
            lineweight: 25,
            flags: LayerFlags::PLOTTABLE,
        });
        right.tables.layouts.push(Layout {
            space_id: SpaceId(7),
            name: r_model,
            kind: LayoutKind::ModelSpace,
            extents: Aabb3::new([0.0, 0.0, 0.0], [100.0, 100.0, 0.0]).unwrap(),
            active: true,
        });

        // Add timestamps that differ; should be ignored by default.
        let tk = left.strings.intern("modified_at_unix_ms").unwrap();
        let tv = left.strings.intern("1000").unwrap();
        left.metadata.properties.insert(tk, tv);
        let rtk = right.strings.intern("modified_at_unix_ms").unwrap();
        let rtv = right.strings.intern("9999").unwrap();
        right.metadata.properties.insert(rtk, rtv);

        let mut ids = IdGenerator::new(1);
        let e1 = ids.next_id();
        let e2 = ids.next_id();

        left.spaces.entry(SpaceId(0)).or_default().extend([
            Entity {
                common: CommonProps::new(e1, 10, LayerId(0)),
                geometry: EntityGeometry::Arc {
                    center: [10.0, 20.0, -0.0],
                    radius: 5.0,
                    start_angle: 0.25,
                    end_angle: 1.5,
                    extrusion: None,
                },
            },
            Entity {
                common: CommonProps::new(e2, 20, LayerId(0)),
                geometry: EntityGeometry::Line {
                    start: [0.0, 0.0, 0.0],
                    end: [10.0, 0.0, 0.0],
                },
            },
        ]);

        // Right: extrusion Some([0,0,1]), angles shifted by 2*pi, coord perturbed by 5e-10,
        // monotonic draw_order re-indexed 10,20 -> 1,2.
        right.spaces.entry(SpaceId(7)).or_default().extend([
            Entity {
                common: CommonProps::new(e1, 1, LayerId(99)),
                geometry: EntityGeometry::Arc {
                    center: [10.0 + 5e-10, 20.0 - 5e-10, 0.0],
                    radius: 5.0,
                    start_angle: 0.25 + TAU,
                    end_angle: 1.5 - TAU,
                    extrusion: Some([0.0, 0.0, 1.0]),
                },
            },
            Entity {
                common: CommonProps::new(e2, 2, LayerId(99)),
                geometry: EntityGeometry::Line {
                    start: [0.0, 0.0, 0.0],
                    end: [10.0 + 5e-10, 0.0, 0.0],
                },
            },
        ]);

        let (bytes_l, _) = left
            .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
            .unwrap();
        let (bytes_r, _) = right
            .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
            .unwrap();

        let report = diff_containers_semantic(
            &bytes_l,
            &bytes_r,
            &Limits::default(),
            &SemanticDiffOptions::default(),
        )
        .unwrap();
        assert!(report.is_empty(), "unexpected diffs: {:?}", report.entries);
    }

    #[test]
    fn fails_on_coord_exceeding_tol_draw_order_swap_and_extension_bit_flip() {
        let mut left = make_base_doc();
        let mut ids = IdGenerator::new(10);
        let e1 = ids.next_id();
        let e2 = ids.next_id();

        left.spaces.entry(SpaceId(0)).or_default().extend([
            Entity {
                common: CommonProps::new(e1, 1, LayerId(0)),
                geometry: EntityGeometry::Point([1.0, 2.0, 3.0]),
            },
            Entity {
                common: CommonProps::new(e2, 2, LayerId(0)),
                geometry: EntityGeometry::Point([4.0, 5.0, 6.0]),
            },
        ]);
        left.extensions.extensions_used.push(ExtensionDecl {
            id: 1,
            version_major: 1,
            version_minor: 0,
            name: "example.opaque".to_string(),
        });
        left.extensions.records.push(ExtensionRecord {
            record_id: 100,
            extension_id: 1,
            binding: BindingKind::EntityAttached {
                target_id: e1,
                on_delete: OnDeletePolicy::CascadeDelete,
                target_fingerprint: 0,
                on_target_modify: OnTargetModifyPolicy::PreserveAndFlagStale,
            },
            flags: 0,
            refs: Vec::new(),
            payload_bytes: vec![0xAA, 0xBB, 0xCC],
        });
        left.extensions.custom_entities.push(CustomEntityEnvelope {
            entity_id: ids.next_id(),
            extension_id: 1,
            space_id: SpaceId(0),
            layer_id: LayerId(0),
            draw_order: 3,
            aabb: Aabb3::from_point([0.0, 0.0, 0.0]).unwrap(),
            envelope_transform: crate::extensions::IDENTITY_TRANSFORM,
            transform_policy: TransformPolicy::Rigid2D,
            proxy_geometry_ref: None,
            flags: 0,
            refs: Vec::new(),
            payload_bytes: vec![0x10, 0x20, 0x30],
        });

        // 1. Coordinate delta > tol (2e-9 > 1e-9)
        let mut right_coord = left.clone();
        if let EntityGeometry::Point(ref mut p) =
            right_coord.spaces.get_mut(&SpaceId(0)).unwrap()[0].geometry
        {
            p[0] += 2e-9;
        }
        let rep =
            diff_documents_semantic(&left, &right_coord, &SemanticDiffOptions::default()).unwrap();
        assert!(!rep.is_empty());

        // 2. Swapped relative draw_order
        let mut right_order = left.clone();
        let sp = right_order.spaces.get_mut(&SpaceId(0)).unwrap();
        sp[0].common.draw_order = 2;
        sp[1].common.draw_order = 1;
        let rep =
            diff_documents_semantic(&left, &right_order, &SemanticDiffOptions::default()).unwrap();
        assert!(
            rep.entries.iter().any(|e| e.path.contains("draw_order")),
            "expected draw_order diff, got {:?}",
            rep.entries
        );

        // 3. 1-bit flip in ExtensionRecord payload_bytes
        let mut right_ext = left.clone();
        right_ext.extensions.records[0].payload_bytes[1] ^= 0x01;
        let rep =
            diff_documents_semantic(&left, &right_ext, &SemanticDiffOptions::default()).unwrap();
        assert!(
            rep.entries
                .iter()
                .any(|e| e.path.contains("extension_record") && e.path.contains("payload_bytes")),
            "expected extension payload diff, got {:?}",
            rep.entries
        );

        // 4. 1-bit flip in CustomEntityEnvelope payload_bytes
        let mut right_ce = left.clone();
        right_ce.extensions.custom_entities[0].payload_bytes[0] ^= 0x01;
        let rep =
            diff_documents_semantic(&left, &right_ce, &SemanticDiffOptions::default()).unwrap();
        assert!(
            rep.entries
                .iter()
                .any(|e| e.path.contains("custom_entity") && e.path.contains("payload_bytes")),
            "expected custom_entity payload diff, got {:?}",
            rep.entries
        );
    }

    #[test]
    fn ignore_unreferenced_tables_allows_extra_unused_layer_only_when_enabled() {
        let left = make_base_doc();
        let mut right = make_base_doc();
        let extra_name = right.strings.intern("UnusedLayer").unwrap();
        right.tables.layers.push(Layer {
            id: LayerId(5),
            name: extra_name,
            color: Color::Index(3),
            linetype_id: LinetypeId(0),
            lineweight: 25,
            flags: LayerFlags::PLOTTABLE,
        });

        let strict = SemanticDiffOptions::default();
        assert!(!diff_documents_semantic(&left, &right, &strict)
            .unwrap()
            .is_empty());

        let relaxed = SemanticDiffOptions {
            ignore_unreferenced_tables: true,
            ..SemanticDiffOptions::default()
        };
        assert!(diff_documents_semantic(&left, &right, &relaxed)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn text_alignment_canonicalization_left_baseline_and_aligned() {
        let mut left = make_base_doc();
        let style_name = left.strings.intern("Standard").unwrap();
        let font_name = left.strings.intern("txt.shx").unwrap();
        left.tables.text_styles.push(TextStyle {
            id: TextStyleId(0),
            name: style_name,
            font: font_name,
            fixed_height: 0.0,
            width_factor: 1.0,
            oblique_angle: 0.0,
        });
        let label_left = left.strings.intern("LEFT").unwrap();
        let label_center = left.strings.intern("CENTER").unwrap();

        let mut ids = IdGenerator::new(77);
        let e_left = ids.next_id();
        let e_center = ids.next_id();

        left.spaces.entry(SpaceId(0)).or_default().extend([
            Entity {
                common: CommonProps::new(e_left, 1, LayerId(0)),
                geometry: EntityGeometry::Text {
                    position: [10.0, 20.0, 0.0],
                    align_point: None,
                    height: 2.5,
                    rotation: 0.0,
                    text: label_left,
                    style_id: TextStyleId(0),
                    h_align: 0,
                    v_align: 0,
                    extrusion: None,
                },
            },
            Entity {
                common: CommonProps::new(e_center, 2, LayerId(0)),
                geometry: EntityGeometry::Text {
                    position: [45.0, 18.0, 0.0],
                    align_point: Some([50.0, 20.0, 0.0]),
                    height: 2.5,
                    rotation: 0.0,
                    text: label_center,
                    style_id: TextStyleId(0),
                    h_align: 1,
                    v_align: 2,
                    extrusion: None,
                },
            },
        ]);

        // Right: left-baseline has unused align_point=Some(...), aligned has drifted position
        // (font-metric-derived) while align_point matches within tol.
        let mut right = left.clone();
        {
            let ents = right.spaces.get_mut(&SpaceId(0)).unwrap();
            if let EntityGeometry::Text {
                ref mut align_point,
                ..
            } = ents[0].geometry
            {
                *align_point = Some([10.0, 20.0, 0.0]);
            }
            if let EntityGeometry::Text {
                ref mut position,
                ref mut align_point,
                ..
            } = ents[1].geometry
            {
                *position = [41.25, 19.75, 0.0];
                *align_point = Some([50.0 + 5e-10, 20.0 - 5e-10, 0.0]);
            }
        }
        let rep = diff_documents_semantic(&left, &right, &SemanticDiffOptions::default()).unwrap();
        assert!(rep.is_empty(), "unexpected diffs: {:?}", rep.entries);

        // Aligned text must still fail if align_point drifts beyond tol.
        let mut right_bad_align = right.clone();
        if let EntityGeometry::Text {
            ref mut align_point,
            ..
        } = right_bad_align.spaces.get_mut(&SpaceId(0)).unwrap()[1].geometry
        {
            *align_point = Some([50.5, 20.0, 0.0]);
        }
        let rep_bad =
            diff_documents_semantic(&left, &right_bad_align, &SemanticDiffOptions::default())
                .unwrap();
        assert!(!rep_bad.is_empty());

        // Left-baseline text must still fail if position drifts beyond tol.
        let mut right_bad_pos = right.clone();
        if let EntityGeometry::Text {
            ref mut position, ..
        } = right_bad_pos.spaces.get_mut(&SpaceId(0)).unwrap()[0].geometry
        {
            *position = [10.5, 20.0, 0.0];
        }
        let rep_bad_pos =
            diff_documents_semantic(&left, &right_bad_pos, &SemanticDiffOptions::default())
                .unwrap();
        assert!(!rep_bad_pos.is_empty());
    }

    #[test]
    fn extension_record_binding_policy_and_fingerprint_mutations_are_detected() {
        let mut left = make_base_doc();
        let mut ids = IdGenerator::new(123);
        let e1 = ids.next_id();
        let e2 = ids.next_id();
        left.spaces.entry(SpaceId(0)).or_default().extend([
            Entity {
                common: CommonProps::new(e1, 1, LayerId(0)),
                geometry: EntityGeometry::Point([0.0, 0.0, 0.0]),
            },
            Entity {
                common: CommonProps::new(e2, 2, LayerId(0)),
                geometry: EntityGeometry::Point([1.0, 0.0, 0.0]),
            },
        ]);
        left.extensions.extensions_used.push(ExtensionDecl {
            id: 1,
            version_major: 1,
            version_minor: 0,
            name: "test.ext".to_string(),
        });
        left.extensions.records.push(ExtensionRecord {
            record_id: 10,
            extension_id: 1,
            binding: BindingKind::EntityAttached {
                target_id: e1,
                on_delete: OnDeletePolicy::CascadeDelete,
                target_fingerprint: 0x1111,
                on_target_modify: OnTargetModifyPolicy::PreserveAndFlagStale,
            },
            flags: 0,
            refs: Vec::new(),
            payload_bytes: vec![1, 2, 3],
        });
        left.extensions.records.push(ExtensionRecord {
            record_id: 20,
            extension_id: 1,
            binding: BindingKind::MultiEntityAttached {
                target_ids: vec![e1, e2],
                on_any_delete: OnDeletePolicy::CascadeDelete,
                target_fingerprints: vec![0xAAAA, 0xBBBB],
                on_target_modify: OnTargetModifyPolicy::PreserveAndFlagStale,
            },
            flags: 0,
            refs: Vec::new(),
            payload_bytes: vec![4, 5, 6],
        });

        // 1. Mutate EntityAttached::on_delete
        let mut r_od = left.clone();
        if let BindingKind::EntityAttached {
            ref mut on_delete, ..
        } = r_od.extensions.records[0].binding
        {
            *on_delete = OnDeletePolicy::OrphanPreserve;
        }
        let rep = diff_documents_semantic(&left, &r_od, &SemanticDiffOptions::default()).unwrap();
        assert!(
            rep.entries
                .iter()
                .any(|e| e.path.ends_with(".binding.on_delete")),
            "expected on_delete diff, got {:?}",
            rep.entries
        );

        // 2. Mutate EntityAttached::on_target_modify
        let mut r_om = left.clone();
        if let BindingKind::EntityAttached {
            ref mut on_target_modify,
            ..
        } = r_om.extensions.records[0].binding
        {
            *on_target_modify = OnTargetModifyPolicy::DropExtension;
        }
        let rep = diff_documents_semantic(&left, &r_om, &SemanticDiffOptions::default()).unwrap();
        assert!(
            rep.entries
                .iter()
                .any(|e| e.path.ends_with(".binding.on_target_modify")),
            "expected on_target_modify diff, got {:?}",
            rep.entries
        );

        // 3. Mutate EntityAttached::target_fingerprint
        let mut r_fp = left.clone();
        if let BindingKind::EntityAttached {
            ref mut target_fingerprint,
            ..
        } = r_fp.extensions.records[0].binding
        {
            *target_fingerprint = 0x2222;
        }
        let rep = diff_documents_semantic(&left, &r_fp, &SemanticDiffOptions::default()).unwrap();
        assert!(
            rep.entries
                .iter()
                .any(|e| e.path.ends_with(".binding.target_fingerprint")),
            "expected target_fingerprint diff, got {:?}",
            rep.entries
        );

        // 4. Mutate MultiEntityAttached::on_any_delete, on_target_modify, target_fingerprints
        let mut r_multi = left.clone();
        if let BindingKind::MultiEntityAttached {
            ref mut on_any_delete,
            ref mut on_target_modify,
            ref mut target_fingerprints,
            ..
        } = r_multi.extensions.records[1].binding
        {
            *on_any_delete = OnDeletePolicy::OrphanPreserve;
            *on_target_modify = OnTargetModifyPolicy::DropExtension;
            target_fingerprints[1] = 0xCCCC;
        }
        let rep =
            diff_documents_semantic(&left, &r_multi, &SemanticDiffOptions::default()).unwrap();
        assert!(rep
            .entries
            .iter()
            .any(|e| e.path.ends_with(".binding.on_any_delete")));
        assert!(rep
            .entries
            .iter()
            .any(|e| e.path.ends_with(".binding.on_target_modify")));
        assert!(rep
            .entries
            .iter()
            .any(|e| e.path.ends_with(".binding.target_fingerprints")));
    }
}
