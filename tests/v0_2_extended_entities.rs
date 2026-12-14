//! Comprehensive CADF v0.2 Phase 2 extended CAD entities failure-mode & conformance test suite.

use std::collections::BTreeMap;

use cadf::{
    diff_documents_semantic, encode_proxy_geometry, upgrade_draft_extensions_to_v02,
    verify_container, Aabb3, AssociativeAnchor, AssociativeBinding, BlockDefinition, BlockId,
    ChunkKind, CodecId, Color, CommonProps, ContainerReader, CustomEntityEnvelope, DimStyle,
    DimStyleId, DimStyleOverrides, DimensionKind, Document, Entity, EntityGeometry, EntityId,
    EntityKind, Error, ExtensionDecl, ExtensionRecord, FormatVersion, IdGenerator, IndexedReader,
    IssueSeverity, Layer, LayerFlags, LayerId, Layout, LayoutKind, Limits, Linetype, LinetypeId,
    MLeaderCluster, MLeaderContent, MLeaderLine, MLeaderStyle, MLeaderStyleId, OnDeletePolicy,
    OnTargetModifyPolicy, PartitionConfig, ReconcileOptions, RefKind, SemanticDiffOptions,
    SliceSource, SnapshotWriteOptions, SpaceId, SpatialBounds, SubElementRef, SuperblockSlot,
    TableCell, TableCellContent, TableCellMerge, TableStyle, TableStyleId, TextStyle, TextStyleId,
    TransformPolicy, TypedRef, ViewportClip, ViewportLayerOverride, WorkBudget,
    CHUNK_ID_EXTENDED_TABLES, CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED,
    CUSTOM_ENTITY_FLAG_INVALIDATED, CUSTOM_ENTITY_FLAG_UNBOUNDED, DIM_OVR_ARROW_SIZE,
    DIM_OVR_POST_FIX, DIM_OVR_TEXT_HEIGHT, ENTITY_FLAG_STALE_ASSOCIATIVITY, ENTITY_TILE_VERSION_V1,
    ENTITY_TILE_VERSION_V2, EXT_DRAFT_DIMENSION, EXT_DRAFT_UNBOUNDED, EXT_DRAFT_VIEWPORT,
    IDENTITY_TRANSFORM, MAX_TABLE_CELLS, SUPERBLOCK_SLOT_LEN, TILE_FLAG_HAS_UNBOUNDED,
    VIEWPORT_FLAG_ON,
};

fn base_doc() -> Document {
    let mut doc = Document::new();
    let lt_name = doc.strings.intern("CONTINUOUS").unwrap();
    let lt_desc = doc.strings.intern("Solid").unwrap();
    let l0_name = doc.strings.intern("0").unwrap();
    let ts_name = doc.strings.intern("Standard").unwrap();
    let ts_font = doc.strings.intern("txt.shx").unwrap();
    let model_name = doc.strings.intern("Model").unwrap();
    let paper_name = doc.strings.intern("Layout1").unwrap();

    doc.tables.linetypes.push(Linetype {
        id: LinetypeId(0),
        name: lt_name,
        description: lt_desc,
        dashes: Vec::new(),
    });
    doc.tables.layers.push(Layer {
        id: LayerId(0),
        name: l0_name,
        color: Color::Index(7),
        linetype_id: LinetypeId(0),
        lineweight: 25,
        flags: LayerFlags::PLOTTABLE,
    });
    doc.tables.text_styles.push(TextStyle {
        id: TextStyleId(0),
        name: ts_name,
        font: ts_font,
        fixed_height: 0.0,
        width_factor: 1.0,
        oblique_angle: 0.0,
    });
    doc.tables.layouts.push(Layout {
        space_id: SpaceId(0),
        name: model_name,
        kind: LayoutKind::ModelSpace,
        extents: Aabb3::new([0.0, 0.0, 0.0], [100.0, 100.0, 0.0]).unwrap(),
        active: true,
    });
    doc.tables.layouts.push(Layout {
        space_id: SpaceId(1),
        name: paper_name,
        kind: LayoutKind::PaperSpace,
        extents: Aabb3::new([0.0, 0.0, 0.0], [297.0, 210.0, 0.0]).unwrap(),
        active: false,
    });
    doc
}

fn add_standard_v02_styles(doc: &mut Document) -> (DimStyleId, MLeaderStyleId, TableStyleId) {
    let empty = doc.strings.intern("").unwrap();
    let ds_name = doc.strings.intern("ISO-25").unwrap();
    let ds_post = doc.strings.intern("<> mm").unwrap();
    let mut ds = DimStyle::default_with_id(DimStyleId(0), ds_name, TextStyleId(0), empty);
    ds.post_fix = ds_post;
    doc.extended_tables.dim_styles.push(ds);

    let ms_name = doc.strings.intern("StandardML").unwrap();
    doc.extended_tables.mleader_styles.push(MLeaderStyle {
        id: MLeaderStyleId(0),
        name: ms_name,
        text_style_id: TextStyleId(0),
        arrow_block_id: None,
        content_block_id: None,
        leader_linetype_id: None,
        leader_color: Color::ByLayer,
        text_color: Color::ByLayer,
        leader_lineweight: -1,
        leader_type: 1,
        content_type: 2,
        arrow_size: 2.5,
        text_height: 2.5,
        dogleg_length: 8.0,
        landing_gap: 1.0,
        enable_landing: true,
        enable_dogleg: true,
        scale: 1.0,
    });

    let ts_name = doc.strings.intern("StandardTbl").unwrap();
    doc.extended_tables.table_styles.push(TableStyle {
        id: TableStyleId(0),
        name: ts_name,
        text_style_id: TextStyleId(0),
        flow_direction: 0,
        horizontal_cell_margin: 1.5,
        vertical_cell_margin: 1.0,
        title_suppressed: false,
        header_suppressed: false,
        title_text_height: 4.5,
        header_text_height: 3.5,
        data_text_height: 2.5,
        grid_color: Color::Index(8),
        text_color: Color::Index(7),
        fill_color: Some(Color::TrueColor {
            r: 240,
            g: 240,
            b: 240,
        }),
    });

    (DimStyleId(0), MLeaderStyleId(0), TableStyleId(0))
}

