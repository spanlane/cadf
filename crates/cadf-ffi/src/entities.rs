//! Batch SoA push functions for all 12 core CADF v0.1 entity kinds plus `CustomEntityEnvelope`.

use cadf::{
    BlockId, CustomEntityEnvelope, DimStyleId, DimStyleOverrides, DimensionKind, Entity,
    EntityGeometry, EntityId, HatchLoop, LayerId, LinetypeId, MLeaderCluster, MLeaderContent,
    MLeaderLine, MLeaderStyleId, SpaceId, TableCell, TableCellContent, TableCellMerge,
    TableStyleId, TextStyleId, ViewportClip, ViewportLayerOverride,
};

use crate::error::{CadfStatus, FfiError, FfiResult};
use crate::handles::CadfDoc;
use crate::types::{
    parse_transform_policy, read_extrusions, read_slice, CadfArcBatch, CadfBlockInsertBatch,
    CadfCircleBatch, CadfCustomEntityInfo, CadfDimensionBatch, CadfEllipseBatch, CadfHatchBatch,
    CadfLeaderBatch, CadfLineBatch, CadfLwPolylineBatch, CadfMLeaderBatch, CadfMTextBatch,
    CadfPointBatch, CadfPolyline3dBatch, CadfRayBatch, CadfSplineBatch, CadfTableBatch,
    CadfTextBatch, CadfViewportBatch, CadfXLineBatch, CADF_DIM_KIND_ALIGNED, CADF_DIM_KIND_ANGULAR,
    CADF_DIM_KIND_ANGULAR_3P, CADF_DIM_KIND_ARC_LENGTH, CADF_DIM_KIND_DIAMETER,
    CADF_DIM_KIND_LINEAR, CADF_DIM_KIND_ORDINATE, CADF_DIM_KIND_RADIUS, CADF_MLEADER_CONTENT_BLOCK,
    CADF_MLEADER_CONTENT_MTEXT, CADF_MLEADER_CONTENT_NONE, CADF_TABLE_CELL_BLOCK,
    CADF_TABLE_CELL_EMPTY, CADF_TABLE_CELL_TEXT, CADF_VIEWPORT_CLIP_ENTITY_REF,
    CADF_VIEWPORT_CLIP_INLINE_LOOP, CADF_VIEWPORT_CLIP_NONE,
};

fn validate_csr_offsets(
    offsets: &[u32],
    count: usize,
    total_len: usize,
    name: &str,
) -> FfiResult<()> {
    if offsets.len() != count + 1 {
        return Err(FfiError::invalid_arg(format!(
            "{name} length must be count + 1"
        )));
    }
    if offsets[0] != 0 {
        return Err(FfiError::invalid_arg(format!("{name}[0] must be 0")));
    }
    let mut prev = 0u32;
    for &off in &offsets[1..] {
        if off < prev {
            return Err(FfiError::invalid_arg(format!(
                "{name} must be monotonically non-decreasing"
            )));
        }
        prev = off;
    }
    if (prev as usize) > total_len {
        return Err(FfiError::invalid_arg(format!(
            "{name} final offset ({prev}) exceeds buffer length ({total_len})"
        )));
    }
    Ok(())
}

