//! Zero-dependency `no_std + alloc` draft-extension migrator (`M123-5`).
//!
//! Upgrades legacy v0.1 `spanlane-cad` M2.5 and pre-M2.5 DXF/DWG draft extensions
//! (`cadf.draft.dimension`, `cadf.draft.viewport`, `cadf.draft.unbounded`) stored as
//! [`crate::CustomEntityEnvelope`] / [`crate::ExtensionRecord`] JSON payloads into native CADF v0.2
//! entities and [`crate::ExtendedTables`] entries with zero external Cargo dependencies.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::f64::consts::PI;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::extensions::{
    BindingKind, CustomEntityEnvelope, RefKind, CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED,
    CUSTOM_ENTITY_FLAG_INVALIDATED, IDENTITY_TRANSFORM,
};
use crate::limits::{Limits, WorkBudget};
use crate::math::{abs_f64, sqrt_f64, DEFAULT_NORMAL_EPS};
use crate::schema::{
    AssociativeAnchor, AssociativeBinding, CommonProps, DimensionKind, Entity, EntityGeometry,
    SubElementRef, VIEWPORT_FLAG_ON,
};
use crate::tables::{
    DimStyle, DimStyleId, DimStyleOverrides, TextStyleId, DIM_OVR_ARROW_SIZE, DIM_OVR_TEXT_HEIGHT,
};

/// Draft dimension extension name used by `spanlane-cad` v0.1.
pub const EXT_DRAFT_DIMENSION: &str = "cadf.draft.dimension";
/// Draft viewport extension name used by `spanlane-cad` v0.1.
pub const EXT_DRAFT_VIEWPORT: &str = "cadf.draft.viewport";
/// Draft unbounded (`Ray`/`XLine`) extension name used by `spanlane-cad` v0.1.
pub const EXT_DRAFT_UNBOUNDED: &str = "cadf.draft.unbounded";

/// Maximum JSON nesting depth permitted by the DoS-bounded internal parser.
const MAX_JSON_DEPTH: usize = 16;

/// Summary report returned by [`upgrade_draft_extensions_to_v02`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpgradeV02Report {
    /// Number of `DimStyle` records migrated into `doc.extended_tables.dim_styles`.
    pub dim_styles_migrated: usize,
    /// Number of `Dimension` envelopes migrated into native `EntityGeometry::Dimension`.
    pub dimensions_migrated: usize,
    /// Number of floating `Viewport` envelopes migrated into native `EntityGeometry::Viewport`.
    pub viewports_migrated: usize,
    /// Number of synthetic PaperSpace overall viewports (`id == 1`) dropped during migration.
    pub overall_viewports_dropped: usize,
    /// Number of `Ray` envelopes migrated into native `EntityGeometry::Ray`.
    pub rays_migrated: usize,
    /// Number of `XLine` envelopes migrated into native `EntityGeometry::XLine`.
    pub xlines_migrated: usize,
    /// Number of associative extension records converted into native [`AssociativeBinding`].
    pub associative_bindings_preserved: usize,
    /// Number of malformed, invalidated, or unsupported draft envelopes left untouched.
    pub skipped_envelopes: usize,
    /// Names of `cadf.draft.*` extensions fully migrated and stripped from `extensions_used`.
    pub stripped_extensions: Vec<String>,
}

