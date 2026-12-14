//! Deterministic fallback lowering routines for hosts lacking native support
//! for splines, ellipses, hatches, polyline bulges, `MINSERT` grids, or custom entities.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::TAU;

use cadf::{
    Aabb3, CommonProps, CoreTables, CustomEntityEnvelope, DimensionKind, Entity, EntityGeometry,
    ExtendedTables, IdGenerator, MLeaderContent, StringPool, TableCellContent, TextStyleId,
    ViewportClip, DEFAULT_EXTRUSION_NORMAL, DIM_OVR_ANGULAR_PRECISION, DIM_OVR_ARROW_SIZE,
    DIM_OVR_LINEAR_PRECISION, DIM_OVR_TEXT_HEIGHT, DIM_OVR_TEXT_STYLE_ID,
};

use crate::capabilities::{FallbackPolicy, HostCapabilities, LoweringConfig};
use crate::error::{AdapterDiagnostic, AdapterError, AdapterResult, DiagnosticCode};
use crate::math::{
    abs_f64, atan2_f64, atan_f64, cross3, dot3, floor_f64, normalize3, ocs_to_wcs, sin_cos_f64,
    sqrt_f64,
};

/// Evaluates a B-spline / NURBS curve at parameter `u` using the iterative De Boor algorithm.
fn eval_nurbs_point(
    degree: usize,
    knots: &[f64],
    control_points: &[[f64; 3]],
    weights: &[f64],
    span: usize,
    u: f64,
) -> Option<[f64; 3]> {
    let p = degree;
    if span < p || span >= control_points.len() {
        return None;
    }
    let mut d = Vec::with_capacity(p + 1);
    for j in 0..=p {
        let idx = span - p + j;
        let cp = *control_points.get(idx)?;
        let w = if weights.is_empty() {
            1.0
        } else {
            *weights.get(idx)?
        };
        d.push([cp[0] * w, cp[1] * w, cp[2] * w, w]);
    }
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = span - p + j;
            let left = *knots.get(i)?;
            let right = *knots.get(i + p + 1 - r)?;
            let denom = right - left;
            let alpha = if abs_f64(denom) <= 1e-15 {
                0.0
            } else {
                (u - left) / denom
            };
            let prev = d[j - 1];
            let cur = d[j];
            d[j] = [
                (1.0 - alpha) * prev[0] + alpha * cur[0],
                (1.0 - alpha) * prev[1] + alpha * cur[1],
                (1.0 - alpha) * prev[2] + alpha * cur[2],
                (1.0 - alpha) * prev[3] + alpha * cur[3],
            ];
        }
    }
    let h = d[p];
    if abs_f64(h[3]) <= 1e-15 || !h[3].is_finite() {
        return None;
    }
    Some([h[0] / h[3], h[1] / h[3], h[2] / h[3]])
}

/// Lowers an [`EntityGeometry::Spline`] entity into a sampled [`EntityGeometry::Polyline3d`].
pub fn lower_spline(entity: &Entity, config: &LoweringConfig) -> AdapterResult<Entity> {
    config.validate()?;
    let EntityGeometry::Spline {
        degree,
        knots,
        control_points,
        weights,
        closed,
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_spline requires EntityGeometry::Spline",
        });
    };

    let p = usize::from(*degree);
    let n = control_points.len();
    if p == 0 || n <= p || knots.len() < n + p + 1 {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "invalid spline degree, control point count, or knot vector length",
        });
    }

    let mut vertices = Vec::new();
    let samples = config.spline_samples_per_span;

    for span in p..n {
        let u0 = knots[span];
        let u1 = knots[span + 1];
        if abs_f64(u1 - u0) <= 1e-15 {
            continue;
        }
        let start_step = if vertices.is_empty() { 0 } else { 1 };
        for step in start_step..=samples {
            let t = (step as f64) / (samples as f64);
            let u = u0 + (u1 - u0) * t;
            if let Some(pt) = eval_nurbs_point(p, knots, control_points, weights, span, u) {
                vertices.push(pt);
            }
        }
    }

    if vertices.is_empty() {
        vertices.extend_from_slice(control_points);
    }

    Ok(Entity {
        common: entity.common.clone(),
        geometry: EntityGeometry::Polyline3d {
            vertices,
            closed: *closed,
        },
    })
}

/// Lowers an [`EntityGeometry::Ellipse`] entity into a sampled [`EntityGeometry::Polyline3d`].
pub fn lower_ellipse(entity: &Entity, config: &LoweringConfig) -> AdapterResult<Entity> {
    config.validate()?;
    let EntityGeometry::Ellipse {
        center,
        major_axis,
        minor_ratio,
        start_param,
        end_param,
        extrusion,
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_ellipse requires EntityGeometry::Ellipse",
        });
    };

    let major_len = sqrt_f64(
        major_axis[0] * major_axis[0]
            + major_axis[1] * major_axis[1]
            + major_axis[2] * major_axis[2],
    );
    if major_len <= 0.0 || !major_len.is_finite() {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "ellipse major_axis must be non-zero",
        });
    }

    let normal = normalize3(extrusion.unwrap_or(DEFAULT_EXTRUSION_NORMAL));
    let minor_dir = normalize3(cross3(normal, *major_axis));
    let minor_len = major_len * *minor_ratio;
    let minor_axis = [
        minor_dir[0] * minor_len,
        minor_dir[1] * minor_len,
        minor_dir[2] * minor_len,
    ];

    let mut sweep = *end_param - *start_param;
    if sweep <= 0.0 {
        sweep += TAU;
    }
    let closed = abs_f64(sweep - TAU) <= 1e-9;

    let by_angle = ceil_usize(sweep / config.max_angle_step);
    let max_radius = if major_len > minor_len {
        major_len
    } else {
        minor_len
    };
    let by_chord = if max_radius > config.chord_tolerance {
        let ratio = 1.0 - config.chord_tolerance / max_radius;
        // Approximate half-angle from chord sagitta: sin(theta/2) ~= sqrt(2 * tol / R)
        let sin_half = sqrt_f64((1.0 - ratio) * 2.0);
        let step = if sin_half > 0.0 {
            2.0 * atan_f64(sin_half)
        } else {
            config.max_angle_step
        };
        if step > 0.0 {
            ceil_usize(sweep / step)
        } else {
            config.max_segments
        }
    } else {
        config.min_segments
    };

    let segments = by_angle
        .max(by_chord)
        .clamp(config.min_segments, config.max_segments);

    let count = if closed { segments } else { segments + 1 };
    let mut vertices = Vec::with_capacity(count);
    for i in 0..count {
        let t = *start_param + sweep * (i as f64) / (segments as f64);
        let (sin_t, cos_t) = sin_cos_f64(t);
        vertices.push([
            center[0] + major_axis[0] * cos_t + minor_axis[0] * sin_t,
            center[1] + major_axis[1] * cos_t + minor_axis[1] * sin_t,
            center[2] + major_axis[2] * cos_t + minor_axis[2] * sin_t,
        ]);
    }

    Ok(Entity {
        common: entity.common.clone(),
        geometry: EntityGeometry::Polyline3d { vertices, closed },
    })
}