/// Pushes a SoA batch of `Point` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_points(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfPointBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let positions = unsafe { read_slice(b.positions, b.count, "batch.positions")? };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Point(positions[i]),
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of `Line` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_lines(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfLineBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let starts = unsafe { read_slice(b.starts, b.count, "batch.starts")? };
        let ends = unsafe { read_slice(b.ends, b.count, "batch.ends")? };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Line {
                    start: starts[i],
                    end: ends[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of `Circle` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_circles(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfCircleBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let centers = unsafe { read_slice(b.centers, b.count, "batch.centers")? };
        let radii = unsafe { read_slice(b.radii, b.count, "batch.radii")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Circle {
                    center: centers[i],
                    radius: radii[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of `Arc` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_arcs(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfArcBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let centers = unsafe { read_slice(b.centers, b.count, "batch.centers")? };
        let radii = unsafe { read_slice(b.radii, b.count, "batch.radii")? };
        let start_angles = unsafe { read_slice(b.start_angles, b.count, "batch.start_angles")? };
        let end_angles = unsafe { read_slice(b.end_angles, b.count, "batch.end_angles")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Arc {
                    center: centers[i],
                    radius: radii[i],
                    start_angle: start_angles[i],
                    end_angle: end_angles[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of `Ellipse` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_ellipses(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfEllipseBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let centers = unsafe { read_slice(b.centers, b.count, "batch.centers")? };
        let major_axes = unsafe { read_slice(b.major_axes, b.count, "batch.major_axes")? };
        let minor_ratios = unsafe { read_slice(b.minor_ratios, b.count, "batch.minor_ratios")? };
        let start_params = unsafe { read_slice(b.start_params, b.count, "batch.start_params")? };
        let end_params = unsafe { read_slice(b.end_params, b.count, "batch.end_params")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Ellipse {
                    center: centers[i],
                    major_axis: major_axes[i],
                    minor_ratio: minor_ratios[i],
                    start_param: start_params[i],
                    end_param: end_params[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of 3D `Polyline3d` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_polylines(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfPolyline3dBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees array lengths match CSR descriptors.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let closed = unsafe { read_slice(b.closed, b.count, "batch.closed")? };
        let v_offs = unsafe { read_slice(b.vertex_offsets, b.count + 1, "batch.vertex_offsets")? };
        let verts = unsafe { read_slice(b.vertices, b.vertices_len, "batch.vertices")? };
        validate_csr_offsets(v_offs, b.count, verts.len(), "batch.vertex_offsets")?;

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let s = v_offs[i] as usize;
            let e = v_offs[i + 1] as usize;
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Polyline3d {
                    vertices: verts[s..e].to_vec(),
                    closed: closed[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of 2D `LwPolyline` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_lwpolylines(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfLwPolylineBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees array lengths match CSR descriptors.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let closed = unsafe { read_slice(b.closed, b.count, "batch.closed")? };
        let elevations = unsafe { read_slice(b.elevations, b.count, "batch.elevations")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };
        let v_offs = unsafe { read_slice(b.vertex_offsets, b.count + 1, "batch.vertex_offsets")? };
        let verts = unsafe { read_slice(b.vertices, b.vertices_len, "batch.vertices")? };
        validate_csr_offsets(v_offs, b.count, verts.len(), "batch.vertex_offsets")?;

        let (b_offs, bulges) = if b.bulge_offsets.is_null() {
            (None, &[][..])
        } else {
            // SAFETY: non-null per check above.
            let offs = unsafe { read_slice(b.bulge_offsets, b.count + 1, "batch.bulge_offsets")? };
            let vals = unsafe { read_slice(b.bulges, b.bulges_len, "batch.bulges")? };
            validate_csr_offsets(offs, b.count, vals.len(), "batch.bulge_offsets")?;
            (Some(offs), vals)
        };

        let (w_offs, widths) = if b.width_offsets.is_null() {
            (None, &[][..])
        } else {
            // SAFETY: non-null per check above.
            let offs = unsafe { read_slice(b.width_offsets, b.count + 1, "batch.width_offsets")? };
            let vals = unsafe { read_slice(b.widths, b.widths_len, "batch.widths")? };
            validate_csr_offsets(offs, b.count, vals.len(), "batch.width_offsets")?;
            (Some(offs), vals)
        };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let vs = v_offs[i] as usize;
            let ve = v_offs[i + 1] as usize;
            let ent_bulges = if let Some(offs) = b_offs {
                let bs = offs[i] as usize;
                let be = offs[i + 1] as usize;
                bulges[bs..be]
                    .iter()
                    .map(|entry| (entry.vertex_index, entry.bulge))
                    .collect()
            } else {
                Vec::new()
            };
            let ent_widths = if let Some(offs) = w_offs {
                let ws = offs[i] as usize;
                let we = offs[i + 1] as usize;
                widths[ws..we]
                    .iter()
                    .map(|entry| (entry.vertex_index, entry.start_width, entry.end_width))
                    .collect()
            } else {
                Vec::new()
            };
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::LwPolyline {
                    vertices: verts[vs..ve].to_vec(),
                    bulges: ent_bulges,
                    widths: ent_widths,
                    closed: closed[i],
                    elevation: elevations[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of `Spline` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_splines(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfSplineBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees array lengths match CSR descriptors.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let degrees = unsafe { read_slice(b.degrees, b.count, "batch.degrees")? };
        let closed = unsafe { read_slice(b.closed, b.count, "batch.closed")? };
        let k_offs = unsafe { read_slice(b.knot_offsets, b.count + 1, "batch.knot_offsets")? };
        let knots = unsafe { read_slice(b.knots, b.knots_len, "batch.knots")? };
        validate_csr_offsets(k_offs, b.count, knots.len(), "batch.knot_offsets")?;

        let cp_offs = unsafe {
            read_slice(
                b.control_point_offsets,
                b.count + 1,
                "batch.control_point_offsets",
            )?
        };
        let cps = unsafe {
            read_slice(
                b.control_points,
                b.control_points_len,
                "batch.control_points",
            )?
        };
        validate_csr_offsets(cp_offs, b.count, cps.len(), "batch.control_point_offsets")?;

        let (w_offs, weights) = if b.weight_offsets.is_null() {
            (None, &[][..])
        } else {
            // SAFETY: non-null per check above.
            let offs =
                unsafe { read_slice(b.weight_offsets, b.count + 1, "batch.weight_offsets")? };
            let vals = unsafe { read_slice(b.weights, b.weights_len, "batch.weights")? };
            validate_csr_offsets(offs, b.count, vals.len(), "batch.weight_offsets")?;
            (Some(offs), vals)
        };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let ks = k_offs[i] as usize;
            let ke = k_offs[i + 1] as usize;
            let cs = cp_offs[i] as usize;
            let ce = cp_offs[i + 1] as usize;
            let ent_weights = if let Some(offs) = w_offs {
                let ws = offs[i] as usize;
                let we = offs[i + 1] as usize;
                weights[ws..we].to_vec()
            } else {
                Vec::new()
            };
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Spline {
                    degree: degrees[i],
                    knots: knots[ks..ke].to_vec(),
                    control_points: cps[cs..ce].to_vec(),
                    weights: ent_weights,
                    closed: closed[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a SoA batch of `Hatch` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_hatches(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfHatchBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees array lengths match CSR descriptors.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let pattern_names = unsafe { read_slice(b.pattern_names, b.count, "batch.pattern_names")? };
        let solid = unsafe { read_slice(b.solid, b.count, "batch.solid")? };
        let angles = unsafe { read_slice(b.angles, b.count, "batch.angles")? };
        let scales = unsafe { read_slice(b.scales, b.count, "batch.scales")? };
        let elevations = unsafe { read_slice(b.elevations, b.count, "batch.elevations")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        let loop_offs = unsafe { read_slice(b.loop_offsets, b.count + 1, "batch.loop_offsets")? };
        validate_csr_offsets(loop_offs, b.count, b.total_loops, "batch.loop_offsets")?;

        let lv_offs = unsafe {
            read_slice(
                b.loop_vertex_offsets,
                b.total_loops + 1,
                "batch.loop_vertex_offsets",
            )?
        };
        let lverts =
            unsafe { read_slice(b.loop_vertices, b.loop_vertices_len, "batch.loop_vertices")? };
        validate_csr_offsets(
            lv_offs,
            b.total_loops,
            lverts.len(),
            "batch.loop_vertex_offsets",
        )?;

        let (lb_offs, lbulges) = if b.loop_bulge_offsets.is_null() {
            (None, &[][..])
        } else {
            // SAFETY: non-null per check above.
            let offs = unsafe {
                read_slice(
                    b.loop_bulge_offsets,
                    b.total_loops + 1,
                    "batch.loop_bulge_offsets",
                )?
            };
            let vals =
                unsafe { read_slice(b.loop_bulges, b.loop_bulges_len, "batch.loop_bulges")? };
            validate_csr_offsets(offs, b.total_loops, vals.len(), "batch.loop_bulge_offsets")?;
            (Some(offs), vals)
        };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            // SAFETY: validated inside `as_str`.
            let pat_str = unsafe { pattern_names[i].as_str("hatch.pattern_name")? };
            let pattern_name = inner.strings.intern(pat_str).map_err(FfiError::from)?;
            let ls = loop_offs[i] as usize;
            let le = loop_offs[i + 1] as usize;
            let mut loops = Vec::with_capacity(le - ls);
            for li in ls..le {
                let vs = lv_offs[li] as usize;
                let ve = lv_offs[li + 1] as usize;
                let bulges = if let Some(offs) = lb_offs {
                    let bs = offs[li] as usize;
                    let be = offs[li + 1] as usize;
                    lbulges[bs..be]
                        .iter()
                        .map(|entry| (entry.vertex_index, entry.bulge))
                        .collect()
                } else {
                    Vec::new()
                };
                loops.push(HatchLoop {
                    vertices: lverts[vs..ve].to_vec(),
                    bulges,
                });
            }
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Hatch {
                    loops,
                    pattern_name,
                    solid: solid[i],
                    angle: angles[i],
                    scale: scales[i],
                    elevation: elevations[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}

/// Pushes a SoA batch of single-line `Text` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_texts(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfTextBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let positions = unsafe { read_slice(b.positions, b.count, "batch.positions")? };
        let heights = unsafe { read_slice(b.heights, b.count, "batch.heights")? };
        let rotations = unsafe { read_slice(b.rotations, b.count, "batch.rotations")? };
        let texts = unsafe { read_slice(b.texts, b.count, "batch.texts")? };
        let style_ids = unsafe { read_slice(b.style_ids, b.count, "batch.style_ids")? };
        let h_aligns = unsafe { read_slice(b.h_aligns, b.count, "batch.h_aligns")? };
        let v_aligns = unsafe { read_slice(b.v_aligns, b.count, "batch.v_aligns")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        let (has_align, align_pts) = if b.has_align_point.is_null() {
            (None, &[][..])
        } else {
            // SAFETY: non-null per check above.
            let flags = unsafe { read_slice(b.has_align_point, b.count, "batch.has_align_point")? };
            let pts = unsafe { read_slice(b.align_points, b.count, "batch.align_points")? };
            (Some(flags), pts)
        };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            // SAFETY: validated inside `as_str`.
            let text_s = unsafe { texts[i].as_str("text.text")? };
            let text_id = inner.strings.intern(text_s).map_err(FfiError::from)?;
            let align_point = has_align.and_then(|flags| flags[i].then_some(align_pts[i]));
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Text {
                    position: positions[i],
                    align_point,
                    height: heights[i],
                    rotation: rotations[i],
                    text: text_id,
                    style_id: TextStyleId(style_ids[i]),
                    h_align: h_aligns[i],
                    v_align: v_aligns[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}

/// Pushes a SoA batch of multi-line `MText` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_mtexts(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfMTextBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let positions = unsafe { read_slice(b.positions, b.count, "batch.positions")? };
        let widths = unsafe { read_slice(b.widths, b.count, "batch.widths")? };
        let heights = unsafe { read_slice(b.heights, b.count, "batch.heights")? };
        let rotations = unsafe { read_slice(b.rotations, b.count, "batch.rotations")? };
        let texts = unsafe { read_slice(b.texts, b.count, "batch.texts")? };
        let style_ids = unsafe { read_slice(b.style_ids, b.count, "batch.style_ids")? };
        let attachments = unsafe { read_slice(b.attachments, b.count, "batch.attachments")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            // SAFETY: validated inside `as_str`.
            let text_s = unsafe { texts[i].as_str("mtext.text")? };
            let text_id = inner.strings.intern(text_s).map_err(FfiError::from)?;
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::MText {
                    position: positions[i],
                    width: widths[i],
                    height: heights[i],
                    rotation: rotations[i],
                    text: text_id,
                    style_id: TextStyleId(style_ids[i]),
                    attachment: attachments[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}

/// Pushes a SoA batch of `BlockInsert` / `MINSERT` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_block_inserts(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfBlockInsertBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let block_ids = unsafe { read_slice(b.block_ids, b.count, "batch.block_ids")? };
        let positions = unsafe { read_slice(b.positions, b.count, "batch.positions")? };
        let scales = unsafe { read_slice(b.scales, b.count, "batch.scales")? };
        let rotations = unsafe { read_slice(b.rotations, b.count, "batch.rotations")? };
        let rows = unsafe { read_slice(b.rows, b.count, "batch.rows")? };
        let cols = unsafe { read_slice(b.cols, b.count, "batch.cols")? };
        let row_spacings = unsafe { read_slice(b.row_spacings, b.count, "batch.row_spacings")? };
        let col_spacings = unsafe { read_slice(b.col_spacings, b.count, "batch.col_spacings")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::BlockInsert {
                    block_id: BlockId(block_ids[i]),
                    position: positions[i],
                    scale: scales[i],
                    rotation: rotations[i],
                    rows: rows[i],
                    cols: cols[i],
                    row_spacing: row_spacings[i],
                    col_spacing: col_spacings[i],
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built)
        };
        Ok(())
    })
}

/// Pushes a batch of `CustomEntityEnvelope` entries into `doc.extensions.custom_entities`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_custom_entities(
    doc: *mut CadfDoc,
    items: *const CadfCustomEntityInfo,
    count: usize,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees `items` has `count` valid elements.
        let slice = unsafe { read_slice(items, count, "items")? };
        let mut built = Vec::with_capacity(count);
        for item in slice {
            let entity_id = EntityId::new(item.entity_id).map_err(FfiError::from)?;
            let aabb = item.aabb.to_cadf()?;
            let transform_policy = parse_transform_policy(item.transform_policy)?;
            // SAFETY: validated inside `read_slice`.
            let raw_refs = unsafe { read_slice(item.refs_ptr, item.refs_len, "custom.refs")? };
            let mut refs = Vec::with_capacity(raw_refs.len());
            for r in raw_refs {
                refs.push(r.to_cadf()?);
            }
            // SAFETY: validated inside `read_slice`.
            let payload_bytes = unsafe {
                read_slice(item.payload.ptr, item.payload.len, "custom.payload")?.to_vec()
            };
            let env = CustomEntityEnvelope {
                entity_id,
                extension_id: item.extension_id,
                space_id: SpaceId(item.space_id),
                layer_id: LayerId(item.layer_id),
                draw_order: item.draw_order,
                aabb,
                envelope_transform: item.envelope_transform,
                transform_policy,
                proxy_geometry_ref: item
                    .has_proxy_geometry_ref
                    .then_some(item.proxy_geometry_ref),
                flags: item.flags,
                refs,
                payload_bytes,
            };
            env.validate().map_err(FfiError::from)?;
            built.push(env);
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.extensions.custom_entities.extend(built) };
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// CADF v0.2 Extended Entity Batch Push Functions (ABI v2)
// ---------------------------------------------------------------------------

/// Pushes a SoA batch of `Dimension` entities (all 8 variants) into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_dimensions(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfDimensionBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have documented lengths.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let style_ids = unsafe { read_slice(b.dim_style_ids, b.count, "batch.dim_style_ids")? };
        let overrides_slice = if b.overrides.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.overrides, b.count, "batch.overrides")? })
        };
        let kinds = unsafe { read_slice(b.kinds, b.count, "batch.kinds")? };
        let p1s = unsafe { read_slice(b.p1, b.count, "batch.p1")? };
        let p2s = unsafe { read_slice(b.p2, b.count, "batch.p2")? };
        let p3s = if b.p3.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.p3, b.count, "batch.p3")? })
        };
        let p4s = if b.p4.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.p4, b.count, "batch.p4")? })
        };
        let p5s = if b.p5.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.p5, b.count, "batch.p5")? })
        };
        let scalar1 = if b.scalar1.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.scalar1, b.count, "batch.scalar1")? })
        };
        let scalar2 = if b.scalar2.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.scalar2, b.count, "batch.scalar2")? })
        };
        let kind_flags = if b.kind_flags.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.kind_flags, b.count, "batch.kind_flags")? })
        };
        let has_mid = if b.has_text_midpoint.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.has_text_midpoint, b.count, "batch.has_text_midpoint")? })
        };
        let mids = if b.text_midpoints.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.text_midpoints, b.count, "batch.text_midpoints")? })
        };
        let has_txt = if b.has_text_override.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.has_text_override, b.count, "batch.has_text_override")? })
        };
        let txts = if b.text_overrides.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.text_overrides, b.count, "batch.text_overrides")? })
        };
        let text_rots = unsafe { read_slice(b.text_rotations, b.count, "batch.text_rotations")? };
        let attachs =
            unsafe { read_slice(b.attachment_points, b.count, "batch.attachment_points")? };
        let has_meas = if b.has_actual_measurement.is_null() {
            None
        } else {
            Some(unsafe {
                read_slice(
                    b.has_actual_measurement,
                    b.count,
                    "batch.has_actual_measurement",
                )?
            })
        };
        let meas = if b.actual_measurements.is_null() {
            None
        } else {
            Some(unsafe {
                read_slice(b.actual_measurements, b.count, "batch.actual_measurements")?
            })
        };
        let has_blk = if b.has_assoc_block_id.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.has_assoc_block_id, b.count, "batch.has_assoc_block_id")? })
        };
        let blks = if b.assoc_block_ids.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.assoc_block_ids, b.count, "batch.assoc_block_ids")? })
        };
        let assocs = if b.associatives.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.associatives, b.count, "batch.associatives")? })
        };
        let anchors =
            unsafe { read_slice(b.assoc_anchors, b.assoc_anchors_len, "batch.assoc_anchors")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let p3 = p3s.map_or([0.0, 0.0, 0.0], |s| s[i]);
            let p4 = p4s.map_or([0.0, 0.0, 0.0], |s| s[i]);
            let p5 = p5s.map_or([0.0, 0.0, 0.0], |s| s[i]);
            let s1 = scalar1.map_or(0.0, |s| s[i]);
            let s2 = scalar2.map_or(0.0, |s| s[i]);
            let kf = kind_flags.is_some_and(|s| s[i]);
            let kind = match kinds[i] {
                CADF_DIM_KIND_LINEAR => DimensionKind::Linear {
                    def_point_1: p1s[i],
                    def_point_2: p2s[i],
                    dim_line_point: p3,
                    rotation: s1,
                    oblique_angle: s2,
                },
                CADF_DIM_KIND_ALIGNED => DimensionKind::Aligned {
                    def_point_1: p1s[i],
                    def_point_2: p2s[i],
                    dim_line_point: p3,
                    oblique_angle: s2,
                },
                CADF_DIM_KIND_ANGULAR => DimensionKind::Angular {
                    line1_start: p1s[i],
                    line1_end: p2s[i],
                    line2_start: p3,
                    line2_end: p4,
                    arc_point: p5,
                },
                CADF_DIM_KIND_ANGULAR_3P => DimensionKind::Angular3P {
                    vertex: p1s[i],
                    point_1: p2s[i],
                    point_2: p3,
                    arc_point: p4,
                },
                CADF_DIM_KIND_DIAMETER => DimensionKind::Diameter {
                    chord_point_1: p1s[i],
                    chord_point_2: p2s[i],
                    leader_length: s1,
                },
                CADF_DIM_KIND_RADIUS => DimensionKind::Radius {
                    center: p1s[i],
                    chord_point: p2s[i],
                    leader_length: s1,
                },
                CADF_DIM_KIND_ORDINATE => DimensionKind::Ordinate {
                    feature_point: p1s[i],
                    leader_end: p2s[i],
                    is_x_datum: kf,
                    origin: p3,
                },
                CADF_DIM_KIND_ARC_LENGTH => DimensionKind::ArcLength {
                    center: p1s[i],
                    point_1: p2s[i],
                    point_2: p3,
                    arc_point: p4,
                    is_partial: kf,
                },
                other => {
                    return Err(FfiError::invalid_arg(format!(
                        "invalid dimension kind tag: {other}"
                    )));
                }
            };
            let overrides = match overrides_slice {
                Some(ov) => unsafe { ov[i].to_cadf(&mut inner.strings)? },
                None => DimStyleOverrides::empty(),
            };
            let text_midpoint = if has_mid.is_some_and(|f| f[i]) {
                let m = mids.ok_or_else(|| FfiError::null_ptr("batch.text_midpoints"))?;
                Some(m[i])
            } else {
                None
            };
            let text_override = if has_txt.is_some_and(|f| f[i]) {
                let t = txts.ok_or_else(|| FfiError::null_ptr("batch.text_overrides"))?;
                // SAFETY: caller guarantees valid UTF-8 view.
                let s = unsafe { t[i].as_str("batch.text_overrides")? };
                Some(inner.strings.intern(s).map_err(FfiError::from)?)
            } else {
                None
            };
            let actual_measurement = if has_meas.is_some_and(|f| f[i]) {
                let m = meas.ok_or_else(|| FfiError::null_ptr("batch.actual_measurements"))?;
                Some(m[i])
            } else {
                None
            };
            let assoc_block_id = if has_blk.is_some_and(|f| f[i]) {
                let bl = blks.ok_or_else(|| FfiError::null_ptr("batch.assoc_block_ids"))?;
                Some(BlockId(bl[i]))
            } else {
                None
            };
            let associative = match assocs {
                Some(hdrs) => hdrs[i].to_cadf(anchors)?,
                None => None,
            };
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Dimension {
                    dim_style_id: DimStyleId(style_ids[i]),
                    overrides,
                    kind,
                    text_midpoint,
                    text_override,
                    text_rotation: text_rots[i],
                    attachment_point: attachs[i],
                    actual_measurement,
                    assoc_block_id,
                    associative,
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}

/// Pushes a SoA batch of PaperSpace `Viewport` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_viewports(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfViewportBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have documented lengths.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let centers = unsafe { read_slice(b.centers, b.count, "batch.centers")? };
        let widths = unsafe { read_slice(b.widths, b.count, "batch.widths")? };
        let heights = unsafe { read_slice(b.heights, b.count, "batch.heights")? };
        let view_centers = unsafe { read_slice(b.view_centers, b.count, "batch.view_centers")? };
        let view_targets = unsafe { read_slice(b.view_targets, b.count, "batch.view_targets")? };
        let view_dirs = unsafe { read_slice(b.view_directions, b.count, "batch.view_directions")? };
        let view_heights = unsafe { read_slice(b.view_heights, b.count, "batch.view_heights")? };
        let twist_angles = unsafe { read_slice(b.twist_angles, b.count, "batch.twist_angles")? };
        let lens_lengths = unsafe { read_slice(b.lens_lengths, b.count, "batch.lens_lengths")? };
        let front_zs = unsafe { read_slice(b.front_clip_zs, b.count, "batch.front_clip_zs")? };
        let back_zs = unsafe { read_slice(b.back_clip_zs, b.count, "batch.back_clip_zs")? };
        let vp_nums = unsafe { read_slice(b.viewport_numbers, b.count, "batch.viewport_numbers")? };
        let status_flags = unsafe { read_slice(b.status_flags, b.count, "batch.status_flags")? };
        let clip_kinds = unsafe { read_slice(b.clip_kinds, b.count, "batch.clip_kinds")? };
        let clip_eids = if b.clip_entity_ids.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.clip_entity_ids, b.count, "batch.clip_entity_ids")? })
        };
        let cv_offs = if b.clip_vertex_offsets.is_null() {
            None
        } else {
            let s = unsafe {
                read_slice(
                    b.clip_vertex_offsets,
                    b.count + 1,
                    "batch.clip_vertex_offsets",
                )?
            };
            validate_csr_offsets(s, b.count, b.clip_vertices_len, "batch.clip_vertex_offsets")?;
            Some(s)
        };
        let cverts =
            unsafe { read_slice(b.clip_vertices, b.clip_vertices_len, "batch.clip_vertices")? };
        let cb_offs = if b.clip_bulge_offsets.is_null() {
            None
        } else {
            let s = unsafe {
                read_slice(
                    b.clip_bulge_offsets,
                    b.count + 1,
                    "batch.clip_bulge_offsets",
                )?
            };
            validate_csr_offsets(s, b.count, b.clip_bulges_len, "batch.clip_bulge_offsets")?;
            Some(s)
        };
        let cbulges = unsafe { read_slice(b.clip_bulges, b.clip_bulges_len, "batch.clip_bulges")? };
        let lo_offs = if b.layer_override_offsets.is_null() {
            None
        } else {
            let s = unsafe {
                read_slice(
                    b.layer_override_offsets,
                    b.count + 1,
                    "batch.layer_override_offsets",
                )?
            };
            validate_csr_offsets(
                s,
                b.count,
                b.layer_overrides_len,
                "batch.layer_override_offsets",
            )?;
            Some(s)
        };
        let lovrs = unsafe {
            read_slice(
                b.layer_overrides,
                b.layer_overrides_len,
                "batch.layer_overrides",
            )?
        };

        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let clip = match clip_kinds[i] {
                CADF_VIEWPORT_CLIP_NONE => None,
                CADF_VIEWPORT_CLIP_ENTITY_REF => {
                    let eids =
                        clip_eids.ok_or_else(|| FfiError::null_ptr("batch.clip_entity_ids"))?;
                    Some(ViewportClip::EntityRef(
                        EntityId::new(eids[i]).map_err(FfiError::from)?,
                    ))
                }
                CADF_VIEWPORT_CLIP_INLINE_LOOP => {
                    let offs =
                        cv_offs.ok_or_else(|| FfiError::null_ptr("batch.clip_vertex_offsets"))?;
                    let v0 = offs[i] as usize;
                    let v1 = offs[i + 1] as usize;
                    let vertices = cverts[v0..v1].to_vec();
                    let bulges = if let Some(bo) = cb_offs {
                        let b0 = bo[i] as usize;
                        let b1 = bo[i + 1] as usize;
                        cbulges[b0..b1]
                            .iter()
                            .map(|e| (e.vertex_index, e.bulge))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    Some(ViewportClip::InlineLoop { vertices, bulges })
                }
                other => {
                    return Err(FfiError::invalid_arg(format!(
                        "invalid viewport clip_kind tag: {other}"
                    )));
                }
            };

            let mut layer_overrides = Vec::new();
            if let Some(lo) = lo_offs {
                let s0 = lo[i] as usize;
                let s1 = lo[i + 1] as usize;
                layer_overrides.reserve(s1 - s0);
                for o in &lovrs[s0..s1] {
                    layer_overrides.push(ViewportLayerOverride {
                        layer_id: LayerId(o.layer_id),
                        frozen: o.frozen,
                        color: if o.has_color {
                            Some(o.color.to_cadf()?)
                        } else {
                            None
                        },
                        linetype_id: o.has_linetype_id.then_some(LinetypeId(o.linetype_id)),
                        lineweight: o.has_lineweight.then_some(o.lineweight),
                        transparency: o.has_transparency.then_some(o.transparency),
                    });
                }
            }

            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Viewport {
                    center: centers[i],
                    width: widths[i],
                    height: heights[i],
                    view_center: view_centers[i],
                    view_target: view_targets[i],
                    view_direction: view_dirs[i],
                    view_height: view_heights[i],
                    twist_angle: twist_angles[i],
                    lens_length: lens_lengths[i],
                    front_clip_z: front_zs[i],
                    back_clip_z: back_zs[i],
                    viewport_number: vp_nums[i],
                    status_flags: status_flags[i],
                    clip,
                    layer_overrides,
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built);
        }
        Ok(())
    })
}