/// Upgrades all supported `cadf.draft.*` v0.1 extension payloads in `doc` into native CADF v0.2
/// entities and [`crate::ExtendedTables`] entries in-place.
///
/// Unparseable, invalid, or [`CUSTOM_ENTITY_FLAG_INVALIDATED`] envelopes are never discarded:
/// they remain untouched in `doc.extensions` and increment [`UpgradeV02Report::skipped_envelopes`].
pub fn upgrade_draft_extensions_to_v02(doc: &mut Document) -> Result<UpgradeV02Report> {
    let mut report = UpgradeV02Report::default();

    let dim_ext_id = find_ext_id(doc, EXT_DRAFT_DIMENSION);
    let vp_ext_id = find_ext_id(doc, EXT_DRAFT_VIEWPORT);
    let unb_ext_id = find_ext_id(doc, EXT_DRAFT_UNBOUNDED);

    if dim_ext_id.is_none() && vp_ext_id.is_none() && unb_ext_id.is_none() {
        return Ok(report);
    }

    let default_text_style_id = doc
        .tables
        .text_styles
        .first()
        .map_or(TextStyleId(0), |ts| ts.id);
    let empty_str = doc.strings.intern("")?;

    let mut next_dim_style_id: u32 = doc
        .extended_tables
        .dim_styles
        .iter()
        .map(|s| s.id.0.saturating_add(1))
        .max()
        .unwrap_or(0);

    let mut dim_style_by_name: BTreeMap<String, DimStyleId> = BTreeMap::new();
    for ds in &doc.extended_tables.dim_styles {
        if let Some(name) = doc.strings.get(ds.name) {
            dim_style_by_name.insert(name.to_string(), ds.id);
        }
    }
    let mut dim_style_by_record: BTreeMap<u64, DimStyleId> = BTreeMap::new();

    let mut consumed_record_ids: BTreeSet<u64> = BTreeSet::new();

    // Pass 1: Migrate DocumentScoped DimStyle ExtensionRecords in cadf.draft.dimension.
    if let Some(dim_eid) = dim_ext_id {
        let records_snapshot = doc.extensions.records.clone();
        for rec in &records_snapshot {
            if rec.extension_id != dim_eid || rec.binding != BindingKind::DocumentScoped {
                continue;
            }
            let Ok(val) = parse_json(&rec.payload_bytes) else {
                continue;
            };
            let Some(obj) = val.as_object() else {
                continue;
            };
            if let Some(ds) = decode_dim_style_record(
                obj,
                &rec.refs,
                next_dim_style_id,
                default_text_style_id,
                empty_str,
                doc,
            )? {
                let id = ds.id;
                let name_str = doc.strings.get(ds.name).unwrap_or("Standard").to_string();
                next_dim_style_id = next_dim_style_id.saturating_add(1);
                dim_style_by_name.insert(name_str, id);
                dim_style_by_record.insert(rec.record_id, id);
                doc.extended_tables.dim_styles.push(ds);
                consumed_record_ids.insert(rec.record_id);
                report.dim_styles_migrated += 1;
            }
        }
    }

    // Index associative ExtensionRecords in cadf.draft.dimension targeting dimension envelopes.
    let mut assoc_records_by_dim: BTreeMap<crate::EntityId, usize> = BTreeMap::new();
    if let Some(dim_eid) = dim_ext_id {
        for (idx, rec) in doc.extensions.records.iter().enumerate() {
            if rec.extension_id != dim_eid || consumed_record_ids.contains(&rec.record_id) {
                continue;
            }
            if matches!(
                rec.binding,
                BindingKind::EntityAttached { .. } | BindingKind::MultiEntityAttached { .. }
            ) {
                for r in &rec.refs {
                    if r.kind == RefKind::Entity && r.target_id != 0 {
                        assoc_records_by_dim
                            .entry(crate::EntityId(r.target_id))
                            .or_insert(idx);
                    }
                }
            }
        }
    }

    // Pass 2: Migrate CustomEntityEnvelopes for Dimension, Viewport, Ray, XLine.
    let old_envelopes = core::mem::take(&mut doc.extensions.custom_entities);
    let mut surviving_envelopes = Vec::with_capacity(old_envelopes.len());

    for env in old_envelopes {
        let is_dim = dim_ext_id == Some(env.extension_id);
        let is_vp = vp_ext_id == Some(env.extension_id);
        let is_unb = unb_ext_id == Some(env.extension_id);

        if !is_dim && !is_vp && !is_unb {
            surviving_envelopes.push(env);
            continue;
        }

        // Never discard invalidated foreign edits.
        if (env.flags & CUSTOM_ENTITY_FLAG_INVALIDATED) != 0 {
            report.skipped_envelopes += 1;
            surviving_envelopes.push(env);
            continue;
        }

        let foreign_xform = if (env.flags & CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED) != 0
            && env.envelope_transform != IDENTITY_TRANSFORM
        {
            Some(env.envelope_transform)
        } else {
            None
        };

        let Ok(json_val) = parse_json(&env.payload_bytes) else {
            report.skipped_envelopes += 1;
            surviving_envelopes.push(env);
            continue;
        };
        let Some(obj) = json_val.as_object() else {
            report.skipped_envelopes += 1;
            surviving_envelopes.push(env);
            continue;
        };

        if is_unb {
            match decode_unbounded_envelope(&env, obj, foreign_xform) {
                Some(entity) => {
                    match entity.geometry {
                        EntityGeometry::Ray { .. } => report.rays_migrated += 1,
                        EntityGeometry::XLine { .. } => report.xlines_migrated += 1,
                        _ => {}
                    }
                    doc.spaces.entry(env.space_id).or_default().push(entity);
                }
                None => {
                    report.skipped_envelopes += 1;
                    surviving_envelopes.push(env);
                }
            }
        } else if is_vp {
            // Viewport uses TransformPolicy::Immutable; skip if unexpectedly foreign-transformed.
            if foreign_xform.is_some() {
                report.skipped_envelopes += 1;
                surviving_envelopes.push(env);
                continue;
            }
            match decode_viewport_envelope(&env, obj) {
                ViewportMigrationOutcome::Migrated(entity) => {
                    report.viewports_migrated += 1;
                    doc.spaces.entry(env.space_id).or_default().push(*entity);
                }
                ViewportMigrationOutcome::DroppedOverall => {
                    report.overall_viewports_dropped += 1;
                }
                ViewportMigrationOutcome::Skip => {
                    report.skipped_envelopes += 1;
                    surviving_envelopes.push(env);
                }
            }
        } else if is_dim {
            let assoc_rec = assoc_records_by_dim
                .get(&env.entity_id)
                .and_then(|&idx| doc.extensions.records.get(idx))
                .cloned();
            let associative = assoc_rec
                .as_ref()
                .and_then(|rec| binding_to_associative(&rec.binding).map(|b| (rec.record_id, b)));
            match decode_dimension_envelope(
                &env,
                obj,
                foreign_xform,
                associative.as_ref().map(|(_, b)| b.clone()),
                &mut dim_style_by_name,
                &dim_style_by_record,
                &mut next_dim_style_id,
                default_text_style_id,
                empty_str,
                doc,
            )? {
                Some(entity) => {
                    if let Some((rec_id, _)) = associative {
                        consumed_record_ids.insert(rec_id);
                        report.associative_bindings_preserved += 1;
                    }
                    report.dimensions_migrated += 1;
                    doc.spaces.entry(env.space_id).or_default().push(entity);
                }
                None => {
                    report.skipped_envelopes += 1;
                    surviving_envelopes.push(env);
                }
            }
        }
    }

    doc.extensions.custom_entities = surviving_envelopes;
    if !consumed_record_ids.is_empty() {
        doc.extensions
            .records
            .retain(|r| !consumed_record_ids.contains(&r.record_id));
    }

    // Pass 3: Strip fully migrated cadf.draft.* extension declarations.
    for (ext_name, ext_id_opt) in [
        (EXT_DRAFT_DIMENSION, dim_ext_id),
        (EXT_DRAFT_VIEWPORT, vp_ext_id),
        (EXT_DRAFT_UNBOUNDED, unb_ext_id),
    ] {
        let Some(ext_id) = ext_id_opt else {
            continue;
        };
        let still_used = doc
            .extensions
            .custom_entities
            .iter()
            .any(|e| e.extension_id == ext_id)
            || doc
                .extensions
                .records
                .iter()
                .any(|r| r.extension_id == ext_id);
        if !still_used {
            doc.extensions.extensions_used.retain(|d| d.id != ext_id);
            doc.extensions
                .extensions_required
                .retain(|&id| id != ext_id);
            report.stripped_extensions.push(ext_name.to_string());
        }
    }

    // Keep spaces deterministically sorted by (draw_order, entity_id).
    for ents in doc.spaces.values_mut() {
        ents.sort_unstable_by_key(|e| (e.common.draw_order, e.common.entity_id));
    }

    Ok(report)
}

