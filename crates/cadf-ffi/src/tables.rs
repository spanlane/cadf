//! Metadata, `$INSUNITS` conversion, core symbol tables, spaces, and draw order FFI functions.

use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;

use cadf::{
    BlockDefinition, BlockId, DimStyle, DimStyleId, EntityId, Layer, LayerFlags, LayerId, Layout,
    Linetype, LinetypeId, MLeaderStyle, MLeaderStyleId, SpaceId, TableStyle, TableStyleId,
    TextStyle, TextStyleId, Units,
};
use cadf_adapter::units::{
    cadf_units_to_insunits as adapter_units_to_insunits, insunits_to_cadf_units,
};
use cadf_adapter::validate::toposort_blocks_with_extended;

use crate::error::{CadfStatus, FfiError};
use crate::handles::CadfDoc;
use crate::types::{
    parse_layout_kind, read_slice, validate_struct_size, CadfAabb3, CadfBlockDefInfo, CadfColor,
    CadfDimStyleInfo, CadfLayerInfo, CadfLayoutInfo, CadfLinetypeInfo, CadfMLeaderStyleInfo,
    CadfMetadata, CadfSpaceInfo, CadfStrView, CadfTableStyleInfo, CadfTextStyleInfo,
    CADF_SPACE_KIND_BLOCK,
};

// ---------------------------------------------------------------------------
// Units & $INSUNITS helpers
// ---------------------------------------------------------------------------

/// Converts a CADF `Units` tag (`0..=14`) to its DWG/DXF `$INSUNITS` code (`0..=16`).
///
/// Handles the `11..=14` (`Microns`, `Decimeters`, `Decameters`, `Hectometers`) <-> `13..=16`
/// divergence via `cadf_adapter::units`. Returns `0` (`Unitless`) for invalid tags.
#[no_mangle]
pub extern "C" fn cadf_units_to_insunits(cadf_units: u16) -> u16 {
    crate::ffi_guard_value!(0, {
        Units::from_u16(cadf_units)
            .map(adapter_units_to_insunits)
            .unwrap_or(0)
    })
}

/// Converts a DWG/DXF `$INSUNITS` code to its CADF `Units` tag (`0..=14`).
///
/// Returns `CADF_ERR_UNSUPPORTED` for unmapped codes (e.g., Angstroms `11`, Nanometers `12`, `> 16`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_insunits_to_units(
    insunits: u16,
    out_cadf_units: *mut u16,
) -> CadfStatus {
    crate::ffi_guard!({
        if out_cadf_units.is_null() {
            return Err(FfiError::null_ptr("out_cadf_units"));
        }
        let units = insunits_to_cadf_units(insunits).ok_or_else(|| {
            FfiError::new(
                CadfStatus::CadfErrUnsupported,
                format!("unmapped $INSUNITS code: {insunits}"),
            )
        })?;
        // SAFETY: `out_cadf_units` is non-null.
        unsafe {
            *out_cadf_units = units.to_u16();
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Metadata & properties
// ---------------------------------------------------------------------------

/// Reads document-level metadata into `*out_meta` (populates `struct_size`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_metadata(
    doc: *const CadfDoc,
    out_meta: *mut CadfMetadata,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_meta.is_null() {
            return Err(FfiError::null_ptr("out_meta"));
        }
        // SAFETY: `doc` is non-null.
        let m = unsafe { &(*doc).doc.metadata };
        // SAFETY: `out_meta` is non-null.
        unsafe {
            *out_meta = CadfMetadata {
                struct_size: size_of::<CadfMetadata>(),
                units: m.units.to_u16(),
                linear_precision: m.linear_precision,
                angular_precision: m.angular_precision,
                default_ltscale: m.default_ltscale,
                default_text_height: m.default_text_height,
            };
        }
        Ok(())
    })
}

/// Updates document-level metadata from `*meta` (validates `struct_size` and finiteness).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_set_metadata(
    doc: *mut CadfDoc,
    meta: *const CadfMetadata,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if meta.is_null() {
            return Err(FfiError::null_ptr("meta"));
        }
        // SAFETY: `meta` is non-null.
        let m = unsafe { *meta };
        validate_struct_size::<CadfMetadata>("CadfMetadata", m.struct_size)?;
        let units = Units::from_u16(m.units).map_err(FfiError::from)?;
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc.metadata };
        let mut next = inner.clone();
        next.units = units;
        next.linear_precision = m.linear_precision;
        next.angular_precision = m.angular_precision;
        next.default_ltscale = m.default_ltscale;
        next.default_text_height = m.default_text_height;
        next.validate().map_err(FfiError::from)?;
        *inner = next;
        Ok(())
    })
}