/// Lowers an [`EntityGeometry::Hatch`] into closed boundary contour [`EntityGeometry::LwPolyline`]
/// entities (one per hatch loop).
pub fn lower_hatch(
    entity: &Entity,
    config: &LoweringConfig,
    subdivide_bulges: bool,
    id_gen: &mut IdGenerator,
) -> AdapterResult<Vec<Entity>> {
    config.validate()?;
    let EntityGeometry::Hatch {
        loops,
        elevation,
        extrusion,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_hatch requires EntityGeometry::Hatch",
        });
    };

    let mut out = Vec::with_capacity(loops.len());
    for (idx, hloop) in loops.iter().enumerate() {
        let mut common = entity.common.clone();
        if idx > 0 {
            common.entity_id = id_gen.next_id();
        }
        let poly = Entity {
            common,
            geometry: EntityGeometry::LwPolyline {
                vertices: hloop.vertices.clone(),
                bulges: hloop.bulges.clone(),
                widths: Vec::new(),
                closed: true,
                elevation: *elevation,
                extrusion: *extrusion,
            },
        };
        if subdivide_bulges && !hloop.bulges.is_empty() {
            out.push(lower_lwpolyline_bulges(&poly, config)?);
        } else {
            out.push(poly);
        }
    }
    Ok(out)
}

/// Subdivides all non-zero bulge arc segments in an [`EntityGeometry::LwPolyline`] into
/// chord-bounded planar straight segments.
pub fn lower_lwpolyline_bulges(entity: &Entity, config: &LoweringConfig) -> AdapterResult<Entity> {
    config.validate()?;
    let EntityGeometry::LwPolyline {
        vertices,
        bulges,
        closed,
        elevation,
        extrusion,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_lwpolyline_bulges requires EntityGeometry::LwPolyline",
        });
    };

    if vertices.len() < 2 || bulges.is_empty() {
        return Ok(Entity {
            common: entity.common.clone(),
            geometry: EntityGeometry::LwPolyline {
                vertices: vertices.clone(),
                bulges: Vec::new(),
                widths: Vec::new(),
                closed: *closed,
                elevation: *elevation,
                extrusion: *extrusion,
            },
        });
    }

    let bulge_map: BTreeMap<usize, f64> =
        bulges.iter().map(|&(idx, b)| (idx as usize, b)).collect();

    let seg_count = if *closed {
        vertices.len()
    } else {
        vertices.len() - 1
    };

    let mut out_verts = Vec::with_capacity(vertices.len() * 2);
    for i in 0..seg_count {
        let p0 = vertices[i];
        let p1 = vertices[(i + 1) % vertices.len()];
        out_verts.push(p0);

        let b = bulge_map.get(&i).copied().unwrap_or(0.0);
        if abs_f64(b) <= 1e-12 {
            continue;
        }

        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let chord = sqrt_f64(dx * dx + dy * dy);
        if chord <= 1e-15 {
            continue;
        }

        let sweep = 4.0 * atan_f64(b);
        let abs_sweep = abs_f64(sweep);
        let half_sweep = abs_sweep * 0.5;
        let (sin_half, _) = sin_cos_f64(half_sweep);
        if abs_f64(sin_half) <= 1e-15 {
            continue;
        }
        let radius = chord / (2.0 * abs_f64(sin_half));
        let sagitta_to_center = (1.0 - b * b) / (2.0 * b);
        let mid_x = 0.5 * (p0[0] + p1[0]);
        let mid_y = 0.5 * (p0[1] + p1[1]);
        // Perpendicular left normal to chord: (-dy, dx) / 2 * sagitta_to_center
        let cx = mid_x - 0.5 * dy * sagitta_to_center;
        let cy = mid_y + 0.5 * dx * sagitta_to_center;
        let start_angle = atan2_f64(p0[1] - cy, p0[0] - cx);

        let by_angle = ceil_usize(abs_sweep / config.max_angle_step);
        let by_chord = if radius > config.chord_tolerance {
            let sin_q = sqrt_f64(2.0 * config.chord_tolerance / radius);
            let step = if sin_q > 0.0 {
                2.0 * atan_f64(sin_q)
            } else {
                config.max_angle_step
            };
            if step > 0.0 {
                ceil_usize(abs_sweep / step)
            } else {
                config.max_segments
            }
        } else {
            config.min_segments
        };
        let steps = by_angle
            .max(by_chord)
            .clamp(config.min_segments, config.max_segments);

        for s in 1..steps {
            let angle = start_angle + sweep * (s as f64) / (steps as f64);
            let (sa, ca) = sin_cos_f64(angle);
            out_verts.push([cx + radius * ca, cy + radius * sa]);
        }
    }
    if !*closed {
        if let Some(&last) = vertices.last() {
            out_verts.push(last);
        }
    }

    Ok(Entity {
        common: entity.common.clone(),
        geometry: EntityGeometry::LwPolyline {
            vertices: out_verts,
            bulges: Vec::new(),
            widths: Vec::new(),
            closed: *closed,
            elevation: *elevation,
            extrusion: *extrusion,
        },
    })
}