fn find_ext_id(doc: &Document, name: &str) -> Option<u16> {
    doc.extensions
        .extensions_used
        .iter()
        .find(|d| d.name == name)
        .map(|d| d.id)
}

fn binding_to_associative(binding: &BindingKind) -> Option<AssociativeBinding> {
    match binding {
        BindingKind::DocumentScoped => None,
        BindingKind::EntityAttached {
            target_id,
            on_delete,
            target_fingerprint,
            on_target_modify,
        } => Some(AssociativeBinding {
            anchors: alloc::vec![AssociativeAnchor {
                target_id: *target_id,
                sub_element: SubElementRef::WholeEntity,
                target_fingerprint: *target_fingerprint,
            }],
            on_delete: *on_delete,
            on_target_modify: *on_target_modify,
        }),
        BindingKind::MultiEntityAttached {
            target_ids,
            on_any_delete,
            target_fingerprints,
            on_target_modify,
        } => {
            if target_ids.is_empty() || target_ids.len() != target_fingerprints.len() {
                return None;
            }
            let anchors = target_ids
                .iter()
                .zip(target_fingerprints.iter())
                .map(|(&tid, &fp)| AssociativeAnchor {
                    target_id: tid,
                    sub_element: SubElementRef::WholeEntity,
                    target_fingerprint: fp,
                })
                .collect();
            Some(AssociativeBinding {
                anchors,
                on_delete: *on_any_delete,
                on_target_modify: *on_target_modify,
            })
        }
    }
}

fn decode_dim_style_record(
    obj: &BTreeMap<String, JsonVal>,
    refs: &[crate::TypedRef],
    next_id: u32,
    default_text_style_id: TextStyleId,
    empty_str: crate::StringId,
    doc: &mut Document,
) -> Result<Option<DimStyle>> {
    let tags = extract_dxf_tags(obj);
    let name_str = obj
        .get("name")
        .and_then(JsonVal::as_str)
        .or_else(|| tags.first_str(2))
        .unwrap_or("Standard");
    let name_id = doc.strings.intern(name_str)?;

    let text_style_id = refs
        .iter()
        .find(|r| r.kind == RefKind::TextStyle)
        .and_then(|r| u32::try_from(r.target_id).ok())
        .map(TextStyleId)
        .unwrap_or(default_text_style_id);

    let mut ds = DimStyle::default_with_id(DimStyleId(next_id), name_id, text_style_id, empty_str);

    if let Some(lt_id) = refs
        .iter()
        .find(|r| r.kind == RefKind::Linetype)
        .and_then(|r| u32::try_from(r.target_id).ok())
    {
        ds.dim_linetype_id = Some(crate::LinetypeId(lt_id));
    }

    if let Some(h) = obj
        .get("text_height")
        .or_else(|| obj.get("dimtxt"))
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(140))
    {
        if h.is_finite() && h > 0.0 {
            ds.text_height = h;
        }
    }
    if let Some(a) = obj
        .get("arrow_size")
        .or_else(|| obj.get("dimasz"))
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(41))
    {
        if a.is_finite() && a >= 0.0 {
            ds.arrow_size = a;
        }
    }
    if let Some(exo) = obj
        .get("ext_line_offset")
        .or_else(|| obj.get("dimexo"))
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(42))
    {
        if exo.is_finite() && exo >= 0.0 {
            ds.ext_line_offset = exo;
        }
    }
    if let Some(exe) = obj
        .get("ext_line_extend")
        .or_else(|| obj.get("dimexe"))
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(44))
    {
        if exe.is_finite() && exe >= 0.0 {
            ds.ext_line_extend = exe;
        }
    }
    if let Some(prec) = obj
        .get("precision")
        .and_then(JsonVal::as_i64)
        .or_else(|| tags.first_i64(271))
    {
        if (0..=12).contains(&prec) {
            ds.linear_precision = prec as u8;
        }
    }
    if let Some(post) = obj
        .get("post_fix")
        .and_then(JsonVal::as_str)
        .or_else(|| tags.first_str(3))
    {
        ds.post_fix = doc.strings.intern(post)?;
    }

    if ds.validate().is_err() {
        return Ok(None);
    }
    Ok(Some(ds))
}

