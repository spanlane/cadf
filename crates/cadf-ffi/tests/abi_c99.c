#include "cadf.h"

#include <assert.h>
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static CadfStrView str_view(const char *s) {
    CadfStrView v;
    v.ptr = (const uint8_t *)s;
    v.len = strlen(s);
    return v;
}

static CadfCommonProps make_common(uint64_t eid, uint32_t draw_order, uint32_t layer_id) {
    CadfCommonProps c;
    memset(&c, 0, sizeof(c));
    c.entity_id = eid;
    c.draw_order = draw_order;
    c.layer_id = layer_id;
    c.flags = CADF_ENTITY_FLAG_VISIBLE | CADF_ENTITY_FLAG_BY_LAYER;
    c.has_color = false;
    c.color.tag = CADF_COLOR_BY_LAYER;
    return c;
}

static void test_abi_layout_and_guards(void) {
    assert(cadf_abi_version() == CADF_ABI_VERSION);

    assert(offsetof(CadfLimits, struct_size) == 0);
    assert(offsetof(CadfLoadOptions, struct_size) == 0);
    assert(offsetof(CadfSaveOptions, struct_size) == 0);
    assert(offsetof(CadfMetadata, struct_size) == 0);
    assert(sizeof(CadfColor) == 4);
    assert(sizeof(CadfAabb3) == 48);
    assert(sizeof(CadfCommonProps) >= 40);
    assert(sizeof(CadfReadBatchView) > sizeof(CadfPointBatch));

    /* NULL-safe frees */
    cadf_doc_free(NULL);
    cadf_indexed_reader_free(NULL);
    cadf_byte_buffer_free(NULL);
    cadf_cancel_token_free(NULL);
    cadf_space_reader_free(NULL);
    cadf_read_batch_free(NULL);

    /* NULL pointer checks */
    assert(cadf_doc_new(NULL) == CADF_ERR_NULL_POINTER);
    assert(strlen(cadf_last_error_message()) > 0);
    assert(cadf_doc_open_path(NULL, NULL, NULL) == CADF_ERR_NULL_POINTER);

    /* Bad struct_size -> CADF_ERR_ABI_MISMATCH */
    CadfDoc *doc = NULL;
    assert(cadf_doc_new(&doc) == CADF_OK);
    assert(doc != NULL);

    CadfMetadata bad_meta;
    memset(&bad_meta, 0, sizeof(bad_meta));
    bad_meta.struct_size = sizeof(CadfMetadata) - 1;
    assert(cadf_doc_set_metadata(doc, &bad_meta) == CADF_ERR_ABI_MISMATCH);
    assert(strlen(cadf_last_error_message()) > 0);

    CadfSaveOptions bad_save;
    memset(&bad_save, 0, sizeof(bad_save));
    bad_save.struct_size = 4;
    CadfByteBuffer *buf = NULL;
    assert(cadf_doc_save_buffer(doc, &bad_save, &buf) == CADF_ERR_ABI_MISMATCH);
    assert(buf == NULL);

    /* Panic guard test */
    assert(cadf_internal_test_panic() == CADF_ERR_PANIC);
    const char *panic_msg = cadf_last_error_message();
    assert(panic_msg != NULL);
    assert(strstr(panic_msg, "cadf_internal_test_panic") != NULL);

    /* $INSUNITS divergence check */
    assert(cadf_units_to_insunits(11) == 13); /* Microns */
    assert(cadf_units_to_insunits(12) == 14); /* Decimeters */
    assert(cadf_units_to_insunits(13) == 15); /* Decameters */
    assert(cadf_units_to_insunits(14) == 16); /* Hectometers */
    uint16_t out_u = 999;
    assert(cadf_insunits_to_units(13, &out_u) == CADF_OK && out_u == 11);
    assert(cadf_insunits_to_units(11, &out_u) == CADF_ERR_UNSUPPORTED);
    assert(cadf_insunits_to_units(12, &out_u) == CADF_ERR_UNSUPPORTED);

    cadf_doc_free(doc);
}

