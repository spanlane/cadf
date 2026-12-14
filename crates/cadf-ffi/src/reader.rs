//! Cursor-based per-space SoA reader yielding `CadfReadBatchView` in strict `(draw_order, entity_id)` order.

use std::ffi::c_void;
use std::sync::Arc;

use cadf::{
    AssociativeBinding, Color, DimensionKind, EntityGeometry, MLeaderContent, SpaceId, StringPool,
    TableCellContent, ViewportClip,
};

use crate::error::{CadfStatus, FfiError};
use crate::handles::{CadfDoc, CadfSpaceReader};
use crate::types::{
    CadfArcBatch, CadfAssociativeAnchor, CadfAssociativeBindingHeader, CadfBlockInsertBatch,
    CadfBulgeEntry, CadfCircleBatch, CadfColor, CadfCommonProps, CadfDimStyleOverrides,
    CadfDimensionBatch, CadfEllipseBatch, CadfHatchBatch, CadfLeaderBatch, CadfLineBatch,
    CadfLwPolylineBatch, CadfMLeaderAttrEntry, CadfMLeaderBatch, CadfMLeaderClusterInfo,
    CadfMLeaderContentInfo, CadfMTextBatch, CadfPointBatch, CadfPolyline3dBatch, CadfRayBatch,
    CadfReadBatchView, CadfSplineBatch, CadfStrView, CadfTableBatch, CadfTableCellInfo,
    CadfTableCellMergeInfo, CadfTextBatch, CadfViewportBatch, CadfViewportLayerOverride,
    CadfWidthEntry, CadfXLineBatch, CADF_DIM_KIND_ALIGNED, CADF_DIM_KIND_ANGULAR,
    CADF_DIM_KIND_ANGULAR_3P, CADF_DIM_KIND_ARC_LENGTH, CADF_DIM_KIND_DIAMETER,
    CADF_DIM_KIND_LINEAR, CADF_DIM_KIND_ORDINATE, CADF_DIM_KIND_RADIUS, CADF_ENTITY_KIND_ARC,
    CADF_ENTITY_KIND_BLOCK_INSERT, CADF_ENTITY_KIND_CIRCLE, CADF_ENTITY_KIND_DIMENSION,
    CADF_ENTITY_KIND_ELLIPSE, CADF_ENTITY_KIND_HATCH, CADF_ENTITY_KIND_LEADER,
    CADF_ENTITY_KIND_LINE, CADF_ENTITY_KIND_LWPOLYLINE, CADF_ENTITY_KIND_MLEADER,
    CADF_ENTITY_KIND_MTEXT, CADF_ENTITY_KIND_POINT, CADF_ENTITY_KIND_POLYLINE3D,
    CADF_ENTITY_KIND_RAY, CADF_ENTITY_KIND_SPLINE, CADF_ENTITY_KIND_TABLE, CADF_ENTITY_KIND_TEXT,
    CADF_ENTITY_KIND_VIEWPORT, CADF_ENTITY_KIND_XLINE, CADF_MLEADER_CONTENT_BLOCK,
    CADF_MLEADER_CONTENT_MTEXT, CADF_MLEADER_CONTENT_NONE, CADF_TABLE_CELL_BLOCK,
    CADF_TABLE_CELL_EMPTY, CADF_TABLE_CELL_TEXT, CADF_VIEWPORT_CLIP_ENTITY_REF,
    CADF_VIEWPORT_CLIP_INLINE_LOOP, CADF_VIEWPORT_CLIP_NONE,
};

/// Owns all heap vectors backing a `CadfReadBatchView`.
struct BatchBacking {
    order_kinds: Vec<u8>,
    order_indices: Vec<u32>,
    strings: Arc<StringPool>,

    // Point
    pt_common: Vec<CadfCommonProps>,
    pt_pos: Vec<[f64; 3]>,

    // Line
    ln_common: Vec<CadfCommonProps>,
    ln_start: Vec<[f64; 3]>,
    ln_end: Vec<[f64; 3]>,

    // Circle
    ci_common: Vec<CadfCommonProps>,
    ci_center: Vec<[f64; 3]>,
    ci_radius: Vec<f64>,
    ci_has_ext: Vec<bool>,
    ci_ext: Vec<[f64; 3]>,

    // Arc
    ar_common: Vec<CadfCommonProps>,
    ar_center: Vec<[f64; 3]>,
    ar_radius: Vec<f64>,
    ar_start: Vec<f64>,
    ar_end: Vec<f64>,
    ar_has_ext: Vec<bool>,
    ar_ext: Vec<[f64; 3]>,

    // Ellipse
    el_common: Vec<CadfCommonProps>,
    el_center: Vec<[f64; 3]>,
    el_major: Vec<[f64; 3]>,
    el_ratio: Vec<f64>,
    el_start: Vec<f64>,
    el_end: Vec<f64>,
    el_has_ext: Vec<bool>,
    el_ext: Vec<[f64; 3]>,

    // Polyline3d
    pl_common: Vec<CadfCommonProps>,
    pl_closed: Vec<bool>,
    pl_voffs: Vec<u32>,
    pl_verts: Vec<[f64; 3]>,

    // LwPolyline
    lw_common: Vec<CadfCommonProps>,
    lw_closed: Vec<bool>,
    lw_elev: Vec<f64>,
    lw_has_ext: Vec<bool>,
    lw_ext: Vec<[f64; 3]>,
    lw_voffs: Vec<u32>,
    lw_verts: Vec<[f64; 2]>,
    lw_boffs: Vec<u32>,
    lw_bulges: Vec<CadfBulgeEntry>,
    lw_woffs: Vec<u32>,
    lw_widths: Vec<CadfWidthEntry>,

    // Spline
    sp_common: Vec<CadfCommonProps>,
    sp_degree: Vec<u16>,
    sp_closed: Vec<bool>,
    sp_koffs: Vec<u32>,
    sp_knots: Vec<f64>,
    sp_cpoffs: Vec<u32>,
    sp_cps: Vec<[f64; 3]>,
    sp_woffs: Vec<u32>,
    sp_weights: Vec<f64>,

    // Hatch
    ha_common: Vec<CadfCommonProps>,
    ha_pattern_views: Vec<CadfStrView>,
    ha_solid: Vec<bool>,
    ha_angle: Vec<f64>,
    ha_scale: Vec<f64>,
    ha_elev: Vec<f64>,
    ha_has_ext: Vec<bool>,
    ha_ext: Vec<[f64; 3]>,
    ha_loop_offs: Vec<u32>,
    ha_lv_offs: Vec<u32>,
    ha_lverts: Vec<[f64; 2]>,
    ha_lb_offs: Vec<u32>,
    ha_lbulges: Vec<CadfBulgeEntry>,

    // Text
    tx_common: Vec<CadfCommonProps>,
    tx_pos: Vec<[f64; 3]>,
    tx_has_align: Vec<bool>,
    tx_align: Vec<[f64; 3]>,
    tx_height: Vec<f64>,
    tx_rot: Vec<f64>,
    tx_views: Vec<CadfStrView>,
    tx_style: Vec<u32>,
    tx_halign: Vec<u8>,
    tx_valign: Vec<u8>,
    tx_has_ext: Vec<bool>,
    tx_ext: Vec<[f64; 3]>,

    // MText
    mt_common: Vec<CadfCommonProps>,
    mt_pos: Vec<[f64; 3]>,
    mt_width: Vec<f64>,
    mt_height: Vec<f64>,
    mt_rot: Vec<f64>,
    mt_views: Vec<CadfStrView>,
    mt_style: Vec<u32>,
    mt_attach: Vec<u8>,
    mt_has_ext: Vec<bool>,
    mt_ext: Vec<[f64; 3]>,

    // BlockInsert
    bi_common: Vec<CadfCommonProps>,
    bi_block_id: Vec<u32>,
    bi_pos: Vec<[f64; 3]>,
    bi_scale: Vec<[f64; 3]>,
    bi_rot: Vec<f64>,
    bi_rows: Vec<u16>,
    bi_cols: Vec<u16>,
    bi_row_sp: Vec<f64>,
    bi_col_sp: Vec<f64>,
    bi_has_ext: Vec<bool>,
    bi_ext: Vec<[f64; 3]>,

    // CADF v0.2 extended entity backing & cached views (ABI v2)
    v02: V02BatchBacking,
    dim_batch: CadfDimensionBatch,
    vp_batch: CadfViewportBatch,
    ray_batch: CadfRayBatch,
    xline_batch: CadfXLineBatch,
    ldr_batch: CadfLeaderBatch,
    mldr_batch: CadfMLeaderBatch,
    tbl_batch: CadfTableBatch,
}

#[derive(Default)]
struct V02BatchBacking {
    // Dimension
    dim_common: Vec<CadfCommonProps>,
    dim_style_id: Vec<u32>,
    dim_overrides: Vec<CadfDimStyleOverrides>,
    dim_kind: Vec<u8>,
    dim_p1: Vec<[f64; 3]>,
    dim_p2: Vec<[f64; 3]>,
    dim_p3: Vec<[f64; 3]>,
    dim_p4: Vec<[f64; 3]>,
    dim_p5: Vec<[f64; 3]>,
    dim_s1: Vec<f64>,
    dim_s2: Vec<f64>,
    dim_kflag: Vec<bool>,
    dim_has_mid: Vec<bool>,
    dim_mid: Vec<[f64; 3]>,
    dim_has_txt: Vec<bool>,
    dim_txt: Vec<CadfStrView>,
    dim_txt_rot: Vec<f64>,
    dim_attach: Vec<u8>,
    dim_has_meas: Vec<bool>,
    dim_meas: Vec<f64>,
    dim_has_blk: Vec<bool>,
    dim_blk: Vec<u32>,
    dim_assocs: Vec<CadfAssociativeBindingHeader>,
    dim_anchors: Vec<CadfAssociativeAnchor>,
    dim_has_ext: Vec<bool>,
    dim_ext: Vec<[f64; 3]>,