#[test]
fn adaptive_format_version_v01_vs_v02_and_tamper_rejection() {
    let mut doc = base_doc();
    let mut ids = IdGenerator::new(100);
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [10.0, 0.0, 0.0],
        },
    });

    // Core-only document emits FormatVersion(0, 1) with zero CXTB chunk.
    let (v01_bytes, _) = doc
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let reader_v01 =
        ContainerReader::open(SliceSource::new(&v01_bytes), Limits::default(), &[]).unwrap();
    assert_eq!(reader_v01.superblock().version, FormatVersion::V0_1);
    assert!(reader_v01.chunk_entry(CHUNK_ID_EXTENDED_TABLES).is_none());
    let rep_v01 = verify_container(&SliceSource::new(&v01_bytes), Limits::default());
    assert!(rep_v01.ok, "{}", rep_v01.format_text());

    // Explicit min_format_version = V0_2 upgrades core-only container to 0.2.
    let (forced_v02_bytes, _) = doc
        .encode_to_vec(
            CodecId::Raw,
            &SnapshotWriteOptions {
                generation: 1,
                max_disposable_bytes: None,
                min_format_version: Some(FormatVersion::V0_2),
            },
        )
        .unwrap();
    let reader_forced =
        ContainerReader::open(SliceSource::new(&forced_v02_bytes), Limits::default(), &[]).unwrap();
    assert_eq!(reader_forced.superblock().version, FormatVersion::V0_2);

    // Unsupported future minor version (0.3) fails closed in O(1) with UnsupportedVersion.
    let future_sb = SuperblockSlot::with_version(
        FormatVersion::new(0, 3),
        1,
        8192,
        64,
        0,
        cadf::SuperblockFlags::COMPACT_CANONICAL,
        0,
    );
    let sb_bytes = future_sb.to_bytes();
    let err = SuperblockSlot::from_bytes(&sb_bytes).unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion(v) if v == FormatVersion::new(0, 3)));

    // Adding an extended style upgrades container to FormatVersion(0, 2) with CXTB chunk.
    let (_ds, _ms, _ts) = add_standard_v02_styles(&mut doc);
    let (mut v02_bytes, _) = doc
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let reader_v02 =
        ContainerReader::open(SliceSource::new(&v02_bytes), Limits::default(), &[]).unwrap();
    assert_eq!(reader_v02.superblock().version, FormatVersion::V0_2);
    assert_eq!(
        reader_v02
            .chunk_entry(CHUNK_ID_EXTENDED_TABLES)
            .unwrap()
            .kind,
        ChunkKind::ExtendedTables
    );
    let rep_v02 = verify_container(&SliceSource::new(&v02_bytes), Limits::default());
    assert!(rep_v02.ok, "{}", rep_v02.format_text());

    // Tampering a 0.1 superblock onto a CXTB container fails verify_container!
    let sb = reader_v02.superblock();
    let tampered_sb = SuperblockSlot::with_version(
        FormatVersion::V0_1,
        sb.generation,
        sb.toc_offset,
        sb.toc_len,
        sb.toc_checksum,
        sb.flags,
        sb.prev_toc_offset,
    );
    v02_bytes[0..SUPERBLOCK_SLOT_LEN].copy_from_slice(&tampered_sb.to_bytes());
    let tampered_rep = verify_container(&SliceSource::new(&v02_bytes), Limits::default());
    assert!(!tampered_rep.ok);
    assert!(tampered_rep
        .issues
        .iter()
        .any(|i| i.code == "v01_version_envelope_violation"));
}