static void test_full_12_entity_roundtrip(const char *tmp_path) {
    CadfDoc *doc = NULL;
    assert(cadf_doc_new(&doc) == CADF_OK);

    /* Metadata */
    CadfMetadata meta;
    meta.struct_size = sizeof(CadfMetadata);
    meta.units = 11; /* Microns */
    meta.linear_precision = 4;
    meta.angular_precision = 2;
    meta.default_ltscale = 1.0;
    meta.default_text_height = 2.5;
    assert(cadf_doc_set_metadata(doc, &meta) == CADF_OK);
    assert(cadf_doc_set_metadata_property(doc, str_view("author"), str_view("c99-harness")) == CADF_OK);

    /* Linetype */
    double dashes[2] = { 10.0, -5.0 };
    CadfLinetypeInfo lt0 = { 0, str_view("CONTINUOUS"), str_view("Solid"), NULL, 0 };
    CadfLinetypeInfo lt1 = { 1, str_view("DASHED"), str_view("Dashed"), dashes, 2 };
    assert(cadf_doc_upsert_linetype(doc, &lt0) == CADF_OK);
    assert(cadf_doc_upsert_linetype(doc, &lt1) == CADF_OK);

    /* Layer */
    CadfColor rgb = { CADF_COLOR_TRUE_COLOR, 12, 34, 56 };
    CadfLayerInfo layer0 = { 0, str_view("0"), rgb, 0, 25, CADF_LAYER_FLAG_PLOTTABLE };
    assert(cadf_doc_upsert_layer(doc, &layer0) == CADF_OK);

    /* TextStyle */
    CadfTextStyleInfo ts0 = { 0, str_view("Standard"), str_view("Arial"), 0.0, 1.0, 0.0 };
    assert(cadf_doc_upsert_text_style(doc, &ts0) == CADF_OK);

    /* BlockDefinition (space 2) */
    CadfBlockDefInfo blk = {
        1,
        str_view("UnitSquare"),
        { 0.0, 0.0, 0.0 },
        { { 0.0, 0.0, 0.0 }, { 1.0, 1.0, 0.0 } },
        2
    };
    assert(cadf_doc_upsert_block_def(doc, &blk) == CADF_OK);

    /* Layout (ModelSpace = space 0) */
    CadfLayoutInfo lay = {
        0,
        str_view("Model"),
        CADF_SPACE_KIND_MODEL,
        { { -100.0, -100.0, -10.0 }, { 100.0, 100.0, 10.0 } },
        true
    };
    assert(cadf_doc_upsert_layout(doc, &lay) == CADF_OK);

    /* Push 1 line into block space 2 */
    {
        CadfCommonProps bc = make_common(200, 0, 0);
        double s[1][3] = { { 0.0, 0.0, 0.0 } };
        double e[1][3] = { { 1.0, 0.0, 0.0 } };
        CadfLineBatch lb = { 1, &bc, s, e };
        assert(cadf_doc_push_lines(doc, 2, &lb) == CADF_OK);
    }

    /* Push all 12 core entity kinds into ModelSpace (space 0) with out-of-order draw_order */
    /* 1. Point (draw_order 12) */
    {
        CadfCommonProps c = make_common(101, 12, 0);
        double pos[1][3] = { { 1.0, 2.0, 3.0 } };
        CadfPointBatch b = { 1, &c, pos };
        assert(cadf_doc_push_points(doc, 0, &b) == CADF_OK);
    }
    /* 2. Line (draw_order 11) */
    {
        CadfCommonProps c = make_common(102, 11, 0);
        c.has_color = true;
        c.color.tag = CADF_COLOR_INDEX;
        c.color.r = 3;
        c.has_lineweight = true;
        c.lineweight = 50;
        double s[1][3] = { { 0.0, 0.0, 0.0 } };
        double e[1][3] = { { 10.0, 20.0, 0.0 } };
        CadfLineBatch b = { 1, &c, s, e };
        assert(cadf_doc_push_lines(doc, 0, &b) == CADF_OK);
    }
    /* 3. Circle (draw_order 10) */
    {
        CadfCommonProps c = make_common(103, 10, 0);
        double ctr[1][3] = { { 5.0, 5.0, 0.0 } };
        double rad[1] = { 2.5 };
        CadfCircleBatch b = { 1, &c, ctr, rad, NULL, NULL };
        assert(cadf_doc_push_circles(doc, 0, &b) == CADF_OK);
    }
    /* 4. Arc (draw_order 9) */
    {
        CadfCommonProps c = make_common(104, 9, 0);
        double ctr[1][3] = { { 0.0, 0.0, 0.0 } };
        double rad[1] = { 4.0 };
        double sa[1] = { 0.0 };
        double ea[1] = { 1.5707963267948966 };
        CadfArcBatch b = { 1, &c, ctr, rad, sa, ea, NULL, NULL };
        assert(cadf_doc_push_arcs(doc, 0, &b) == CADF_OK);
    }
    /* 5. Ellipse (draw_order 8) */
    {
        CadfCommonProps c = make_common(105, 8, 0);
        double ctr[1][3] = { { 2.0, 3.0, 0.0 } };
        double maj[1][3] = { { 5.0, 0.0, 0.0 } };
        double rat[1] = { 0.5 };
        double sp[1] = { 0.0 };
        double ep[1] = { 6.283185307179586 };
        CadfEllipseBatch b = { 1, &c, ctr, maj, rat, sp, ep, NULL, NULL };
        assert(cadf_doc_push_ellipses(doc, 0, &b) == CADF_OK);
    }
    /* 6. Polyline3d (draw_order 7) */
    {
        CadfCommonProps c = make_common(106, 7, 0);
        bool cl[1] = { false };
        uint32_t offs[2] = { 0, 3 };
        double verts[3][3] = { { 0.0, 0.0, 0.0 }, { 1.0, 1.0, 1.0 }, { 2.0, 0.0, 2.0 } };
        CadfPolyline3dBatch b = { 1, &c, cl, offs, verts, 3 };
        assert(cadf_doc_push_polylines(doc, 0, &b) == CADF_OK);
    }
    /* 7. LwPolyline (draw_order 6) */
    {
        CadfCommonProps c = make_common(107, 6, 0);
        bool cl[1] = { true };
        double elev[1] = { 1.25 };
        uint32_t voffs[2] = { 0, 3 };
        double verts[3][2] = { { 0.0, 0.0 }, { 10.0, 0.0 }, { 10.0, 10.0 } };
        uint32_t boffs[2] = { 0, 1 };
        CadfBulgeEntry bulges[1] = { { 1, 0.5 } };
        uint32_t woffs[2] = { 0, 1 };
        CadfWidthEntry widths[1] = { { 0, 0.2, 0.4 } };
        CadfLwPolylineBatch b = {
            1, &c, cl, elev, NULL, NULL,
            voffs, verts, 3,
            boffs, bulges, 1,
            woffs, widths, 1
        };
        assert(cadf_doc_push_lwpolylines(doc, 0, &b) == CADF_OK);
    }
    /* 8. Spline (draw_order 5) */
    {
        CadfCommonProps c = make_common(108, 5, 0);
        uint16_t deg[1] = { 2 };
        bool cl[1] = { false };
        uint32_t koffs[2] = { 0, 6 };
        double knots[6] = { 0.0, 0.0, 0.0, 1.0, 1.0, 1.0 };
        uint32_t cpoffs[2] = { 0, 3 };
        double cps[3][3] = { { 0.0, 0.0, 0.0 }, { 5.0, 10.0, 0.0 }, { 10.0, 0.0, 0.0 } };
        CadfSplineBatch b = { 1, &c, deg, cl, koffs, knots, 6, cpoffs, cps, 3, NULL, NULL, 0 };
        assert(cadf_doc_push_splines(doc, 0, &b) == CADF_OK);
    }
    /* 9. Hatch (draw_order 4) */
    {
        CadfCommonProps c = make_common(109, 4, 0);
        CadfStrView pat[1] = { str_view("SOLID") };
        bool solid[1] = { true };
        double ang[1] = { 0.0 };
        double scl[1] = { 1.0 };
        double elev[1] = { 0.0 };
        uint32_t loffs[2] = { 0, 1 };
        uint32_t lvoffs[2] = { 0, 4 };
        double lverts[4][2] = { { 0.0, 0.0 }, { 4.0, 0.0 }, { 4.0, 4.0 }, { 0.0, 4.0 } };
        CadfHatchBatch b = {
            1, &c, pat, solid, ang, scl, elev, NULL, NULL,
            loffs, 1, lvoffs, lverts, 4, NULL, NULL, 0
        };
        assert(cadf_doc_push_hatches(doc, 0, &b) == CADF_OK);
    }
    /* 10. Text (draw_order 3) */
    {
        CadfCommonProps c = make_common(110, 3, 0);
        double pos[1][3] = { { 1.0, 1.0, 0.0 } };
        double h[1] = { 2.5 };
        double r[1] = { 0.0 };
        CadfStrView tx[1] = { str_view("Hello C99") };
        uint32_t st[1] = { 0 };
        uint8_t ha[1] = { 0 };
        uint8_t va[1] = { 0 };
        CadfTextBatch b = { 1, &c, pos, NULL, NULL, h, r, tx, st, ha, va, NULL, NULL };
        assert(cadf_doc_push_texts(doc, 0, &b) == CADF_OK);
    }
    /* 11. MText (draw_order 2) */
    {
        CadfCommonProps c = make_common(111, 2, 0);
        double pos[1][3] = { { 2.0, 2.0, 0.0 } };
        double w[1] = { 20.0 };
        double h[1] = { 3.0 };
        double r[1] = { 0.0 };
        CadfStrView tx[1] = { str_view("Line1\\PLine2") };
        uint32_t st[1] = { 0 };
        uint8_t att[1] = { 1 };
        CadfMTextBatch b = { 1, &c, pos, w, h, r, tx, st, att, NULL, NULL };
        assert(cadf_doc_push_mtexts(doc, 0, &b) == CADF_OK);
    }
    /* 12. BlockInsert / MINSERT (draw_order 1) */
    {
        CadfCommonProps c = make_common(112, 1, 0);
        uint32_t bid[1] = { 1 };
        double pos[1][3] = { { 10.0, 10.0, 0.0 } };
        double scl[1][3] = { { 1.0, 1.0, 1.0 } };
        double rot[1] = { 0.0 };
        uint16_t rows[1] = { 2 };
        uint16_t cols[1] = { 3 };
        double rsp[1] = { 5.0 };
        double csp[1] = { 6.0 };
        CadfBlockInsertBatch b = { 1, &c, bid, pos, scl, rot, rows, cols, rsp, csp, NULL, NULL };
        assert(cadf_doc_push_block_inserts(doc, 0, &b) == CADF_OK);
    }

    /* Extensions + Custom Entity + Extension Record + Blob */
    CadfExtensionDecl ext_decl = { 1, 0, 1, false, str_view("cadf.test.c99") };
    assert(cadf_doc_declare_extension(doc, &ext_decl) == CADF_OK);

    const uint8_t custom_payload[4] = { 0xDE, 0xAD, 0xBE, 0xEF };
    CadfCustomEntityInfo ce;
    memset(&ce, 0, sizeof(ce));
    ce.entity_id = 500;
    ce.extension_id = 1;
    ce.space_id = 0;
    ce.layer_id = 0;
    ce.draw_order = 20;
    ce.aabb.min[0] = 0.0; ce.aabb.min[1] = 0.0; ce.aabb.min[2] = 0.0;
    ce.aabb.max[0] = 5.0; ce.aabb.max[1] = 5.0; ce.aabb.max[2] = 0.0;
    ce.envelope_transform[0] = 1.0;
    ce.envelope_transform[5] = 1.0;
    ce.envelope_transform[10] = 1.0;
    ce.envelope_transform[15] = 1.0;
    ce.transform_policy = 2; /* Affine3D */
    ce.payload.ptr = custom_payload;
    ce.payload.len = sizeof(custom_payload);
    assert(cadf_doc_push_custom_entities(doc, &ce, 1) == CADF_OK);

    const uint8_t rec_payload[3] = { 1, 2, 3 };
    CadfExtensionRecordInfo rec;
    memset(&rec, 0, sizeof(rec));
    rec.record_id = 1;
    rec.extension_id = 1;
    rec.binding_kind = CADF_BINDING_DOCUMENT;
    rec.payload.ptr = rec_payload;
    rec.payload.len = sizeof(rec_payload);
    assert(cadf_doc_push_extension_record(doc, &rec) == CADF_OK);

    const uint8_t blob_bytes[5] = { 10, 20, 30, 40, 50 };
    assert(cadf_doc_set_blob(doc, 77, blob_bytes, sizeof(blob_bytes)) == CADF_OK);

    /* Save to file */
    assert(cadf_doc_save_path(doc, tmp_path, NULL) == CADF_OK);

    /* Reopen and verify */
    CadfDoc *reopened = NULL;
    assert(cadf_doc_open_path(tmp_path, NULL, &reopened) == CADF_OK);
    assert(reopened != NULL);

    uint16_t units_out = 0;
    assert(cadf_doc_get_units(reopened, &units_out) == CADF_OK && units_out == 11);
    assert(cadf_doc_layer_count(reopened) == 1);
    assert(cadf_doc_linetype_count(reopened) == 2);
    assert(cadf_doc_text_style_count(reopened) == 1);
    assert(cadf_doc_block_def_count(reopened) == 1);
    assert(cadf_doc_layout_count(reopened) == 1);
    assert(cadf_doc_custom_entity_count(reopened) == 1);
    assert(cadf_doc_extension_record_count(reopened) == 1);
    assert(cadf_doc_blob_count(reopened) == 1);

    /* Read space 0 in small batches (5 per batch) and verify strict (draw_order, entity_id) order */
    CadfSpaceReader *reader = NULL;
    assert(cadf_doc_read_space_begin(reopened, 0, 5, &reader) == CADF_OK);
    assert(cadf_space_reader_space_id(reader) == 0);

    size_t total_read = 0;
    uint32_t expected_draw_order = 1;
    for (;;) {
        CadfReadBatchView *batch = NULL;
        assert(cadf_space_reader_next_batch(reader, &batch) == CADF_OK);
        if (batch == NULL) {
            break;
        }
        for (size_t i = 0; i < batch->total_count; ++i) {
            uint8_t kind = batch->order_kinds[i];
            uint32_t idx = batch->order_indices[i];
            uint32_t draw_ord = 0;
            switch (kind) {
                case CADF_ENTITY_KIND_BLOCK_INSERT: draw_ord = batch->block_inserts.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_MTEXT:        draw_ord = batch->mtexts.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_TEXT:         draw_ord = batch->texts.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_HATCH:        draw_ord = batch->hatches.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_SPLINE:       draw_ord = batch->splines.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_LWPOLYLINE:   draw_ord = batch->lwpolylines.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_POLYLINE3D:   draw_ord = batch->polylines3d.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_ELLIPSE:      draw_ord = batch->ellipses.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_ARC:          draw_ord = batch->arcs.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_CIRCLE:       draw_ord = batch->circles.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_LINE:         draw_ord = batch->lines.common[idx].draw_order; break;
                case CADF_ENTITY_KIND_POINT:        draw_ord = batch->points.common[idx].draw_order; break;
                default: assert(0 && "unexpected entity kind");
            }
            assert(draw_ord == expected_draw_order);
            expected_draw_order++;
            total_read++;
        }
        cadf_read_batch_free(batch);
    }
    assert(total_read == 12);
    cadf_space_reader_free(reader);

    /* IndexedReader AABB query */
    CadfIndexedReader *idx_reader = NULL;
    assert(cadf_indexed_reader_open_path(tmp_path, NULL, &idx_reader) == CADF_OK);
    CadfAabb3 query_box = { { -50.0, -50.0, -50.0 }, { 50.0, 50.0, 50.0 } };
    size_t tile_count = 0;
    assert(cadf_indexed_reader_query_aabb(idx_reader, 0, &query_box, NULL, 0, &tile_count) == CADF_OK);
    assert(tile_count >= 1);
    cadf_indexed_reader_free(idx_reader);

    /* Sidecar export + import round-trip */
    CadfByteBuffer *sidecar = NULL;
    assert(cadf_doc_export_sidecar_bytes(reopened, &sidecar) == CADF_OK);
    assert(cadf_byte_buffer_len(sidecar) > 16);

    CadfDoc *dst = NULL;
    assert(cadf_doc_new(&dst) == CADF_OK);
    assert(cadf_doc_import_sidecar_bytes(dst, cadf_byte_buffer_data(sidecar), cadf_byte_buffer_len(sidecar)) == CADF_OK);
    assert(cadf_doc_custom_entity_count(dst) == 1);
    assert(cadf_doc_extension_record_count(dst) == 1);
    assert(cadf_doc_blob_count(dst) == 1);
    assert(cadf_doc_metadata_property_count(dst) == 1);

    cadf_doc_free(dst);
    cadf_byte_buffer_free(sidecar);
    cadf_doc_free(reopened);
    cadf_doc_free(doc);
}

