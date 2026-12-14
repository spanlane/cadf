//! Pre-write document validation: iterative Kahn block topological sort,
//! space ID disjointness, and global `EntityId` uniqueness.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use cadf::{
    BlockDefinition, BlockId, CoreTables, DimStyleOverrides, Document, Entity, EntityGeometry,
    ExtendedTables, MLeaderContent, SpaceId, TableCellContent, DIM_OVR_ARROW_BLOCK_1,
    DIM_OVR_ARROW_BLOCK_2,
};

use crate::error::{AdapterError, AdapterResult};

fn collect_override_block_refs(overrides: &DimStyleOverrides, out: &mut Vec<BlockId>) {
    let Some(vals) = overrides.values.as_deref() else {
        return;
    };
    if (overrides.mask & DIM_OVR_ARROW_BLOCK_1) != 0 {
        if let Some(id) = vals.arrow_block_1 {
            out.push(id);
        }
    }
    if (overrides.mask & DIM_OVR_ARROW_BLOCK_2) != 0 {
        if let Some(id) = vals.arrow_block_2 {
            out.push(id);
        }
    }
}

fn collect_entity_block_refs(
    ent: &Entity,
    extended_tables: Option<&ExtendedTables>,
    out: &mut Vec<BlockId>,
) {
    match &ent.geometry {
        EntityGeometry::BlockInsert { block_id, .. } => {
            out.push(*block_id);
        }
        EntityGeometry::Dimension {
            dim_style_id,
            assoc_block_id,
            overrides,
            ..
        } => {
            if let Some(id) = assoc_block_id {
                out.push(*id);
            }
            collect_override_block_refs(overrides, out);
            if let Some(ext) = extended_tables {
                if let Some(style) = ext.dim_style(*dim_style_id) {
                    if let Some(id) = style.arrow_block_1 {
                        out.push(id);
                    }
                    if let Some(id) = style.arrow_block_2 {
                        out.push(id);
                    }
                    if let Some(id) = style.leader_arrow_block {
                        out.push(id);
                    }
                }
            }
        }
        EntityGeometry::Leader {
            dim_style_id,
            overrides,
            ..
        } => {
            collect_override_block_refs(overrides, out);
            if let Some(ext) = extended_tables {
                if let Some(style) = ext.dim_style(*dim_style_id) {
                    if let Some(id) = style.leader_arrow_block {
                        out.push(id);
                    }
                }
            }
        }
        EntityGeometry::MLeader {
            style_id, content, ..
        } => {
            if let MLeaderContent::Block { block_id, .. } = content {
                out.push(*block_id);
            }
            if let Some(ext) = extended_tables {
                if let Some(style) = ext.mleader_style(*style_id) {
                    if let Some(id) = style.arrow_block_id {
                        out.push(id);
                    }
                    if let Some(id) = style.content_block_id {
                        out.push(id);
                    }
                }
            }
        }
        EntityGeometry::Table { cells, .. } => {
            for cell in cells {
                if let TableCellContent::Block { block_id, .. } = cell.content {
                    out.push(block_id);
                }
            }
        }
        _ => {}
    }
}

/// Performs an iterative Kahn topological sort over block dependencies (including v0.1
/// `BlockInsert` and v0.2 `Dimension`/`Leader`/`MLeader`/`Table` block references),
/// returning block IDs in **leaf-first** order (dependencies before dependents).
///
/// Uses zero recursion so deeply nested block trees cannot overflow the stack, and rejects
/// cyclic block references deterministically with [`AdapterError::CyclicBlockReference`].
pub fn toposort_blocks(
    blocks: &[BlockDefinition],
    spaces: &BTreeMap<SpaceId, Vec<Entity>>,
) -> AdapterResult<Vec<BlockId>> {
    toposort_blocks_inner(blocks, spaces, None)
}

/// Variant of [`toposort_blocks`] that also traverses block references inherited through
/// [`ExtendedTables`] (`DimStyle` arrow blocks and `MLeaderStyle` arrow/content blocks).
pub fn toposort_blocks_with_extended(
    blocks: &[BlockDefinition],
    spaces: &BTreeMap<SpaceId, Vec<Entity>>,
    extended_tables: &ExtendedTables,
) -> AdapterResult<Vec<BlockId>> {
    toposort_blocks_inner(blocks, spaces, Some(extended_tables))
}