/// Sets the drawing units (`0..=14`) on `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_set_units(doc: *mut CadfDoc, cadf_units: u16) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        let units = Units::from_u16(cadf_units).map_err(FfiError::from)?;
        // SAFETY: `doc` is non-null.
        unsafe {
            (*doc).doc.metadata.units = units;
        }
        Ok(())
    })
}

/// Gets the drawing units (`0..=14`) from `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_units(
    doc: *const CadfDoc,
    out_units: *mut u16,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_units.is_null() {
            return Err(FfiError::null_ptr("out_units"));
        }
        // SAFETY: both pointers are non-null.
        unsafe {
            *out_units = (*doc).doc.metadata.units.to_u16();
        }
        Ok(())
    })
}

/// Returns the number of custom key-value properties in `doc.metadata.properties`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_metadata_property_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.metadata.properties.len() }
    })
}

/// Reads the `index`-th custom metadata property as borrowed `CadfStrView`s.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_metadata_property(
    doc: *const CadfDoc,
    index: usize,
    out_key: *mut CadfStrView,
    out_value: *mut CadfStrView,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_key.is_null() {
            return Err(FfiError::null_ptr("out_key"));
        }
        if out_value.is_null() {
            return Err(FfiError::null_ptr("out_value"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let (&k_id, &v_id) = inner
            .metadata
            .properties
            .iter()
            .nth(index)
            .ok_or_else(|| FfiError::invalid_arg("metadata property index out of bounds"))?;
        let key_str = inner.strings.get(k_id).unwrap_or("");
        let val_str = inner.strings.get(v_id).unwrap_or("");
        // SAFETY: `out_key` and `out_value` are non-null.
        unsafe {
            *out_key = CadfStrView::from_str(key_str);
            *out_value = CadfStrView::from_str(val_str);
        }
        Ok(())
    })
}

/// Inserts or updates a UTF-8 key-value property in `doc.metadata.properties`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_set_metadata_property(
    doc: *mut CadfDoc,
    key: CadfStrView,
    value: CadfStrView,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        // SAFETY: validated inside `as_str`.
        let key_s = unsafe { key.as_str("key")? };
        // SAFETY: validated inside `as_str`.
        let val_s = unsafe { value.as_str("value")? };
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let k_id = inner.strings.intern(key_s).map_err(FfiError::from)?;
        let v_id = inner.strings.intern(val_s).map_err(FfiError::from)?;
        inner.metadata.properties.insert(k_id, v_id);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Layers
// ---------------------------------------------------------------------------

/// Returns the number of `Layer` entries in `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_layer_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.tables.layers.len() }
    })
}

/// Reads the `index`-th `Layer` entry into `*out_info`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_layer(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfLayerInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let layer = inner
            .tables
            .layers
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("layer index out of bounds"))?;
        let name = inner.strings.get(layer.name).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfLayerInfo {
                id: layer.id.0,
                name: CadfStrView::from_str(name),
                color: CadfColor::from_cadf(layer.color),
                linetype_id: layer.linetype_id.0,
                lineweight: layer.lineweight,
                flags: layer.flags.bits(),
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `Layer` entry matched by `info->id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_layer(
    doc: *mut CadfDoc,
    info: *const CadfLayerInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        // SAFETY: validated inside `as_str`.
        let name_s = unsafe { i.name.as_str("layer.name")? };
        let color = i.color.to_cadf()?;
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_s).map_err(FfiError::from)?;
        let entry = Layer {
            id: LayerId(i.id),
            name,
            color,
            linetype_id: LinetypeId(i.linetype_id),
            lineweight: i.lineweight,
            flags: LayerFlags::from_bits(i.flags),
        };
        if let Some(existing) = inner.tables.layers.iter_mut().find(|l| l.id == entry.id) {
            *existing = entry;
        } else {
            inner.tables.layers.push(entry);
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Linetypes
// ---------------------------------------------------------------------------

/// Returns the number of `Linetype` entries in `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_linetype_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.tables.linetypes.len() }
    })
}