/// Expands a `BlockInsert` `MINSERT` grid (`rows > 1 || cols > 1`) into individual
/// `BlockInsert` instances (`rows = 1, cols = 1`).
pub fn expand_minsert(entity: &Entity, id_gen: &mut IdGenerator) -> AdapterResult<Vec<Entity>> {
    let EntityGeometry::BlockInsert {
        block_id,
        position,
        scale,
        rotation,
        rows,
        cols,
        row_spacing,
        col_spacing,
        extrusion,
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "expand_minsert requires EntityGeometry::BlockInsert",
        });
    };

    let r_cnt = usize::from((*rows).max(1));
    let c_cnt = usize::from((*cols).max(1));
    let total = r_cnt.saturating_mul(c_cnt);
    let (sin_r, cos_r) = sin_cos_f64(*rotation);

    let mut out = Vec::with_capacity(total);
    let mut first = true;
    for r in 0..r_cnt {
        for c in 0..c_cnt {
            let lx = (c as f64) * *col_spacing;
            let ly = (r as f64) * *row_spacing;
            let rx = lx * cos_r - ly * sin_r;
            let ry = lx * sin_r + ly * cos_r;
            let world_offset = match extrusion {
                Some(n) => ocs_to_wcs([rx, ry, 0.0], *n),
                None => [rx, ry, 0.0],
            };
            let mut common = entity.common.clone();
            if !first {
                common.entity_id = id_gen.next_id();
            }
            first = false;
            out.push(Entity {
                common,
                geometry: EntityGeometry::BlockInsert {
                    block_id: *block_id,
                    position: [
                        position[0] + world_offset[0],
                        position[1] + world_offset[1],
                        position[2] + world_offset[2],
                    ],
                    scale: *scale,
                    rotation: *rotation,
                    rows: 1,
                    cols: 1,
                    row_spacing: 0.0,
                    col_spacing: 0.0,
                    extrusion: *extrusion,
                },
            });
        }
    }
    Ok(out)
}

/// Lowers a [`CustomEntityEnvelope`] to core proxy entities when the host lacks
/// `CustomEntityPort` support.
///
/// If `proxy_entities` is non-empty, returns cloned proxy entities with deterministic IDs.
/// Otherwise synthesizes a closed 3D bounding-box wireframe `Polyline3d` from `envelope.aabb`.
#[must_use]
pub fn lower_custom_entity_to_proxy(
    envelope: &CustomEntityEnvelope,
    proxy_entities: &[Entity],
    id_gen: &mut IdGenerator,
) -> Vec<Entity> {
    if !proxy_entities.is_empty() {
        return proxy_entities
            .iter()
            .enumerate()
            .map(|(i, ent)| {
                let mut cloned = ent.clone();
                if i > 0 {
                    cloned.common.entity_id = id_gen.next_id();
                }
                cloned
            })
            .collect();
    }

    let min = envelope.aabb.min;
    let max = envelope.aabb.max;
    let vertices = vec![
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], max[1], min[2]],
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [max[0], max[1], max[2]],
        [min[0], max[1], max[2]],
    ];
    vec![Entity {
        common: CommonProps::new(envelope.entity_id, envelope.draw_order, envelope.layer_id),
        geometry: EntityGeometry::Polyline3d {
            vertices,
            closed: true,
        },
    }]
}

fn vec3_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vec3_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vec3_scale(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn vec3_len(v: [f64; 3]) -> f64 {
    sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
}

fn vec3_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    vec3_len(vec3_sub(a, b))
}

fn vec3_mid(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        0.5 * (a[0] + b[0]),
        0.5 * (a[1] + b[1]),
        0.5 * (a[2] + b[2]),
    ]
}

fn angle_between_deg(u: [f64; 3], v: [f64; 3]) -> f64 {
    let lu = vec3_len(u);
    let lv = vec3_len(v);
    if lu <= 1e-12 || lv <= 1e-12 {
        return 0.0;
    }
    let du = vec3_scale(u, 1.0 / lu);
    let dv = vec3_scale(v, 1.0 / lv);
    let c = dot3(du, dv).clamp(-1.0, 1.0);
    let s = vec3_len(cross3(du, dv));
    let rad = atan2_f64(s, c);
    rad * (180.0 / core::f64::consts::PI)
}

fn next_common(base: &CommonProps, first: &mut bool, id_gen: &mut IdGenerator) -> CommonProps {
    let mut c = base.clone();
    if *first {
        *first = false;
    } else {
        c.entity_id = id_gen.next_id();
    }
    c
}