#[test]
fn all_7_entities_8_dim_kinds_3_tables_overrides_and_dos_caps() {
    let mut doc = base_doc();
    let (ds_id, ms_id, ts_id) = add_standard_v02_styles(&mut doc);
    let mut ids = IdGenerator::new(200);

    // Block for MLeader/Table/Dimension assoc_block_id
    let blk_name = doc.strings.intern("ArrowBlk").unwrap();
    doc.tables.blocks.push(BlockDefinition {
        id: BlockId(0),
        name: blk_name,
        base_point: [0.0, 0.0, 0.0],
        local_aabb: Aabb3::new([0.0, 0.0, 0.0], [1.0, 1.0, 0.0]).unwrap(),
        space_id: SpaceId(10),
    });
    doc.spaces.entry(SpaceId(10)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [1.0, 1.0, 0.0],
        },
    });

    // All 8 DimensionKind variants + populated DimStyleOverrides (including bit 26 post_fix)
    let ovr_post = doc.strings.intern("<> in").unwrap();
    let mut populated_ovr = DimStyleOverrides::empty();
    populated_ovr.set_bit_mut(DIM_OVR_TEXT_HEIGHT).text_height = 3.5;
    populated_ovr.set_bit_mut(DIM_OVR_ARROW_SIZE).arrow_size = 4.0;
    populated_ovr.set_bit_mut(DIM_OVR_POST_FIX).post_fix = ovr_post;

    let dim_kinds = [
        DimensionKind::Linear {
            def_point_1: [0.0, 0.0, 0.0],
            def_point_2: [10.0, 0.0, 0.0],
            dim_line_point: [5.0, 5.0, 0.0],
            rotation: 0.0,
            oblique_angle: 0.0,
        },
        DimensionKind::Aligned {
            def_point_1: [0.0, 0.0, 0.0],
            def_point_2: [10.0, 10.0, 0.0],
            dim_line_point: [2.0, 8.0, 0.0],
            oblique_angle: 0.0,
        },
        DimensionKind::Angular {
            line1_start: [0.0, 0.0, 0.0],
            line1_end: [10.0, 0.0, 0.0],
            line2_start: [0.0, 0.0, 0.0],
            line2_end: [0.0, 10.0, 0.0],
            arc_point: [5.0, 5.0, 0.0],
        },
        DimensionKind::Angular3P {
            vertex: [0.0, 0.0, 0.0],
            point_1: [10.0, 0.0, 0.0],
            point_2: [0.0, 10.0, 0.0],
            arc_point: [4.0, 4.0, 0.0],
        },
        DimensionKind::Diameter {
            chord_point_1: [-5.0, 0.0, 0.0],
            chord_point_2: [5.0, 0.0, 0.0],
            leader_length: 2.0,
        },
        DimensionKind::Radius {
            center: [0.0, 0.0, 0.0],
            chord_point: [5.0, 0.0, 0.0],
            leader_length: 1.5,
        },
        DimensionKind::Ordinate {
            feature_point: [12.0, 3.0, 0.0],
            leader_end: [12.0, 15.0, 0.0],
            is_x_datum: true,
            origin: [0.0, 0.0, 0.0],
        },
        DimensionKind::ArcLength {
            center: [0.0, 0.0, 0.0],
            point_1: [5.0, 0.0, 0.0],
            point_2: [0.0, 5.0, 0.0],
            arc_point: [4.0, 4.0, 0.0],
            is_partial: false,
        },
    ];

    let mut order = 1u32;
    for (i, kind) in dim_kinds.into_iter().enumerate() {
        let ovr = if i == 0 {
            populated_ovr.clone()
        } else {
            DimStyleOverrides::empty()
        };
        doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
            common: CommonProps::new(ids.next_id(), order, LayerId(0)),
            geometry: EntityGeometry::Dimension {
                dim_style_id: ds_id,
                overrides: ovr,
                kind,
                text_midpoint: Some([5.0, 6.0, 0.0]),
                text_override: None,
                text_rotation: 0.0,
                attachment_point: 5,
                actual_measurement: Some(10.0),
                assoc_block_id: if i == 0 { Some(BlockId(0)) } else { None },
                associative: None,
                extrusion: None,
            },
        });
        order += 1;
    }

    // Ray & XLine
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), order, LayerId(0)),
        geometry: EntityGeometry::Ray {
            origin: [1.0, 2.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        },
    });
    order += 1;
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), order, LayerId(0)),
        geometry: EntityGeometry::XLine {
            origin: [0.0, 5.0, 0.0],
            direction: [0.0, 1.0, 0.0],
        },
    });
    order += 1;

    // Annotation MText + Leader referencing it
    let ann_text = doc.strings.intern("NOTE A").unwrap();
    let ann_id = ids.next_id();
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ann_id, order, LayerId(0)),
        geometry: EntityGeometry::MText {
            position: [25.0, 25.0, 0.0],
            width: 20.0,
            height: 2.5,
            rotation: 0.0,
            text: ann_text,
            style_id: TextStyleId(0),
            attachment: 1,
            extrusion: None,
        },
    });
    order += 1;
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), order, LayerId(0)),
        geometry: EntityGeometry::Leader {
            vertices: vec![[10.0, 10.0, 0.0], [20.0, 25.0, 0.0], [24.0, 25.0, 0.0]],
            dim_style_id: ds_id,
            overrides: DimStyleOverrides::empty(),
            annotation_ref: Some(ann_id),
            annotation_type: 0,
            arrowhead_enabled: true,
            hookline_enabled: true,
            hookline_positive_x: true,
            spline_path: false,
            horizontal_dir: [1.0, 0.0, 0.0],
            text_height: 2.5,
            text_width: 20.0,
            associative: None,
            extrusion: None,
        },
    });
    order += 1;

    // MLeader (None, MText, Block)
    let ml_tag = doc.strings.intern("TAG").unwrap();
    let ml_val = doc.strings.intern("V1").unwrap();
    for content in [
        MLeaderContent::None,
        MLeaderContent::MText {
            position: [35.0, 35.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            text: ann_text,
            text_style_id: TextStyleId(0),
            text_height: 2.5,
            width: 15.0,
            rotation: 0.0,
            attachment: 1,
            color: Color::ByLayer,
        },
        MLeaderContent::Block {
            block_id: BlockId(0),
            position: [45.0, 45.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            rotation: 0.0,
            color: Color::ByLayer,
            attributes: vec![(ml_tag, ml_val)],
        },
    ] {
        doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
            common: CommonProps::new(ids.next_id(), order, LayerId(0)),
            geometry: EntityGeometry::MLeader {
                style_id: ms_id,
                leader_clusters: vec![MLeaderCluster {
                    landing_point: [30.0, 35.0, 0.0],
                    dogleg_vector: [1.0, 0.0, 0.0],
                    dogleg_length: 4.0,
                    lines: vec![MLeaderLine {
                        vertices: vec![[20.0, 20.0, 0.0], [30.0, 35.0, 0.0]],
                    }],
                }],
                content,
                scale: 1.0,
                leader_type: 1,
                enable_landing: true,
                enable_dogleg: true,
                associative: None,
                extrusion: None,
            },
        });
        order += 1;
    }

    // Table with Empty, Text, Block cells + merge
    let cell_text = doc.strings.intern("QTY").unwrap();
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), order, LayerId(0)),
        geometry: EntityGeometry::Table {
            style_id: ts_id,
            position: [60.0, 60.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            rows: 2,
            cols: 2,
            row_heights: vec![8.0, 6.0],
            col_widths: vec![20.0, 15.0],
            flow_direction: 0,
            cells: vec![
                TableCell {
                    row: 0,
                    col: 0,
                    content: TableCellContent::Text(cell_text),
                    text_style_id: Some(TextStyleId(0)),
                    text_height: Some(3.0),
                    text_color: Some(Color::Index(7)),
                    background_color: None,
                    alignment: 5,
                    rotation: 0.0,
                    margins: Some([1.0, 1.0]),
                    border_mask: 0x0F,
                    border_color: None,
                    border_lineweight: None,
                },
                TableCell {
                    row: 1,
                    col: 0,
                    content: TableCellContent::Empty,
                    text_style_id: None,
                    text_height: None,
                    text_color: None,
                    background_color: None,
                    alignment: 5,
                    rotation: 0.0,
                    margins: None,
                    border_mask: 0x0F,
                    border_color: None,
                    border_lineweight: None,
                },
                TableCell {
                    row: 1,
                    col: 1,
                    content: TableCellContent::Block {
                        block_id: BlockId(0),
                        scale: 1.0,
                        rotation: 0.0,
                        auto_fit: true,
                    },
                    text_style_id: None,
                    text_height: None,
                    text_color: None,
                    background_color: None,
                    alignment: 5,
                    rotation: 0.0,
                    margins: None,
                    border_mask: 0x0F,
                    border_color: None,
                    border_lineweight: None,
                },
            ],
            merges: vec![TableCellMerge {
                top_row: 0,
                bottom_row: 0,
                left_col: 0,
                right_col: 1,
            }],
            extrusion: None,
        },
    });

    // PaperSpace Viewports (EntityRef clip + InlineLoop clip + ViewportLayerOverride)
    let clip_id = ids.next_id();
    doc.spaces.entry(SpaceId(1)).or_default().push(Entity {
        common: CommonProps::new(clip_id, 1, LayerId(0)),
        geometry: EntityGeometry::LwPolyline {
            vertices: vec![[10.0, 10.0], [100.0, 10.0], [100.0, 80.0], [10.0, 80.0]],
            bulges: Vec::new(),
            widths: Vec::new(),
            closed: true,
            elevation: 0.0,
            extrusion: None,
        },
    });
    doc.spaces.entry(SpaceId(1)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 2, LayerId(0)),
        geometry: EntityGeometry::Viewport {
            center: [55.0, 45.0, 0.0],
            width: 90.0,
            height: 70.0,
            view_center: [0.0, 0.0],
            view_target: [50.0, 50.0, 0.0],
            view_direction: [0.0, 0.0, 1.0],
            view_height: 100.0,
            twist_angle: 0.0,
            lens_length: 50.0,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number: 2,
            status_flags: VIEWPORT_FLAG_ON,
            clip: Some(ViewportClip::EntityRef(clip_id)),
            layer_overrides: vec![ViewportLayerOverride {
                layer_id: LayerId(0),
                frozen: false,
                color: Some(Color::Index(1)),
                linetype_id: Some(LinetypeId(0)),
                lineweight: Some(35),
                transparency: Some(128),
            }],
        },
    });
    doc.spaces.entry(SpaceId(1)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 3, LayerId(0)),
        geometry: EntityGeometry::Viewport {
            center: [200.0, 100.0, 0.0],
            width: 80.0,
            height: 60.0,
            view_center: [0.0, 0.0],
            view_target: [0.0, 0.0, 0.0],
            view_direction: [0.0, 0.0, 1.0],
            view_height: 80.0,
            twist_angle: 0.25,
            lens_length: 50.0,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number: 3,
            status_flags: VIEWPORT_FLAG_ON,
            clip: Some(ViewportClip::InlineLoop {
                vertices: vec![[160.0, 70.0], [240.0, 70.0], [200.0, 130.0]],
                bulges: vec![(0, 0.25)],
            }),
            layer_overrides: Vec::new(),
        },
    });

    // Encode, verify, reopen, and assert exact structural equality.
    let (bytes, _) = doc
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let rep = verify_container(&SliceSource::new(&bytes), Limits::default());
    assert!(rep.ok, "{}", rep.format_text());
    let reopened = Document::open(SliceSource::new(&bytes), Limits::default(), &[]).unwrap();
    assert_eq!(reopened, doc);

    // Also test Pcodec 0x10 bit-exact round-trip on CTIL v2 tiles!
    #[cfg(feature = "codec-pco")]
    {
        let (pco_bytes, _) = doc
            .encode_to_vec(CodecId::Pcodec, &SnapshotWriteOptions::default())
            .unwrap();
        let pco_rep = verify_container(&SliceSource::new(&pco_bytes), Limits::default());
        assert!(pco_rep.ok, "{}", pco_rep.format_text());
        let pco_reopened =
            Document::open(SliceSource::new(&pco_bytes), Limits::default(), &[]).unwrap();
        assert_eq!(pco_reopened, doc);
    }

    // DoS & validation rejection checks:
    // 1. Unknown high bit >= 32 on DimStyleOverrides rejected
    let bad_ovr = DimStyleOverrides {
        mask: 1u64 << 32,
        values: Some(Box::default()),
    };
    assert!(bad_ovr.validate().is_err());

    // 2. Table rows * cols > 1_000_000 rejected
    let bad_table = Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Table {
            style_id: ts_id,
            position: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            rows: 1001,
            cols: 1000,
            row_heights: Vec::new(),
            col_widths: Vec::new(),
            flow_direction: 0,
            cells: Vec::new(),
            merges: Vec::new(),
            extrusion: None,
        },
    };
    assert!(matches!(
        bad_table.validate(),
        Err(Error::BudgetExceeded {
            limit: MAX_TABLE_CELLS,
            ..
        })
    ));

    // 3. Zero direction on Ray rejected
    let bad_ray = Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Ray {
            origin: [0.0, 0.0, 0.0],
            direction: [0.0, 0.0, 0.0],
        },
    };
    assert!(bad_ray.validate().is_err());

    // 4. Viewport with viewport_number == 1 rejected
    let bad_vp = Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Viewport {
            center: [0.0, 0.0, 0.0],
            width: 10.0,
            height: 10.0,
            view_center: [0.0, 0.0],
            view_target: [0.0, 0.0, 0.0],
            view_direction: [0.0, 0.0, 1.0],
            view_height: 10.0,
            twist_angle: 0.0,
            lens_length: 50.0,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number: 1,
            status_flags: VIEWPORT_FLAG_ON,
            clip: None,
            layer_overrides: Vec::new(),
        },
    };
    assert!(bad_vp.validate().is_err());

    // 5. Duplicate ViewportLayerOverride layer_id rejected
    let dup_vp = Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Viewport {
            center: [0.0, 0.0, 0.0],
            width: 10.0,
            height: 10.0,
            view_center: [0.0, 0.0],
            view_target: [0.0, 0.0, 0.0],
            view_direction: [0.0, 0.0, 1.0],
            view_height: 10.0,
            twist_angle: 0.0,
            lens_length: 50.0,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number: 2,
            status_flags: VIEWPORT_FLAG_ON,
            clip: None,
            layer_overrides: vec![
                ViewportLayerOverride {
                    layer_id: LayerId(0),
                    frozen: true,
                    color: None,
                    linetype_id: None,
                    lineweight: None,
                    transparency: None,
                },
                ViewportLayerOverride {
                    layer_id: LayerId(0),
                    frozen: false,
                    color: None,
                    linetype_id: None,
                    lineweight: None,
                    transparency: None,
                },
            ],
        },
    };
    assert!(dup_vp.validate().is_err());
}