fn toposort_blocks_inner(
    blocks: &[BlockDefinition],
    spaces: &BTreeMap<SpaceId, Vec<Entity>>,
    extended_tables: Option<&ExtendedTables>,
) -> AdapterResult<Vec<BlockId>> {
    let mut block_space: BTreeMap<BlockId, SpaceId> = BTreeMap::new();
    let mut in_degree: BTreeMap<BlockId, usize> = BTreeMap::new();
    // dependents[dep] = set of blocks that reference `dep` (so `dep` must come before them).
    let mut dependents: BTreeMap<BlockId, BTreeSet<BlockId>> = BTreeMap::new();

    for blk in blocks {
        block_space.insert(blk.id, blk.space_id);
        in_degree.entry(blk.id).or_insert(0);
        dependents.entry(blk.id).or_default();
    }

    let mut refs_buf = Vec::new();
    for (&blk_id, &sp_id) in &block_space {
        let Some(ents) = spaces.get(&sp_id) else {
            continue;
        };
        let mut deps_seen = BTreeSet::new();
        for ent in ents {
            refs_buf.clear();
            collect_entity_block_refs(ent, extended_tables, &mut refs_buf);
            for &dep in &refs_buf {
                if block_space.contains_key(&dep) && deps_seen.insert(dep) {
                    dependents.entry(dep).or_default().insert(blk_id);
                    if let Some(deg) = in_degree.get_mut(&blk_id) {
                        *deg += 1;
                    }
                }
            }
        }
    }

    // Use BTreeSet as a deterministic min-heap of zero-indegree blocks.
    let mut ready: BTreeSet<BlockId> = in_degree
        .iter()
        .filter_map(|(&id, &deg)| if deg == 0 { Some(id) } else { None })
        .collect();

    let mut ordered = Vec::with_capacity(block_space.len());
    while let Some(next_id) = ready.pop_first() {
        ordered.push(next_id);
        if let Some(children) = dependents.get(&next_id) {
            for &child in children {
                if let Some(deg) = in_degree.get_mut(&child) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert(child);
                    }
                }
            }
        }
    }

    if ordered.len() != block_space.len() {
        let cycle: Vec<BlockId> = in_degree
            .into_iter()
            .filter_map(|(id, deg)| if deg > 0 { Some(id) } else { None })
            .collect();
        return Err(AdapterError::CyclicBlockReference { cycle });
    }

    Ok(ordered)
}

/// Verifies that `BlockDefinition::space_id` and `Layout::space_id` sets are strictly disjoint.
pub fn validate_space_id_disjointness(tables: &CoreTables) -> AdapterResult<()> {
    let layout_spaces: BTreeSet<SpaceId> = tables.layouts.iter().map(|l| l.space_id).collect();
    for blk in &tables.blocks {
        if layout_spaces.contains(&blk.space_id) {
            return Err(AdapterError::SpaceIdConflict {
                space_id: blk.space_id,
            });
        }
    }
    Ok(())
}

/// Verifies that every `EntityId` across all spaces and custom entity envelopes is globally unique.
pub fn validate_global_entity_id_uniqueness(doc: &Document) -> AdapterResult<()> {
    let mut seen = BTreeSet::new();
    for entities in doc.spaces.values() {
        for ent in entities {
            let eid = ent.common.entity_id;
            if !seen.insert(eid) {
                return Err(AdapterError::DuplicateEntityId { entity_id: eid });
            }
        }
    }
    for ce in &doc.extensions.custom_entities {
        let eid = ce.entity_id;
        if !seen.insert(eid) {
            return Err(AdapterError::DuplicateEntityId { entity_id: eid });
        }
    }
    Ok(())
}

/// Runs all pre-write safety guards on `doc` and returns the leaf-first block topological order.
pub fn validate_document_for_host_write(doc: &Document) -> AdapterResult<Vec<BlockId>> {
    doc.tables.validate()?;
    doc.extended_tables.validate()?;
    validate_space_id_disjointness(&doc.tables)?;
    validate_global_entity_id_uniqueness(doc)?;
    toposort_blocks_with_extended(&doc.tables.blocks, &doc.spaces, &doc.extended_tables)
}