/// Lowers an [`EntityGeometry::Dimension`] into a `BlockInsert` (when `assoc_block_id` resolves)
/// or deterministic extension/dimension `Line`s plus a `Text` label.
pub fn lower_dimension(
    entity: &Entity,
    tables: &CoreTables,
    extended_tables: &ExtendedTables,
    strings: &mut StringPool,
    id_gen: &mut IdGenerator,
) -> AdapterResult<Vec<Entity>> {
    let EntityGeometry::Dimension {
        dim_style_id,
        overrides,
        kind,
        text_midpoint,
        text_override,
        text_rotation,
        actual_measurement,
        assoc_block_id,
        extrusion,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_dimension requires EntityGeometry::Dimension",
        });
    };

    if let Some(block_id) = *assoc_block_id {
        if tables.blocks.iter().any(|b| b.id == block_id) {
            return Ok(vec![Entity {
                common: entity.common.clone(),
                geometry: EntityGeometry::BlockInsert {
                    block_id,
                    position: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    rotation: 0.0,
                    rows: 1,
                    cols: 1,
                    row_spacing: 0.0,
                    col_spacing: 0.0,
                    extrusion: *extrusion,
                },
            }]);
        }
    }

    let style = extended_tables.dim_style(*dim_style_id);
    let ovr = overrides.values.as_deref();
    let text_height = if (overrides.mask & DIM_OVR_TEXT_HEIGHT) != 0 {
        ovr.map_or(2.5, |v| v.text_height)
    } else {
        style.map_or(2.5, |s| s.text_height)
    };
    let text_style_id = if (overrides.mask & DIM_OVR_TEXT_STYLE_ID) != 0 {
        ovr.map_or(TextStyleId(0), |v| v.text_style_id)
    } else if let Some(s) = style {
        s.text_style_id
    } else {
        tables
            .text_styles
            .first()
            .map_or(TextStyleId(0), |ts| ts.id)
    };
    let lin_prec = if (overrides.mask & DIM_OVR_LINEAR_PRECISION) != 0 {
        usize::from(ovr.map_or(2, |v| v.linear_precision))
    } else {
        usize::from(style.map_or(2, |s| s.linear_precision))
    };
    let ang_prec = if (overrides.mask & DIM_OVR_ANGULAR_PRECISION) != 0 {
        usize::from(ovr.map_or(0, |v| v.angular_precision))
    } else {
        usize::from(style.map_or(0, |s| s.angular_precision))
    };

    let mut out = Vec::with_capacity(6);
    let mut first = true;
    let mut push_line = |start: [f64; 3], end: [f64; 3]| {
        out.push(Entity {
            common: next_common(&entity.common, &mut first, id_gen),
            geometry: EntityGeometry::Line { start, end },
        });
    };

    let (label_pos, computed_value, precision) = match kind {
        DimensionKind::Linear {
            def_point_1,
            def_point_2,
            dim_line_point,
            rotation,
            ..
        } => {
            let (s, c) = sin_cos_f64(*rotation);
            let dir = match extrusion {
                Some(n) => normalize3(ocs_to_wcs([c, s, 0.0], *n)),
                None => [c, s, 0.0],
            };
            let proj = |p: [f64; 3]| {
                let delta = vec3_sub(p, *dim_line_point);
                let t = dot3(delta, dir);
                vec3_add(*dim_line_point, vec3_scale(dir, t))
            };
            let p1 = proj(*def_point_1);
            let p2 = proj(*def_point_2);
            push_line(*def_point_1, p1);
            push_line(*def_point_2, p2);
            push_line(p1, p2);
            (
                text_midpoint.unwrap_or_else(|| vec3_mid(p1, p2)),
                vec3_dist(p1, p2),
                lin_prec,
            )
        }
        DimensionKind::Aligned {
            def_point_1,
            def_point_2,
            dim_line_point,
            ..
        } => {
            let axis = vec3_sub(*def_point_2, *def_point_1);
            let len = vec3_len(axis);
            let (p1, p2) = if len > 1e-12 {
                let dir = vec3_scale(axis, 1.0 / len);
                let delta = vec3_sub(*dim_line_point, *def_point_1);
                let along = vec3_scale(dir, dot3(delta, dir));
                let perp = vec3_sub(delta, along);
                (vec3_add(*def_point_1, perp), vec3_add(*def_point_2, perp))
            } else {
                (*def_point_1, *def_point_2)
            };
            push_line(*def_point_1, p1);
            push_line(*def_point_2, p2);
            push_line(p1, p2);
            (
                text_midpoint.unwrap_or_else(|| vec3_mid(p1, p2)),
                vec3_dist(p1, p2),
                lin_prec,
            )
        }
        DimensionKind::Angular {
            line1_start,
            line1_end,
            line2_start,
            line2_end,
            arc_point,
        } => {
            push_line(*line1_start, *line1_end);
            push_line(*line2_start, *line2_end);
            push_line(*line1_end, *arc_point);
            push_line(*arc_point, *line2_end);
            let deg = angle_between_deg(
                vec3_sub(*line1_end, *line1_start),
                vec3_sub(*line2_end, *line2_start),
            );
            (text_midpoint.unwrap_or(*arc_point), deg, ang_prec)
        }
        DimensionKind::Angular3P {
            vertex,
            point_1,
            point_2,
            arc_point,
        } => {
            push_line(*vertex, *point_1);
            push_line(*vertex, *point_2);
            push_line(*point_1, *arc_point);
            push_line(*arc_point, *point_2);
            let deg = angle_between_deg(vec3_sub(*point_1, *vertex), vec3_sub(*point_2, *vertex));
            (text_midpoint.unwrap_or(*arc_point), deg, ang_prec)
        }
        DimensionKind::Diameter {
            chord_point_1,
            chord_point_2,
            ..
        } => {
            push_line(*chord_point_1, *chord_point_2);
            (
                text_midpoint.unwrap_or_else(|| vec3_mid(*chord_point_1, *chord_point_2)),
                vec3_dist(*chord_point_1, *chord_point_2),
                lin_prec,
            )
        }
        DimensionKind::Radius {
            center,
            chord_point,
            ..
        } => {
            push_line(*center, *chord_point);
            (
                text_midpoint.unwrap_or_else(|| vec3_mid(*center, *chord_point)),
                vec3_dist(*center, *chord_point),
                lin_prec,
            )
        }
        DimensionKind::Ordinate {
            feature_point,
            leader_end,
            is_x_datum,
            origin,
        } => {
            push_line(*feature_point, *leader_end);
            let meas = if *is_x_datum {
                abs_f64(feature_point[0] - origin[0])
            } else {
                abs_f64(feature_point[1] - origin[1])
            };
            (text_midpoint.unwrap_or(*leader_end), meas, lin_prec)
        }
        DimensionKind::ArcLength {
            center,
            point_1,
            point_2,
            arc_point,
            ..
        } => {
            push_line(*center, *point_1);
            push_line(*center, *point_2);
            push_line(*point_1, *arc_point);
            push_line(*arc_point, *point_2);
            let r = vec3_dist(*center, *point_1);
            let deg = angle_between_deg(vec3_sub(*point_1, *center), vec3_sub(*point_2, *center));
            let arc_len = r * deg * (core::f64::consts::PI / 180.0);
            (text_midpoint.unwrap_or(*arc_point), arc_len, lin_prec)
        }
    };

    let label_sid = match *text_override {
        Some(sid) if strings.get(sid).is_some_and(|s| !s.is_empty() && s != "<>") => sid,
        _ => {
            let val = actual_measurement.unwrap_or(computed_value);
            let formatted = format!("{val:.precision$}");
            strings.intern(&formatted)?
        }
    };

    out.push(Entity {
        common: next_common(&entity.common, &mut first, id_gen),
        geometry: EntityGeometry::Text {
            position: label_pos,
            align_point: None,
            height: text_height,
            rotation: *text_rotation,
            text: label_sid,
            style_id: text_style_id,
            h_align: 1,
            v_align: 2,
            extrusion: *extrusion,
        },
    });

    Ok(out)
}