#[test]
fn unbounded_tier0_slab_intersection_and_finite_extents() {
    // 1. Space with 100% Ray/XLine emits Tier 0 only + empty PackedRTree + TILE_FLAG_HAS_UNBOUNDED
    let mut only_unb = base_doc();
    let mut ids = IdGenerator::new(300);
    let ray_id = ids.next_id();
    let xline_id = ids.next_id();
    only_unb.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ray_id, 1, LayerId(0)),
        geometry: EntityGeometry::Ray {
            origin: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        },
    });
    only_unb.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(xline_id, 2, LayerId(0)),
        geometry: EntityGeometry::XLine {
            origin: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        },
    });
    assert!(matches!(
        only_unb.spaces[&SpaceId(0)][0].spatial_bounds().unwrap(),
        SpatialBounds::Unbounded { anchor } if anchor == [0.0, 0.0, 0.0]
    ));
    assert_eq!(only_unb.finite_drawing_extents(SpaceId(0)).unwrap(), None);

    let (unb_bytes, _) = only_unb
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let rep = verify_container(&SliceSource::new(&unb_bytes), Limits::default());
    assert!(rep.ok, "{}", rep.format_text());

    let mut idx =
        IndexedReader::open_indexed(SliceSource::new(&unb_bytes), Limits::default(), &[]).unwrap();
    assert!(idx.rtree(SpaceId(0)).unwrap().leaves().is_empty());
    let ov_cid = idx.oversized_chunk_id(SpaceId(0)).unwrap();
    let ov_tile = idx.load_tile(ov_cid).unwrap();
    assert_ne!(ov_tile.header.flags & TILE_FLAG_HAS_UNBOUNDED, 0);
    assert_eq!(idx.finite_space_extents(SpaceId(0)).unwrap(), None);

    // Negative-X bbox: misses Ray (t < 0), hits XLine (t < 0 valid for XLine)!
    let neg_box = Aabb3::new([-20.0, -5.0, -1.0], [-10.0, 5.0, 1.0]).unwrap();
    let neg_hits = idx
        .query_and_merge_filtered(SpaceId(0), &neg_box, |_| true)
        .unwrap();
    assert_eq!(neg_hits.len(), 1);
    assert_eq!(neg_hits[0].common.entity_id, xline_id);

    // Positive-X bbox: hits both Ray and XLine!
    let pos_box = Aabb3::new([10.0, -5.0, -1.0], [20.0, 5.0, 1.0]).unwrap();
    let pos_hits = idx
        .query_and_merge_filtered(SpaceId(0), &pos_box, |_| true)
        .unwrap();
    assert_eq!(pos_hits.len(), 2);

    // Axis-parallel outside-Y bbox: misses both!
    let off_box = Aabb3::new([10.0, 5.0, -1.0], [20.0, 15.0, 1.0]).unwrap();
    let off_hits = idx
        .query_and_merge_filtered(SpaceId(0), &off_box, |_| true)
        .unwrap();
    assert!(off_hits.is_empty());

    // 2. Mixed space: finite line + huge finite oversized line + far-away Ray + CUSTOM_ENTITY_FLAG_UNBOUNDED
    let mut mixed = base_doc();
    mixed.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [10.0, 10.0, 0.0],
        },
    });
    // Far-away Ray at anchor (1_000_000, 1_000_000, 0) must NOT inflate finite_drawing_extents!
    mixed.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 2, LayerId(0)),
        geometry: EntityGeometry::Ray {
            origin: [1_000_000.0, 1_000_000.0, 0.0],
            direction: [0.0, 1.0, 0.0],
        },
    });
    mixed.extensions.extensions_used.push(ExtensionDecl {
        id: 1,
        name: "app.spanlane.unbounded_test".to_string(),
        version_major: 1,
        version_minor: 0,
    });
    let unb_custom_id = ids.next_id();
    mixed.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: unb_custom_id,
        extension_id: 1,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 3,
        aabb: Aabb3::from_point([999_999.0, 999_999.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Affine3D,
        flags: CUSTOM_ENTITY_FLAG_UNBOUNDED,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: b"unb".to_vec(),
    });

    let doc_ext = mixed.finite_drawing_extents(SpaceId(0)).unwrap().unwrap();
    assert_eq!(
        doc_ext,
        Aabb3::new([0.0, 0.0, 0.0], [10.0, 10.0, 0.0]).unwrap()
    );

    let (mixed_bytes, _) = mixed
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let mixed_rep = verify_container(&SliceSource::new(&mixed_bytes), Limits::default());
    assert!(mixed_rep.ok, "{}", mixed_rep.format_text());

    let mut mixed_idx =
        IndexedReader::open_indexed(SliceSource::new(&mixed_bytes), Limits::default(), &[])
            .unwrap();
    assert_eq!(
        mixed_idx.finite_space_extents(SpaceId(0)).unwrap(),
        Some(doc_ext)
    );
    // Unbounded custom entity returned by custom_entities_in_bbox even though env.aabb is far away
    let query = Aabb3::new([0.0, 0.0, 0.0], [1.0, 1.0, 0.0]).unwrap();
    let custom_hits = mixed_idx.custom_entities_in_bbox(SpaceId(0), &query, |_| true);
    assert_eq!(custom_hits.len(), 1);
    assert_eq!(custom_hits[0].entity_id, unb_custom_id);
}