    // Viewport
    vp_common: Vec<CadfCommonProps>,
    vp_center: Vec<[f64; 3]>,
    vp_width: Vec<f64>,
    vp_height: Vec<f64>,
    vp_vcenter: Vec<[f64; 2]>,
    vp_vtarget: Vec<[f64; 3]>,
    vp_vdir: Vec<[f64; 3]>,
    vp_vheight: Vec<f64>,
    vp_twist: Vec<f64>,
    vp_lens: Vec<f64>,
    vp_fclip: Vec<f64>,
    vp_bclip: Vec<f64>,
    vp_num: Vec<i16>,
    vp_flags: Vec<u32>,
    vp_clip_kind: Vec<u8>,
    vp_clip_eid: Vec<u64>,
    vp_cv_offs: Vec<u32>,
    vp_cverts: Vec<[f64; 2]>,
    vp_cb_offs: Vec<u32>,
    vp_cbulges: Vec<CadfBulgeEntry>,
    vp_lo_offs: Vec<u32>,
    vp_lovrs: Vec<CadfViewportLayerOverride>,

    // Ray
    ray_common: Vec<CadfCommonProps>,
    ray_origin: Vec<[f64; 3]>,
    ray_dir: Vec<[f64; 3]>,

    // XLine
    xl_common: Vec<CadfCommonProps>,
    xl_origin: Vec<[f64; 3]>,
    xl_dir: Vec<[f64; 3]>,

    // Leader
    ldr_common: Vec<CadfCommonProps>,
    ldr_voffs: Vec<u32>,
    ldr_verts: Vec<[f64; 3]>,
    ldr_style_id: Vec<u32>,
    ldr_overrides: Vec<CadfDimStyleOverrides>,
    ldr_has_ann: Vec<bool>,
    ldr_ann: Vec<u64>,
    ldr_ann_type: Vec<u8>,
    ldr_arrow: Vec<bool>,
    ldr_hook: Vec<bool>,
    ldr_hook_pos: Vec<bool>,
    ldr_spline: Vec<bool>,
    ldr_hdir: Vec<[f64; 3]>,
    ldr_th: Vec<f64>,
    ldr_tw: Vec<f64>,
    ldr_assocs: Vec<CadfAssociativeBindingHeader>,
    ldr_anchors: Vec<CadfAssociativeAnchor>,
    ldr_has_ext: Vec<bool>,
    ldr_ext: Vec<[f64; 3]>,

    // MLeader
    ml_common: Vec<CadfCommonProps>,
    ml_style_id: Vec<u32>,
    ml_coffs: Vec<u32>,
    ml_clusters: Vec<CadfMLeaderClusterInfo>,
    ml_lvoffs: Vec<u32>,
    ml_lverts: Vec<[f64; 3]>,
    ml_contents: Vec<CadfMLeaderContentInfo>,
    ml_attrs: Vec<CadfMLeaderAttrEntry>,
    ml_scale: Vec<f64>,
    ml_ltype: Vec<u8>,
    ml_eland: Vec<bool>,
    ml_edog: Vec<bool>,
    ml_assocs: Vec<CadfAssociativeBindingHeader>,
    ml_anchors: Vec<CadfAssociativeAnchor>,
    ml_has_ext: Vec<bool>,
    ml_ext: Vec<[f64; 3]>,

    // Table
    tbl_common: Vec<CadfCommonProps>,
    tbl_style_id: Vec<u32>,
    tbl_pos: Vec<[f64; 3]>,
    tbl_dir: Vec<[f64; 3]>,
    tbl_rows: Vec<u32>,
    tbl_cols: Vec<u32>,
    tbl_rhoffs: Vec<u32>,
    tbl_rheights: Vec<f64>,
    tbl_cwoffs: Vec<u32>,
    tbl_cwidths: Vec<f64>,
    tbl_flow: Vec<u8>,
    tbl_coffs: Vec<u32>,
    tbl_cells: Vec<CadfTableCellInfo>,
    tbl_moffs: Vec<u32>,
    tbl_merges: Vec<CadfTableCellMergeInfo>,
    tbl_has_ext: Vec<bool>,
    tbl_ext: Vec<[f64; 3]>,
}

fn push_assoc(
    binding: &Option<AssociativeBinding>,
    hdrs: &mut Vec<CadfAssociativeBindingHeader>,
    anchors_out: &mut Vec<CadfAssociativeAnchor>,
) {
    if let Some(b) = binding {
        let off = anchors_out.len() as u32;
        for &a in &b.anchors {
            anchors_out.push(CadfAssociativeAnchor::from_cadf(a));
        }
        hdrs.push(CadfAssociativeBindingHeader {
            has_binding: true,
            on_delete: b.on_delete.to_u8(),
            on_target_modify: b.on_target_modify.to_u8(),
            anchor_offset: off,
            anchor_count: b.anchors.len() as u32,
        });
    } else {
        hdrs.push(CadfAssociativeBindingHeader::none());
    }
}

fn empty_dim_batch() -> CadfDimensionBatch {
    CadfDimensionBatch {
        count: 0,
        common: std::ptr::null(),
        dim_style_ids: std::ptr::null(),
        overrides: std::ptr::null(),
        kinds: std::ptr::null(),
        p1: std::ptr::null(),
        p2: std::ptr::null(),
        p3: std::ptr::null(),
        p4: std::ptr::null(),
        p5: std::ptr::null(),
        scalar1: std::ptr::null(),
        scalar2: std::ptr::null(),
        kind_flags: std::ptr::null(),
        has_text_midpoint: std::ptr::null(),
        text_midpoints: std::ptr::null(),
        has_text_override: std::ptr::null(),
        text_overrides: std::ptr::null(),
        text_rotations: std::ptr::null(),
        attachment_points: std::ptr::null(),
        has_actual_measurement: std::ptr::null(),
        actual_measurements: std::ptr::null(),
        has_assoc_block_id: std::ptr::null(),
        assoc_block_ids: std::ptr::null(),
        associatives: std::ptr::null(),
        assoc_anchors: std::ptr::null(),
        assoc_anchors_len: 0,
        has_extrusion: std::ptr::null(),
        extrusions: std::ptr::null(),
    }
}

fn empty_vp_batch() -> CadfViewportBatch {
    CadfViewportBatch {
        count: 0,
        common: std::ptr::null(),
        centers: std::ptr::null(),
        widths: std::ptr::null(),
        heights: std::ptr::null(),
        view_centers: std::ptr::null(),
        view_targets: std::ptr::null(),
        view_directions: std::ptr::null(),
        view_heights: std::ptr::null(),
        twist_angles: std::ptr::null(),
        lens_lengths: std::ptr::null(),
        front_clip_zs: std::ptr::null(),
        back_clip_zs: std::ptr::null(),
        viewport_numbers: std::ptr::null(),
        status_flags: std::ptr::null(),
        clip_kinds: std::ptr::null(),
        clip_entity_ids: std::ptr::null(),
        clip_vertex_offsets: std::ptr::null(),
        clip_vertices: std::ptr::null(),
        clip_vertices_len: 0,
        clip_bulge_offsets: std::ptr::null(),
        clip_bulges: std::ptr::null(),
        clip_bulges_len: 0,
        layer_override_offsets: std::ptr::null(),
        layer_overrides: std::ptr::null(),
        layer_overrides_len: 0,
    }
}

fn empty_ray_batch() -> CadfRayBatch {
    CadfRayBatch {
        count: 0,
        common: std::ptr::null(),
        origins: std::ptr::null(),
        directions: std::ptr::null(),
    }
}

fn empty_xline_batch() -> CadfXLineBatch {
    CadfXLineBatch {
        count: 0,
        common: std::ptr::null(),
        origins: std::ptr::null(),
        directions: std::ptr::null(),
    }
}

fn empty_ldr_batch() -> CadfLeaderBatch {
    CadfLeaderBatch {
        count: 0,
        common: std::ptr::null(),
        vertex_offsets: std::ptr::null(),
        vertices: std::ptr::null(),
        vertices_len: 0,
        dim_style_ids: std::ptr::null(),
        overrides: std::ptr::null(),
        has_annotation_ref: std::ptr::null(),
        annotation_refs: std::ptr::null(),
        annotation_types: std::ptr::null(),
        arrowhead_enabled: std::ptr::null(),
        hookline_enabled: std::ptr::null(),
        hookline_positive_x: std::ptr::null(),
        spline_path: std::ptr::null(),
        horizontal_dirs: std::ptr::null(),
        text_heights: std::ptr::null(),
        text_widths: std::ptr::null(),
        associatives: std::ptr::null(),
        assoc_anchors: std::ptr::null(),
        assoc_anchors_len: 0,
        has_extrusion: std::ptr::null(),
        extrusions: std::ptr::null(),
    }
}

fn empty_mldr_batch() -> CadfMLeaderBatch {
    CadfMLeaderBatch {
        count: 0,
        common: std::ptr::null(),
        style_ids: std::ptr::null(),
        cluster_offsets: std::ptr::null(),
        clusters: std::ptr::null(),
        clusters_len: 0,
        line_vertex_offsets: std::ptr::null(),
        total_lines: 0,
        line_vertices: std::ptr::null(),
        line_vertices_len: 0,
        contents: std::ptr::null(),
        attributes: std::ptr::null(),
        attributes_len: 0,
        scales: std::ptr::null(),
        leader_types: std::ptr::null(),
        enable_landing: std::ptr::null(),
        enable_dogleg: std::ptr::null(),
        associatives: std::ptr::null(),
        assoc_anchors: std::ptr::null(),
        assoc_anchors_len: 0,
        has_extrusion: std::ptr::null(),
        extrusions: std::ptr::null(),
    }
}