/// Reads the `index`-th `Linetype` entry into `*out_info`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_linetype(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfLinetypeInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let lt = inner
            .tables
            .linetypes
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("linetype index out of bounds"))?;
        let name = inner.strings.get(lt.name).unwrap_or("");
        let desc = inner.strings.get(lt.description).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfLinetypeInfo {
                id: lt.id.0,
                name: CadfStrView::from_str(name),
                description: CadfStrView::from_str(desc),
                dashes_ptr: if lt.dashes.is_empty() {
                    std::ptr::null()
                } else {
                    lt.dashes.as_ptr()
                },
                dashes_len: lt.dashes.len(),
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `Linetype` entry matched by `info->id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_linetype(
    doc: *mut CadfDoc,
    info: *const CadfLinetypeInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        // SAFETY: validated inside helpers.
        let name_s = unsafe { i.name.as_str("linetype.name")? };
        let desc_s = unsafe { i.description.as_str("linetype.description")? };
        let dashes = unsafe { read_slice(i.dashes_ptr, i.dashes_len, "linetype.dashes")?.to_vec() };
        for &d in &dashes {
            if !d.is_finite() {
                return Err(FfiError::invalid_arg("linetype dash must be finite"));
            }
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_s).map_err(FfiError::from)?;
        let description = inner.strings.intern(desc_s).map_err(FfiError::from)?;
        let entry = Linetype {
            id: LinetypeId(i.id),
            name,
            description,
            dashes,
        };
        if let Some(existing) = inner.tables.linetypes.iter_mut().find(|l| l.id == entry.id) {
            *existing = entry;
        } else {
            inner.tables.linetypes.push(entry);
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// TextStyles
// ---------------------------------------------------------------------------

/// Returns the number of `TextStyle` entries in `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_text_style_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.tables.text_styles.len() }
    })
}

/// Reads the `index`-th `TextStyle` entry into `*out_info`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_text_style(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfTextStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let ts = inner
            .tables
            .text_styles
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("text_style index out of bounds"))?;
        let name = inner.strings.get(ts.name).unwrap_or("");
        let font = inner.strings.get(ts.font).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfTextStyleInfo {
                id: ts.id.0,
                name: CadfStrView::from_str(name),
                font: CadfStrView::from_str(font),
                fixed_height: ts.fixed_height,
                width_factor: ts.width_factor,
                oblique_angle: ts.oblique_angle,
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `TextStyle` entry matched by `info->id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_text_style(
    doc: *mut CadfDoc,
    info: *const CadfTextStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        if !i.fixed_height.is_finite() || i.fixed_height < 0.0 {
            return Err(FfiError::invalid_arg(
                "text_style.fixed_height must be finite and >= 0",
            ));
        }
        if !i.width_factor.is_finite() || i.width_factor <= 0.0 {
            return Err(FfiError::invalid_arg(
                "text_style.width_factor must be finite and > 0",
            ));
        }
        if !i.oblique_angle.is_finite() {
            return Err(FfiError::invalid_arg(
                "text_style.oblique_angle must be finite",
            ));
        }
        // SAFETY: validated inside `as_str`.
        let name_s = unsafe { i.name.as_str("text_style.name")? };
        let font_s = unsafe { i.font.as_str("text_style.font")? };
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_s).map_err(FfiError::from)?;
        let font = inner.strings.intern(font_s).map_err(FfiError::from)?;
        let entry = TextStyle {
            id: TextStyleId(i.id),
            name,
            font,
            fixed_height: i.fixed_height,
            width_factor: i.width_factor,
            oblique_angle: i.oblique_angle,
        };
        if let Some(existing) = inner
            .tables
            .text_styles
            .iter_mut()
            .find(|t| t.id == entry.id)
        {
            *existing = entry;
        } else {
            inner.tables.text_styles.push(entry);
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// BlockDefinitions & topological order
// ---------------------------------------------------------------------------

/// Returns the number of `BlockDefinition` entries in `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_block_def_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.tables.blocks.len() }
    })
}