/// Lowers an [`EntityGeometry::Viewport`] into a closed PaperSpace frame `LwPolyline`
/// (using `ViewportClip::InlineLoop` when present, or the rectangular `width x height` frame).
pub fn lower_viewport(
    entity: &Entity,
    config: &LoweringConfig,
    subdivide_bulges: bool,
) -> AdapterResult<Entity> {
    config.validate()?;
    let EntityGeometry::Viewport {
        center,
        width,
        height,
        clip,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_viewport requires EntityGeometry::Viewport",
        });
    };

    let poly = match clip {
        Some(ViewportClip::InlineLoop { vertices, bulges }) if vertices.len() >= 3 => Entity {
            common: entity.common.clone(),
            geometry: EntityGeometry::LwPolyline {
                vertices: vertices.clone(),
                bulges: bulges.clone(),
                widths: Vec::new(),
                closed: true,
                elevation: center[2],
                extrusion: None,
            },
        },
        _ => {
            let hw = *width * 0.5;
            let hh = *height * 0.5;
            let cx = center[0];
            let cy = center[1];
            Entity {
                common: entity.common.clone(),
                geometry: EntityGeometry::LwPolyline {
                    vertices: vec![
                        [cx - hw, cy - hh],
                        [cx + hw, cy - hh],
                        [cx + hw, cy + hh],
                        [cx - hw, cy + hh],
                    ],
                    bulges: Vec::new(),
                    widths: Vec::new(),
                    closed: true,
                    elevation: center[2],
                    extrusion: None,
                },
            }
        }
    };

    if subdivide_bulges {
        if let EntityGeometry::LwPolyline { bulges, .. } = &poly.geometry {
            if bulges.iter().any(|&(_, b)| abs_f64(b) > 1e-12) {
                return lower_lwpolyline_bulges(&poly, config);
            }
        }
    }

    Ok(poly)
}

fn clip_line_to_aabb(origin: [f64; 3], unit_dir: [f64; 3], bounds: Aabb3) -> Option<(f64, f64)> {
    let mut t_min = f64::NEG_INFINITY;
    let mut t_max = f64::INFINITY;
    for axis in 0..3 {
        let d = unit_dir[axis];
        if abs_f64(d) <= 1e-15 {
            if origin[axis] < bounds.min[axis] || origin[axis] > bounds.max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t0 = (bounds.min[axis] - origin[axis]) * inv;
            let mut t1 = (bounds.max[axis] - origin[axis]) * inv;
            if t0 > t1 {
                core::mem::swap(&mut t0, &mut t1);
            }
            if t0 > t_min {
                t_min = t0;
            }
            if t1 < t_max {
                t_max = t1;
            }
            if t_min > t_max {
                return None;
            }
        }
    }
    Some((t_min, t_max))
}

fn lower_unbounded_line(
    entity: &Entity,
    origin: [f64; 3],
    direction: [f64; 3],
    is_ray: bool,
    space_finite_extents: Option<Aabb3>,
) -> AdapterResult<Entity> {
    let len = vec3_len(direction);
    if !len.is_finite() || len <= 1e-12 {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "ray/xline direction must be finite and non-zero",
        });
    }
    let unit_dir = vec3_scale(direction, 1.0 / len);

    let clip_box = match space_finite_extents {
        Some(ext) => {
            let pad = (ext.diagonal() * 0.1).max(1.0);
            let expanded = Aabb3 {
                min: [ext.min[0] - pad, ext.min[1] - pad, ext.min[2] - pad],
                max: [ext.max[0] + pad, ext.max[1] + pad, ext.max[2] + pad],
            };
            let anchor = Aabb3::from_point(origin)?;
            expanded.union(&anchor)
        }
        None => {
            let span = 100.0;
            Aabb3 {
                min: [origin[0] - span, origin[1] - span, origin[2] - span],
                max: [origin[0] + span, origin[1] + span, origin[2] + span],
            }
        }
    };

    let (t_start, t_end) = match clip_line_to_aabb(origin, unit_dir, clip_box) {
        Some((t_min, t_max)) if is_ray => {
            let ts = if t_min > 0.0 { t_min } else { 0.0 };
            let te = if t_max > ts + 1e-9 { t_max } else { ts + 100.0 };
            (ts, te)
        }
        Some((t_min, t_max)) => {
            if t_max > t_min + 1e-9 {
                (t_min, t_max)
            } else {
                (-100.0, 100.0)
            }
        }
        None if is_ray => (0.0, 100.0),
        None => (-100.0, 100.0),
    };

    Ok(Entity {
        common: entity.common.clone(),
        geometry: EntityGeometry::Line {
            start: vec3_add(origin, vec3_scale(unit_dir, t_start)),
            end: vec3_add(origin, vec3_scale(unit_dir, t_end)),
        },
    })
}