fn empty_tbl_batch() -> CadfTableBatch {
    CadfTableBatch {
        count: 0,
        common: std::ptr::null(),
        style_ids: std::ptr::null(),
        positions: std::ptr::null(),
        directions: std::ptr::null(),
        rows: std::ptr::null(),
        cols: std::ptr::null(),
        row_height_offsets: std::ptr::null(),
        row_heights: std::ptr::null(),
        row_heights_len: 0,
        col_width_offsets: std::ptr::null(),
        col_widths: std::ptr::null(),
        col_widths_len: 0,
        flow_directions: std::ptr::null(),
        cell_offsets: std::ptr::null(),
        cells: std::ptr::null(),
        cells_len: 0,
        merge_offsets: std::ptr::null(),
        merges: std::ptr::null(),
        merges_len: 0,
        has_extrusion: std::ptr::null(),
        extrusions: std::ptr::null(),
    }
}

fn ptr_or_null<T>(v: &[T]) -> *const T {
    if v.is_empty() {
        std::ptr::null()
    } else {
        v.as_ptr()
    }
}

/// Begins a cursor-based read over `space_id` yielding entities sorted strictly by
/// `(draw_order, entity_id)` in batches of at most `max_batch_entities`.
///
/// Passing `max_batch_entities == 0` uses a default batch size of `4096`.
/// The caller owns `*out_reader` and must free it with `cadf_space_reader_free`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_read_space_begin(
    doc: *const CadfDoc,
    space_id: u32,
    max_batch_entities: usize,
    out_reader: *mut *mut CadfSpaceReader,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_reader.is_null() {
            return Err(FfiError::null_ptr("out_reader"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let sid = SpaceId(space_id);
        let mut entities = inner.spaces.get(&sid).cloned().unwrap_or_default();
        let is_sorted = entities.windows(2).all(|w| {
            (w[0].common.draw_order, w[0].common.entity_id)
                <= (w[1].common.draw_order, w[1].common.entity_id)
        });
        if !is_sorted {
            entities.sort_unstable_by_key(|e| (e.common.draw_order, e.common.entity_id));
        }
        let batch_size = if max_batch_entities == 0 {
            4096
        } else {
            max_batch_entities
        };
        let reader = Box::new(CadfSpaceReader {
            space_id: sid,
            entities,
            strings: Arc::new(inner.strings.clone()),
            cursor: 0,
            max_batch_entities: batch_size,
        });
        // SAFETY: `out_reader` is non-null.
        unsafe {
            *out_reader = Box::into_raw(reader);
        }
        Ok(())
    })
}

/// Returns the `SpaceId` associated with `reader` (or `0` if `NULL`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_space_reader_space_id(reader: *const CadfSpaceReader) -> u32 {
    crate::ffi_guard_value!(0, {
        if reader.is_null() {
            return 0;
        }
        // SAFETY: `reader` is non-null.
        unsafe { (*reader).space_id.0 }
    })
}