/// Reads the `index`-th `BlockDefinition` entry into `*out_info`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_block_def(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfBlockDefInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let blk = inner
            .tables
            .blocks
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("block_def index out of bounds"))?;
        let name = inner.strings.get(blk.name).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfBlockDefInfo {
                id: blk.id.0,
                name: CadfStrView::from_str(name),
                base_point: blk.base_point,
                local_aabb: CadfAabb3::from_cadf(blk.local_aabb),
                space_id: blk.space_id.0,
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `BlockDefinition` entry matched by `info->id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_block_def(
    doc: *mut CadfDoc,
    info: *const CadfBlockDefInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        if !i.base_point.iter().all(|v| v.is_finite()) {
            return Err(FfiError::invalid_arg("block_def.base_point must be finite"));
        }
        let local_aabb = i.local_aabb.to_cadf()?;
        // SAFETY: validated inside `as_str`.
        let name_s = unsafe { i.name.as_str("block_def.name")? };
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_s).map_err(FfiError::from)?;
        let entry = BlockDefinition {
            id: BlockId(i.id),
            name,
            base_point: i.base_point,
            local_aabb,
            space_id: SpaceId(i.space_id),
        };
        if let Some(existing) = inner.tables.blocks.iter_mut().find(|b| b.id == entry.id) {
            *existing = entry;
        } else {
            inner.tables.blocks.push(entry);
        }
        Ok(())
    })
}

/// Computes leaf-first topological order of `BlockDefinition` IDs via `cadf_adapter::validate::toposort_blocks`.
///
/// Rejects cyclic block references with `CADF_ERR_INVALID_ARG`.
/// If `out_block_ids` is `NULL`, writes only the count into `*out_count`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_block_topo_order(
    doc: *const CadfDoc,
    out_block_ids: *mut u32,
    capacity: usize,
    out_count: *mut usize,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_count.is_null() {
            return Err(FfiError::null_ptr("out_count"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let order = toposort_blocks_with_extended(
            &inner.tables.blocks,
            &inner.spaces,
            &inner.extended_tables,
        )
        .map_err(FfiError::from)?;
        // SAFETY: `out_count` is non-null.
        unsafe {
            *out_count = order.len();
        }
        if !out_block_ids.is_null() && capacity > 0 {
            let n = order.len().min(capacity);
            // SAFETY: caller guarantees `out_block_ids` has room for `capacity` elements.
            let dst = unsafe { std::slice::from_raw_parts_mut(out_block_ids, n) };
            for (i, bid) in order.iter().take(n).enumerate() {
                dst[i] = bid.0;
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Layouts
// ---------------------------------------------------------------------------

/// Returns the number of `Layout` entries in `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_layout_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.tables.layouts.len() }
    })
}

/// Reads the `index`-th `Layout` entry into `*out_info`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_layout(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfLayoutInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let lay = inner
            .tables
            .layouts
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("layout index out of bounds"))?;
        let name = inner.strings.get(lay.name).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfLayoutInfo {
                space_id: lay.space_id.0,
                name: CadfStrView::from_str(name),
                kind: lay.kind.to_u8(),
                extents: CadfAabb3::from_cadf(lay.extents),
                active: lay.active,
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `Layout` entry matched by `info->space_id`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_layout(
    doc: *mut CadfDoc,
    info: *const CadfLayoutInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        let kind = parse_layout_kind(i.kind)?;
        let extents = i.extents.to_cadf()?;
        // SAFETY: validated inside `as_str`.
        let name_s = unsafe { i.name.as_str("layout.name")? };
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_s).map_err(FfiError::from)?;
        let entry = Layout {
            space_id: SpaceId(i.space_id),
            name,
            kind,
            extents,
            active: i.active,
        };
        if let Some(existing) = inner
            .tables
            .layouts
            .iter_mut()
            .find(|l| l.space_id == entry.space_id)
        {
            *existing = entry;
        } else {
            inner.tables.layouts.push(entry);
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Spaces & Draw Order
// ---------------------------------------------------------------------------

fn collect_space_ids(doc: &cadf::Document) -> Vec<SpaceId> {
    let mut ids = BTreeSet::new();
    for lay in &doc.tables.layouts {
        ids.insert(lay.space_id);
    }
    for blk in &doc.tables.blocks {
        ids.insert(blk.space_id);
    }
    for &sid in doc.spaces.keys() {
        ids.insert(sid);
    }
    ids.into_iter().collect()
}

/// Returns the number of distinct drawing spaces known in `doc`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_space_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        collect_space_ids(unsafe { &(*doc).doc }).len()
    })
}

/// Reads metadata for the `index`-th space (ordered ascending by `SpaceId`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_space(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfSpaceInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let ids = collect_space_ids(inner);
        let &sid = ids
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("space index out of bounds"))?;
        let (kind, name) =
            if let Some(lay) = inner.tables.layouts.iter().find(|l| l.space_id == sid) {
                (lay.kind.to_u8(), inner.strings.get(lay.name).unwrap_or(""))
            } else if let Some(blk) = inner.tables.blocks.iter().find(|b| b.space_id == sid) {
                (
                    CADF_SPACE_KIND_BLOCK,
                    inner.strings.get(blk.name).unwrap_or(""),
                )
            } else {
                (0, "")
            };
        let entity_count = inner.spaces.get(&sid).map_or(0, Vec::len);
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfSpaceInfo {
                space_id: sid.0,
                kind,
                name: CadfStrView::from_str(name),
                entity_count,
            };
        }
        Ok(())
    })
}