/// Clips an infinite [`EntityGeometry::Ray`] into a finite [`EntityGeometry::Line`]
/// against `space_finite_extents` (or a deterministic finite span when empty).
pub fn lower_ray(entity: &Entity, space_finite_extents: Option<Aabb3>) -> AdapterResult<Entity> {
    let EntityGeometry::Ray { origin, direction } = &entity.geometry else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_ray requires EntityGeometry::Ray",
        });
    };
    lower_unbounded_line(entity, *origin, *direction, true, space_finite_extents)
}

/// Clips an infinite [`EntityGeometry::XLine`] into a finite [`EntityGeometry::Line`]
/// against `space_finite_extents` (or a deterministic finite span when empty).
pub fn lower_xline(entity: &Entity, space_finite_extents: Option<Aabb3>) -> AdapterResult<Entity> {
    let EntityGeometry::XLine { origin, direction } = &entity.geometry else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_xline requires EntityGeometry::XLine",
        });
    };
    lower_unbounded_line(entity, *origin, *direction, false, space_finite_extents)
}

/// Lowers an [`EntityGeometry::Leader`] into a `Polyline3d` plus optional arrowhead `Line` segments.
pub fn lower_leader(
    entity: &Entity,
    extended_tables: &ExtendedTables,
    id_gen: &mut IdGenerator,
) -> AdapterResult<Vec<Entity>> {
    let EntityGeometry::Leader {
        vertices,
        dim_style_id,
        overrides,
        arrowhead_enabled,
        extrusion,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_leader requires EntityGeometry::Leader",
        });
    };

    if vertices.len() < 2 {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "leader must have at least 2 vertices",
        });
    }

    let mut out = Vec::with_capacity(3);
    out.push(Entity {
        common: entity.common.clone(),
        geometry: EntityGeometry::Polyline3d {
            vertices: vertices.clone(),
            closed: false,
        },
    });

    if *arrowhead_enabled {
        let arrow_size = if (overrides.mask & DIM_OVR_ARROW_SIZE) != 0 {
            overrides.values.as_deref().map_or(2.5, |v| v.arrow_size)
        } else {
            extended_tables
                .dim_style(*dim_style_id)
                .map_or(2.5, |s| s.arrow_size)
        };
        let seg = vec3_sub(vertices[1], vertices[0]);
        let seg_len = vec3_len(seg);
        if arrow_size > 1e-12 && seg_len > 1e-12 {
            let dir = vec3_scale(seg, 1.0 / seg_len);
            let normal = normalize3(extrusion.unwrap_or(DEFAULT_EXTRUSION_NORMAL));
            let perp = normalize3(cross3(normal, dir));
            let tip = vertices[0];
            let base = vec3_add(tip, vec3_scale(dir, arrow_size));
            let wing_offset = vec3_scale(perp, arrow_size * 0.25);
            let wing1 = vec3_add(base, wing_offset);
            let wing2 = vec3_sub(base, wing_offset);

            let mut c1 = entity.common.clone();
            c1.entity_id = id_gen.next_id();
            out.push(Entity {
                common: c1,
                geometry: EntityGeometry::Line {
                    start: tip,
                    end: wing1,
                },
            });
            let mut c2 = entity.common.clone();
            c2.entity_id = id_gen.next_id();
            out.push(Entity {
                common: c2,
                geometry: EntityGeometry::Line {
                    start: tip,
                    end: wing2,
                },
            });
        }
    }

    Ok(out)
}

/// Lowers an [`EntityGeometry::MLeader`] into leader `Polyline3d`s, dogleg `Line`s,
/// and `MText`/`BlockInsert` content.
pub fn lower_mleader(entity: &Entity, id_gen: &mut IdGenerator) -> AdapterResult<Vec<Entity>> {
    let EntityGeometry::MLeader {
        leader_clusters,
        content,
        enable_dogleg,
        extrusion,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_mleader requires EntityGeometry::MLeader",
        });
    };

    let mut out = Vec::new();
    let mut first = true;

    for cluster in leader_clusters {
        for line in &cluster.lines {
            let mut verts = line.vertices.clone();
            if verts.len() == 1 {
                verts.push(cluster.landing_point);
            }
            if verts.len() >= 2 {
                out.push(Entity {
                    common: next_common(&entity.common, &mut first, id_gen),
                    geometry: EntityGeometry::Polyline3d {
                        vertices: verts,
                        closed: false,
                    },
                });
            }
        }
        if *enable_dogleg && cluster.dogleg_length > 1e-12 {
            let dlen = vec3_len(cluster.dogleg_vector);
            if dlen > 1e-12 {
                let dir = vec3_scale(cluster.dogleg_vector, 1.0 / dlen);
                let end = vec3_add(
                    cluster.landing_point,
                    vec3_scale(dir, cluster.dogleg_length),
                );
                out.push(Entity {
                    common: next_common(&entity.common, &mut first, id_gen),
                    geometry: EntityGeometry::Line {
                        start: cluster.landing_point,
                        end,
                    },
                });
            }
        }
    }

    match content {
        MLeaderContent::None => {}
        MLeaderContent::MText {
            position,
            text,
            text_style_id,
            text_height,
            width,
            rotation,
            attachment,
            ..
        } => {
            out.push(Entity {
                common: next_common(&entity.common, &mut first, id_gen),
                geometry: EntityGeometry::MText {
                    position: *position,
                    width: *width,
                    height: *text_height,
                    rotation: *rotation,
                    text: *text,
                    style_id: *text_style_id,
                    attachment: *attachment,
                    extrusion: *extrusion,
                },
            });
        }
        MLeaderContent::Block {
            block_id,
            position,
            scale,
            rotation,
            ..
        } => {
            out.push(Entity {
                common: next_common(&entity.common, &mut first, id_gen),
                geometry: EntityGeometry::BlockInsert {
                    block_id: *block_id,
                    position: *position,
                    scale: *scale,
                    rotation: *rotation,
                    rows: 1,
                    cols: 1,
                    row_spacing: 0.0,
                    col_spacing: 0.0,
                    extrusion: *extrusion,
                },
            });
        }
    }

    if out.is_empty() {
        out.push(Entity {
            common: entity.common.clone(),
            geometry: EntityGeometry::Point([0.0, 0.0, 0.0]),
        });
    }

    Ok(out)
}