static void test_v02_abi_v2_full_roundtrip(void) {
    /* 1. ABI v2 version + frozen v1 CadfReadBatchView layout assertions */
    assert(CADF_ABI_VERSION == 2);
    assert(cadf_abi_version() == 2);
    assert(offsetof(CadfReadBatchView, total_count) == 0);
    assert(offsetof(CadfReadBatchView, order_kinds) > offsetof(CadfReadBatchView, total_count));
    assert(offsetof(CadfReadBatchView, order_indices) > offsetof(CadfReadBatchView, order_kinds));
    assert(offsetof(CadfReadBatchView, points) > offsetof(CadfReadBatchView, order_indices));
    assert(offsetof(CadfReadBatchView, block_inserts) > offsetof(CadfReadBatchView, points));
    assert(offsetof(CadfReadBatchView, _backing) > offsetof(CadfReadBatchView, block_inserts));

    /* 2. NULL-safe opaque batch getters */
    assert(cadf_read_batch_dimensions(NULL) == NULL);
    assert(cadf_read_batch_viewports(NULL) == NULL);
    assert(cadf_read_batch_rays(NULL) == NULL);
    assert(cadf_read_batch_xlines(NULL) == NULL);
    assert(cadf_read_batch_leaders(NULL) == NULL);
    assert(cadf_read_batch_mleaders(NULL) == NULL);
    assert(cadf_read_batch_tables(NULL) == NULL);

    CadfDoc *doc = NULL;
    assert(cadf_doc_new(&doc) == CADF_OK);

    /* 3. ABI struct_size mismatch rejection for all 3 new style structs */
    CadfDimStyleInfo bad_ds;
    memset(&bad_ds, 0, sizeof(bad_ds));
    bad_ds.struct_size = 1;
    assert(cadf_doc_upsert_dim_style(doc, &bad_ds) == CADF_ERR_ABI_MISMATCH);

    CadfMLeaderStyleInfo bad_mls;
    memset(&bad_mls, 0, sizeof(bad_mls));
    bad_mls.struct_size = 1;
    assert(cadf_doc_upsert_mleader_style(doc, &bad_mls) == CADF_ERR_ABI_MISMATCH);

    CadfTableStyleInfo bad_ts;
    memset(&bad_ts, 0, sizeof(bad_ts));
    bad_ts.struct_size = 1;
    assert(cadf_doc_upsert_table_style(doc, &bad_ts) == CADF_ERR_ABI_MISMATCH);

    /* Setup core tables */
    CadfLinetypeInfo lt0 = { 0, str_view("CONTINUOUS"), str_view("Solid"), NULL, 0 };
    assert(cadf_doc_upsert_linetype(doc, &lt0) == CADF_OK);
    CadfLayerInfo l0 = { 0, str_view("0"), { CADF_COLOR_INDEX, 7, 0, 0 }, 0, 25, CADF_LAYER_FLAG_PLOTTABLE };
    assert(cadf_doc_upsert_layer(doc, &l0) == CADF_OK);
    CadfTextStyleInfo txt0 = { 0, str_view("Standard"), str_view("txt.shx"), 0.0, 1.0, 0.0 };
    assert(cadf_doc_upsert_text_style(doc, &txt0) == CADF_OK);
    CadfBlockDefInfo blk1 = { 1, str_view("ArrowBlk"), { 0.0, 0.0, 0.0 }, { { 0.0, 0.0, 0.0 }, { 1.0, 1.0, 0.0 } }, 10 };
    assert(cadf_doc_upsert_block_def(doc, &blk1) == CADF_OK);
    CadfLayoutInfo model = { 0, str_view("Model"), CADF_SPACE_KIND_MODEL, { { 0.0, 0.0, 0.0 }, { 100.0, 100.0, 0.0 } }, true };
    assert(cadf_doc_upsert_layout(doc, &model) == CADF_OK);

    /* 4. Upsert all 3 v0.2 extended style tables */
    CadfDimStyleInfo ds;
    memset(&ds, 0, sizeof(ds));
    ds.struct_size = sizeof(CadfDimStyleInfo);
    ds.id = 10;
    ds.name = str_view("ISO-25");
    ds.text_style_id = 0;
    ds.has_arrow_block_1 = true;
    ds.arrow_block_1 = 1;
    ds.text_height = 2.5;
    ds.arrow_size = 2.5;
    ds.ext_line_offset = 0.625;
    ds.ext_line_extend = 1.25;
    ds.text_gap = 0.625;
    ds.scale_factor = 1.0;
    ds.linear_scale = 1.0;
    ds.dim_line_color.tag = CADF_COLOR_BY_BLOCK;
    ds.ext_line_color.tag = CADF_COLOR_BY_BLOCK;
    ds.text_color.tag = CADF_COLOR_BY_BLOCK;
    ds.linear_precision = 2;
    ds.decimal_separator = '.';
    ds.post_fix = str_view("<> mm");
    ds.alt_units_enabled = false;
    ds.alt_scale = 0.03937;
    ds.alt_precision = 2;
    ds.alt_post_fix = str_view("");
    assert(cadf_doc_upsert_dim_style(doc, &ds) == CADF_OK);

    CadfMLeaderStyleInfo mls;
    memset(&mls, 0, sizeof(mls));
    mls.struct_size = sizeof(CadfMLeaderStyleInfo);
    mls.id = 20;
    mls.name = str_view("MLStandard");
    mls.text_style_id = 0;
    mls.leader_color.tag = CADF_COLOR_BY_LAYER;
    mls.text_color.tag = CADF_COLOR_BY_LAYER;
    mls.leader_type = 1;
    mls.content_type = 2;
    mls.arrow_size = 2.5;
    mls.text_height = 2.5;
    mls.dogleg_length = 8.0;
    mls.landing_gap = 1.0;
    mls.enable_landing = true;
    mls.enable_dogleg = true;
    mls.scale = 1.0;
    assert(cadf_doc_upsert_mleader_style(doc, &mls) == CADF_OK);

    CadfTableStyleInfo tbs;
    memset(&tbs, 0, sizeof(tbs));
    tbs.struct_size = sizeof(CadfTableStyleInfo);
    tbs.id = 30;
    tbs.name = str_view("TblStandard");
    tbs.text_style_id = 0;
    tbs.flow_direction = 0;
    tbs.horizontal_cell_margin = 1.5;
    tbs.vertical_cell_margin = 1.0;
    tbs.title_text_height = 4.0;
    tbs.header_text_height = 3.0;
    tbs.data_text_height = 2.5;
    tbs.grid_color.tag = CADF_COLOR_BY_LAYER;
    tbs.text_color.tag = CADF_COLOR_BY_LAYER;
    assert(cadf_doc_upsert_table_style(doc, &tbs) == CADF_OK);

    /* 5. Push all 8 DimensionKind variants + DimStyleOverrides + AssociativeBinding */
    CadfCommonProps dim_cp[8];
    uint32_t dim_sids[8];
    CadfDimStyleOverrides dim_ovrs[8];
    uint8_t dim_kinds[8] = {
        CADF_DIM_KIND_LINEAR, CADF_DIM_KIND_ALIGNED, CADF_DIM_KIND_ANGULAR,
        CADF_DIM_KIND_ANGULAR_3P, CADF_DIM_KIND_DIAMETER, CADF_DIM_KIND_RADIUS,
        CADF_DIM_KIND_ORDINATE, CADF_DIM_KIND_ARC_LENGTH
    };
    double dp1[8][3], dp2[8][3], dp3[8][3], dp4[8][3], dp5[8][3];
    double ds1[8], ds2[8], drot[8];
    bool dkflag[8], dhas_mid[8], dhas_txt[8], dhas_meas[8], dhas_blk[8];
    double dmid[8][3], dmeas[8];
    CadfStrView dtxt[8];
    uint8_t datt[8];
    uint32_t dblk[8];
    CadfAssociativeBindingHeader dassoc[8];
    for (int i = 0; i < 8; ++i) {
        dim_cp[i] = make_common((uint64_t)(100 + i), (uint32_t)(1 + i), 0);
        dim_sids[i] = 10;
        memset(&dim_ovrs[i], 0, sizeof(dim_ovrs[i]));
        dp1[i][0] = 0.0; dp1[i][1] = 0.0; dp1[i][2] = 0.0;
        dp2[i][0] = 10.0; dp2[i][1] = 0.0; dp2[i][2] = 0.0;
        dp3[i][0] = 5.0; dp3[i][1] = 5.0; dp3[i][2] = 0.0;
        dp4[i][0] = 5.0; dp4[i][1] = 10.0; dp4[i][2] = 0.0;
        dp5[i][0] = 7.0; dp5[i][1] = 7.0; dp5[i][2] = 0.0;
        ds1[i] = 0.0; ds2[i] = 0.0; drot[i] = 0.0;
        dkflag[i] = (i == 6);
        dhas_mid[i] = (i == 0);
        dmid[i][0] = 5.0; dmid[i][1] = 6.0; dmid[i][2] = 0.0;
        dhas_txt[i] = (i == 0);
        dtxt[i] = str_view("10.00 mm");
        datt[i] = 5;
        dhas_meas[i] = (i == 0);
        dmeas[i] = 10.0;
        dhas_blk[i] = false;
        dblk[i] = 0;
        memset(&dassoc[i], 0, sizeof(dassoc[i]));
    }
    dim_ovrs[0].mask = CADF_DIM_OVR_TEXT_HEIGHT | CADF_DIM_OVR_POST_FIX;
    dim_ovrs[0].text_height = 3.5;
    dim_ovrs[0].post_fix = str_view("<> cm");
    CadfAssociativeAnchor dim_anchor = { 200, CADF_SUB_ELEMENT_VERTEX, 0, 1, 0x12345678ULL };
    dassoc[0].has_binding = true;
    dassoc[0].on_delete = 1;
    dassoc[0].on_target_modify = 0;
    dassoc[0].anchor_offset = 0;
    dassoc[0].anchor_count = 1;

    CadfDimensionBatch dim_batch;
    memset(&dim_batch, 0, sizeof(dim_batch));
    dim_batch.count = 8;
    dim_batch.common = dim_cp;
    dim_batch.dim_style_ids = dim_sids;
    dim_batch.overrides = dim_ovrs;
    dim_batch.kinds = dim_kinds;
    dim_batch.p1 = dp1; dim_batch.p2 = dp2; dim_batch.p3 = dp3; dim_batch.p4 = dp4; dim_batch.p5 = dp5;
    dim_batch.scalar1 = ds1; dim_batch.scalar2 = ds2; dim_batch.kind_flags = dkflag;
    dim_batch.has_text_midpoint = dhas_mid; dim_batch.text_midpoints = dmid;
    dim_batch.has_text_override = dhas_txt; dim_batch.text_overrides = dtxt;
    dim_batch.text_rotations = drot; dim_batch.attachment_points = datt;
    dim_batch.has_actual_measurement = dhas_meas; dim_batch.actual_measurements = dmeas;
    dim_batch.has_assoc_block_id = dhas_blk; dim_batch.assoc_block_ids = dblk;
    dim_batch.associatives = dassoc; dim_batch.assoc_anchors = &dim_anchor; dim_batch.assoc_anchors_len = 1;
    assert(cadf_doc_push_dimensions(doc, 0, &dim_batch) == CADF_OK);

    /* 6. Push Viewport with InlineLoop clip + ViewportLayerOverride */
    CadfCommonProps vp_cp = make_common(200, 9, 0);
    double vp_c[1][3] = { { 50.0, 25.0, 0.0 } };
    double vp_w[1] = { 80.0 }, vp_h[1] = { 40.0 };
    double vp_vc[1][2] = { { 0.0, 0.0 } };
    double vp_vt[1][3] = { { 10.0, 20.0, 0.0 } };
    double vp_vd[1][3] = { { 0.0, 0.0, 1.0 } };
    double vp_vh[1] = { 50.0 }, vp_tw[1] = { 0.25 }, vp_lens[1] = { 50.0 };
    double vp_fc[1] = { 0.0 }, vp_bc[1] = { 0.0 };
    int16_t vp_num[1] = { 2 };
    uint32_t vp_fl[1] = { CADF_VIEWPORT_FLAG_ON | CADF_VIEWPORT_FLAG_NON_RECT_CLIP };
    uint8_t vp_ck[1] = { CADF_VIEWPORT_CLIP_INLINE_LOOP };
    uint32_t vp_cvo[2] = { 0, 3 };
    double vp_cv[3][2] = { { 0.0, 0.0 }, { 80.0, 0.0 }, { 40.0, 40.0 } };
    uint32_t vp_loo[2] = { 0, 1 };
    CadfViewportLayerOverride vp_lo;
    memset(&vp_lo, 0, sizeof(vp_lo));
    vp_lo.layer_id = 0;
    vp_lo.frozen = true;
    vp_lo.has_color = true;
    vp_lo.color.tag = CADF_COLOR_INDEX;
    vp_lo.color.r = 1;

    CadfViewportBatch vp_batch;
    memset(&vp_batch, 0, sizeof(vp_batch));
    vp_batch.count = 1;
    vp_batch.common = &vp_cp;
    vp_batch.centers = vp_c; vp_batch.widths = vp_w; vp_batch.heights = vp_h;
    vp_batch.view_centers = vp_vc; vp_batch.view_targets = vp_vt; vp_batch.view_directions = vp_vd;
    vp_batch.view_heights = vp_vh; vp_batch.twist_angles = vp_tw; vp_batch.lens_lengths = vp_lens;
    vp_batch.front_clip_zs = vp_fc; vp_batch.back_clip_zs = vp_bc;
    vp_batch.viewport_numbers = vp_num; vp_batch.status_flags = vp_fl;
    vp_batch.clip_kinds = vp_ck;
    vp_batch.clip_vertex_offsets = vp_cvo; vp_batch.clip_vertices = vp_cv; vp_batch.clip_vertices_len = 3;
    vp_batch.layer_override_offsets = vp_loo; vp_batch.layer_overrides = &vp_lo; vp_batch.layer_overrides_len = 1;
    assert(cadf_doc_push_viewports(doc, 0, &vp_batch) == CADF_OK);

    /* 7. Push Ray & XLine */
    CadfCommonProps ray_cp = make_common(201, 10, 0);
    double r_orig[1][3] = { { 1.0, 2.0, 3.0 } }, r_dir[1][3] = { { 1.0, 0.0, 0.0 } };
    CadfRayBatch ray_batch = { 1, &ray_cp, r_orig, r_dir };
    assert(cadf_doc_push_rays(doc, 0, &ray_batch) == CADF_OK);

    CadfCommonProps xl_cp = make_common(202, 11, 0);
    double x_orig[1][3] = { { 4.0, 5.0, 6.0 } }, x_dir[1][3] = { { 0.0, 1.0, 0.0 } };
    CadfXLineBatch xl_batch = { 1, &xl_cp, x_orig, x_dir };
    assert(cadf_doc_push_xlines(doc, 0, &xl_batch) == CADF_OK);

    /* 8. Push Leader */
    CadfCommonProps ldr_cp = make_common(203, 12, 0);
    uint32_t ldr_vo[2] = { 0, 2 };
    double ldr_v[2][3] = { { 0.0, 0.0, 0.0 }, { 10.0, 10.0, 0.0 } };
    uint32_t ldr_ds[1] = { 10 };
    bool ldr_has_ann[1] = { true };
    uint64_t ldr_ann[1] = { 200 };
    uint8_t ldr_atype[1] = { 0 };
    bool ldr_t[1] = { true }, ldr_f[1] = { false };
    double ldr_hdir[1][3] = { { 1.0, 0.0, 0.0 } };
    double ldr_th[1] = { 2.5 }, ldr_tw[1] = { 20.0 };
    CadfLeaderBatch ldr_batch;
    memset(&ldr_batch, 0, sizeof(ldr_batch));
    ldr_batch.count = 1;
    ldr_batch.common = &ldr_cp;
    ldr_batch.vertex_offsets = ldr_vo; ldr_batch.vertices = ldr_v; ldr_batch.vertices_len = 2;
    ldr_batch.dim_style_ids = ldr_ds;
    ldr_batch.has_annotation_ref = ldr_has_ann; ldr_batch.annotation_refs = ldr_ann;
    ldr_batch.annotation_types = ldr_atype;
    ldr_batch.arrowhead_enabled = ldr_t; ldr_batch.hookline_enabled = ldr_t;
    ldr_batch.hookline_positive_x = ldr_t; ldr_batch.spline_path = ldr_f;
    ldr_batch.horizontal_dirs = ldr_hdir; ldr_batch.text_heights = ldr_th; ldr_batch.text_widths = ldr_tw;
    assert(cadf_doc_push_leaders(doc, 0, &ldr_batch) == CADF_OK);

    /* 9. Push MLeader */
    CadfCommonProps ml_cp = make_common(204, 13, 0);
    uint32_t ml_sid[1] = { 20 };
    uint32_t ml_co[2] = { 0, 1 };
    CadfMLeaderClusterInfo ml_cl = { { 20.0, 20.0, 0.0 }, { 1.0, 0.0, 0.0 }, 8.0, 0, 1 };
    uint32_t ml_lvo[2] = { 0, 2 };
    double ml_lv[2][3] = { { 5.0, 5.0, 0.0 }, { 20.0, 20.0, 0.0 } };
    CadfMLeaderContentInfo ml_cnt;
    memset(&ml_cnt, 0, sizeof(ml_cnt));
    ml_cnt.kind = CADF_MLEADER_CONTENT_MTEXT;
    ml_cnt.position[0] = 29.0; ml_cnt.position[1] = 20.0;
    ml_cnt.direction[0] = 1.0;
    ml_cnt.text = str_view("MLeader Note");
    ml_cnt.text_style_id = 0;
    ml_cnt.text_height = 2.5;
    ml_cnt.width = 40.0;
    ml_cnt.attachment = 4;
    ml_cnt.color.tag = CADF_COLOR_BY_LAYER;
    double ml_sc[1] = { 1.0 };
    uint8_t ml_lt[1] = { 1 };
    CadfMLeaderBatch ml_batch;
    memset(&ml_batch, 0, sizeof(ml_batch));
    ml_batch.count = 1;
    ml_batch.common = &ml_cp; ml_batch.style_ids = ml_sid;
    ml_batch.cluster_offsets = ml_co; ml_batch.clusters = &ml_cl; ml_batch.clusters_len = 1;
    ml_batch.line_vertex_offsets = ml_lvo; ml_batch.total_lines = 1;
    ml_batch.line_vertices = ml_lv; ml_batch.line_vertices_len = 2;
    ml_batch.contents = &ml_cnt;
    ml_batch.scales = ml_sc; ml_batch.leader_types = ml_lt;
    ml_batch.enable_landing = ldr_t; ml_batch.enable_dogleg = ldr_t;
    assert(cadf_doc_push_mleaders(doc, 0, &ml_batch) == CADF_OK);

    /* 10. Push Table with cells and merge */
    CadfCommonProps tb_cp = make_common(205, 14, 0);
    uint32_t tb_sid[1] = { 30 };
    double tb_pos[1][3] = { { 0.0, 50.0, 0.0 } }, tb_dir[1][3] = { { 1.0, 0.0, 0.0 } };
    uint32_t tb_rows[1] = { 2 }, tb_cols[1] = { 2 };
    uint32_t tb_rho[2] = { 0, 2 }, tb_cwo[2] = { 0, 2 };
    double tb_rh[2] = { 10.0, 10.0 }, tb_cw[2] = { 25.0, 25.0 };
    uint8_t tb_fl[1] = { 0 };
    uint32_t tb_co[2] = { 0, 1 }, tb_mo[2] = { 0, 1 };
    CadfTableCellInfo tb_cell;
    memset(&tb_cell, 0, sizeof(tb_cell));
    tb_cell.row = 0; tb_cell.col = 0;
    tb_cell.content_kind = CADF_TABLE_CELL_TEXT;
    tb_cell.text = str_view("Header");
    tb_cell.alignment = 5;
    tb_cell.border_mask = 0x0F;
    CadfTableCellMergeInfo tb_merge = { 0, 0, 0, 1 };
    CadfTableBatch tb_batch;
    memset(&tb_batch, 0, sizeof(tb_batch));
    tb_batch.count = 1;
    tb_batch.common = &tb_cp; tb_batch.style_ids = tb_sid;
    tb_batch.positions = tb_pos; tb_batch.directions = tb_dir;
    tb_batch.rows = tb_rows; tb_batch.cols = tb_cols;
    tb_batch.row_height_offsets = tb_rho; tb_batch.row_heights = tb_rh; tb_batch.row_heights_len = 2;
    tb_batch.col_width_offsets = tb_cwo; tb_batch.col_widths = tb_cw; tb_batch.col_widths_len = 2;
    tb_batch.flow_directions = tb_fl;
    tb_batch.cell_offsets = tb_co; tb_batch.cells = &tb_cell; tb_batch.cells_len = 1;
    tb_batch.merge_offsets = tb_mo; tb_batch.merges = &tb_merge; tb_batch.merges_len = 1;
    assert(cadf_doc_push_tables(doc, 0, &tb_batch) == CADF_OK);

    /* Save to buffer, reopen, and verify full v0.2 round-trip */
    CadfByteBuffer *buf = NULL;
    assert(cadf_doc_save_buffer(doc, NULL, &buf) == CADF_OK);
    CadfDoc *reopened = NULL;
    assert(cadf_doc_open_buffer(cadf_byte_buffer_data(buf), cadf_byte_buffer_len(buf), NULL, &reopened) == CADF_OK);

    assert(cadf_doc_dim_style_count(reopened) == 1);
    assert(cadf_doc_mleader_style_count(reopened) == 1);
    assert(cadf_doc_table_style_count(reopened) == 1);
    CadfDimStyleInfo ds_out;
    assert(cadf_doc_get_dim_style(reopened, 0, &ds_out) == CADF_OK);
    assert(ds_out.struct_size == sizeof(CadfDimStyleInfo));
    assert(ds_out.id == 10 && ds_out.has_arrow_block_1 && ds_out.arrow_block_1 == 1);
    assert(ds_out.post_fix.len == 5 && memcmp(ds_out.post_fix.ptr, "<> mm", 5) == 0);

    CadfSpaceReader *reader = NULL;
    assert(cadf_doc_read_space_begin(reopened, 0, 64, &reader) == CADF_OK);
    CadfReadBatchView *view = NULL;
    assert(cadf_space_reader_next_batch(reader, &view) == CADF_OK);
    assert(view != NULL && view->total_count == 14);

    const CadfDimensionBatch *rd_dim = cadf_read_batch_dimensions(view);
    const CadfViewportBatch *rd_vp = cadf_read_batch_viewports(view);
    const CadfRayBatch *rd_ray = cadf_read_batch_rays(view);
    const CadfXLineBatch *rd_xl = cadf_read_batch_xlines(view);
    const CadfLeaderBatch *rd_ldr = cadf_read_batch_leaders(view);
    const CadfMLeaderBatch *rd_ml = cadf_read_batch_mleaders(view);
    const CadfTableBatch *rd_tb = cadf_read_batch_tables(view);
    assert(rd_dim != NULL && rd_dim->count == 8);
    assert(rd_dim->overrides[0].mask == (CADF_DIM_OVR_TEXT_HEIGHT | CADF_DIM_OVR_POST_FIX));
    assert(rd_dim->overrides[0].text_height == 3.5);
    assert(rd_dim->associatives[0].has_binding && rd_dim->associatives[0].anchor_count == 1);
    assert(rd_vp != NULL && rd_vp->count == 1 && rd_vp->clip_vertices_len == 3 && rd_vp->layer_overrides_len == 1);
    assert(rd_ray != NULL && rd_ray->count == 1 && rd_ray->origins[0][0] == 1.0);
    assert(rd_xl != NULL && rd_xl->count == 1 && rd_xl->origins[0][1] == 5.0);
    assert(rd_ldr != NULL && rd_ldr->count == 1 && rd_ldr->has_annotation_ref[0] && rd_ldr->annotation_refs[0] == 200);
    assert(rd_ml != NULL && rd_ml->count == 1 && rd_ml->clusters_len == 1 && rd_ml->contents[0].kind == CADF_MLEADER_CONTENT_MTEXT);
    assert(rd_tb != NULL && rd_tb->count == 1 && rd_tb->cells_len == 1 && rd_tb->merges_len == 1);

    /* Verify strict (draw_order, entity_id) ordering across all 14 v0.2 entities */
    for (size_t i = 0; i < view->total_count; ++i) {
        uint8_t k = view->order_kinds[i];
        uint32_t ix = view->order_indices[i];
        uint32_t dord = 0;
        switch (k) {
            case CADF_ENTITY_KIND_DIMENSION: dord = rd_dim->common[ix].draw_order; break;
            case CADF_ENTITY_KIND_VIEWPORT:  dord = rd_vp->common[ix].draw_order; break;
            case CADF_ENTITY_KIND_RAY:       dord = rd_ray->common[ix].draw_order; break;
            case CADF_ENTITY_KIND_XLINE:     dord = rd_xl->common[ix].draw_order; break;
            case CADF_ENTITY_KIND_LEADER:    dord = rd_ldr->common[ix].draw_order; break;
            case CADF_ENTITY_KIND_MLEADER:   dord = rd_ml->common[ix].draw_order; break;
            case CADF_ENTITY_KIND_TABLE:     dord = rd_tb->common[ix].draw_order; break;
            default: assert(0 && "unexpected v0.2 kind");
        }
        assert(dord == (uint32_t)(i + 1));
    }

    cadf_read_batch_free(view);
    cadf_space_reader_free(reader);

    /* 11. CSDC v3 sidecar extended style ID remapping */
    CadfExtensionDecl ext_decl = { 1, 1, 0, false, str_view("app.spanlane.v02test") };
    assert(cadf_doc_declare_extension(reopened, &ext_decl) == CADF_OK);
    CadfTypedRef srefs[3] = {
        { CADF_REF_KIND_DIM_STYLE, 0, 10 },
        { CADF_REF_KIND_MLEADER_STYLE, 0, 20 },
        { CADF_REF_KIND_TABLE_STYLE, 0, 30 },
    };
    const uint8_t spayload[2] = { 0x42, 0x99 };
    CadfExtensionRecordInfo srec;
    memset(&srec, 0, sizeof(srec));
    srec.record_id = 55;
    srec.extension_id = 1;
    srec.binding_kind = CADF_BINDING_DOCUMENT;
    srec.refs_ptr = srefs;
    srec.refs_len = 3;
    srec.payload.ptr = spayload;
    srec.payload.len = sizeof(spayload);
    assert(cadf_doc_push_extension_record(reopened, &srec) == CADF_OK);

    CadfByteBuffer *sc = NULL;
    assert(cadf_doc_export_sidecar_bytes(reopened, &sc) == CADF_OK);

    CadfDoc *remapped = NULL;
    assert(cadf_doc_new(&remapped) == CADF_OK);
    ds.id = 100;
    mls.id = 200;
    tbs.id = 300;
    assert(cadf_doc_upsert_dim_style(remapped, &ds) == CADF_OK);
    assert(cadf_doc_upsert_mleader_style(remapped, &mls) == CADF_OK);
    assert(cadf_doc_upsert_table_style(remapped, &tbs) == CADF_OK);
    assert(cadf_doc_import_sidecar_bytes(remapped, cadf_byte_buffer_data(sc), cadf_byte_buffer_len(sc)) == CADF_OK);

    CadfExtensionRecordInfo rec_out;
    assert(cadf_doc_get_extension_record(remapped, 0, &rec_out) == CADF_OK);
    assert(rec_out.refs_len == 3);
    assert(rec_out.refs_ptr[0].kind == CADF_REF_KIND_DIM_STYLE && rec_out.refs_ptr[0].target_id == 100);
    assert(rec_out.refs_ptr[1].kind == CADF_REF_KIND_MLEADER_STYLE && rec_out.refs_ptr[1].target_id == 200);
    assert(rec_out.refs_ptr[2].kind == CADF_REF_KIND_TABLE_STYLE && rec_out.refs_ptr[2].target_id == 300);

    cadf_doc_free(remapped);
    cadf_byte_buffer_free(sc);
    cadf_doc_free(reopened);
    cadf_byte_buffer_free(buf);
    cadf_doc_free(doc);
}

int main(int argc, char **argv) {
    const char *tmp_path = (argc > 1) ? argv[1] : "/tmp/cadf_ffi_c99_test.cadf";
    test_abi_layout_and_guards();
    test_full_12_entity_roundtrip(tmp_path);
    test_v02_abi_v2_full_roundtrip();
    printf("abi_c99: PASS\n");
    return 0;
}