/// Assigns monotonic `draw_order` values (`0, 1, 2, ...`) to entities in `space_id` according
/// to the ordered `entity_ids` slice. Entities not listed keep their relative order after listed ones.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_set_space_draw_order(
    doc: *mut CadfDoc,
    space_id: u32,
    entity_ids_ptr: *const u64,
    count: usize,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        // SAFETY: validated inside `read_slice`.
        let ordered_ids = unsafe { read_slice(entity_ids_ptr, count, "entity_ids_ptr")? };
        let mut rank: BTreeMap<EntityId, u32> = BTreeMap::new();
        for (idx, &raw_id) in ordered_ids.iter().enumerate() {
            let eid = EntityId::new(raw_id).map_err(FfiError::from)?;
            let ord = u32::try_from(idx)
                .map_err(|_| FfiError::invalid_arg("draw_order count exceeds u32"))?;
            rank.insert(eid, ord);
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let next_base = u32::try_from(ordered_ids.len())
            .map_err(|_| FfiError::invalid_arg("draw_order count exceeds u32"))?;
        if let Some(entities) = inner.spaces.get_mut(&SpaceId(space_id)) {
            let mut tail = next_base;
            for ent in entities.iter_mut() {
                if let Some(&ord) = rank.get(&ent.common.entity_id) {
                    ent.common.draw_order = ord;
                } else {
                    ent.common.draw_order = tail;
                    tail = tail.saturating_add(1);
                }
            }
        }
        for ce in &mut inner.extensions.custom_entities {
            if ce.space_id == SpaceId(space_id) {
                if let Some(&ord) = rank.get(&ce.entity_id) {
                    ce.draw_order = ord;
                }
            }
        }
        Ok(())
    })
}