#[allow(clippy::too_many_arguments)]
fn decode_dimension_envelope(
    env: &CustomEntityEnvelope,
    obj: &BTreeMap<String, JsonVal>,
    foreign_xform: Option<[f64; 16]>,
    associative: Option<AssociativeBinding>,
    dim_style_by_name: &mut BTreeMap<String, DimStyleId>,
    dim_style_by_record: &BTreeMap<u64, DimStyleId>,
    next_dim_style_id: &mut u32,
    default_text_style_id: TextStyleId,
    empty_str: crate::StringId,
    doc: &mut Document,
) -> Result<Option<Entity>> {
    let tags = extract_dxf_tags(obj);

    // Resolve DimStyleId: by style_name / dim_style_name -> RefKind::DimStyle -> fallback Standard
    let style_name = obj
        .get("style_name")
        .or_else(|| obj.get("dim_style_name"))
        .and_then(JsonVal::as_str)
        .or_else(|| tags.first_str(3));
    let dim_style_id = if let Some(sname) = style_name {
        if let Some(&id) = dim_style_by_name.get(sname) {
            id
        } else {
            let id = DimStyleId(*next_dim_style_id);
            *next_dim_style_id = next_dim_style_id.saturating_add(1);
            let sid = doc.strings.intern(sname)?;
            doc.extended_tables
                .dim_styles
                .push(DimStyle::default_with_id(
                    id,
                    sid,
                    default_text_style_id,
                    empty_str,
                ));
            dim_style_by_name.insert(sname.to_string(), id);
            id
        }
    } else if let Some(ds_ref) = env.refs.iter().find(|r| r.kind == RefKind::DimStyle) {
        if let Some(&mapped) = dim_style_by_record.get(&ds_ref.target_id) {
            mapped
        } else if let Ok(raw) = u32::try_from(ds_ref.target_id) {
            let candidate = DimStyleId(raw);
            if doc.extended_tables.dim_style(candidate).is_some() {
                candidate
            } else {
                ensure_standard_dim_style(
                    dim_style_by_name,
                    next_dim_style_id,
                    default_text_style_id,
                    empty_str,
                    doc,
                )?
            }
        } else {
            ensure_standard_dim_style(
                dim_style_by_name,
                next_dim_style_id,
                default_text_style_id,
                empty_str,
                doc,
            )?
        }
    } else {
        ensure_standard_dim_style(
            dim_style_by_name,
            next_dim_style_id,
            default_text_style_id,
            empty_str,
            doc,
        )?
    };

    // Extract common points from M2.5, legacy DWG, or DXF tags.
    let dim_line_pt = json_point3(obj.get("dim_line_point"))
        .or_else(|| json_point3(obj.get("definition_point")))
        .or_else(|| tags.point3(10, 20, 30));
    let def_p1 = json_point3(obj.get("def_point_1"))
        .or_else(|| tags.point3(13, 23, 33))
        .or(dim_line_pt);
    let def_p2 = json_point3(obj.get("def_point_2"))
        .or_else(|| tags.point3(14, 24, 34))
        .or(dim_line_pt);

    let (Some(mut dp1), Some(mut dp2), Some(mut dlp)) = (def_p1, def_p2, dim_line_pt) else {
        return Ok(None);
    };
    let mut text_midpoint = json_point3(obj.get("text_midpoint"))
        .or_else(|| json_point3(obj.get("text_middle_point")))
        .or_else(|| tags.point3(11, 21, 31));
    let mut pt15 = tags.point3(15, 25, 35);
    let mut pt16 = tags.point3(16, 26, 36);

    if let Some(m) = foreign_xform {
        let Some(t1) = transform_point3(m, dp1) else {
            return Ok(None);
        };
        let Some(t2) = transform_point3(m, dp2) else {
            return Ok(None);
        };
        let Some(tl) = transform_point3(m, dlp) else {
            return Ok(None);
        };
        dp1 = t1;
        dp2 = t2;
        dlp = tl;
        if let Some(mp) = text_midpoint {
            let Some(tmp) = transform_point3(m, mp) else {
                return Ok(None);
            };
            text_midpoint = Some(tmp);
        }
        if let Some(p) = pt15 {
            let Some(tp) = transform_point3(m, p) else {
                return Ok(None);
            };
            pt15 = Some(tp);
        }
        if let Some(p) = pt16 {
            let Some(tp) = transform_point3(m, p) else {
                return Ok(None);
            };
            pt16 = Some(tp);
        }
    }

    let rotation = obj
        .get("rotation_rad")
        .or_else(|| obj.get("rotation"))
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(50).map(|deg| deg * PI / 180.0))
        .unwrap_or(0.0);
    let oblique_angle = obj
        .get("oblique_angle")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(52).map(|deg| deg * PI / 180.0))
        .unwrap_or(0.0);
    let leader_length = obj
        .get("leader_length")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(40))
        .unwrap_or(0.0);
    let text_rotation = obj
        .get("text_rotation")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(53).map(|deg| deg * PI / 180.0))
        .unwrap_or(0.0);

    let text_override_str = obj
        .get("text_override")
        .or_else(|| obj.get("text"))
        .and_then(JsonVal::as_str)
        .or_else(|| tags.first_str(1))
        .filter(|s| !s.is_empty());
    let text_override = match text_override_str {
        Some(s) => Some(doc.strings.intern(s)?),
        None => None,
    };

    let mut overrides = DimStyleOverrides::empty();
    if let Some(th) = obj.get("text_height_override").and_then(JsonVal::as_f64) {
        if th.is_finite() && th > 0.0 {
            overrides.set_bit_mut(DIM_OVR_TEXT_HEIGHT).text_height = th;
        }
    }
    if let Some(asz) = obj.get("arrow_size_override").and_then(JsonVal::as_f64) {
        if asz.is_finite() && asz >= 0.0 {
            overrides.set_bit_mut(DIM_OVR_ARROW_SIZE).arrow_size = asz;
        }
    }

    let kind_str = obj.get("kind").and_then(JsonVal::as_str);
    let dxf_70 = tags.first_i64(70);
    let dxf_base_type = dxf_70.map(|v| v & 0x0F);

    let dim_kind = match kind_str {
        Some("Linear") | Some("Rotated") => DimensionKind::Linear {
            def_point_1: dp1,
            def_point_2: dp2,
            dim_line_point: dlp,
            rotation,
            oblique_angle,
        },
        Some("Aligned") => DimensionKind::Aligned {
            def_point_1: dp1,
            def_point_2: dp2,
            dim_line_point: dlp,
            oblique_angle,
        },
        Some("Angular") | Some("Angular2Line") => {
            let line1_start = dp1;
            let line1_end = tags
                .point3(14, 24, 34)
                .and_then(|p| foreign_xform.map_or(Some(p), |m| transform_point3(m, p)))
                .unwrap_or(dlp);
            let line2_start = pt15.unwrap_or(dp2);
            let line2_end = dlp;
            let arc_point = pt16.or(text_midpoint).unwrap_or(dlp);
            DimensionKind::Angular {
                line1_start,
                line1_end,
                line2_start,
                line2_end,
                arc_point,
            }
        }
        Some("Angular3P") | Some("Angular3Point") => DimensionKind::Angular3P {
            vertex: pt15.unwrap_or(dlp),
            point_1: dp1,
            point_2: dp2,
            arc_point: text_midpoint.unwrap_or(dlp),
        },
        Some("Diameter") | Some("Diametric") => DimensionKind::Diameter {
            chord_point_1: pt15.unwrap_or(dp1),
            chord_point_2: dlp,
            leader_length,
        },
        Some("Radius") | Some("Radial") => DimensionKind::Radius {
            center: dlp,
            chord_point: pt15.unwrap_or(dp1),
            leader_length,
        },
        Some("Ordinate") => {
            let is_x_datum = dxf_70
                .map(|v| (v & 64) != 0)
                .unwrap_or_else(|| abs_f64(dp2[0] - dp1[0]) <= abs_f64(dp2[1] - dp1[1]));
            DimensionKind::Ordinate {
                feature_point: dp1,
                leader_end: dp2,
                is_x_datum,
                origin: dlp,
            }
        }
        Some("ArcLength") => DimensionKind::ArcLength {
            center: pt15.unwrap_or(dlp),
            point_1: dp1,
            point_2: dp2,
            arc_point: text_midpoint.unwrap_or(dp1),
            is_partial: false,
        },
        None => match dxf_base_type.unwrap_or(0) {
            1 => DimensionKind::Aligned {
                def_point_1: dp1,
                def_point_2: dp2,
                dim_line_point: dlp,
                oblique_angle,
            },
            2 => DimensionKind::Angular {
                line1_start: dp1,
                line1_end: dp2,
                line2_start: pt15.unwrap_or(dp2),
                line2_end: dlp,
                arc_point: pt16.or(text_midpoint).unwrap_or(dlp),
            },
            3 => DimensionKind::Diameter {
                chord_point_1: pt15.unwrap_or(dp1),
                chord_point_2: dlp,
                leader_length,
            },
            4 => DimensionKind::Radius {
                center: dlp,
                chord_point: pt15.unwrap_or(dp1),
                leader_length,
            },
            5 => DimensionKind::Angular3P {
                vertex: pt15.unwrap_or(dlp),
                point_1: dp1,
                point_2: dp2,
                arc_point: text_midpoint.unwrap_or(dlp),
            },
            6 => {
                let is_x_datum = dxf_70
                    .map(|v| (v & 64) != 0)
                    .unwrap_or_else(|| abs_f64(dp2[0] - dp1[0]) <= abs_f64(dp2[1] - dp1[1]));
                DimensionKind::Ordinate {
                    feature_point: dp1,
                    leader_end: dp2,
                    is_x_datum,
                    origin: dlp,
                }
            }
            _ => DimensionKind::Linear {
                def_point_1: dp1,
                def_point_2: dp2,
                dim_line_point: dlp,
                rotation,
                oblique_angle,
            },
        },
        Some(_) => return Ok(None),
    };

    let entity = Entity {
        common: CommonProps::new(env.entity_id, env.draw_order, env.layer_id),
        geometry: EntityGeometry::Dimension {
            dim_style_id,
            overrides,
            kind: dim_kind,
            text_midpoint,
            text_override,
            text_rotation,
            attachment_point: 5,
            actual_measurement: None,
            assoc_block_id: None,
            associative,
            extrusion: None,
        },
    };
    if entity.validate().is_err() {
        return Ok(None);
    }
    Ok(Some(entity))
}