/// Advances `reader` and yields the next `CadfReadBatchView` via `*out_batch`.
///
/// When no entities remain, sets `*out_batch = NULL` and returns `CADF_OK`.
/// Non-NULL batches MUST be freed with `cadf_read_batch_free`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_space_reader_next_batch(
    reader: *mut CadfSpaceReader,
    out_batch: *mut *mut CadfReadBatchView,
) -> CadfStatus {
    crate::ffi_guard!({
        if reader.is_null() {
            return Err(FfiError::null_ptr("reader"));
        }
        if out_batch.is_null() {
            return Err(FfiError::null_ptr("out_batch"));
        }
        // SAFETY: `reader` is non-null.
        let r = unsafe { &mut *reader };
        if r.cursor >= r.entities.len() {
            // SAFETY: `out_batch` is non-null.
            unsafe {
                *out_batch = std::ptr::null_mut();
            }
            return Ok(());
        }

        let end = (r.cursor + r.max_batch_entities).min(r.entities.len());
        let slice = &r.entities[r.cursor..end];
        r.cursor = end;

        // Pre-count per-kind entity and variable-length sub-array sizes to eliminate Vec reallocations.
        let mut n_pt = 0usize;
        let mut n_ln = 0usize;
        let mut n_ci = 0usize;
        let mut n_ar = 0usize;
        let mut n_el = 0usize;
        let mut n_pl = 0usize;
        let mut n_pl_verts = 0usize;
        let mut n_lw = 0usize;
        let mut n_lw_verts = 0usize;
        let mut n_lw_bulges = 0usize;
        let mut n_lw_widths = 0usize;
        let mut n_sp = 0usize;
        let mut n_sp_knots = 0usize;
        let mut n_sp_cps = 0usize;
        let mut n_sp_weights = 0usize;
        let mut n_ha = 0usize;
        let mut n_ha_loops = 0usize;
        let mut n_ha_lverts = 0usize;
        let mut n_ha_lbulges = 0usize;
        let mut n_tx = 0usize;
        let mut n_mt = 0usize;
        let mut n_bi = 0usize;

        for ent in slice {
            match &ent.geometry {
                EntityGeometry::Point(_) => n_pt += 1,
                EntityGeometry::Line { .. } => n_ln += 1,
                EntityGeometry::Circle { .. } => n_ci += 1,
                EntityGeometry::Arc { .. } => n_ar += 1,
                EntityGeometry::Ellipse { .. } => n_el += 1,
                EntityGeometry::Polyline3d { vertices, .. } => {
                    n_pl += 1;
                    n_pl_verts += vertices.len();
                }
                EntityGeometry::LwPolyline {
                    vertices,
                    bulges,
                    widths,
                    ..
                } => {
                    n_lw += 1;
                    n_lw_verts += vertices.len();
                    n_lw_bulges += bulges.len();
                    n_lw_widths += widths.len();
                }
                EntityGeometry::Spline {
                    knots,
                    control_points,
                    weights,
                    ..
                } => {
                    n_sp += 1;
                    n_sp_knots += knots.len();
                    n_sp_cps += control_points.len();
                    n_sp_weights += weights.len();
                }
                EntityGeometry::Hatch { loops, .. } => {
                    n_ha += 1;
                    n_ha_loops += loops.len();
                    for lp in loops {
                        n_ha_lverts += lp.vertices.len();
                        n_ha_lbulges += lp.bulges.len();
                    }
                }
                EntityGeometry::Text { .. } => n_tx += 1,
                EntityGeometry::MText { .. } => n_mt += 1,
                EntityGeometry::BlockInsert { .. } => n_bi += 1,
                _ => {}
            }
        }

        let mut pl_voffs = Vec::with_capacity(n_pl + 1);
        pl_voffs.push(0);
        let mut lw_voffs = Vec::with_capacity(n_lw + 1);
        lw_voffs.push(0);
        let mut lw_boffs = Vec::with_capacity(n_lw + 1);
        lw_boffs.push(0);
        let mut lw_woffs = Vec::with_capacity(n_lw + 1);
        lw_woffs.push(0);
        let mut sp_koffs = Vec::with_capacity(n_sp + 1);
        sp_koffs.push(0);
        let mut sp_cpoffs = Vec::with_capacity(n_sp + 1);
        sp_cpoffs.push(0);
        let mut sp_woffs = Vec::with_capacity(n_sp + 1);
        sp_woffs.push(0);
        let mut ha_loop_offs = Vec::with_capacity(n_ha + 1);
        ha_loop_offs.push(0);
        let mut ha_lv_offs = Vec::with_capacity(n_ha_loops + 1);
        ha_lv_offs.push(0);
        let mut ha_lb_offs = Vec::with_capacity(n_ha_loops + 1);
        ha_lb_offs.push(0);

        let mut backing = Box::new(BatchBacking {
            order_kinds: Vec::with_capacity(slice.len()),
            order_indices: Vec::with_capacity(slice.len()),
            strings: Arc::clone(&r.strings),
            pt_common: Vec::with_capacity(n_pt),
            pt_pos: Vec::with_capacity(n_pt),
            ln_common: Vec::with_capacity(n_ln),
            ln_start: Vec::with_capacity(n_ln),
            ln_end: Vec::with_capacity(n_ln),
            ci_common: Vec::with_capacity(n_ci),
            ci_center: Vec::with_capacity(n_ci),
            ci_radius: Vec::with_capacity(n_ci),
            ci_has_ext: Vec::with_capacity(n_ci),
            ci_ext: Vec::with_capacity(n_ci),
            ar_common: Vec::with_capacity(n_ar),
            ar_center: Vec::with_capacity(n_ar),
            ar_radius: Vec::with_capacity(n_ar),
            ar_start: Vec::with_capacity(n_ar),
            ar_end: Vec::with_capacity(n_ar),
            ar_has_ext: Vec::with_capacity(n_ar),
            ar_ext: Vec::with_capacity(n_ar),
            el_common: Vec::with_capacity(n_el),
            el_center: Vec::with_capacity(n_el),
            el_major: Vec::with_capacity(n_el),
            el_ratio: Vec::with_capacity(n_el),
            el_start: Vec::with_capacity(n_el),
            el_end: Vec::with_capacity(n_el),
            el_has_ext: Vec::with_capacity(n_el),
            el_ext: Vec::with_capacity(n_el),
            pl_common: Vec::with_capacity(n_pl),
            pl_closed: Vec::with_capacity(n_pl),
            pl_voffs,
            pl_verts: Vec::with_capacity(n_pl_verts),
            lw_common: Vec::with_capacity(n_lw),
            lw_closed: Vec::with_capacity(n_lw),
            lw_elev: Vec::with_capacity(n_lw),
            lw_has_ext: Vec::with_capacity(n_lw),
            lw_ext: Vec::with_capacity(n_lw),
            lw_voffs,
            lw_verts: Vec::with_capacity(n_lw_verts),
            lw_boffs,
            lw_bulges: Vec::with_capacity(n_lw_bulges),
            lw_woffs,
            lw_widths: Vec::with_capacity(n_lw_widths),
            sp_common: Vec::with_capacity(n_sp),
            sp_degree: Vec::with_capacity(n_sp),
            sp_closed: Vec::with_capacity(n_sp),
            sp_koffs,
            sp_knots: Vec::with_capacity(n_sp_knots),
            sp_cpoffs,
            sp_cps: Vec::with_capacity(n_sp_cps),
            sp_woffs,
            sp_weights: Vec::with_capacity(n_sp_weights),
            ha_common: Vec::with_capacity(n_ha),
            ha_pattern_views: Vec::with_capacity(n_ha),
            ha_solid: Vec::with_capacity(n_ha),
            ha_angle: Vec::with_capacity(n_ha),
            ha_scale: Vec::with_capacity(n_ha),
            ha_elev: Vec::with_capacity(n_ha),
            ha_has_ext: Vec::with_capacity(n_ha),
            ha_ext: Vec::with_capacity(n_ha),
            ha_loop_offs,
            ha_lv_offs,
            ha_lverts: Vec::with_capacity(n_ha_lverts),
            ha_lb_offs,
            ha_lbulges: Vec::with_capacity(n_ha_lbulges),
            tx_common: Vec::with_capacity(n_tx),
            tx_pos: Vec::with_capacity(n_tx),
            tx_has_align: Vec::with_capacity(n_tx),
            tx_align: Vec::with_capacity(n_tx),
            tx_height: Vec::with_capacity(n_tx),
            tx_rot: Vec::with_capacity(n_tx),
            tx_views: Vec::with_capacity(n_tx),
            tx_style: Vec::with_capacity(n_tx),
            tx_halign: Vec::with_capacity(n_tx),
            tx_valign: Vec::with_capacity(n_tx),
            tx_has_ext: Vec::with_capacity(n_tx),
            tx_ext: Vec::with_capacity(n_tx),
            mt_common: Vec::with_capacity(n_mt),
            mt_pos: Vec::with_capacity(n_mt),
            mt_width: Vec::with_capacity(n_mt),
            mt_height: Vec::with_capacity(n_mt),
            mt_rot: Vec::with_capacity(n_mt),
            mt_views: Vec::with_capacity(n_mt),
            mt_style: Vec::with_capacity(n_mt),
            mt_attach: Vec::with_capacity(n_mt),
            mt_has_ext: Vec::with_capacity(n_mt),
            mt_ext: Vec::with_capacity(n_mt),
            bi_common: Vec::with_capacity(n_bi),
            bi_block_id: Vec::with_capacity(n_bi),
            bi_pos: Vec::with_capacity(n_bi),
            bi_scale: Vec::with_capacity(n_bi),
            bi_rot: Vec::with_capacity(n_bi),
            bi_rows: Vec::with_capacity(n_bi),
            bi_cols: Vec::with_capacity(n_bi),
            bi_row_sp: Vec::with_capacity(n_bi),
            bi_col_sp: Vec::with_capacity(n_bi),
            bi_has_ext: Vec::with_capacity(n_bi),
            bi_ext: Vec::with_capacity(n_bi),
            v02: V02BatchBacking::default(),
            dim_batch: empty_dim_batch(),
            vp_batch: empty_vp_batch(),
            ray_batch: empty_ray_batch(),
            xline_batch: empty_xline_batch(),
            ldr_batch: empty_ldr_batch(),
            mldr_batch: empty_mldr_batch(),
            tbl_batch: empty_tbl_batch(),
        });
        backing.v02.vp_cv_offs.push(0);
        backing.v02.vp_cb_offs.push(0);
        backing.v02.vp_lo_offs.push(0);
        backing.v02.ldr_voffs.push(0);
        backing.v02.ml_coffs.push(0);
        backing.v02.ml_lvoffs.push(0);
        backing.v02.tbl_rhoffs.push(0);
        backing.v02.tbl_cwoffs.push(0);
        backing.v02.tbl_coffs.push(0);
        backing.v02.tbl_moffs.push(0);

        let mut ha_pat_ids = Vec::with_capacity(n_ha);
        let mut tx_str_ids = Vec::with_capacity(n_tx);
        let mut mt_str_ids = Vec::with_capacity(n_mt);

        for ent in slice {
            let common = CadfCommonProps::from_cadf(&ent.common);
            match &ent.geometry {
                EntityGeometry::Point(p) => {
                    let idx = backing.pt_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_POINT);
                    backing.order_indices.push(idx);
                    backing.pt_common.push(common);
                    backing.pt_pos.push(*p);
                }
                EntityGeometry::Line { start, end } => {
                    let idx = backing.ln_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_LINE);
                    backing.order_indices.push(idx);
                    backing.ln_common.push(common);
                    backing.ln_start.push(*start);
                    backing.ln_end.push(*end);
                }
                EntityGeometry::Circle {
                    center,
                    radius,
                    extrusion,
                } => {
                    let idx = backing.ci_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_CIRCLE);
                    backing.order_indices.push(idx);
                    backing.ci_common.push(common);
                    backing.ci_center.push(*center);
                    backing.ci_radius.push(*radius);
                    backing.ci_has_ext.push(extrusion.is_some());
                    backing.ci_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::Arc {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                    extrusion,
                } => {
                    let idx = backing.ar_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_ARC);
                    backing.order_indices.push(idx);
                    backing.ar_common.push(common);
                    backing.ar_center.push(*center);
                    backing.ar_radius.push(*radius);
                    backing.ar_start.push(*start_angle);
                    backing.ar_end.push(*end_angle);
                    backing.ar_has_ext.push(extrusion.is_some());
                    backing.ar_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::Ellipse {
                    center,
                    major_axis,
                    minor_ratio,
                    start_param,
                    end_param,
                    extrusion,
                } => {
                    let idx = backing.el_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_ELLIPSE);
                    backing.order_indices.push(idx);
                    backing.el_common.push(common);
                    backing.el_center.push(*center);
                    backing.el_major.push(*major_axis);
                    backing.el_ratio.push(*minor_ratio);
                    backing.el_start.push(*start_param);
                    backing.el_end.push(*end_param);
                    backing.el_has_ext.push(extrusion.is_some());
                    backing.el_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::Polyline3d { vertices, closed } => {
                    let idx = backing.pl_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_POLYLINE3D);
                    backing.order_indices.push(idx);
                    backing.pl_common.push(common);
                    backing.pl_closed.push(*closed);
                    backing.pl_verts.extend_from_slice(vertices);
                    backing.pl_voffs.push(backing.pl_verts.len() as u32);
                }
                EntityGeometry::LwPolyline {
                    vertices,
                    bulges,
                    widths,
                    closed,
                    elevation,
                    extrusion,
                } => {
                    let idx = backing.lw_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_LWPOLYLINE);
                    backing.order_indices.push(idx);
                    backing.lw_common.push(common);
                    backing.lw_closed.push(*closed);
                    backing.lw_elev.push(*elevation);
                    backing.lw_has_ext.push(extrusion.is_some());
                    backing.lw_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                    backing.lw_verts.extend_from_slice(vertices);
                    backing.lw_voffs.push(backing.lw_verts.len() as u32);
                    for &(vi, b) in bulges {
                        backing.lw_bulges.push(CadfBulgeEntry {
                            vertex_index: vi,
                            bulge: b,
                        });
                    }
                    backing.lw_boffs.push(backing.lw_bulges.len() as u32);
                    for &(vi, sw, ew) in widths {
                        backing.lw_widths.push(CadfWidthEntry {
                            vertex_index: vi,
                            start_width: sw,
                            end_width: ew,
                        });
                    }
                    backing.lw_woffs.push(backing.lw_widths.len() as u32);
                }
                EntityGeometry::Spline {
                    degree,
                    knots,
                    control_points,
                    weights,
                    closed,
                } => {
                    let idx = backing.sp_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_SPLINE);
                    backing.order_indices.push(idx);
                    backing.sp_common.push(common);
                    backing.sp_degree.push(*degree);
                    backing.sp_closed.push(*closed);
                    backing.sp_knots.extend_from_slice(knots);
                    backing.sp_koffs.push(backing.sp_knots.len() as u32);
                    backing.sp_cps.extend_from_slice(control_points);
                    backing.sp_cpoffs.push(backing.sp_cps.len() as u32);
                    backing.sp_weights.extend_from_slice(weights);
                    backing.sp_woffs.push(backing.sp_weights.len() as u32);
                }
                EntityGeometry::Hatch {
                    loops,
                    pattern_name,
                    solid,
                    angle,
                    scale,
                    elevation,
                    extrusion,
                } => {
                    let idx = backing.ha_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_HATCH);
                    backing.order_indices.push(idx);
                    backing.ha_common.push(common);
                    ha_pat_ids.push(*pattern_name);
                    backing.ha_solid.push(*solid);
                    backing.ha_angle.push(*angle);
                    backing.ha_scale.push(*scale);
                    backing.ha_elev.push(*elevation);
                    backing.ha_has_ext.push(extrusion.is_some());
                    backing.ha_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                    for lp in loops {
                        backing.ha_lverts.extend_from_slice(&lp.vertices);
                        backing.ha_lv_offs.push(backing.ha_lverts.len() as u32);
                        for &(vi, b) in &lp.bulges {
                            backing.ha_lbulges.push(CadfBulgeEntry {
                                vertex_index: vi,
                                bulge: b,
                            });
                        }
                        backing.ha_lb_offs.push(backing.ha_lbulges.len() as u32);
                    }
                    backing
                        .ha_loop_offs
                        .push((backing.ha_lv_offs.len() - 1) as u32);
                }
                EntityGeometry::Text {
                    position,
                    align_point,
                    height,
                    rotation,
                    text,
                    style_id,
                    h_align,
                    v_align,
                    extrusion,
                } => {
                    let idx = backing.tx_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_TEXT);
                    backing.order_indices.push(idx);
                    backing.tx_common.push(common);
                    backing.tx_pos.push(*position);
                    backing.tx_has_align.push(align_point.is_some());
                    backing
                        .tx_align
                        .push(align_point.unwrap_or([0.0, 0.0, 0.0]));
                    backing.tx_height.push(*height);
                    backing.tx_rot.push(*rotation);
                    tx_str_ids.push(*text);
                    backing.tx_style.push(style_id.0);
                    backing.tx_halign.push(*h_align);
                    backing.tx_valign.push(*v_align);
                    backing.tx_has_ext.push(extrusion.is_some());
                    backing.tx_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::MText {
                    position,
                    width,
                    height,
                    rotation,
                    text,
                    style_id,
                    attachment,
                    extrusion,
                } => {
                    let idx = backing.mt_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_MTEXT);
                    backing.order_indices.push(idx);
                    backing.mt_common.push(common);
                    backing.mt_pos.push(*position);
                    backing.mt_width.push(*width);
                    backing.mt_height.push(*height);
                    backing.mt_rot.push(*rotation);
                    mt_str_ids.push(*text);
                    backing.mt_style.push(style_id.0);
                    backing.mt_attach.push(*attachment);
                    backing.mt_has_ext.push(extrusion.is_some());
                    backing.mt_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::BlockInsert {
                    block_id,
                    position,
                    scale,
                    rotation,
                    rows,
                    cols,
                    row_spacing,
                    col_spacing,
                    extrusion,
                } => {
                    let idx = backing.bi_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_BLOCK_INSERT);
                    backing.order_indices.push(idx);
                    backing.bi_common.push(common);
                    backing.bi_block_id.push(block_id.0);
                    backing.bi_pos.push(*position);
                    backing.bi_scale.push(*scale);
                    backing.bi_rot.push(*rotation);
                    backing.bi_rows.push(*rows);
                    backing.bi_cols.push(*cols);
                    backing.bi_row_sp.push(*row_spacing);
                    backing.bi_col_sp.push(*col_spacing);
                    backing.bi_has_ext.push(extrusion.is_some());
                    backing.bi_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::Dimension {
                    dim_style_id,
                    overrides,
                    kind,
                    text_midpoint,
                    text_override,
                    text_rotation,
                    attachment_point,
                    actual_measurement,
                    assoc_block_id,
                    associative,
                    extrusion,
                } => {
                    let v = &mut backing.v02;
                    let idx = v.dim_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_DIMENSION);
                    backing.order_indices.push(idx);
                    v.dim_common.push(common);
                    v.dim_style_id.push(dim_style_id.0);
                    v.dim_overrides.push(CadfDimStyleOverrides::from_cadf(
                        overrides,
                        &backing.strings,
                    ));
                    let z = [0.0, 0.0, 0.0];
                    let (ktag, p1, p2, p3, p4, p5, s1, s2, kf) = match kind {
                        DimensionKind::Linear {
                            def_point_1,
                            def_point_2,
                            dim_line_point,
                            rotation,
                            oblique_angle,
                        } => (
                            CADF_DIM_KIND_LINEAR,
                            *def_point_1,
                            *def_point_2,
                            *dim_line_point,
                            z,
                            z,
                            *rotation,
                            *oblique_angle,
                            false,
                        ),
                        DimensionKind::Aligned {
                            def_point_1,
                            def_point_2,
                            dim_line_point,
                            oblique_angle,
                        } => (
                            CADF_DIM_KIND_ALIGNED,
                            *def_point_1,
                            *def_point_2,
                            *dim_line_point,
                            z,
                            z,
                            0.0,
                            *oblique_angle,
                            false,
                        ),
                        DimensionKind::Angular {
                            line1_start,
                            line1_end,
                            line2_start,
                            line2_end,
                            arc_point,
                        } => (
                            CADF_DIM_KIND_ANGULAR,
                            *line1_start,
                            *line1_end,
                            *line2_start,
                            *line2_end,
                            *arc_point,
                            0.0,
                            0.0,
                            false,
                        ),
                        DimensionKind::Angular3P {
                            vertex,
                            point_1,
                            point_2,
                            arc_point,
                        } => (
                            CADF_DIM_KIND_ANGULAR_3P,
                            *vertex,
                            *point_1,
                            *point_2,
                            *arc_point,
                            z,
                            0.0,
                            0.0,
                            false,
                        ),
                        DimensionKind::Diameter {
                            chord_point_1,
                            chord_point_2,
                            leader_length,
                        } => (
                            CADF_DIM_KIND_DIAMETER,
                            *chord_point_1,
                            *chord_point_2,
                            z,
                            z,
                            z,
                            *leader_length,
                            0.0,
                            false,
                        ),
                        DimensionKind::Radius {
                            center,
                            chord_point,
                            leader_length,
                        } => (
                            CADF_DIM_KIND_RADIUS,
                            *center,
                            *chord_point,
                            z,
                            z,
                            z,
                            *leader_length,
                            0.0,
                            false,
                        ),
                        DimensionKind::Ordinate {
                            feature_point,
                            leader_end,
                            is_x_datum,
                            origin,
                        } => (
                            CADF_DIM_KIND_ORDINATE,
                            *feature_point,
                            *leader_end,
                            *origin,
                            z,
                            z,
                            0.0,
                            0.0,
                            *is_x_datum,
                        ),
                        DimensionKind::ArcLength {
                            center,
                            point_1,
                            point_2,
                            arc_point,
                            is_partial,
                        } => (
                            CADF_DIM_KIND_ARC_LENGTH,
                            *center,
                            *point_1,
                            *point_2,
                            *arc_point,
                            z,
                            0.0,
                            0.0,
                            *is_partial,
                        ),
                    };
                    v.dim_kind.push(ktag);
                    v.dim_p1.push(p1);
                    v.dim_p2.push(p2);
                    v.dim_p3.push(p3);
                    v.dim_p4.push(p4);
                    v.dim_p5.push(p5);
                    v.dim_s1.push(s1);
                    v.dim_s2.push(s2);
                    v.dim_kflag.push(kf);
                    v.dim_has_mid.push(text_midpoint.is_some());
                    v.dim_mid.push(text_midpoint.unwrap_or(z));
                    v.dim_has_txt.push(text_override.is_some());
                    v.dim_txt.push(match *text_override {
                        Some(sid) => CadfStrView::from_str(backing.strings.get(sid).unwrap_or("")),
                        None => CadfStrView::empty(),
                    });
                    v.dim_txt_rot.push(*text_rotation);
                    v.dim_attach.push(*attachment_point);
                    v.dim_has_meas.push(actual_measurement.is_some());
                    v.dim_meas.push(actual_measurement.unwrap_or(0.0));
                    v.dim_has_blk.push(assoc_block_id.is_some());
                    v.dim_blk.push(assoc_block_id.map_or(0, |id| id.0));
                    push_assoc(associative, &mut v.dim_assocs, &mut v.dim_anchors);
                    v.dim_has_ext.push(extrusion.is_some());
                    v.dim_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::Viewport {
                    center,
                    width,
                    height,
                    view_center,
                    view_target,
                    view_direction,
                    view_height,
                    twist_angle,
                    lens_length,
                    front_clip_z,
                    back_clip_z,
                    viewport_number,
                    status_flags,
                    clip,
                    layer_overrides,
                } => {
                    let v = &mut backing.v02;
                    let idx = v.vp_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_VIEWPORT);
                    backing.order_indices.push(idx);
                    v.vp_common.push(common);
                    v.vp_center.push(*center);
                    v.vp_width.push(*width);
                    v.vp_height.push(*height);
                    v.vp_vcenter.push(*view_center);
                    v.vp_vtarget.push(*view_target);
                    v.vp_vdir.push(*view_direction);
                    v.vp_vheight.push(*view_height);
                    v.vp_twist.push(*twist_angle);
                    v.vp_lens.push(*lens_length);
                    v.vp_fclip.push(*front_clip_z);
                    v.vp_bclip.push(*back_clip_z);
                    v.vp_num.push(*viewport_number);
                    v.vp_flags.push(*status_flags);
                    match clip {
                        None => {
                            v.vp_clip_kind.push(CADF_VIEWPORT_CLIP_NONE);
                            v.vp_clip_eid.push(0);
                        }
                        Some(ViewportClip::EntityRef(eid)) => {
                            v.vp_clip_kind.push(CADF_VIEWPORT_CLIP_ENTITY_REF);
                            v.vp_clip_eid.push(eid.0);
                        }
                        Some(ViewportClip::InlineLoop { vertices, bulges }) => {
                            v.vp_clip_kind.push(CADF_VIEWPORT_CLIP_INLINE_LOOP);
                            v.vp_clip_eid.push(0);
                            v.vp_cverts.extend_from_slice(vertices);
                            for &(vi, b) in bulges {
                                v.vp_cbulges.push(CadfBulgeEntry {
                                    vertex_index: vi,
                                    bulge: b,
                                });
                            }
                        }
                    }
                    v.vp_cv_offs.push(v.vp_cverts.len() as u32);
                    v.vp_cb_offs.push(v.vp_cbulges.len() as u32);
                    for lo in layer_overrides {
                        v.vp_lovrs.push(CadfViewportLayerOverride {
                            layer_id: lo.layer_id.0,
                            frozen: lo.frozen,
                            has_color: lo.color.is_some(),
                            color: lo
                                .color
                                .map(CadfColor::from_cadf)
                                .unwrap_or(CadfColor::from_cadf(Color::ByLayer)),
                            has_linetype_id: lo.linetype_id.is_some(),
                            linetype_id: lo.linetype_id.map_or(0, |id| id.0),
                            has_lineweight: lo.lineweight.is_some(),
                            lineweight: lo.lineweight.unwrap_or(0),
                            has_transparency: lo.transparency.is_some(),
                            transparency: lo.transparency.unwrap_or(0),
                        });
                    }
                    v.vp_lo_offs.push(v.vp_lovrs.len() as u32);
                }
                EntityGeometry::Ray { origin, direction } => {
                    let v = &mut backing.v02;
                    let idx = v.ray_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_RAY);
                    backing.order_indices.push(idx);
                    v.ray_common.push(common);
                    v.ray_origin.push(*origin);
                    v.ray_dir.push(*direction);
                }
                EntityGeometry::XLine { origin, direction } => {
                    let v = &mut backing.v02;
                    let idx = v.xl_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_XLINE);
                    backing.order_indices.push(idx);
                    v.xl_common.push(common);
                    v.xl_origin.push(*origin);
                    v.xl_dir.push(*direction);
                }
                EntityGeometry::Leader {
                    vertices,
                    dim_style_id,
                    overrides,
                    annotation_ref,
                    annotation_type,
                    arrowhead_enabled,
                    hookline_enabled,
                    hookline_positive_x,
                    spline_path,
                    horizontal_dir,
                    text_height,
                    text_width,
                    associative,
                    extrusion,
                } => {
                    let v = &mut backing.v02;
                    let idx = v.ldr_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_LEADER);
                    backing.order_indices.push(idx);
                    v.ldr_common.push(common);
                    v.ldr_verts.extend_from_slice(vertices);
                    v.ldr_voffs.push(v.ldr_verts.len() as u32);
                    v.ldr_style_id.push(dim_style_id.0);
                    v.ldr_overrides.push(CadfDimStyleOverrides::from_cadf(
                        overrides,
                        &backing.strings,
                    ));
                    v.ldr_has_ann.push(annotation_ref.is_some());
                    v.ldr_ann.push(annotation_ref.map_or(0, |id| id.0));
                    v.ldr_ann_type.push(*annotation_type);
                    v.ldr_arrow.push(*arrowhead_enabled);
                    v.ldr_hook.push(*hookline_enabled);
                    v.ldr_hook_pos.push(*hookline_positive_x);
                    v.ldr_spline.push(*spline_path);
                    v.ldr_hdir.push(*horizontal_dir);
                    v.ldr_th.push(*text_height);
                    v.ldr_tw.push(*text_width);
                    push_assoc(associative, &mut v.ldr_assocs, &mut v.ldr_anchors);
                    v.ldr_has_ext.push(extrusion.is_some());
                    v.ldr_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::MLeader {
                    style_id,
                    leader_clusters,
                    content,
                    scale,
                    leader_type,
                    enable_landing,
                    enable_dogleg,
                    associative,
                    extrusion,
                } => {
                    let v = &mut backing.v02;
                    let idx = v.ml_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_MLEADER);
                    backing.order_indices.push(idx);
                    v.ml_common.push(common);
                    v.ml_style_id.push(style_id.0);
                    for cl in leader_clusters {
                        let line_offset = (v.ml_lvoffs.len() - 1) as u32;
                        for ln in &cl.lines {
                            v.ml_lverts.extend_from_slice(&ln.vertices);
                            v.ml_lvoffs.push(v.ml_lverts.len() as u32);
                        }
                        v.ml_clusters.push(CadfMLeaderClusterInfo {
                            landing_point: cl.landing_point,
                            dogleg_vector: cl.dogleg_vector,
                            dogleg_length: cl.dogleg_length,
                            line_offset,
                            line_count: cl.lines.len() as u32,
                        });
                    }
                    v.ml_coffs.push(v.ml_clusters.len() as u32);
                    let content_info = match content {
                        MLeaderContent::None => CadfMLeaderContentInfo {
                            kind: CADF_MLEADER_CONTENT_NONE,
                            position: [0.0, 0.0, 0.0],
                            direction: [1.0, 0.0, 0.0],
                            text: CadfStrView::empty(),
                            text_style_id: 0,
                            text_height: 0.0,
                            width: 0.0,
                            rotation: 0.0,
                            attachment: 0,
                            color: CadfColor::from_cadf(Color::ByLayer),
                            block_id: 0,
                            scale: [1.0, 1.0, 1.0],
                            attr_offset: 0,
                            attr_count: 0,
                        },
                        MLeaderContent::MText {
                            position,
                            direction,
                            text,
                            text_style_id,
                            text_height,
                            width,
                            rotation,
                            attachment,
                            color,
                        } => CadfMLeaderContentInfo {
                            kind: CADF_MLEADER_CONTENT_MTEXT,
                            position: *position,
                            direction: *direction,
                            text: CadfStrView::from_str(backing.strings.get(*text).unwrap_or("")),
                            text_style_id: text_style_id.0,
                            text_height: *text_height,
                            width: *width,
                            rotation: *rotation,
                            attachment: *attachment,
                            color: CadfColor::from_cadf(*color),
                            block_id: 0,
                            scale: [1.0, 1.0, 1.0],
                            attr_offset: 0,
                            attr_count: 0,
                        },
                        MLeaderContent::Block {
                            block_id,
                            position,
                            scale: bscale,
                            rotation,
                            color,
                            attributes,
                        } => {
                            let attr_offset = v.ml_attrs.len() as u32;
                            for &(tid, vid) in attributes {
                                v.ml_attrs.push(CadfMLeaderAttrEntry {
                                    tag: CadfStrView::from_str(
                                        backing.strings.get(tid).unwrap_or(""),
                                    ),
                                    value: CadfStrView::from_str(
                                        backing.strings.get(vid).unwrap_or(""),
                                    ),
                                });
                            }
                            CadfMLeaderContentInfo {
                                kind: CADF_MLEADER_CONTENT_BLOCK,
                                position: *position,
                                direction: [1.0, 0.0, 0.0],
                                text: CadfStrView::empty(),
                                text_style_id: 0,
                                text_height: 0.0,
                                width: 0.0,
                                rotation: *rotation,
                                attachment: 0,
                                color: CadfColor::from_cadf(*color),
                                block_id: block_id.0,
                                scale: *bscale,
                                attr_offset,
                                attr_count: attributes.len() as u32,
                            }
                        }
                    };
                    v.ml_contents.push(content_info);
                    v.ml_scale.push(*scale);
                    v.ml_ltype.push(*leader_type);
                    v.ml_eland.push(*enable_landing);
                    v.ml_edog.push(*enable_dogleg);
                    push_assoc(associative, &mut v.ml_assocs, &mut v.ml_anchors);
                    v.ml_has_ext.push(extrusion.is_some());
                    v.ml_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
                EntityGeometry::Table {
                    style_id,
                    position,
                    direction,
                    rows,
                    cols,
                    row_heights,
                    col_widths,
                    flow_direction,
                    cells,
                    merges,
                    extrusion,
                } => {
                    let v = &mut backing.v02;
                    let idx = v.tbl_common.len() as u32;
                    backing.order_kinds.push(CADF_ENTITY_KIND_TABLE);
                    backing.order_indices.push(idx);
                    v.tbl_common.push(common);
                    v.tbl_style_id.push(style_id.0);
                    v.tbl_pos.push(*position);
                    v.tbl_dir.push(*direction);
                    v.tbl_rows.push(*rows);
                    v.tbl_cols.push(*cols);
                    v.tbl_rheights.extend_from_slice(row_heights);
                    v.tbl_rhoffs.push(v.tbl_rheights.len() as u32);
                    v.tbl_cwidths.extend_from_slice(col_widths);
                    v.tbl_cwoffs.push(v.tbl_cwidths.len() as u32);
                    v.tbl_flow.push(*flow_direction);
                    for cell in cells {
                        let (ckind, text, block_id, block_scale, block_rotation, block_auto_fit) =
                            match cell.content {
                                TableCellContent::Empty => (
                                    CADF_TABLE_CELL_EMPTY,
                                    CadfStrView::empty(),
                                    0,
                                    1.0,
                                    0.0,
                                    false,
                                ),
                                TableCellContent::Text(sid) => (
                                    CADF_TABLE_CELL_TEXT,
                                    CadfStrView::from_str(backing.strings.get(sid).unwrap_or("")),
                                    0,
                                    1.0,
                                    0.0,
                                    false,
                                ),
                                TableCellContent::Block {
                                    block_id,
                                    scale,
                                    rotation,
                                    auto_fit,
                                } => (
                                    CADF_TABLE_CELL_BLOCK,
                                    CadfStrView::empty(),
                                    block_id.0,
                                    scale,
                                    rotation,
                                    auto_fit,
                                ),
                            };
                        v.tbl_cells.push(CadfTableCellInfo {
                            row: cell.row,
                            col: cell.col,
                            content_kind: ckind,
                            text,
                            block_id,
                            block_scale,
                            block_rotation,
                            block_auto_fit,
                            has_text_style_id: cell.text_style_id.is_some(),
                            text_style_id: cell.text_style_id.map_or(0, |id| id.0),
                            has_text_height: cell.text_height.is_some(),
                            text_height: cell.text_height.unwrap_or(0.0),
                            has_text_color: cell.text_color.is_some(),
                            text_color: cell
                                .text_color
                                .map(CadfColor::from_cadf)
                                .unwrap_or(CadfColor::from_cadf(Color::ByLayer)),
                            has_background_color: cell.background_color.is_some(),
                            background_color: cell
                                .background_color
                                .map(CadfColor::from_cadf)
                                .unwrap_or(CadfColor::from_cadf(Color::ByLayer)),
                            alignment: cell.alignment,
                            rotation: cell.rotation,
                            has_margins: cell.margins.is_some(),
                            margins: cell.margins.unwrap_or([0.0, 0.0]),
                            border_mask: cell.border_mask,
                            has_border_color: cell.border_color.is_some(),
                            border_color: cell
                                .border_color
                                .map(CadfColor::from_cadf)
                                .unwrap_or(CadfColor::from_cadf(Color::ByLayer)),
                            has_border_lineweight: cell.border_lineweight.is_some(),
                            border_lineweight: cell.border_lineweight.unwrap_or(0),
                        });
                    }
                    v.tbl_coffs.push(v.tbl_cells.len() as u32);
                    for m in merges {
                        v.tbl_merges.push(CadfTableCellMergeInfo {
                            top_row: m.top_row,
                            bottom_row: m.bottom_row,
                            left_col: m.left_col,
                            right_col: m.right_col,
                        });
                    }
                    v.tbl_moffs.push(v.tbl_merges.len() as u32);
                    v.tbl_has_ext.push(extrusion.is_some());
                    v.tbl_ext.push(extrusion.unwrap_or([0.0, 0.0, 1.0]));
                }
            }
        }

        // Populate borrowed CadfStrViews pointing into `backing.strings` (immutable once boxed).
        for sid in ha_pat_ids {
            let s = backing.strings.get(sid).unwrap_or("");
            backing.ha_pattern_views.push(CadfStrView::from_str(s));
        }
        for sid in tx_str_ids {
            let s = backing.strings.get(sid).unwrap_or("");
            backing.tx_views.push(CadfStrView::from_str(s));
        }
        for sid in mt_str_ids {
            let s = backing.strings.get(sid).unwrap_or("");
            backing.mt_views.push(CadfStrView::from_str(s));
        }

        // Finalize cached v0.2 batch views pointing into `backing.v02` (immutable once boxed).
        {
            let v = &backing.v02;
            backing.dim_batch = CadfDimensionBatch {
                count: v.dim_common.len(),
                common: ptr_or_null(&v.dim_common),
                dim_style_ids: ptr_or_null(&v.dim_style_id),
                overrides: ptr_or_null(&v.dim_overrides),
                kinds: ptr_or_null(&v.dim_kind),
                p1: ptr_or_null(&v.dim_p1),
                p2: ptr_or_null(&v.dim_p2),
                p3: ptr_or_null(&v.dim_p3),
                p4: ptr_or_null(&v.dim_p4),
                p5: ptr_or_null(&v.dim_p5),
                scalar1: ptr_or_null(&v.dim_s1),
                scalar2: ptr_or_null(&v.dim_s2),
                kind_flags: ptr_or_null(&v.dim_kflag),
                has_text_midpoint: ptr_or_null(&v.dim_has_mid),
                text_midpoints: ptr_or_null(&v.dim_mid),
                has_text_override: ptr_or_null(&v.dim_has_txt),
                text_overrides: ptr_or_null(&v.dim_txt),
                text_rotations: ptr_or_null(&v.dim_txt_rot),
                attachment_points: ptr_or_null(&v.dim_attach),
                has_actual_measurement: ptr_or_null(&v.dim_has_meas),
                actual_measurements: ptr_or_null(&v.dim_meas),
                has_assoc_block_id: ptr_or_null(&v.dim_has_blk),
                assoc_block_ids: ptr_or_null(&v.dim_blk),
                associatives: ptr_or_null(&v.dim_assocs),
                assoc_anchors: ptr_or_null(&v.dim_anchors),
                assoc_anchors_len: v.dim_anchors.len(),
                has_extrusion: ptr_or_null(&v.dim_has_ext),
                extrusions: ptr_or_null(&v.dim_ext),
            };
            backing.vp_batch = CadfViewportBatch {
                count: v.vp_common.len(),
                common: ptr_or_null(&v.vp_common),
                centers: ptr_or_null(&v.vp_center),
                widths: ptr_or_null(&v.vp_width),
                heights: ptr_or_null(&v.vp_height),
                view_centers: ptr_or_null(&v.vp_vcenter),
                view_targets: ptr_or_null(&v.vp_vtarget),
                view_directions: ptr_or_null(&v.vp_vdir),
                view_heights: ptr_or_null(&v.vp_vheight),
                twist_angles: ptr_or_null(&v.vp_twist),
                lens_lengths: ptr_or_null(&v.vp_lens),
                front_clip_zs: ptr_or_null(&v.vp_fclip),
                back_clip_zs: ptr_or_null(&v.vp_bclip),
                viewport_numbers: ptr_or_null(&v.vp_num),
                status_flags: ptr_or_null(&v.vp_flags),
                clip_kinds: ptr_or_null(&v.vp_clip_kind),
                clip_entity_ids: ptr_or_null(&v.vp_clip_eid),
                clip_vertex_offsets: ptr_or_null(&v.vp_cv_offs),
                clip_vertices: ptr_or_null(&v.vp_cverts),
                clip_vertices_len: v.vp_cverts.len(),
                clip_bulge_offsets: ptr_or_null(&v.vp_cb_offs),
                clip_bulges: ptr_or_null(&v.vp_cbulges),
                clip_bulges_len: v.vp_cbulges.len(),
                layer_override_offsets: ptr_or_null(&v.vp_lo_offs),
                layer_overrides: ptr_or_null(&v.vp_lovrs),
                layer_overrides_len: v.vp_lovrs.len(),
            };
            backing.ray_batch = CadfRayBatch {
                count: v.ray_common.len(),
                common: ptr_or_null(&v.ray_common),
                origins: ptr_or_null(&v.ray_origin),
                directions: ptr_or_null(&v.ray_dir),
            };
            backing.xline_batch = CadfXLineBatch {
                count: v.xl_common.len(),
                common: ptr_or_null(&v.xl_common),
                origins: ptr_or_null(&v.xl_origin),
                directions: ptr_or_null(&v.xl_dir),
            };
            backing.ldr_batch = CadfLeaderBatch {
                count: v.ldr_common.len(),
                common: ptr_or_null(&v.ldr_common),
                vertex_offsets: ptr_or_null(&v.ldr_voffs),
                vertices: ptr_or_null(&v.ldr_verts),
                vertices_len: v.ldr_verts.len(),
                dim_style_ids: ptr_or_null(&v.ldr_style_id),
                overrides: ptr_or_null(&v.ldr_overrides),
                has_annotation_ref: ptr_or_null(&v.ldr_has_ann),
                annotation_refs: ptr_or_null(&v.ldr_ann),
                annotation_types: ptr_or_null(&v.ldr_ann_type),
                arrowhead_enabled: ptr_or_null(&v.ldr_arrow),
                hookline_enabled: ptr_or_null(&v.ldr_hook),
                hookline_positive_x: ptr_or_null(&v.ldr_hook_pos),
                spline_path: ptr_or_null(&v.ldr_spline),
                horizontal_dirs: ptr_or_null(&v.ldr_hdir),
                text_heights: ptr_or_null(&v.ldr_th),
                text_widths: ptr_or_null(&v.ldr_tw),
                associatives: ptr_or_null(&v.ldr_assocs),
                assoc_anchors: ptr_or_null(&v.ldr_anchors),
                assoc_anchors_len: v.ldr_anchors.len(),
                has_extrusion: ptr_or_null(&v.ldr_has_ext),
                extrusions: ptr_or_null(&v.ldr_ext),
            };
            backing.mldr_batch = CadfMLeaderBatch {
                count: v.ml_common.len(),
                common: ptr_or_null(&v.ml_common),
                style_ids: ptr_or_null(&v.ml_style_id),
                cluster_offsets: ptr_or_null(&v.ml_coffs),
                clusters: ptr_or_null(&v.ml_clusters),
                clusters_len: v.ml_clusters.len(),
                line_vertex_offsets: ptr_or_null(&v.ml_lvoffs),
                total_lines: v.ml_lvoffs.len().saturating_sub(1),
                line_vertices: ptr_or_null(&v.ml_lverts),
                line_vertices_len: v.ml_lverts.len(),
                contents: ptr_or_null(&v.ml_contents),
                attributes: ptr_or_null(&v.ml_attrs),
                attributes_len: v.ml_attrs.len(),
                scales: ptr_or_null(&v.ml_scale),
                leader_types: ptr_or_null(&v.ml_ltype),
                enable_landing: ptr_or_null(&v.ml_eland),
                enable_dogleg: ptr_or_null(&v.ml_edog),
                associatives: ptr_or_null(&v.ml_assocs),
                assoc_anchors: ptr_or_null(&v.ml_anchors),
                assoc_anchors_len: v.ml_anchors.len(),
                has_extrusion: ptr_or_null(&v.ml_has_ext),
                extrusions: ptr_or_null(&v.ml_ext),
            };
            backing.tbl_batch = CadfTableBatch {
                count: v.tbl_common.len(),
                common: ptr_or_null(&v.tbl_common),
                style_ids: ptr_or_null(&v.tbl_style_id),
                positions: ptr_or_null(&v.tbl_pos),
                directions: ptr_or_null(&v.tbl_dir),
                rows: ptr_or_null(&v.tbl_rows),
                cols: ptr_or_null(&v.tbl_cols),
                row_height_offsets: ptr_or_null(&v.tbl_rhoffs),
                row_heights: ptr_or_null(&v.tbl_rheights),
                row_heights_len: v.tbl_rheights.len(),
                col_width_offsets: ptr_or_null(&v.tbl_cwoffs),
                col_widths: ptr_or_null(&v.tbl_cwidths),
                col_widths_len: v.tbl_cwidths.len(),
                flow_directions: ptr_or_null(&v.tbl_flow),
                cell_offsets: ptr_or_null(&v.tbl_coffs),
                cells: ptr_or_null(&v.tbl_cells),
                cells_len: v.tbl_cells.len(),
                merge_offsets: ptr_or_null(&v.tbl_moffs),
                merges: ptr_or_null(&v.tbl_merges),
                merges_len: v.tbl_merges.len(),
                has_extrusion: ptr_or_null(&v.tbl_has_ext),
                extrusions: ptr_or_null(&v.tbl_ext),
            };
        }

        let total_loops = backing.ha_lv_offs.len().saturating_sub(1);
        let view = Box::new(CadfReadBatchView {
            total_count: backing.order_kinds.len(),
            order_kinds: ptr_or_null(&backing.order_kinds),
            order_indices: ptr_or_null(&backing.order_indices),
            points: CadfPointBatch {
                count: backing.pt_common.len(),
                common: ptr_or_null(&backing.pt_common),
                positions: ptr_or_null(&backing.pt_pos),
            },
            lines: CadfLineBatch {
                count: backing.ln_common.len(),
                common: ptr_or_null(&backing.ln_common),
                starts: ptr_or_null(&backing.ln_start),
                ends: ptr_or_null(&backing.ln_end),
            },
            circles: CadfCircleBatch {
                count: backing.ci_common.len(),
                common: ptr_or_null(&backing.ci_common),
                centers: ptr_or_null(&backing.ci_center),
                radii: ptr_or_null(&backing.ci_radius),
                has_extrusion: ptr_or_null(&backing.ci_has_ext),
                extrusions: ptr_or_null(&backing.ci_ext),
            },
            arcs: CadfArcBatch {
                count: backing.ar_common.len(),
                common: ptr_or_null(&backing.ar_common),
                centers: ptr_or_null(&backing.ar_center),
                radii: ptr_or_null(&backing.ar_radius),
                start_angles: ptr_or_null(&backing.ar_start),
                end_angles: ptr_or_null(&backing.ar_end),
                has_extrusion: ptr_or_null(&backing.ar_has_ext),
                extrusions: ptr_or_null(&backing.ar_ext),
            },
            ellipses: CadfEllipseBatch {
                count: backing.el_common.len(),
                common: ptr_or_null(&backing.el_common),
                centers: ptr_or_null(&backing.el_center),
                major_axes: ptr_or_null(&backing.el_major),
                minor_ratios: ptr_or_null(&backing.el_ratio),
                start_params: ptr_or_null(&backing.el_start),
                end_params: ptr_or_null(&backing.el_end),
                has_extrusion: ptr_or_null(&backing.el_has_ext),
                extrusions: ptr_or_null(&backing.el_ext),
            },
            polylines3d: CadfPolyline3dBatch {
                count: backing.pl_common.len(),
                common: ptr_or_null(&backing.pl_common),
                closed: ptr_or_null(&backing.pl_closed),
                vertex_offsets: ptr_or_null(&backing.pl_voffs),
                vertices: ptr_or_null(&backing.pl_verts),
                vertices_len: backing.pl_verts.len(),
            },
            lwpolylines: CadfLwPolylineBatch {
                count: backing.lw_common.len(),
                common: ptr_or_null(&backing.lw_common),
                closed: ptr_or_null(&backing.lw_closed),
                elevations: ptr_or_null(&backing.lw_elev),
                has_extrusion: ptr_or_null(&backing.lw_has_ext),
                extrusions: ptr_or_null(&backing.lw_ext),
                vertex_offsets: ptr_or_null(&backing.lw_voffs),
                vertices: ptr_or_null(&backing.lw_verts),
                vertices_len: backing.lw_verts.len(),
                bulge_offsets: ptr_or_null(&backing.lw_boffs),
                bulges: ptr_or_null(&backing.lw_bulges),
                bulges_len: backing.lw_bulges.len(),
                width_offsets: ptr_or_null(&backing.lw_woffs),
                widths: ptr_or_null(&backing.lw_widths),
                widths_len: backing.lw_widths.len(),
            },
            splines: CadfSplineBatch {
                count: backing.sp_common.len(),
                common: ptr_or_null(&backing.sp_common),
                degrees: ptr_or_null(&backing.sp_degree),
                closed: ptr_or_null(&backing.sp_closed),
                knot_offsets: ptr_or_null(&backing.sp_koffs),
                knots: ptr_or_null(&backing.sp_knots),
                knots_len: backing.sp_knots.len(),
                control_point_offsets: ptr_or_null(&backing.sp_cpoffs),
                control_points: ptr_or_null(&backing.sp_cps),
                control_points_len: backing.sp_cps.len(),
                weight_offsets: ptr_or_null(&backing.sp_woffs),
                weights: ptr_or_null(&backing.sp_weights),
                weights_len: backing.sp_weights.len(),
            },
            hatches: CadfHatchBatch {
                count: backing.ha_common.len(),
                common: ptr_or_null(&backing.ha_common),
                pattern_names: ptr_or_null(&backing.ha_pattern_views),
                solid: ptr_or_null(&backing.ha_solid),
                angles: ptr_or_null(&backing.ha_angle),
                scales: ptr_or_null(&backing.ha_scale),
                elevations: ptr_or_null(&backing.ha_elev),
                has_extrusion: ptr_or_null(&backing.ha_has_ext),
                extrusions: ptr_or_null(&backing.ha_ext),
                loop_offsets: ptr_or_null(&backing.ha_loop_offs),
                total_loops,
                loop_vertex_offsets: ptr_or_null(&backing.ha_lv_offs),
                loop_vertices: ptr_or_null(&backing.ha_lverts),
                loop_vertices_len: backing.ha_lverts.len(),
                loop_bulge_offsets: ptr_or_null(&backing.ha_lb_offs),
                loop_bulges: ptr_or_null(&backing.ha_lbulges),
                loop_bulges_len: backing.ha_lbulges.len(),
            },
            texts: CadfTextBatch {
                count: backing.tx_common.len(),
                common: ptr_or_null(&backing.tx_common),
                positions: ptr_or_null(&backing.tx_pos),
                has_align_point: ptr_or_null(&backing.tx_has_align),
                align_points: ptr_or_null(&backing.tx_align),
                heights: ptr_or_null(&backing.tx_height),
                rotations: ptr_or_null(&backing.tx_rot),
                texts: ptr_or_null(&backing.tx_views),
                style_ids: ptr_or_null(&backing.tx_style),
                h_aligns: ptr_or_null(&backing.tx_halign),
                v_aligns: ptr_or_null(&backing.tx_valign),
                has_extrusion: ptr_or_null(&backing.tx_has_ext),
                extrusions: ptr_or_null(&backing.tx_ext),
            },
            mtexts: CadfMTextBatch {
                count: backing.mt_common.len(),
                common: ptr_or_null(&backing.mt_common),
                positions: ptr_or_null(&backing.mt_pos),
                widths: ptr_or_null(&backing.mt_width),
                heights: ptr_or_null(&backing.mt_height),
                rotations: ptr_or_null(&backing.mt_rot),
                texts: ptr_or_null(&backing.mt_views),
                style_ids: ptr_or_null(&backing.mt_style),
                attachments: ptr_or_null(&backing.mt_attach),
                has_extrusion: ptr_or_null(&backing.mt_has_ext),
                extrusions: ptr_or_null(&backing.mt_ext),
            },
            block_inserts: CadfBlockInsertBatch {
                count: backing.bi_common.len(),
                common: ptr_or_null(&backing.bi_common),
                block_ids: ptr_or_null(&backing.bi_block_id),
                positions: ptr_or_null(&backing.bi_pos),
                scales: ptr_or_null(&backing.bi_scale),
                rotations: ptr_or_null(&backing.bi_rot),
                rows: ptr_or_null(&backing.bi_rows),
                cols: ptr_or_null(&backing.bi_cols),
                row_spacings: ptr_or_null(&backing.bi_row_sp),
                col_spacings: ptr_or_null(&backing.bi_col_sp),
                has_extrusion: ptr_or_null(&backing.bi_has_ext),
                extrusions: ptr_or_null(&backing.bi_ext),
            },
            _backing: Box::into_raw(backing) as *mut c_void,
        });

        // SAFETY: `out_batch` is non-null.
        unsafe {
            *out_batch = Box::into_raw(view);
        }
        Ok(())
    })
}