/// Returns entity IDs in `space_id` sorted deterministically by `(draw_order, entity_id)`.
///
/// If `out_entity_ids` is `NULL`, writes only the total count into `*out_count`.
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned for their documented types and lengths.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_space_draw_order(
    doc: *const CadfDoc,
    space_id: u32,
    out_entity_ids: *mut u64,
    capacity: usize,
    out_count: *mut usize,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_count.is_null() {
            return Err(FfiError::null_ptr("out_count"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let mut pairs: Vec<(u32, u64)> = inner
            .spaces
            .get(&SpaceId(space_id))
            .map(|ents| {
                ents.iter()
                    .map(|e| (e.common.draw_order, e.common.entity_id.0))
                    .collect()
            })
            .unwrap_or_default();
        pairs.sort_unstable();
        // SAFETY: `out_count` is non-null.
        unsafe {
            *out_count = pairs.len();
        }
        if !out_entity_ids.is_null() && capacity > 0 {
            let n = pairs.len().min(capacity);
            // SAFETY: caller guarantees `out_entity_ids` has room for `capacity` elements.
            let dst = unsafe { std::slice::from_raw_parts_mut(out_entity_ids, n) };
            for (i, &(_, eid)) in pairs.iter().take(n).enumerate() {
                dst[i] = eid;
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// CADF v0.2 Extended Style Tables (DimStyle, MLeaderStyle, TableStyle)
// ---------------------------------------------------------------------------

/// Returns the number of `DimStyle` entries in `doc.extended_tables`.
///
/// # Safety
/// `doc` must be a valid `CadfDoc` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_dim_style_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.extended_tables.dim_styles.len() }
    })
}

/// Reads the `DimStyle` entry at `index` into `*out_info` (populates `struct_size`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_dim_style(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfDimStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let s = inner
            .extended_tables
            .dim_styles
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("dim_style index out of bounds"))?;
        let name = inner.strings.get(s.name).unwrap_or("");
        let post_fix = inner.strings.get(s.post_fix).unwrap_or("");
        let alt_post_fix = inner.strings.get(s.alt_post_fix).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfDimStyleInfo {
                struct_size: size_of::<CadfDimStyleInfo>(),
                id: s.id.0,
                name: CadfStrView::from_str(name),
                text_style_id: s.text_style_id.0,
                has_dim_linetype_id: s.dim_linetype_id.is_some(),
                dim_linetype_id: s.dim_linetype_id.map_or(0, |id| id.0),
                has_ext1_linetype_id: s.ext1_linetype_id.is_some(),
                ext1_linetype_id: s.ext1_linetype_id.map_or(0, |id| id.0),
                has_ext2_linetype_id: s.ext2_linetype_id.is_some(),
                ext2_linetype_id: s.ext2_linetype_id.map_or(0, |id| id.0),
                has_arrow_block_1: s.arrow_block_1.is_some(),
                arrow_block_1: s.arrow_block_1.map_or(0, |id| id.0),
                has_arrow_block_2: s.arrow_block_2.is_some(),
                arrow_block_2: s.arrow_block_2.map_or(0, |id| id.0),
                has_leader_arrow_block: s.leader_arrow_block.is_some(),
                leader_arrow_block: s.leader_arrow_block.map_or(0, |id| id.0),
                text_height: s.text_height,
                arrow_size: s.arrow_size,
                ext_line_offset: s.ext_line_offset,
                ext_line_extend: s.ext_line_extend,
                text_gap: s.text_gap,
                scale_factor: s.scale_factor,
                linear_scale: s.linear_scale,
                tick_size: s.tick_size,
                center_mark_size: s.center_mark_size,
                dim_line_increment: s.dim_line_increment,
                rounding: s.rounding,
                dim_line_color: CadfColor::from_cadf(s.dim_line_color),
                ext_line_color: CadfColor::from_cadf(s.ext_line_color),
                text_color: CadfColor::from_cadf(s.text_color),
                dim_line_weight: s.dim_line_weight,
                ext_line_weight: s.ext_line_weight,
                linear_precision: s.linear_precision,
                angular_precision: s.angular_precision,
                linear_unit_format: s.linear_unit_format,
                angular_unit_format: s.angular_unit_format,
                zero_suppression: s.zero_suppression,
                angular_zero_suppression: s.angular_zero_suppression,
                decimal_separator: s.decimal_separator,
                text_vertical_pos: s.text_vertical_pos,
                text_horizontal_pos: s.text_horizontal_pos,
                text_alignment_flags: s.text_alignment_flags,
                suppress_flags: s.suppress_flags,
                post_fix: CadfStrView::from_str(post_fix),
                alt_units_enabled: s.alt_units_enabled,
                alt_scale: s.alt_scale,
                alt_precision: s.alt_precision,
                alt_post_fix: CadfStrView::from_str(alt_post_fix),
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `DimStyle` entry in `doc.extended_tables` by `info->id`
/// (validates `struct_size` and all numeric invariants).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_dim_style(
    doc: *mut CadfDoc,
    info: *const CadfDimStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        validate_struct_size::<CadfDimStyleInfo>("CadfDimStyleInfo", i.struct_size)?;
        // SAFETY: caller guarantees valid UTF-8 views.
        let name_str = unsafe { i.name.as_str("dim_style.name")? };
        let post_str = unsafe { i.post_fix.as_str("dim_style.post_fix")? };
        let alt_post_str = unsafe { i.alt_post_fix.as_str("dim_style.alt_post_fix")? };
        let dim_line_color = i.dim_line_color.to_cadf()?;
        let ext_line_color = i.ext_line_color.to_cadf()?;
        let text_color = i.text_color.to_cadf()?;

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_str).map_err(FfiError::from)?;
        let post_fix = inner.strings.intern(post_str).map_err(FfiError::from)?;
        let alt_post_fix = inner.strings.intern(alt_post_str).map_err(FfiError::from)?;

        let style = DimStyle {
            id: DimStyleId(i.id),
            name,
            text_style_id: TextStyleId(i.text_style_id),
            dim_linetype_id: i
                .has_dim_linetype_id
                .then_some(LinetypeId(i.dim_linetype_id)),
            ext1_linetype_id: i
                .has_ext1_linetype_id
                .then_some(LinetypeId(i.ext1_linetype_id)),
            ext2_linetype_id: i
                .has_ext2_linetype_id
                .then_some(LinetypeId(i.ext2_linetype_id)),
            arrow_block_1: i.has_arrow_block_1.then_some(BlockId(i.arrow_block_1)),
            arrow_block_2: i.has_arrow_block_2.then_some(BlockId(i.arrow_block_2)),
            leader_arrow_block: i
                .has_leader_arrow_block
                .then_some(BlockId(i.leader_arrow_block)),
            text_height: i.text_height,
            arrow_size: i.arrow_size,
            ext_line_offset: i.ext_line_offset,
            ext_line_extend: i.ext_line_extend,
            text_gap: i.text_gap,
            scale_factor: i.scale_factor,
            linear_scale: i.linear_scale,
            tick_size: i.tick_size,
            center_mark_size: i.center_mark_size,
            dim_line_increment: i.dim_line_increment,
            rounding: i.rounding,
            dim_line_color,
            ext_line_color,
            text_color,
            dim_line_weight: i.dim_line_weight,
            ext_line_weight: i.ext_line_weight,
            linear_precision: i.linear_precision,
            angular_precision: i.angular_precision,
            linear_unit_format: i.linear_unit_format,
            angular_unit_format: i.angular_unit_format,
            zero_suppression: i.zero_suppression,
            angular_zero_suppression: i.angular_zero_suppression,
            decimal_separator: i.decimal_separator,
            text_vertical_pos: i.text_vertical_pos,
            text_horizontal_pos: i.text_horizontal_pos,
            text_alignment_flags: i.text_alignment_flags,
            suppress_flags: i.suppress_flags,
            post_fix,
            alt_units_enabled: i.alt_units_enabled,
            alt_scale: i.alt_scale,
            alt_precision: i.alt_precision,
            alt_post_fix,
        };
        style.validate().map_err(FfiError::from)?;
        if let Some(existing) = inner
            .extended_tables
            .dim_styles
            .iter_mut()
            .find(|s| s.id == style.id)
        {
            *existing = style;
        } else {
            inner.extended_tables.dim_styles.push(style);
        }
        Ok(())
    })
}