#[test]
fn strict_rigid_2d_transform_validation_on_custom_envelope() {
    let mut env = CustomEntityEnvelope {
        entity_id: EntityId(42),
        extension_id: 1,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 1,
        aabb: Aabb3::new([0.0, 0.0, 0.0], [10.0, 10.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Rigid2D,
        flags: 0,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: b"payload".to_vec(),
    };

    let bad_matrices = [
        // Mirror (det = -1)
        [
            -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // Scale 2x
        [
            2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // Shear
        [
            1.0, 0.25, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // Z translation (m[11] != 0)
        [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // Projective bottom row
        [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.1, 0.0, 0.0, 1.0,
        ],
    ];
    for m in bad_matrices {
        let before = env.clone();
        assert!(env.apply_foreign_transform(m, None).is_err());
        assert_eq!(env, before);
    }

    // Valid 90-degree CCW rotation + XY translation succeeds
    let valid_rot = [
        0.0, -1.0, 0.0, 5.0, //
        1.0, 0.0, 0.0, -3.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    assert!(env.apply_foreign_transform(valid_rot, None).is_ok());
    assert_ne!(env.flags & CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED, 0);
}

#[test]
fn proxy_geometry_purge_v01_dimstyle_tolerance_and_associativity_overlay() {
    let mut doc = base_doc();
    let (ds_id, _ms_id, _ts_id) = add_standard_v02_styles(&mut doc);
    let mut ids = IdGenerator::new(400);

    // Extra layer referenced ONLY by a ViewportLayerOverride
    let ovr_layer_name = doc.strings.intern("VP_ONLY").unwrap();
    doc.tables.layers.push(Layer {
        id: LayerId(1),
        name: ovr_layer_name,
        color: Color::Index(3),
        linetype_id: LinetypeId(0),
        lineweight: 25,
        flags: LayerFlags::PLOTTABLE,
    });
    doc.spaces.entry(SpaceId(1)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Viewport {
            center: [50.0, 50.0, 0.0],
            width: 80.0,
            height: 60.0,
            view_center: [0.0, 0.0],
            view_target: [0.0, 0.0, 0.0],
            view_direction: [0.0, 0.0, 1.0],
            view_height: 60.0,
            twist_angle: 0.0,
            lens_length: 50.0,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number: 2,
            status_flags: VIEWPORT_FLAG_ON,
            clip: None,
            layer_overrides: vec![ViewportLayerOverride {
                layer_id: LayerId(1),
                frozen: true,
                color: None,
                linetype_id: None,
                lineweight: None,
                transparency: None,
            }],
        },
    });

    // PURGE must retain LayerId(1) while ViewportLayerOverride exists, while purging unused DimStyle(0)!
    let purge1 = doc.purge();
    assert!(!purge1.purged_layers.contains(&LayerId(1)));
    assert!(purge1.purged_dim_styles.contains(&ds_id));
    assert!(doc.tables.layers.iter().any(|l| l.id == LayerId(1)));

    // Opt-in prune_unused_viewport_overrides removes it, then purge() drops LayerId(1).
    assert_eq!(doc.prune_unused_viewport_overrides(), 1);
    let purge2 = doc.purge();
    assert!(purge2.purged_layers.contains(&LayerId(1)));

    // Proxy geometry round-trip & PURGE retention
    let proxy_line = Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [5.0, 5.0, 0.0],
        },
    };
    let (blob_id, proxy_cid) = doc
        .insert_proxy_geometry(std::slice::from_ref(&proxy_line))
        .unwrap();
    doc.extensions.extensions_used.push(ExtensionDecl {
        id: 1,
        name: "app.spanlane.proxy_test".to_string(),
        version_major: 1,
        version_minor: 0,
    });
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: ids.next_id(),
        extension_id: 1,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 1,
        aabb: Aabb3::new([0.0, 0.0, 0.0], [5.0, 5.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Affine3D,
        flags: 0,
        proxy_geometry_ref: Some(proxy_cid),
        refs: Vec::new(),
        payload_bytes: b"wall".to_vec(),
    });
    let purge3 = doc.purge();
    assert!(purge3.reachable.blobs.contains(&blob_id));

    // Re-add standard v0.2 styles (plus TextStyleId(0) if purged) for the Dimension entity below.
    let ts_name = doc.strings.intern("Standard").unwrap();
    let ts_font = doc.strings.intern("txt.shx").unwrap();
    if doc.tables.text_styles.is_empty() {
        doc.tables.text_styles.push(TextStyle {
            id: TextStyleId(0),
            name: ts_name,
            font: ts_font,
            fixed_height: 0.0,
            width_factor: 1.0,
            oblique_angle: 0.0,
        });
    }
    let (ds_id, _, _) = add_standard_v02_styles(&mut doc);

    // Native AssociativeBinding on Dimension with ZERO ExtensionRecords:
    // Mutating target line sets ENTITY_FLAG_STALE_ASSOCIATIVITY during encode_to_vec overlay!
    let target_id = ids.next_id();
    let target_line = Entity {
        common: CommonProps::new(target_id, 2, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [10.0, 0.0, 0.0],
        },
    };
    let orig_fp = cadf::canonical_geometry_fingerprint(&target_line);
    let dim_id = ids.next_id();
    doc.spaces.entry(SpaceId(0)).or_default().push(target_line);
    doc.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(dim_id, 3, LayerId(0)),
        geometry: EntityGeometry::Dimension {
            dim_style_id: ds_id,
            overrides: DimStyleOverrides::empty(),
            kind: DimensionKind::Linear {
                def_point_1: [0.0, 0.0, 0.0],
                def_point_2: [10.0, 0.0, 0.0],
                dim_line_point: [5.0, 5.0, 0.0],
                rotation: 0.0,
                oblique_angle: 0.0,
            },
            text_midpoint: None,
            text_override: None,
            text_rotation: 0.0,
            attachment_point: 5,
            actual_measurement: Some(10.0),
            assoc_block_id: None,
            associative: Some(AssociativeBinding {
                anchors: vec![AssociativeAnchor {
                    target_id,
                    sub_element: SubElementRef::WholeEntity,
                    target_fingerprint: orig_fp,
                }],
                on_delete: OnDeletePolicy::OrphanPreserve,
                on_target_modify: OnTargetModifyPolicy::PreserveAndFlagStale,
            }),
            extrusion: None,
        },
    });
    // Mutate target line geometry without touching Dimension
    if let EntityGeometry::Line { end, .. } =
        &mut doc.spaces.get_mut(&SpaceId(0)).unwrap()[0].geometry
    {
        *end = [20.0, 0.0, 0.0];
    }

    let (bytes, _) = doc
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let rep = verify_container(&SliceSource::new(&bytes), Limits::default());
    assert!(rep.ok, "{}", rep.format_text());
    assert!(rep
        .issues
        .iter()
        .any(|i| i.severity == IssueSeverity::Warning && i.code == "stale_associativity"));

    let mut idx =
        IndexedReader::open_indexed(SliceSource::new(&bytes), Limits::default(), &[]).unwrap();
    let decoded_proxy = idx.read_proxy_geometry(proxy_cid).unwrap();
    assert_eq!(decoded_proxy, vec![proxy_line]);

    // Corrupting proxy geometry blob's internal LayerId fails verify_container!
    let bad_proxy_line = Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(999)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [1.0, 0.0, 0.0],
        },
    };
    doc.blobs
        .insert(blob_id, encode_proxy_geometry(&[bad_proxy_line]).unwrap());
    let (bad_proxy_bytes, _) = doc
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let bad_proxy_rep = verify_container(&SliceSource::new(&bad_proxy_bytes), Limits::default());
    assert!(!bad_proxy_rep.ok);
    assert!(bad_proxy_rep
        .issues
        .iter()
        .any(|i| i.code == "proxy_geometry_referential_integrity"));

    // v0.1 backward-compatible RefKind::DimStyle tolerance vs v0.2 strict enforcement
    let mut v01_legacy = base_doc();
    v01_legacy.extensions.extensions_used.push(ExtensionDecl {
        id: 1,
        name: EXT_DRAFT_DIMENSION.to_string(),
        version_major: 1,
        version_minor: 0,
    });
    v01_legacy.extensions.records.push(ExtensionRecord {
        record_id: 77,
        extension_id: 1,
        binding: cadf::BindingKind::DocumentScoped,
        flags: 0,
        refs: vec![TypedRef::hard(RefKind::DimStyle, 77)],
        payload_bytes: b"{}".to_vec(),
    });
    let (v01_legacy_bytes, _) = v01_legacy
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let v01_legacy_rep = verify_container(&SliceSource::new(&v01_legacy_bytes), Limits::default());
    assert!(v01_legacy_rep.ok, "{}", v01_legacy_rep.format_text());

    // Under FormatVersion 0.2, dangling RefKind::DimStyle MUST fail verify_container!
    let (v02_dangling_bytes, _) = v01_legacy
        .encode_to_vec(
            CodecId::Raw,
            &SnapshotWriteOptions {
                generation: 1,
                max_disposable_bytes: None,
                min_format_version: Some(FormatVersion::V0_2),
            },
        )
        .unwrap();
    let v02_dangling_rep =
        verify_container(&SliceSource::new(&v02_dangling_bytes), Limits::default());
    assert!(!v02_dangling_rep.ok);
}