/// Frees a `CadfReadBatchView` returned by `cadf_space_reader_next_batch`.
/// Passing `NULL` is a safe no-op.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_free(batch: *mut CadfReadBatchView) {
    crate::ffi_guard_value!((), {
        if !batch.is_null() {
            // SAFETY: `batch` and `_backing` were allocated via `Box::into_raw` in this module.
            unsafe {
                let view = Box::from_raw(batch);
                if !view._backing.is_null() {
                    drop(Box::from_raw(view._backing as *mut BatchBacking));
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// CADF v0.2 Opaque Batch Getters (ABI v2 — frozen v1 CadfReadBatchView layout)
// ---------------------------------------------------------------------------

unsafe fn backing_ref<'a>(view: *const CadfReadBatchView) -> Option<&'a BatchBacking> {
    if view.is_null() {
        return None;
    }
    // SAFETY: `view` is non-null and valid per caller contract.
    let backing_ptr = unsafe { (*view)._backing as *const BatchBacking };
    if backing_ptr.is_null() {
        return None;
    }
    // SAFETY: `_backing` is owned by `view` and remains valid until `cadf_read_batch_free`.
    Some(unsafe { &*backing_ptr })
}

/// Returns a borrowed pointer to the `Dimension` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_dimensions(
    view: *const CadfReadBatchView,
) -> *const CadfDimensionBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }.map_or(std::ptr::null(), |b| {
            &b.dim_batch as *const CadfDimensionBatch
        })
    })
}