/// Returns the number of `MLeaderStyle` entries in `doc.extended_tables`.
///
/// # Safety
/// `doc` must be a valid `CadfDoc` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_mleader_style_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.extended_tables.mleader_styles.len() }
    })
}

/// Reads the `MLeaderStyle` entry at `index` into `*out_info` (populates `struct_size`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_mleader_style(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfMLeaderStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let s = inner
            .extended_tables
            .mleader_styles
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("mleader_style index out of bounds"))?;
        let name = inner.strings.get(s.name).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfMLeaderStyleInfo {
                struct_size: size_of::<CadfMLeaderStyleInfo>(),
                id: s.id.0,
                name: CadfStrView::from_str(name),
                text_style_id: s.text_style_id.0,
                has_arrow_block_id: s.arrow_block_id.is_some(),
                arrow_block_id: s.arrow_block_id.map_or(0, |id| id.0),
                has_content_block_id: s.content_block_id.is_some(),
                content_block_id: s.content_block_id.map_or(0, |id| id.0),
                has_leader_linetype_id: s.leader_linetype_id.is_some(),
                leader_linetype_id: s.leader_linetype_id.map_or(0, |id| id.0),
                leader_color: CadfColor::from_cadf(s.leader_color),
                text_color: CadfColor::from_cadf(s.text_color),
                leader_lineweight: s.leader_lineweight,
                leader_type: s.leader_type,
                content_type: s.content_type,
                arrow_size: s.arrow_size,
                text_height: s.text_height,
                dogleg_length: s.dogleg_length,
                landing_gap: s.landing_gap,
                enable_landing: s.enable_landing,
                enable_dogleg: s.enable_dogleg,
                scale: s.scale,
            };
        }
        Ok(())
    })
}

/// Inserts or updates an `MLeaderStyle` entry in `doc.extended_tables` by `info->id`
/// (validates `struct_size` and all numeric invariants).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_mleader_style(
    doc: *mut CadfDoc,
    info: *const CadfMLeaderStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        validate_struct_size::<CadfMLeaderStyleInfo>("CadfMLeaderStyleInfo", i.struct_size)?;
        // SAFETY: caller guarantees valid UTF-8 view.
        let name_str = unsafe { i.name.as_str("mleader_style.name")? };
        let leader_color = i.leader_color.to_cadf()?;
        let text_color = i.text_color.to_cadf()?;

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_str).map_err(FfiError::from)?;
        let style = MLeaderStyle {
            id: MLeaderStyleId(i.id),
            name,
            text_style_id: TextStyleId(i.text_style_id),
            arrow_block_id: i.has_arrow_block_id.then_some(BlockId(i.arrow_block_id)),
            content_block_id: i
                .has_content_block_id
                .then_some(BlockId(i.content_block_id)),
            leader_linetype_id: i
                .has_leader_linetype_id
                .then_some(LinetypeId(i.leader_linetype_id)),
            leader_color,
            text_color,
            leader_lineweight: i.leader_lineweight,
            leader_type: i.leader_type,
            content_type: i.content_type,
            arrow_size: i.arrow_size,
            text_height: i.text_height,
            dogleg_length: i.dogleg_length,
            landing_gap: i.landing_gap,
            enable_landing: i.enable_landing,
            enable_dogleg: i.enable_dogleg,
            scale: i.scale,
        };
        style.validate().map_err(FfiError::from)?;
        if let Some(existing) = inner
            .extended_tables
            .mleader_styles
            .iter_mut()
            .find(|s| s.id == style.id)
        {
            *existing = style;
        } else {
            inner.extended_tables.mleader_styles.push(style);
        }
        Ok(())
    })
}