#[test]
fn semantic_diff_remapped_cross_entity_refs_and_verbatim_tile_reuse() {
    let mut doc_a = base_doc();
    let (ds_id, _, _) = add_standard_v02_styles(&mut doc_a);

    let line_a = Entity {
        common: CommonProps::new(EntityId(10), 1, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [50.0, 0.0, 0.0],
        },
    };
    let fp_a = cadf::canonical_geometry_fingerprint(&line_a);
    let dim_a = Entity {
        common: CommonProps::new(EntityId(11), 2, LayerId(0)),
        geometry: EntityGeometry::Dimension {
            dim_style_id: ds_id,
            overrides: DimStyleOverrides::empty(),
            kind: DimensionKind::Linear {
                def_point_1: [0.0, 0.0, 0.0],
                def_point_2: [50.0, 0.0, 0.0],
                dim_line_point: [25.0, 10.0, 0.0],
                rotation: 0.0,
                oblique_angle: 0.0,
            },
            text_midpoint: None,
            text_override: None,
            text_rotation: 0.0,
            attachment_point: 5,
            actual_measurement: Some(50.0),
            assoc_block_id: None,
            associative: Some(AssociativeBinding {
                anchors: vec![AssociativeAnchor {
                    target_id: EntityId(10),
                    sub_element: SubElementRef::WholeEntity,
                    target_fingerprint: fp_a,
                }],
                on_delete: OnDeletePolicy::OrphanPreserve,
                on_target_modify: OnTargetModifyPolicy::PreserveAndFlagStale,
            }),
            extrusion: None,
        },
    };
    doc_a.spaces.insert(SpaceId(0), vec![line_a, dim_a]);

    // Build doc_b with all EntityIds remapped (10 -> 1010, 11 -> 1011)
    let mut doc_b = doc_a.clone();
    doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[0]
        .common
        .entity_id = EntityId(1010);
    doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[1]
        .common
        .entity_id = EntityId(1011);
    if let EntityGeometry::Dimension {
        associative: Some(b),
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[1].geometry
    {
        b.anchors[0].target_id = EntityId(1010);
    }

    let ok_diff = diff_documents_semantic(&doc_a, &doc_b, &SemanticDiffOptions::default()).unwrap();
    assert!(ok_diff.entries.is_empty(), "{}", ok_diff.format_text());

    // Pointing doc_b's anchor to wrong target ID must be caught by post-pass!
    if let EntityGeometry::Dimension {
        associative: Some(b),
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[1].geometry
    {
        b.anchors[0].target_id = EntityId(1011);
    }
    let bad_diff =
        diff_documents_semantic(&doc_a, &doc_b, &SemanticDiffOptions::default()).unwrap();
    assert!(!bad_diff.entries.is_empty());

    // Verbatim reuse: editing one tile to add a Dimension reuses untouched v0.1 tiles verbatim!
    let mut multi = base_doc();
    let mut ids = IdGenerator::new(500);
    for i in 0..40 {
        let x = (i as f64) * 500.0;
        multi.spaces.entry(SpaceId(0)).or_default().push(Entity {
            common: CommonProps::new(ids.next_id(), i + 1, LayerId(0)),
            geometry: EntityGeometry::Line {
                start: [x, 0.0, 0.0],
                end: [x + 10.0, 0.0, 0.0],
            },
        });
    }
    let cfg = PartitionConfig {
        target_tile_entities: 4,
        max_tile_entities: 8,
        oversized_diagonal_multiplier: 2.0,
        ..PartitionConfig::default()
    };
    let (v1_bytes, _) = multi
        .encode_to_vec_with_config(
            CodecId::Raw,
            &SnapshotWriteOptions::default(),
            &cfg,
            ReconcileOptions::default(),
        )
        .unwrap();
    let reader1 =
        ContainerReader::open(SliceSource::new(&v1_bytes), Limits::default(), &[]).unwrap();
    let mut doc_v2 = Document::open(SliceSource::new(&v1_bytes), Limits::default(), &[]).unwrap();
    let (ds0, _, _) = add_standard_v02_styles(&mut doc_v2);
    doc_v2.spaces.entry(SpaceId(0)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 100, LayerId(0)),
        geometry: EntityGeometry::Dimension {
            dim_style_id: ds0,
            overrides: DimStyleOverrides::empty(),
            kind: DimensionKind::Linear {
                def_point_1: [0.0, 0.0, 0.0],
                def_point_2: [10.0, 0.0, 0.0],
                dim_line_point: [5.0, 5.0, 0.0],
                rotation: 0.0,
                oblique_angle: 0.0,
            },
            text_midpoint: None,
            text_override: None,
            text_rotation: 0.0,
            attachment_point: 5,
            actual_measurement: None,
            assoc_block_id: None,
            associative: None,
            extrusion: None,
        },
    });
    let (v2_bytes, stats) = doc_v2
        .save_reusing_from_source_with_config(
            &reader1,
            CodecId::Raw,
            &SnapshotWriteOptions {
                generation: 2,
                max_disposable_bytes: None,
                min_format_version: None,
            },
            &cfg,
            ReconcileOptions::default(),
        )
        .unwrap();
    assert!(stats.chunks_reused_verbatim > 0);
    let rep2 = verify_container(&SliceSource::new(&v2_bytes), Limits::default());
    assert!(rep2.ok, "{}", rep2.format_text());
}