/// Lowers an [`EntityGeometry::Table`] into grid `Line`s plus cell `MText`/`BlockInsert` entities.
pub fn lower_table(
    entity: &Entity,
    tables: &CoreTables,
    extended_tables: &ExtendedTables,
    id_gen: &mut IdGenerator,
) -> AdapterResult<Vec<Entity>> {
    let EntityGeometry::Table {
        style_id,
        position,
        direction,
        rows,
        cols,
        row_heights,
        col_widths,
        flow_direction,
        cells,
        extrusion,
        ..
    } = &entity.geometry
    else {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "lower_table requires EntityGeometry::Table",
        });
    };

    let r_cnt = *rows as usize;
    let c_cnt = *cols as usize;
    if r_cnt == 0 || c_cnt == 0 || row_heights.len() != r_cnt || col_widths.len() != c_cnt {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "table dimensions or row/col vectors are invalid",
        });
    }

    let x_len = vec3_len(*direction);
    if !x_len.is_finite() || x_len <= 1e-12 {
        return Err(AdapterError::InvalidGeometry {
            entity_id: Some(entity.common.entity_id),
            reason: "table direction must be finite and non-zero",
        });
    }
    let x_axis = vec3_scale(*direction, 1.0 / x_len);
    let normal = normalize3(extrusion.unwrap_or(DEFAULT_EXTRUSION_NORMAL));
    let y_axis = normalize3(cross3(normal, x_axis));
    let row_dir = if *flow_direction == 1 {
        y_axis
    } else {
        vec3_scale(y_axis, -1.0)
    };

    let mut col_x = Vec::with_capacity(c_cnt + 1);
    col_x.push(0.0);
    for &w in col_widths {
        col_x.push(col_x[col_x.len() - 1] + w);
    }
    let mut row_y = Vec::with_capacity(r_cnt + 1);
    row_y.push(0.0);
    for &h in row_heights {
        row_y.push(row_y[row_y.len() - 1] + h);
    }
    let total_w = col_x[c_cnt];
    let total_h = row_y[r_cnt];

    let grid_pt = |gx: f64, gy: f64| -> [f64; 3] {
        vec3_add(
            vec3_add(*position, vec3_scale(x_axis, gx)),
            vec3_scale(row_dir, gy),
        )
    };

    let mut out = Vec::with_capacity((r_cnt + 1) + (c_cnt + 1) + cells.len());
    let mut first = true;

    for &y in &row_y {
        out.push(Entity {
            common: next_common(&entity.common, &mut first, id_gen),
            geometry: EntityGeometry::Line {
                start: grid_pt(0.0, y),
                end: grid_pt(total_w, y),
            },
        });
    }
    for &x in &col_x {
        out.push(Entity {
            common: next_common(&entity.common, &mut first, id_gen),
            geometry: EntityGeometry::Line {
                start: grid_pt(x, 0.0),
                end: grid_pt(x, total_h),
            },
        });
    }

    let style = extended_tables.table_style(*style_id);
    let default_text_style = style.map_or_else(
        || {
            tables
                .text_styles
                .first()
                .map_or(TextStyleId(0), |ts| ts.id)
        },
        |s| s.text_style_id,
    );
    let default_text_height = style.map_or(2.5, |s| s.data_text_height);

    for cell in cells {
        let r = cell.row as usize;
        let c = cell.col as usize;
        if r >= r_cnt || c >= c_cnt {
            continue;
        }
        let cx = 0.5 * (col_x[c] + col_x[c + 1]);
        let cy = 0.5 * (row_y[r] + row_y[r + 1]);
        let cell_pos = grid_pt(cx, cy);
        match cell.content {
            TableCellContent::Empty => {}
            TableCellContent::Text(sid) => {
                out.push(Entity {
                    common: next_common(&entity.common, &mut first, id_gen),
                    geometry: EntityGeometry::MText {
                        position: cell_pos,
                        width: col_widths[c],
                        height: cell.text_height.unwrap_or(default_text_height),
                        rotation: cell.rotation,
                        text: sid,
                        style_id: cell.text_style_id.unwrap_or(default_text_style),
                        attachment: cell.alignment,
                        extrusion: *extrusion,
                    },
                });
            }
            TableCellContent::Block {
                block_id,
                scale,
                rotation,
                ..
            } => {
                out.push(Entity {
                    common: next_common(&entity.common, &mut first, id_gen),
                    geometry: EntityGeometry::BlockInsert {
                        block_id,
                        position: cell_pos,
                        scale: [scale, scale, scale],
                        rotation,
                        rows: 1,
                        cols: 1,
                        row_spacing: 0.0,
                        col_spacing: 0.0,
                        extrusion: *extrusion,
                    },
                });
            }
        }
    }

    Ok(out)
}