fn ensure_standard_dim_style(
    dim_style_by_name: &mut BTreeMap<String, DimStyleId>,
    next_dim_style_id: &mut u32,
    default_text_style_id: TextStyleId,
    empty_str: crate::StringId,
    doc: &mut Document,
) -> Result<DimStyleId> {
    if let Some(&id) = dim_style_by_name.get("Standard") {
        return Ok(id);
    }
    if let Some(first) = doc.extended_tables.dim_styles.first() {
        return Ok(first.id);
    }
    let id = DimStyleId(*next_dim_style_id);
    *next_dim_style_id = next_dim_style_id.saturating_add(1);
    let sid = doc.strings.intern("Standard")?;
    doc.extended_tables
        .dim_styles
        .push(DimStyle::default_with_id(
            id,
            sid,
            default_text_style_id,
            empty_str,
        ));
    dim_style_by_name.insert("Standard".to_string(), id);
    Ok(id)
}

enum ViewportMigrationOutcome {
    Migrated(alloc::boxed::Box<Entity>),
    DroppedOverall,
    Skip,
}

fn decode_viewport_envelope(
    env: &CustomEntityEnvelope,
    obj: &BTreeMap<String, JsonVal>,
) -> ViewportMigrationOutcome {
    let tags = extract_dxf_tags(obj);

    let raw_id = obj
        .get("id")
        .or_else(|| obj.get("viewport_number"))
        .and_then(JsonVal::as_i64)
        .or_else(|| tags.first_i64(69));
    if raw_id == Some(1) {
        return ViewportMigrationOutcome::DroppedOverall;
    }
    let viewport_number: i16 = match raw_id {
        Some(n) if n >= 2 && n <= i64::from(i16::MAX) => n as i16,
        _ => 0,
    };

    let Some(center) = json_point3(obj.get("center")).or_else(|| tags.point3(10, 20, 30)) else {
        return ViewportMigrationOutcome::Skip;
    };
    let Some(width) = obj
        .get("width")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(40))
    else {
        return ViewportMigrationOutcome::Skip;
    };
    let Some(height) = obj
        .get("height")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(41))
    else {
        return ViewportMigrationOutcome::Skip;
    };
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return ViewportMigrationOutcome::Skip;
    }

    let view_center = json_point2_or_3(obj.get("view_center"))
        .or_else(|| tags.point2(12, 22))
        .unwrap_or([0.0, 0.0]);
    let view_target = json_point3(obj.get("view_target"))
        .or_else(|| tags.point3(17, 27, 37))
        .unwrap_or([0.0, 0.0, 0.0]);
    let raw_dir = json_point3(obj.get("view_direction"))
        .or_else(|| tags.point3(16, 26, 36))
        .unwrap_or([0.0, 0.0, 1.0]);
    let dir_len =
        sqrt_f64(raw_dir[0] * raw_dir[0] + raw_dir[1] * raw_dir[1] + raw_dir[2] * raw_dir[2]);
    let view_direction = if dir_len.is_finite() && dir_len > DEFAULT_NORMAL_EPS {
        raw_dir
    } else {
        [0.0, 0.0, 1.0]
    };

    let raw_vh = obj
        .get("view_height")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(45))
        .unwrap_or(0.0);
    let view_height = if raw_vh.is_finite() && raw_vh > 0.0 {
        raw_vh
    } else if height > 1.0 {
        height
    } else {
        1.0
    };

    let twist_angle = obj
        .get("twist_angle")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(51).map(|deg| deg * PI / 180.0))
        .unwrap_or(0.0);
    let lens_length = obj
        .get("lens_length")
        .and_then(JsonVal::as_f64)
        .or_else(|| tags.first_f64(42))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(50.0);

    let is_on = obj
        .get("is_on")
        .and_then(JsonVal::as_bool)
        .unwrap_or_else(|| tags.first_i64(68).is_none_or(|s| s > 0));
    let status_flags = if is_on { VIEWPORT_FLAG_ON } else { 0 };

    let entity = Entity {
        common: CommonProps::new(env.entity_id, env.draw_order, env.layer_id),
        geometry: EntityGeometry::Viewport {
            center,
            width,
            height,
            view_center,
            view_target,
            view_direction,
            view_height,
            twist_angle,
            lens_length,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number,
            status_flags,
            clip: None,
            layer_overrides: Vec::new(),
        },
    };
    if entity.validate().is_err() {
        ViewportMigrationOutcome::Skip
    } else {
        ViewportMigrationOutcome::Migrated(alloc::boxed::Box::new(entity))
    }
}