/// Pushes a SoA batch of `Ray` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_rays(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfRayBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let origins = unsafe { read_slice(b.origins, b.count, "batch.origins")? };
        let directions = unsafe { read_slice(b.directions, b.count, "batch.directions")? };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Ray {
                    origin: origins[i],
                    direction: directions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built);
        }
        Ok(())
    })
}

/// Pushes a SoA batch of `XLine` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_xlines(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfXLineBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have length `b.count`.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let origins = unsafe { read_slice(b.origins, b.count, "batch.origins")? };
        let directions = unsafe { read_slice(b.directions, b.count, "batch.directions")? };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::XLine {
                    origin: origins[i],
                    direction: directions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc)
                .doc
                .spaces
                .entry(SpaceId(space_id))
                .or_default()
                .extend(built);
        }
        Ok(())
    })
}

/// Pushes a SoA batch of `Leader` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_leaders(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfLeaderBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have documented lengths.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let v_offs = unsafe { read_slice(b.vertex_offsets, b.count + 1, "batch.vertex_offsets")? };
        validate_csr_offsets(v_offs, b.count, b.vertices_len, "batch.vertex_offsets")?;
        let verts = unsafe { read_slice(b.vertices, b.vertices_len, "batch.vertices")? };
        let style_ids = unsafe { read_slice(b.dim_style_ids, b.count, "batch.dim_style_ids")? };
        let overrides_slice = if b.overrides.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.overrides, b.count, "batch.overrides")? })
        };
        let has_ann = if b.has_annotation_ref.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.has_annotation_ref, b.count, "batch.has_annotation_ref")? })
        };
        let anns = if b.annotation_refs.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.annotation_refs, b.count, "batch.annotation_refs")? })
        };
        let ann_types =
            unsafe { read_slice(b.annotation_types, b.count, "batch.annotation_types")? };
        let arrows =
            unsafe { read_slice(b.arrowhead_enabled, b.count, "batch.arrowhead_enabled")? };
        let hooks = unsafe { read_slice(b.hookline_enabled, b.count, "batch.hookline_enabled")? };
        let hook_pos =
            unsafe { read_slice(b.hookline_positive_x, b.count, "batch.hookline_positive_x")? };
        let splines = unsafe { read_slice(b.spline_path, b.count, "batch.spline_path")? };
        let hdirs = unsafe { read_slice(b.horizontal_dirs, b.count, "batch.horizontal_dirs")? };
        let theights = unsafe { read_slice(b.text_heights, b.count, "batch.text_heights")? };
        let twidths = unsafe { read_slice(b.text_widths, b.count, "batch.text_widths")? };
        let assocs = if b.associatives.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.associatives, b.count, "batch.associatives")? })
        };
        let anchors =
            unsafe { read_slice(b.assoc_anchors, b.assoc_anchors_len, "batch.assoc_anchors")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let v0 = v_offs[i] as usize;
            let v1 = v_offs[i + 1] as usize;
            let overrides = match overrides_slice {
                Some(ov) => unsafe { ov[i].to_cadf(&mut inner.strings)? },
                None => DimStyleOverrides::empty(),
            };
            let annotation_ref = if has_ann.is_some_and(|f| f[i]) {
                let a = anns.ok_or_else(|| FfiError::null_ptr("batch.annotation_refs"))?;
                Some(EntityId::new(a[i]).map_err(FfiError::from)?)
            } else {
                None
            };
            let associative = match assocs {
                Some(hdrs) => hdrs[i].to_cadf(anchors)?,
                None => None,
            };
            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Leader {
                    vertices: verts[v0..v1].to_vec(),
                    dim_style_id: DimStyleId(style_ids[i]),
                    overrides,
                    annotation_ref,
                    annotation_type: ann_types[i],
                    arrowhead_enabled: arrows[i],
                    hookline_enabled: hooks[i],
                    hookline_positive_x: hook_pos[i],
                    spline_path: splines[i],
                    horizontal_dir: hdirs[i],
                    text_height: theights[i],
                    text_width: twidths[i],
                    associative,
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}

/// Pushes a SoA batch of `MLeader` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_mleaders(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfMLeaderBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have documented lengths.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let style_ids = unsafe { read_slice(b.style_ids, b.count, "batch.style_ids")? };
        let c_offs = if b.cluster_offsets.is_null() {
            None
        } else {
            let s = unsafe { read_slice(b.cluster_offsets, b.count + 1, "batch.cluster_offsets")? };
            validate_csr_offsets(s, b.count, b.clusters_len, "batch.cluster_offsets")?;
            Some(s)
        };
        let clusters = unsafe { read_slice(b.clusters, b.clusters_len, "batch.clusters")? };
        let lv_offs = if b.line_vertex_offsets.is_null() {
            if b.total_lines > 0 {
                return Err(FfiError::null_ptr("batch.line_vertex_offsets"));
            }
            None
        } else {
            let s = unsafe {
                read_slice(
                    b.line_vertex_offsets,
                    b.total_lines + 1,
                    "batch.line_vertex_offsets",
                )?
            };
            validate_csr_offsets(
                s,
                b.total_lines,
                b.line_vertices_len,
                "batch.line_vertex_offsets",
            )?;
            Some(s)
        };
        let lverts =
            unsafe { read_slice(b.line_vertices, b.line_vertices_len, "batch.line_vertices")? };
        let contents = unsafe { read_slice(b.contents, b.count, "batch.contents")? };
        let attrs = unsafe { read_slice(b.attributes, b.attributes_len, "batch.attributes")? };
        let scales = unsafe { read_slice(b.scales, b.count, "batch.scales")? };
        let ltypes = unsafe { read_slice(b.leader_types, b.count, "batch.leader_types")? };
        let eland = unsafe { read_slice(b.enable_landing, b.count, "batch.enable_landing")? };
        let edog = unsafe { read_slice(b.enable_dogleg, b.count, "batch.enable_dogleg")? };
        let assocs = if b.associatives.is_null() {
            None
        } else {
            Some(unsafe { read_slice(b.associatives, b.count, "batch.associatives")? })
        };
        let anchors =
            unsafe { read_slice(b.assoc_anchors, b.assoc_anchors_len, "batch.assoc_anchors")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let mut leader_clusters = Vec::new();
            if let Some(co) = c_offs {
                let c0 = co[i] as usize;
                let c1 = co[i + 1] as usize;
                leader_clusters.reserve(c1 - c0);
                for cl in &clusters[c0..c1] {
                    let l0 = cl.line_offset as usize;
                    let l1 = l0
                        .checked_add(cl.line_count as usize)
                        .ok_or_else(|| FfiError::invalid_arg("mleader line range overflow"))?;
                    if l1 > b.total_lines {
                        return Err(FfiError::invalid_arg("mleader line range out of bounds"));
                    }
                    let mut lines = Vec::with_capacity(cl.line_count as usize);
                    if let Some(lvo) = lv_offs {
                        for li in l0..l1 {
                            let v0 = lvo[li] as usize;
                            let v1 = lvo[li + 1] as usize;
                            lines.push(MLeaderLine {
                                vertices: lverts[v0..v1].to_vec(),
                            });
                        }
                    }
                    leader_clusters.push(MLeaderCluster {
                        landing_point: cl.landing_point,
                        dogleg_vector: cl.dogleg_vector,
                        dogleg_length: cl.dogleg_length,
                        lines,
                    });
                }
            }

            let ci = contents[i];
            let content = match ci.kind {
                CADF_MLEADER_CONTENT_NONE => MLeaderContent::None,
                CADF_MLEADER_CONTENT_MTEXT => {
                    // SAFETY: caller guarantees valid UTF-8 view.
                    let s = unsafe { ci.text.as_str("mleader.content.text")? };
                    let text = inner.strings.intern(s).map_err(FfiError::from)?;
                    MLeaderContent::MText {
                        position: ci.position,
                        direction: ci.direction,
                        text,
                        text_style_id: TextStyleId(ci.text_style_id),
                        text_height: ci.text_height,
                        width: ci.width,
                        rotation: ci.rotation,
                        attachment: ci.attachment,
                        color: ci.color.to_cadf()?,
                    }
                }
                CADF_MLEADER_CONTENT_BLOCK => {
                    let a0 = ci.attr_offset as usize;
                    let a1 = a0
                        .checked_add(ci.attr_count as usize)
                        .ok_or_else(|| FfiError::invalid_arg("mleader attr range overflow"))?;
                    if a1 > attrs.len() {
                        return Err(FfiError::invalid_arg("mleader attr range out of bounds"));
                    }
                    let mut attributes = Vec::with_capacity(ci.attr_count as usize);
                    for ae in &attrs[a0..a1] {
                        // SAFETY: caller guarantees valid UTF-8 views.
                        let t = unsafe { ae.tag.as_str("mleader.attr.tag")? };
                        let v = unsafe { ae.value.as_str("mleader.attr.value")? };
                        let tid = inner.strings.intern(t).map_err(FfiError::from)?;
                        let vid = inner.strings.intern(v).map_err(FfiError::from)?;
                        attributes.push((tid, vid));
                    }
                    MLeaderContent::Block {
                        block_id: BlockId(ci.block_id),
                        position: ci.position,
                        scale: ci.scale,
                        rotation: ci.rotation,
                        color: ci.color.to_cadf()?,
                        attributes,
                    }
                }
                other => {
                    return Err(FfiError::invalid_arg(format!(
                        "invalid mleader content kind: {other}"
                    )));
                }
            };

            let associative = match assocs {
                Some(hdrs) => hdrs[i].to_cadf(anchors)?,
                None => None,
            };

            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::MLeader {
                    style_id: MLeaderStyleId(style_ids[i]),
                    leader_clusters,
                    content,
                    scale: scales[i],
                    leader_type: ltypes[i],
                    enable_landing: eland[i],
                    enable_dogleg: edog[i],
                    associative,
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}

/// Pushes a SoA batch of `Table` entities into `space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_push_tables(
    doc: *mut CadfDoc,
    space_id: u32,
    batch: *const CadfTableBatch,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if batch.is_null() {
            return Err(FfiError::null_ptr("batch"));
        }
        // SAFETY: `batch` is non-null.
        let b = unsafe { *batch };
        if b.count == 0 {
            return Ok(());
        }
        // SAFETY: caller guarantees arrays have documented lengths.
        let commons = unsafe { read_slice(b.common, b.count, "batch.common")? };
        let style_ids = unsafe { read_slice(b.style_ids, b.count, "batch.style_ids")? };
        let positions = unsafe { read_slice(b.positions, b.count, "batch.positions")? };
        let directions = unsafe { read_slice(b.directions, b.count, "batch.directions")? };
        let rows = unsafe { read_slice(b.rows, b.count, "batch.rows")? };
        let cols = unsafe { read_slice(b.cols, b.count, "batch.cols")? };
        let rh_offs = unsafe {
            read_slice(
                b.row_height_offsets,
                b.count + 1,
                "batch.row_height_offsets",
            )?
        };
        validate_csr_offsets(
            rh_offs,
            b.count,
            b.row_heights_len,
            "batch.row_height_offsets",
        )?;
        let rheights =
            unsafe { read_slice(b.row_heights, b.row_heights_len, "batch.row_heights")? };
        let cw_offs =
            unsafe { read_slice(b.col_width_offsets, b.count + 1, "batch.col_width_offsets")? };
        validate_csr_offsets(
            cw_offs,
            b.count,
            b.col_widths_len,
            "batch.col_width_offsets",
        )?;
        let cwidths = unsafe { read_slice(b.col_widths, b.col_widths_len, "batch.col_widths")? };
        let flows = unsafe { read_slice(b.flow_directions, b.count, "batch.flow_directions")? };
        let cell_offs = if b.cell_offsets.is_null() {
            None
        } else {
            let s = unsafe { read_slice(b.cell_offsets, b.count + 1, "batch.cell_offsets")? };
            validate_csr_offsets(s, b.count, b.cells_len, "batch.cell_offsets")?;
            Some(s)
        };
        let raw_cells = unsafe { read_slice(b.cells, b.cells_len, "batch.cells")? };
        let merge_offs = if b.merge_offsets.is_null() {
            None
        } else {
            let s = unsafe { read_slice(b.merge_offsets, b.count + 1, "batch.merge_offsets")? };
            validate_csr_offsets(s, b.count, b.merges_len, "batch.merge_offsets")?;
            Some(s)
        };
        let raw_merges = unsafe { read_slice(b.merges, b.merges_len, "batch.merges")? };
        let extrusions = unsafe { read_extrusions(b.has_extrusion, b.extrusions, b.count)? };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let mut built = Vec::with_capacity(b.count);
        for i in 0..b.count {
            let rh0 = rh_offs[i] as usize;
            let rh1 = rh_offs[i + 1] as usize;
            let cw0 = cw_offs[i] as usize;
            let cw1 = cw_offs[i + 1] as usize;

            let mut cells = Vec::new();
            if let Some(co) = cell_offs {
                let c0 = co[i] as usize;
                let c1 = co[i + 1] as usize;
                cells.reserve(c1 - c0);
                for rc in &raw_cells[c0..c1] {
                    let content = match rc.content_kind {
                        CADF_TABLE_CELL_EMPTY => TableCellContent::Empty,
                        CADF_TABLE_CELL_TEXT => {
                            // SAFETY: caller guarantees valid UTF-8 view.
                            let s = unsafe { rc.text.as_str("table.cell.text")? };
                            TableCellContent::Text(inner.strings.intern(s).map_err(FfiError::from)?)
                        }
                        CADF_TABLE_CELL_BLOCK => TableCellContent::Block {
                            block_id: BlockId(rc.block_id),
                            scale: rc.block_scale,
                            rotation: rc.block_rotation,
                            auto_fit: rc.block_auto_fit,
                        },
                        other => {
                            return Err(FfiError::invalid_arg(format!(
                                "invalid table cell content_kind: {other}"
                            )));
                        }
                    };
                    cells.push(TableCell {
                        row: rc.row,
                        col: rc.col,
                        content,
                        text_style_id: rc
                            .has_text_style_id
                            .then_some(TextStyleId(rc.text_style_id)),
                        text_height: rc.has_text_height.then_some(rc.text_height),
                        text_color: if rc.has_text_color {
                            Some(rc.text_color.to_cadf()?)
                        } else {
                            None
                        },
                        background_color: if rc.has_background_color {
                            Some(rc.background_color.to_cadf()?)
                        } else {
                            None
                        },
                        alignment: rc.alignment,
                        rotation: rc.rotation,
                        margins: rc.has_margins.then_some(rc.margins),
                        border_mask: rc.border_mask,
                        border_color: if rc.has_border_color {
                            Some(rc.border_color.to_cadf()?)
                        } else {
                            None
                        },
                        border_lineweight: rc.has_border_lineweight.then_some(rc.border_lineweight),
                    });
                }
            }

            let mut merges = Vec::new();
            if let Some(mo) = merge_offs {
                let m0 = mo[i] as usize;
                let m1 = mo[i + 1] as usize;
                merges.reserve(m1 - m0);
                for rm in &raw_merges[m0..m1] {
                    merges.push(TableCellMerge {
                        top_row: rm.top_row,
                        bottom_row: rm.bottom_row,
                        left_col: rm.left_col,
                        right_col: rm.right_col,
                    });
                }
            }

            let entity = Entity {
                common: commons[i].to_cadf()?,
                geometry: EntityGeometry::Table {
                    style_id: TableStyleId(style_ids[i]),
                    position: positions[i],
                    direction: directions[i],
                    rows: rows[i],
                    cols: cols[i],
                    row_heights: rheights[rh0..rh1].to_vec(),
                    col_widths: cwidths[cw0..cw1].to_vec(),
                    flow_direction: flows[i],
                    cells,
                    merges,
                    extrusion: extrusions[i],
                },
            };
            entity.validate().map_err(FfiError::from)?;
            built.push(entity);
        }
        inner
            .spaces
            .entry(SpaceId(space_id))
            .or_default()
            .extend(built);
        Ok(())
    })
}