/// Applies capability-driven fallback lowering to a single `Entity`, respecting
/// [`HostCapabilities::fallback_policy`] and appending any warnings to `diagnostics`.
#[allow(clippy::too_many_arguments)]
pub fn apply_fallbacks_for_entity(
    entity: &Entity,
    caps: &HostCapabilities,
    tables: &CoreTables,
    extended_tables: &ExtendedTables,
    space_finite_extents: Option<Aabb3>,
    strings: &mut StringPool,
    id_gen: &mut IdGenerator,
    diagnostics: &mut Vec<AdapterDiagnostic>,
) -> AdapterResult<Vec<Entity>> {
    match &entity.geometry {
        EntityGeometry::Spline { .. } if !caps.supports_spline => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Spline",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_spline(entity, &caps.lowering)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::SplineLowered,
                Some(entity.common.entity_id),
                "Spline lowered to sampled Polyline3d".to_string(),
            ));
            Ok(vec![lowered])
        }
        EntityGeometry::Ellipse { .. } if !caps.supports_ellipse => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Ellipse",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_ellipse(entity, &caps.lowering)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::EllipseLowered,
                Some(entity.common.entity_id),
                "Ellipse lowered to sampled Polyline3d".to_string(),
            ));
            Ok(vec![lowered])
        }
        EntityGeometry::Hatch { .. } if !caps.supports_hatch => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Hatch",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_hatch(
                entity,
                &caps.lowering,
                !caps.supports_lwpolyline_bulge,
                id_gen,
            )?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::HatchLowered,
                Some(entity.common.entity_id),
                format!("Hatch lowered to {} boundary contour(s)", lowered.len()),
            ));
            Ok(lowered)
        }
        EntityGeometry::LwPolyline { bulges, .. }
            if !caps.supports_lwpolyline_bulge
                && bulges.iter().any(|&(_, b)| abs_f64(b) > 1e-12) =>
        {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "LwPolyline.bulge",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_lwpolyline_bulges(entity, &caps.lowering)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::BulgeSubdivided,
                Some(entity.common.entity_id),
                "LwPolyline bulge arcs subdivided into straight segments".to_string(),
            ));
            Ok(vec![lowered])
        }
        EntityGeometry::BlockInsert { rows, cols, .. }
            if !caps.supports_minsert && (*rows > 1 || *cols > 1) =>
        {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "BlockInsert.MINSERT",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let expanded = expand_minsert(entity, id_gen)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::MinsertExpanded,
                Some(entity.common.entity_id),
                format!(
                    "MINSERT {}x{} expanded into {} individual inserts",
                    rows,
                    cols,
                    expanded.len()
                ),
            ));
            Ok(expanded)
        }
        EntityGeometry::Dimension { .. } if !caps.supports_dimension => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Dimension",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_dimension(entity, tables, extended_tables, strings, id_gen)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::DimensionLowered,
                Some(entity.common.entity_id),
                format!("Dimension lowered to {} core primitive(s)", lowered.len()),
            ));
            Ok(lowered)
        }
        EntityGeometry::Viewport { .. } if !caps.supports_viewport => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Viewport",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_viewport(entity, &caps.lowering, !caps.supports_lwpolyline_bulge)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::ViewportLowered,
                Some(entity.common.entity_id),
                "Viewport lowered to closed frame LwPolyline".to_string(),
            ));
            Ok(vec![lowered])
        }
        EntityGeometry::Ray { .. } if !caps.supports_ray_xline => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Ray",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_ray(entity, space_finite_extents)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::RayLowered,
                Some(entity.common.entity_id),
                "Ray clipped to finite Line".to_string(),
            ));
            Ok(vec![lowered])
        }
        EntityGeometry::XLine { .. } if !caps.supports_ray_xline => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "XLine",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_xline(entity, space_finite_extents)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::XLineLowered,
                Some(entity.common.entity_id),
                "XLine clipped to finite Line".to_string(),
            ));
            Ok(vec![lowered])
        }
        EntityGeometry::Leader { .. } if !caps.supports_leader => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Leader",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_leader(entity, extended_tables, id_gen)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::LeaderLowered,
                Some(entity.common.entity_id),
                format!("Leader lowered to {} core primitive(s)", lowered.len()),
            ));
            Ok(lowered)
        }
        EntityGeometry::MLeader { .. } if !caps.supports_mleader => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "MLeader",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_mleader(entity, id_gen)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::MLeaderLowered,
                Some(entity.common.entity_id),
                format!("MLeader lowered to {} core primitive(s)", lowered.len()),
            ));
            Ok(lowered)
        }
        EntityGeometry::Table { .. } if !caps.supports_table => {
            if caps.fallback_policy == FallbackPolicy::StrictReject {
                return Err(AdapterError::UnsupportedFeature {
                    feature: "Table",
                    entity_id: Some(entity.common.entity_id),
                });
            }
            let lowered = lower_table(entity, tables, extended_tables, id_gen)?;
            diagnostics.push(AdapterDiagnostic::warning(
                DiagnosticCode::TableLowered,
                Some(entity.common.entity_id),
                format!("Table lowered to {} core primitive(s)", lowered.len()),
            ));
            Ok(lowered)
        }
        _ => Ok(vec![entity.clone()]),
    }
}

fn ceil_usize(x: f64) -> usize {
    if !x.is_finite() || x <= 0.0 {
        return 0;
    }
    let f = floor_f64(x);
    let c = if x > f { f + 1.0 } else { f };
    if c >= (usize::MAX as f64) {
        usize::MAX
    } else {
        c as usize
    }
}