#[test]
fn upgrade_draft_extensions_m25_dxf_dwg_and_safety() {
    let mut doc = base_doc();
    let mut ids = IdGenerator::new(600);

    // Core line target for associative dimension migration
    let target_line_id = ids.next_id();
    let target_line = Entity {
        common: CommonProps::new(target_line_id, 1, LayerId(0)),
        geometry: EntityGeometry::Line {
            start: [0.0, 0.0, 0.0],
            end: [50.0, 0.0, 0.0],
        },
    };
    let target_fp = cadf::canonical_geometry_fingerprint(&target_line);
    doc.spaces.entry(SpaceId(0)).or_default().push(target_line);

    doc.extensions.extensions_used.push(ExtensionDecl {
        id: 1,
        name: EXT_DRAFT_DIMENSION.to_string(),
        version_major: 1,
        version_minor: 0,
    });
    doc.extensions.extensions_used.push(ExtensionDecl {
        id: 2,
        name: EXT_DRAFT_VIEWPORT.to_string(),
        version_major: 1,
        version_minor: 0,
    });
    doc.extensions.extensions_used.push(ExtensionDecl {
        id: 3,
        name: EXT_DRAFT_UNBOUNDED.to_string(),
        version_major: 1,
        version_minor: 0,
    });

    // 1. M2.5 DimStylePayloadV1 (DocumentScoped)
    doc.extensions.records.push(ExtensionRecord {
        record_id: 1001,
        extension_id: 1,
        binding: cadf::BindingKind::DocumentScoped,
        flags: 0,
        refs: vec![TypedRef::hard(RefKind::TextStyle, 0)],
        payload_bytes: br#"{"name":"M25_ISO","text_height":3.0,"arrow_size":2.5,"precision":3,"raw_dxf_tags":[[3,"<> mm"]]}"#.to_vec(),
    });
    // 2. Pre-M2.5 DXF DraftDimStylePayload (`raw_tags`)
    doc.extensions.records.push(ExtensionRecord {
        record_id: 1002,
        extension_id: 1,
        binding: cadf::BindingKind::DocumentScoped,
        flags: 0,
        refs: Vec::new(),
        payload_bytes: br#"{"name":"DXF_STYLE","raw_tags":[{"code":140,"value":{"Real":4.0}},{"code":41,"value":{"Real":3.0}}]}"#.to_vec(),
    });

    // 3. M2.5 DimensionPayloadV1 (Linear + overrides + associative record)
    let dim_env_id = ids.next_id();
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: dim_env_id,
        extension_id: 1,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 2,
        aabb: Aabb3::new([0.0, 0.0, 0.0], [50.0, 10.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Affine3D,
        flags: 0,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: br#"{"kind":"Linear","style_name":"M25_ISO","def_point_1":[0.0,0.0,0.0],"def_point_2":[50.0,0.0,0.0],"dim_line_point":[25.0,10.0,0.0],"text_height_override":3.5}"#.to_vec(),
    });
    doc.extensions.records.push(ExtensionRecord {
        record_id: 1003,
        extension_id: 1,
        binding: cadf::BindingKind::EntityAttached {
            target_id: target_line_id,
            on_delete: OnDeletePolicy::OrphanPreserve,
            target_fingerprint: target_fp,
            on_target_modify: OnTargetModifyPolicy::PreserveAndFlagStale,
        },
        flags: 0,
        refs: vec![TypedRef::hard(RefKind::Entity, dim_env_id.0)],
        payload_bytes: b"{}".to_vec(),
    });

    // 4. DWG ViewportPayload: id == 1 overall (must drop) + id == 2 floating with view_height == 0 (must clamp!)
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: ids.next_id(),
        extension_id: 2,
        space_id: SpaceId(1),
        layer_id: LayerId(0),
        draw_order: 1,
        aabb: Aabb3::new([0.0, 0.0, 0.0], [297.0, 210.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Immutable,
        flags: 0,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: br#"{"id":1,"center":[148.5,105.0,0.0],"width":297.0,"height":210.0,"view_height":0.0,"is_on":true}"#.to_vec(),
    });
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: ids.next_id(),
        extension_id: 2,
        space_id: SpaceId(1),
        layer_id: LayerId(0),
        draw_order: 2,
        aabb: Aabb3::new([20.0, 20.0, 0.0], [120.0, 100.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Immutable,
        flags: 0,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: br#"{"id":2,"center":[70.0,60.0,0.0],"width":100.0,"height":80.0,"view_center":[0.0,0.0,0.0],"view_direction":[0.0,0.0,0.0],"view_height":0.0,"is_on":true}"#.to_vec(),
    });

    // 5. M2.5 UnboundedPayloadV1 (Ray with foreign transform) + legacy XLine (`base_point`)
    let tx_mat = [
        1.0, 0.0, 0.0, 10.0, //
        0.0, 1.0, 0.0, 20.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: ids.next_id(),
        extension_id: 3,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 3,
        aabb: Aabb3::from_point([10.0, 20.0, 0.0]).unwrap(),
        envelope_transform: tx_mat,
        transform_policy: TransformPolicy::Affine3D,
        flags: CUSTOM_ENTITY_FLAG_FOREIGN_TRANSFORMED,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: br#"{"kind":"Ray","origin":[0.0,0.0,0.0],"direction":[1.0,0.0,0.0]}"#
            .to_vec(),
    });
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: ids.next_id(),
        extension_id: 3,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 4,
        aabb: Aabb3::from_point([5.0, 5.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::Affine3D,
        flags: 0,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: br#"{"kind":"XLINE","base_point":[5.0,5.0,0.0],"direction":[0.0,1.0,0.0]}"#
            .to_vec(),
    });

    // 6. Invalidated draft envelope MUST be skipped and preserved intact!
    doc.extensions.custom_entities.push(CustomEntityEnvelope {
        entity_id: ids.next_id(),
        extension_id: 3,
        space_id: SpaceId(0),
        layer_id: LayerId(0),
        draw_order: 5,
        aabb: Aabb3::from_point([0.0, 0.0, 0.0]).unwrap(),
        envelope_transform: IDENTITY_TRANSFORM,
        transform_policy: TransformPolicy::InvalidateOnTransform,
        flags: CUSTOM_ENTITY_FLAG_INVALIDATED,
        proxy_geometry_ref: None,
        refs: Vec::new(),
        payload_bytes: br#"{"kind":"Ray","origin":[0.0,0.0,0.0],"direction":[1.0,0.0,0.0]}"#
            .to_vec(),
    });

    let report = upgrade_draft_extensions_to_v02(&mut doc).unwrap();
    assert_eq!(report.dim_styles_migrated, 2);
    assert_eq!(report.dimensions_migrated, 1);
    assert_eq!(report.associative_bindings_preserved, 1);
    assert_eq!(report.overall_viewports_dropped, 1);
    assert_eq!(report.viewports_migrated, 1);
    assert_eq!(report.rays_migrated, 1);
    assert_eq!(report.xlines_migrated, 1);
    assert_eq!(report.skipped_envelopes, 1);
    assert!(report
        .stripped_extensions
        .contains(&EXT_DRAFT_DIMENSION.to_string()));
    assert!(report
        .stripped_extensions
        .contains(&EXT_DRAFT_VIEWPORT.to_string()));
    assert!(!report
        .stripped_extensions
        .contains(&EXT_DRAFT_UNBOUNDED.to_string()));

    // Verify transformed Ray origin was shifted by (10, 20, 0)
    let ray_ent = doc.spaces[&SpaceId(0)]
        .iter()
        .find(|e| e.geometry.kind() == EntityKind::Ray)
        .unwrap();
    if let EntityGeometry::Ray { origin, .. } = ray_ent.geometry {
        assert_eq!(origin, [10.0, 20.0, 0.0]);
    }

    // Encode upgraded document and verify container passes with 0 errors!
    let (bytes, _) = doc
        .encode_to_vec(CodecId::Raw, &SnapshotWriteOptions::default())
        .unwrap();
    let vrep = verify_container(&SliceSource::new(&bytes), Limits::default());
    assert!(vrep.ok, "{}", vrep.format_text());

    // Also verify CTIL version constants and WorkBudget sanity
    assert_eq!(ENTITY_TILE_VERSION_V1, 1);
    assert_eq!(ENTITY_TILE_VERSION_V2, 2);
    let _ = (
        BTreeMap::<u32, u32>::new(),
        WorkBudget::new(100),
        ENTITY_FLAG_STALE_ASSOCIATIVITY,
    );
}