/// Returns the number of `TableStyle` entries in `doc.extended_tables`.
///
/// # Safety
/// `doc` must be a valid `CadfDoc` pointer or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_table_style_count(doc: *const CadfDoc) -> usize {
    crate::ffi_guard_value!(0, {
        if doc.is_null() {
            return 0;
        }
        // SAFETY: `doc` is non-null.
        unsafe { (*doc).doc.extended_tables.table_styles.len() }
    })
}

/// Reads the `TableStyle` entry at `index` into `*out_info` (populates `struct_size`).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_get_table_style(
    doc: *const CadfDoc,
    index: usize,
    out_info: *mut CadfTableStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if out_info.is_null() {
            return Err(FfiError::null_ptr("out_info"));
        }
        // SAFETY: `doc` is non-null.
        let inner = unsafe { &(*doc).doc };
        let s = inner
            .extended_tables
            .table_styles
            .get(index)
            .ok_or_else(|| FfiError::invalid_arg("table_style index out of bounds"))?;
        let name = inner.strings.get(s.name).unwrap_or("");
        // SAFETY: `out_info` is non-null.
        unsafe {
            *out_info = CadfTableStyleInfo {
                struct_size: size_of::<CadfTableStyleInfo>(),
                id: s.id.0,
                name: CadfStrView::from_str(name),
                text_style_id: s.text_style_id.0,
                flow_direction: s.flow_direction,
                horizontal_cell_margin: s.horizontal_cell_margin,
                vertical_cell_margin: s.vertical_cell_margin,
                title_suppressed: s.title_suppressed,
                header_suppressed: s.header_suppressed,
                title_text_height: s.title_text_height,
                header_text_height: s.header_text_height,
                data_text_height: s.data_text_height,
                grid_color: CadfColor::from_cadf(s.grid_color),
                text_color: CadfColor::from_cadf(s.text_color),
                has_fill_color: s.fill_color.is_some(),
                fill_color: s
                    .fill_color
                    .map(CadfColor::from_cadf)
                    .unwrap_or(CadfColor::from_cadf(cadf::Color::ByLayer)),
            };
        }
        Ok(())
    })
}

/// Inserts or updates a `TableStyle` entry in `doc.extended_tables` by `info->id`
/// (validates `struct_size` and all numeric invariants).
///
/// # Safety
/// All non-NULL pointer arguments must be valid and properly aligned.
#[no_mangle]
pub unsafe extern "C" fn cadf_doc_upsert_table_style(
    doc: *mut CadfDoc,
    info: *const CadfTableStyleInfo,
) -> CadfStatus {
    crate::ffi_guard!({
        if doc.is_null() {
            return Err(FfiError::null_ptr("doc"));
        }
        if info.is_null() {
            return Err(FfiError::null_ptr("info"));
        }
        // SAFETY: `info` is non-null.
        let i = unsafe { *info };
        validate_struct_size::<CadfTableStyleInfo>("CadfTableStyleInfo", i.struct_size)?;
        // SAFETY: caller guarantees valid UTF-8 view.
        let name_str = unsafe { i.name.as_str("table_style.name")? };
        let grid_color = i.grid_color.to_cadf()?;
        let text_color = i.text_color.to_cadf()?;
        let fill_color = if i.has_fill_color {
            Some(i.fill_color.to_cadf()?)
        } else {
            None
        };

        // SAFETY: `doc` is non-null.
        let inner = unsafe { &mut (*doc).doc };
        let name = inner.strings.intern(name_str).map_err(FfiError::from)?;
        let style = TableStyle {
            id: TableStyleId(i.id),
            name,
            text_style_id: TextStyleId(i.text_style_id),
            flow_direction: i.flow_direction,
            horizontal_cell_margin: i.horizontal_cell_margin,
            vertical_cell_margin: i.vertical_cell_margin,
            title_suppressed: i.title_suppressed,
            header_suppressed: i.header_suppressed,
            title_text_height: i.title_text_height,
            header_text_height: i.header_text_height,
            data_text_height: i.data_text_height,
            grid_color,
            text_color,
            fill_color,
        };
        style.validate().map_err(FfiError::from)?;
        if let Some(existing) = inner
            .extended_tables
            .table_styles
            .iter_mut()
            .find(|s| s.id == style.id)
        {
            *existing = style;
        } else {
            inner.extended_tables.table_styles.push(style);
        }
        Ok(())
    })
}