/// Returns a borrowed pointer to the `Viewport` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_viewports(
    view: *const CadfReadBatchView,
) -> *const CadfViewportBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }.map_or(std::ptr::null(), |b| {
            &b.vp_batch as *const CadfViewportBatch
        })
    })
}

/// Returns a borrowed pointer to the `Ray` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_rays(
    view: *const CadfReadBatchView,
) -> *const CadfRayBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }
            .map_or(std::ptr::null(), |b| &b.ray_batch as *const CadfRayBatch)
    })
}

/// Returns a borrowed pointer to the `XLine` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_xlines(
    view: *const CadfReadBatchView,
) -> *const CadfXLineBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }.map_or(std::ptr::null(), |b| {
            &b.xline_batch as *const CadfXLineBatch
        })
    })
}

/// Returns a borrowed pointer to the `Leader` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_leaders(
    view: *const CadfReadBatchView,
) -> *const CadfLeaderBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }
            .map_or(std::ptr::null(), |b| &b.ldr_batch as *const CadfLeaderBatch)
    })
}

/// Returns a borrowed pointer to the `MLeader` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_mleaders(
    view: *const CadfReadBatchView,
) -> *const CadfMLeaderBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }.map_or(std::ptr::null(), |b| {
            &b.mldr_batch as *const CadfMLeaderBatch
        })
    })
}

/// Returns a borrowed pointer to the `Table` SoA batch inside `view`, or `NULL` if `view` is `NULL`.
///
/// The returned pointer remains valid until `cadf_read_batch_free(view)`.
///
/// # Safety
/// `view` must be a valid `CadfReadBatchView` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_read_batch_tables(
    view: *const CadfReadBatchView,
) -> *const CadfTableBatch {
    crate::ffi_guard_value!(std::ptr::null(), {
        // SAFETY: validated inside `backing_ref`.
        unsafe { backing_ref(view) }
            .map_or(std::ptr::null(), |b| &b.tbl_batch as *const CadfTableBatch)
    })
}