#[test]
fn semantic_diff_live_host_geometry_equivalences_and_rejections() {
    let mut doc_a = base_doc();
    let mut ids = IdGenerator::new(700);
    let (ds0, mls0, _ts0) = add_standard_v02_styles(&mut doc_a);
    let mtext_id = ids.next_id();
    let note_s = doc_a.strings.intern("Host Note").unwrap();
    doc_a.spaces.entry(SpaceId(0)).or_default().extend([
        Entity {
            common: CommonProps::new(mtext_id, 1, LayerId(0)),
            geometry: EntityGeometry::MText {
                position: [35.0, 25.0, 0.0],
                width: 25.0,
                height: 2.5,
                rotation: 0.0,
                text: note_s,
                style_id: TextStyleId(0),
                attachment: 1,
                extrusion: None,
            },
        },
        Entity {
            common: CommonProps::new(ids.next_id(), 2, LayerId(0)),
            geometry: EntityGeometry::Dimension {
                dim_style_id: ds0,
                overrides: DimStyleOverrides::empty(),
                kind: DimensionKind::Linear {
                    def_point_1: [0.0, 0.0, 0.0],
                    def_point_2: [40.0, 0.0, 0.0],
                    dim_line_point: [20.0, 10.0, 0.0],
                    rotation: 0.0,
                    oblique_angle: 0.0,
                },
                text_midpoint: None,
                text_override: None,
                text_rotation: 0.0,
                attachment_point: 5,
                actual_measurement: None,
                assoc_block_id: None,
                associative: None,
                extrusion: None,
            },
        },
        Entity {
            common: CommonProps::new(ids.next_id(), 3, LayerId(0)),
            geometry: EntityGeometry::Dimension {
                dim_style_id: ds0,
                overrides: DimStyleOverrides::empty(),
                kind: DimensionKind::Angular3P {
                    vertex: [50.0, 40.0, 0.0],
                    point_1: [80.0, 40.0, 0.0],
                    point_2: [50.0, 70.0, 0.0],
                    arc_point: [62.0, 52.0, 0.0],
                },
                text_midpoint: None,
                text_override: None,
                text_rotation: 0.0,
                attachment_point: 5,
                actual_measurement: None,
                assoc_block_id: None,
                associative: None,
                extrusion: None,
            },
        },
        Entity {
            common: CommonProps::new(ids.next_id(), 4, LayerId(0)),
            geometry: EntityGeometry::Dimension {
                dim_style_id: ds0,
                overrides: DimStyleOverrides::empty(),
                kind: DimensionKind::Diameter {
                    chord_point_1: [95.0, 10.0, 0.0],
                    chord_point_2: [115.0, 10.0, 0.0],
                    leader_length: 3.0,
                },
                text_midpoint: None,
                text_override: None,
                text_rotation: 0.0,
                attachment_point: 5,
                actual_measurement: None,
                assoc_block_id: None,
                associative: None,
                extrusion: None,
            },
        },
        Entity {
            common: CommonProps::new(ids.next_id(), 5, LayerId(0)),
            geometry: EntityGeometry::Leader {
                vertices: vec![[15.0, 10.0, 0.0], [28.0, 25.0, 0.0], [34.0, 25.0, 0.0]],
                dim_style_id: ds0,
                overrides: DimStyleOverrides::empty(),
                annotation_ref: Some(mtext_id),
                annotation_type: 0,
                arrowhead_enabled: true,
                hookline_enabled: true,
                hookline_positive_x: true,
                spline_path: false,
                horizontal_dir: [1.0, 0.0, 0.0],
                text_height: 2.5,
                text_width: 25.0,
                associative: None,
                extrusion: None,
            },
        },
        Entity {
            common: CommonProps::new(ids.next_id(), 6, LayerId(0)),
            geometry: EntityGeometry::MLeader {
                style_id: mls0,
                leader_clusters: vec![MLeaderCluster {
                    landing_point: [55.0, 35.0, 0.0],
                    dogleg_vector: [1.0, 0.0, 0.0],
                    dogleg_length: 6.0,
                    lines: vec![MLeaderLine {
                        vertices: vec![[40.0, 15.0, 0.0], [55.0, 35.0, 0.0]],
                    }],
                }],
                content: MLeaderContent::MText {
                    position: [63.0, 35.0, 0.0],
                    direction: [1.0, 0.0, 0.0],
                    text: note_s,
                    text_style_id: TextStyleId(0),
                    text_height: 2.5,
                    width: 25.0,
                    rotation: 0.0,
                    attachment: 1,
                    color: Color::ByLayer,
                },
                scale: 1.0,
                leader_type: 1,
                enable_landing: true,
                enable_dogleg: true,
                associative: None,
                extrusion: None,
            },
        },
    ]);
    doc_a.spaces.entry(SpaceId(1)).or_default().push(Entity {
        common: CommonProps::new(ids.next_id(), 1, LayerId(0)),
        geometry: EntityGeometry::Viewport {
            center: [120.0, 90.0, 0.0],
            width: 100.0,
            height: 80.0,
            view_center: [0.0, 0.0],
            view_target: [50.0, 20.0, 0.0],
            view_direction: [0.0, 0.0, 1.0],
            view_height: 80.0,
            twist_angle: 0.0,
            lens_length: 50.0,
            front_clip_z: 0.0,
            back_clip_z: 0.0,
            viewport_number: 3,
            status_flags: 1,
            clip: None,
            layer_overrides: Vec::new(),
        },
    });

    // Host-normalized equivalent document (matching AutoCAD 2025/2027 & BricsCAD V24 behavior)
    let mut doc_b = doc_a.clone();
    if let EntityGeometry::Dimension {
        kind: DimensionKind::Linear { dim_line_point, .. },
        actual_measurement,
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[1].geometry
    {
        *dim_line_point = [40.0, 10.0, 0.0]; // projected onto def_point_2 extension line
        *actual_measurement = Some(40.0);
    }
    if let EntityGeometry::Dimension {
        kind: DimensionKind::Angular3P { arc_point, .. },
        actual_measurement,
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[2].geometry
    {
        // Same radius sqrt(12^2 + 12^2) = sqrt(288) from vertex [50, 40, 0]
        *arc_point = [64.69693845669907, 48.48528137423857, 0.0];
        *actual_measurement = Some(core::f64::consts::FRAC_PI_2);
    }
    if let EntityGeometry::Dimension {
        kind: DimensionKind::Diameter { leader_length, .. },
        text_midpoint,
        actual_measurement,
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[3].geometry
    {
        *leader_length = 0.0;
        *text_midpoint = Some([82.625, 10.0, 0.0]);
        *actual_measurement = Some(20.0);
    }
    if let EntityGeometry::Leader {
        vertices,
        hookline_enabled,
        text_height,
        text_width,
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[4].geometry
    {
        vertices[2] = [34.375, 17.708333333333332, 0.0];
        *hookline_enabled = false;
        *text_height = 6.666666666666667;
        *text_width = 14.166666666666666;
    }
    if let EntityGeometry::MLeader {
        content: MLeaderContent::MText { position, .. },
        ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(0)).unwrap()[5].geometry
    {
        *position = [62.0, 37.5, 0.0];
    }
    if let EntityGeometry::Viewport {
        viewport_number, ..
    } = &mut doc_b.spaces.get_mut(&SpaceId(1)).unwrap()[0].geometry
    {
        *viewport_number = 2;
    }

    let opts = SemanticDiffOptions {
        tol: 1e-6,
        ignore_unreferenced_tables: true,
        ..SemanticDiffOptions::default()
    };
    let eq_report = diff_documents_semantic(&doc_a, &doc_b, &opts).unwrap();
    assert!(
        eq_report.entries.is_empty(),
        "expected host-normalized equivalents to match: {:?}",
        eq_report.entries
    );

    // Negative test: shifting Linear dim_line_point OFF the dimension line (y = 10 -> y = 12) must fail!
    let mut doc_bad = doc_b.clone();
    if let EntityGeometry::Dimension {
        kind: DimensionKind::Linear { dim_line_point, .. },
        ..
    } = &mut doc_bad.spaces.get_mut(&SpaceId(0)).unwrap()[1].geometry
    {
        *dim_line_point = [40.0, 12.0, 0.0];
    }
    assert!(!diff_documents_semantic(&doc_a, &doc_bad, &opts)
        .unwrap()
        .entries
        .is_empty());

    // Negative test: changing Angular3P arc radius must fail!
    let mut doc_bad_arc = doc_b.clone();
    if let EntityGeometry::Dimension {
        kind: DimensionKind::Angular3P { arc_point, .. },
        ..
    } = &mut doc_bad_arc.spaces.get_mut(&SpaceId(0)).unwrap()[2].geometry
    {
        *arc_point = [70.0, 60.0, 0.0];
    }
    assert!(!diff_documents_semantic(&doc_a, &doc_bad_arc, &opts)
        .unwrap()
        .entries
        .is_empty());
}