fn decode_unbounded_envelope(
    env: &CustomEntityEnvelope,
    obj: &BTreeMap<String, JsonVal>,
    foreign_xform: Option<[f64; 16]>,
) -> Option<Entity> {
    let tags = extract_dxf_tags(obj);
    let kind_raw = obj
        .get("kind")
        .or_else(|| obj.get("entity_type"))
        .and_then(JsonVal::as_str)?;
    let is_ray = if kind_raw.eq_ignore_ascii_case("ray") {
        true
    } else if kind_raw.eq_ignore_ascii_case("xline") {
        false
    } else {
        return None;
    };

    let mut origin = json_point3(obj.get("origin"))
        .or_else(|| json_point3(obj.get("base_point")))
        .or_else(|| tags.point3(10, 20, 30))?;
    let mut direction = json_point3(obj.get("direction")).or_else(|| tags.point3(11, 21, 31))?;

    if let Some(m) = foreign_xform {
        origin = transform_point3(m, origin)?;
        direction = transform_dir3(m, direction)?;
    }

    let geometry = if is_ray {
        EntityGeometry::Ray { origin, direction }
    } else {
        EntityGeometry::XLine { origin, direction }
    };
    let entity = Entity {
        common: CommonProps::new(env.entity_id, env.draw_order, env.layer_id),
        geometry,
    };
    entity.validate().ok()?;
    Some(entity)
}

fn transform_point3(m: [f64; 16], p: [f64; 3]) -> Option<[f64; 3]> {
    let out = [
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3],
        m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7],
        m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11],
    ];
    if out.iter().all(|v| v.is_finite()) {
        Some(out)
    } else {
        None
    }
}

fn transform_dir3(m: [f64; 16], d: [f64; 3]) -> Option<[f64; 3]> {
    let out = [
        m[0] * d[0] + m[1] * d[1] + m[2] * d[2],
        m[4] * d[0] + m[5] * d[1] + m[6] * d[2],
        m[8] * d[0] + m[9] * d[1] + m[10] * d[2],
    ];
    if !out.iter().all(|v| v.is_finite()) {
        return None;
    }
    let len = sqrt_f64(out[0] * out[0] + out[1] * out[1] + out[2] * out[2]);
    if len.is_finite() && len > DEFAULT_NORMAL_EPS {
        Some(out)
    } else {
        None
    }
}

// ============================================================================
// Dual DXF Tag Array Extraction (raw_tags + raw_dxf_tags)
// ============================================================================

struct DxfTagList {
    entries: Vec<(i32, DxfTagVal)>,
}

enum DxfTagVal {
    Str(String),
    Num(f64),
    Int(i64),
}

impl DxfTagList {
    fn first_str(&self, code: i32) -> Option<&str> {
        self.entries.iter().find_map(|(c, v)| {
            if *c == code {
                match v {
                    DxfTagVal::Str(s) => Some(s.as_str()),
                    _ => None,
                }
            } else {
                None
            }
        })
    }

    fn first_f64(&self, code: i32) -> Option<f64> {
        self.entries.iter().find_map(|(c, v)| {
            if *c == code {
                match v {
                    DxfTagVal::Num(n) if n.is_finite() => Some(*n),
                    DxfTagVal::Int(i) => Some(*i as f64),
                    DxfTagVal::Str(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
                    _ => None,
                }
            } else {
                None
            }
        })
    }

    fn first_i64(&self, code: i32) -> Option<i64> {
        self.entries.iter().find_map(|(c, v)| {
            if *c == code {
                match v {
                    DxfTagVal::Int(i) => Some(*i),
                    DxfTagVal::Num(n) if n.is_finite() => Some(*n as i64),
                    DxfTagVal::Str(s) => s.trim().parse::<i64>().ok(),
                    _ => None,
                }
            } else {
                None
            }
        })
    }

    fn point2(&self, cx: i32, cy: i32) -> Option<[f64; 2]> {
        Some([self.first_f64(cx)?, self.first_f64(cy)?])
    }

    fn point3(&self, cx: i32, cy: i32, cz: i32) -> Option<[f64; 3]> {
        let x = self.first_f64(cx)?;
        let y = self.first_f64(cy)?;
        let z = self.first_f64(cz).unwrap_or(0.0);
        Some([x, y, z])
    }
}

fn extract_dxf_tags(obj: &BTreeMap<String, JsonVal>) -> DxfTagList {
    let mut entries = Vec::new();
    // Shape 1: pre-M2.5 DXF `raw_tags`: [{"code": 140, "value": {"Real": 2.5}}, ...]
    if let Some(arr) = obj.get("raw_tags").and_then(JsonVal::as_array) {
        for item in arr {
            let Some(o) = item.as_object() else {
                continue;
            };
            let Some(code) = o.get("code").and_then(JsonVal::as_i64) else {
                continue;
            };
            let Some(val_obj) = o.get("value").and_then(JsonVal::as_object) else {
                continue;
            };
            let parsed = if let Some(s) = val_obj
                .get("Str")
                .or_else(|| val_obj.get("Hex"))
                .and_then(JsonVal::as_str)
            {
                Some(DxfTagVal::Str(s.to_string()))
            } else if let Some(n) = val_obj.get("Real").and_then(JsonVal::as_f64) {
                Some(DxfTagVal::Num(n))
            } else if let Some(i) = val_obj
                .get("Int16")
                .or_else(|| val_obj.get("Int32"))
                .or_else(|| val_obj.get("Int64"))
                .and_then(JsonVal::as_i64)
            {
                Some(DxfTagVal::Int(i))
            } else {
                val_obj
                    .get("Bool")
                    .and_then(JsonVal::as_bool)
                    .map(|b| DxfTagVal::Int(i64::from(b)))
            };
            if let Some(tv) = parsed {
                entries.push((code as i32, tv));
            }
        }
    }
    // Shape 2: M2.5 `raw_dxf_tags`: [[140, "2.5"], ...]
    if let Some(arr) = obj.get("raw_dxf_tags").and_then(JsonVal::as_array) {
        for item in arr {
            let Some(pair) = item.as_array() else {
                continue;
            };
            if pair.len() != 2 {
                continue;
            }
            let Some(code) = pair[0].as_i64() else {
                continue;
            };
            if let Some(s) = pair[1].as_str() {
                entries.push((code as i32, DxfTagVal::Str(s.to_string())));
            } else if let Some(n) = pair[1].as_f64() {
                entries.push((code as i32, DxfTagVal::Num(n)));
            }
        }
    }
    DxfTagList { entries }
}

fn json_point3(val: Option<&JsonVal>) -> Option<[f64; 3]> {
    let arr = val?.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    let x = arr[0].as_f64()?;
    let y = arr[1].as_f64()?;
    let z = arr.get(2).and_then(JsonVal::as_f64).unwrap_or(0.0);
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

fn json_point2_or_3(val: Option<&JsonVal>) -> Option<[f64; 2]> {
    let arr = val?.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    let x = arr[0].as_f64()?;
    let y = arr[1].as_f64()?;
    if x.is_finite() && y.is_finite() {
        Some([x, y])
    } else {
        None
    }
}

// ============================================================================
// Zero-Dependency DoS-Bounded Recursive-Descent JSON Parser (`no_std + alloc`)
// ============================================================================

#[derive(Debug, Clone)]
enum JsonVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(BTreeMap<String, JsonVal>),
}

impl JsonVal {
    fn as_object(&self) -> Option<&BTreeMap<String, JsonVal>> {
        match self {
            Self::Obj(m) => Some(m),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonVal]> {
        match self {
            Self::Arr(v) => Some(v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Num(n) if n.is_finite() => Some(*n as i64),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

fn parse_json(bytes: &[u8]) -> Result<JsonVal> {
    let text =
        core::str::from_utf8(bytes).map_err(|_| Error::InvalidData("draft payload not UTF-8"))?;
    let mut budget = WorkBudget::new(Limits::default().max_work_units);
    budget.pay(bytes.len() as u64)?;
    let mut parser = JsonParser {
        bytes: text.as_bytes(),
        pos: 0,
        budget,
    };
    let val = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(Error::InvalidData("trailing characters in JSON payload"));
    }
    Ok(val)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    budget: WorkBudget,
}

impl JsonParser<'_> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonVal> {
        if depth > MAX_JSON_DEPTH {
            return Err(Error::InvalidData("JSON nesting depth exceeded"));
        }
        self.budget.pay(1)?;
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonVal::Str),
            Some(b't') => self.expect_lit(b"true").map(|()| JsonVal::Bool(true)),
            Some(b'f') => self.expect_lit(b"false").map(|()| JsonVal::Bool(false)),
            Some(b'n') => self.expect_lit(b"null").map(|()| JsonVal::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number().map(JsonVal::Num),
            _ => Err(Error::InvalidData("unexpected token in JSON payload")),
        }
    }

    fn expect_lit(&mut self, lit: &[u8]) -> Result<()> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(Error::InvalidData("invalid JSON literal"))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonVal> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonVal::Obj(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(Error::InvalidData("expected JSON object key string"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(Error::InvalidData("expected ':' after JSON object key"));
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(map));
                }
                _ => return Err(Error::InvalidData("expected ',' or '}' in JSON object")),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonVal> {
        self.pos += 1; // '['
        let mut arr = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonVal::Arr(arr));
        }
        loop {
            let val = self.parse_value(depth)?;
            arr.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(arr));
                }
                _ => return Err(Error::InvalidData("expected ',' or ']' in JSON array")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or(Error::InvalidData("unterminated JSON string escape"))?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            // Surrogate pair
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(Error::InvalidData("invalid UTF-16 surrogate pair"));
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(Error::InvalidData("invalid low UTF-16 surrogate"));
                            }
                            let cp = 0x10000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            let ch = char::from_u32(cp)
                                .ok_or(Error::InvalidData("invalid unicode scalar"))?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(u32::from(code))
                                .ok_or(Error::InvalidData("invalid unicode scalar"))?;
                            out.push(ch);
                        }
                    }
                    _ => return Err(Error::InvalidData("invalid JSON escape character")),
                }
            } else if b < 0x20 {
                return Err(Error::InvalidData("unescaped control character in JSON"));
            } else {
                // Safe UTF-8 chunk copy up to next '"' or '\'
                let start = self.pos;
                while let Some(&c) = self.bytes.get(self.pos) {
                    if c == b'"' || c == b'\\' || c < 0x20 {
                        break;
                    }
                    self.pos += 1;
                }
                let s = core::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| Error::InvalidData("invalid UTF-8 in JSON string"))?;
                out.push_str(s);
            }
        }
        Err(Error::InvalidData("unterminated JSON string"))
    }

    fn parse_hex4(&mut self) -> Result<u16> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or(Error::InvalidData("truncated \\uXXXX escape"))?;
        self.pos += 4;
        let s = core::str::from_utf8(slice)
            .map_err(|_| Error::InvalidData("invalid hex in \\uXXXX"))?;
        u16::from_str_radix(s, 16).map_err(|_| Error::InvalidData("invalid hex in \\uXXXX"))
    }

    fn parse_number(&mut self) -> Result<f64> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
        }
        let s = core::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| Error::InvalidData("invalid JSON number"))?;
        let val = s
            .parse::<f64>()
            .map_err(|_| Error::InvalidData("invalid JSON f64 number"))?;
        if !val.is_finite() {
            return Err(Error::InvalidData("non-finite JSON number"));
        }
        Ok(val)
    }
}
